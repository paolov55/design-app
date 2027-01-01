//! Image > Looks: the colour, light and texture of a picture as one thing that can
//! be given to other pictures, ready-made or saved by name.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tandem_core::raster_tools::{Filter, Op, Step, create_step};
use tandem_core::{Command, LayerId, Props};
use tandem_i18n::{noop, tr, trf};

use crate::editor::Editor;

/// The settings of a picture, without anything that belongs to its own shapes:
/// brush work, masked adjustments, blurs and distortions stay with their picture.
#[derive(Clone, Serialize, Deserialize)]
pub struct Look {
    pub name: String,
    pub steps: Vec<Step>,
}

/// Whether a step is part of a picture's look.
fn in_look(step: &Step) -> bool {
    step.mask.is_none()
        && matches!(
            step.op,
            Op::Adjust(_)
                | Op::Filter(
                    Filter::Sharpen { .. }
                        | Filter::UnsharpMask { .. }
                        | Filter::AddNoise { .. }
                        | Filter::Vignette { .. }
                        | Filter::ShadowsHighlights { .. }
                        | Filter::Clarity { .. }
                )
        )
}

/// Noise reduction corrects one photo, so a look leaves it alone, but copying
/// the adjustments of a photo takes it along.
fn in_copy(step: &Step) -> bool {
    let noise = matches!(step.op, Op::Filter(Filter::ReduceNoise { .. }));
    in_look(step) || (noise && step.mask.is_none())
}

/// What of a picture's edits would be saved as a look.
pub fn of(props: &Props) -> Vec<Step> {
    let steps = props.edits.steps.iter().map(|s| Step::clone(s));
    steps.filter(|s| s.enabled && in_look(s)).collect()
}

type Recipe = &'static [(&'static str, fn() -> Value)];

/// The ready-made looks: each is a list of tools and their settings.
const READY: [(&str, Recipe); 6] = [
    (
        noop("Warm"),
        &[
            ("temperature", || json!({"temperature": 28})),
            ("vibrance", || json!({"vibrance": 15})),
        ],
    ),
    (
        noop("Cool"),
        &[
            ("temperature", || json!({"temperature": -28})),
            ("brightness_contrast", || json!({"contrast": 8})),
        ],
    ),
    (
        noop("Vivid"),
        &[
            ("vibrance", || json!({"vibrance": 40})),
            ("brightness_contrast", || json!({"contrast": 14})),
            ("clarity", || json!({"amount": 15})),
        ],
    ),
    (
        noop("Soft matte"),
        &[
            (
                "curves",
                || json!({"rgb": [[0, 32], [70, 80], [190, 192], [255, 240]]}),
            ),
            ("vibrance", || json!({"saturation": -10})),
        ],
    ),
    (
        noop("Faded film"),
        &[
            (
                "curves",
                || json!({"rgb": [[0, 22], [128, 132], [255, 244]]}),
            ),
            ("temperature", || json!({"temperature": 12})),
            ("add_noise", || json!({"amount": 5, "monochrome": true})),
            ("vignette", || json!({"amount": -22})),
        ],
    ),
    (
        noop("Punchy black and white"),
        &[
            ("black_and_white", || json!({})),
            ("brightness_contrast", || json!({"contrast": 28})),
        ],
    ),
];

/// The commands that give the picture on a layer a look, in place of the one it had.
fn give(look: &[Step], id: LayerId, props: &Props) -> Vec<Command> {
    replace(look, id, props, in_look)
}

/// The commands that put `steps` on a layer's picture in place of those of its
/// own that `goes` picks out.
fn replace(steps: &[Step], id: LayerId, props: &Props, goes: fn(&Step) -> bool) -> Vec<Command> {
    let had = props.edits.steps.iter().filter(|s| goes(s));
    let take = had.map(|s| Command::RemoveEdit { id, step: s.id });
    let add = steps.iter().map(|step| {
        let step = Box::new(step.clone());
        Command::AddEdit { id, step }
    });
    take.chain(add).collect()
}

/// The ready-made looks and the person's own, which are numbered after them.
#[derive(Clone, Default)]
pub struct Looks {
    pub saved: Vec<Look>,
    /// Where the saved ones are kept. Without one they last until the app closes.
    path: Option<PathBuf>,
}

impl Looks {
    pub const READY: usize = READY.len();

    /// A file that is missing or cannot be read gives no saved looks.
    pub fn load(path: Option<PathBuf>) -> Self {
        let saved = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Looks { saved, path }
    }

    /// Next to the app's other files.
    pub fn default_path() -> Option<PathBuf> {
        let recovery = crate::app::recovery_folder()?;
        Some(recovery.parent()?.join("looks.json"))
    }

    fn write(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // In full beside the file first, so a crash cannot lose the saved looks.
        let new = path.with_extension("new");
        std::fs::write(&new, serde_json::to_vec_pretty(&self.saved)?)?;
        std::fs::rename(new, path)
    }

    pub fn ready_names() -> impl Iterator<Item = &'static str> {
        READY.iter().map(|(name, _)| *name)
    }

    /// Every look's name, ready-made first.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let ready = READY.iter().map(|(name, _)| -> &str { name });
        ready.chain(self.saved.iter().map(|l| l.name.as_str()))
    }

    /// The commands that give a picture the look called `name`, whatever its
    /// capitals. One the person saved comes before a ready-made one of that name.
    pub fn commands(&self, name: &str, id: LayerId, props: &Props) -> Option<Vec<Command>> {
        let wanted = name.trim().to_lowercase();
        let names: Vec<&str> = self.names().collect();
        let at = names.iter().rposition(|n| n.to_lowercase() == wanted)?;
        Some(give(&self.steps(at)?, id, props))
    }

    fn steps(&self, at: usize) -> Option<Vec<Step>> {
        match READY.get(at) {
            Some((_, recipe)) => Some(
                recipe
                    .iter()
                    .filter_map(|(tool, settings)| create_step(tool, &settings()).ok())
                    .collect(),
            ),
            None => Some(self.saved.get(at - READY.len())?.steps.clone()),
        }
    }
}

impl Editor {
    /// Gives the selected pictures a look, in place of the one they had, as one
    /// undo step.
    pub fn apply_look(&mut self, at: usize) {
        let Some(look) = self.looks.steps(at) else {
            return;
        };
        let images = self.selected_images();
        if images.is_empty() {
            self.say(tr("Select a picture first."));
            return;
        }
        let mut commands = Vec::new();
        for (id, props, _) in images {
            commands.extend(give(&look, id, &props));
        }
        self.run_step(commands);
    }

    /// Whether the selected picture has adjustments that can be copied.
    pub fn can_copy_adjustments(&self) -> bool {
        let images = self.selected_images();
        let first = images.first();
        first.is_some_and(|(_, props, _)| props.edits.steps.iter().any(|s| s.enabled && in_copy(s)))
    }

    /// Image > Copy adjustments: keeps the selected picture's colour, light and
    /// texture settings until others are copied.
    pub fn copy_adjustments(&mut self) {
        let images = self.selected_images();
        let Some((_, props, _)) = images.first() else {
            self.say(tr("Select a picture first."));
            return;
        };
        let steps = props.edits.steps.iter().map(|s| Step::clone(s));
        let steps: Vec<Step> = steps.filter(|s| s.enabled && in_copy(s)).collect();
        if steps.is_empty() {
            self.say(tr("This picture has no adjustments to copy."));
            return;
        }
        self.copied_adjustments = Some(steps);
        self.say(tr("Adjustments copied."));
    }

    /// Gives the selected pictures the copied adjustments, in place of their
    /// own, as one undo step.
    pub fn paste_adjustments(&mut self) {
        let Some(steps) = self.copied_adjustments.clone() else {
            self.say(tr("Copy the adjustments of a picture first."));
            return;
        };
        let images = self.selected_images();
        if images.is_empty() {
            self.say(tr("Select a picture first."));
            return;
        }
        let commands = images
            .iter()
            .flat_map(|(id, props, _)| replace(&steps, *id, props, in_copy))
            .collect::<Vec<_>>();
        self.run_step(commands);
        match images.len() {
            1 => self.say(tr("Adjustments pasted onto the picture.")),
            count => self.say(trf!("Adjustments pasted onto {count} pictures.", count)),
        }
    }

    /// The picture a look would be saved from, if it has any settings to save.
    pub fn look_source(&self) -> Option<(LayerId, Vec<Step>)> {
        let (id, props, _) = self.selected_images().into_iter().next()?;
        let steps = of(&props);
        (!steps.is_empty()).then_some((id, steps))
    }

    /// Keeps the selected picture's settings under `name`, over any of that name.
    pub fn save_look(&mut self, name: &str) {
        let name = name.trim();
        let Some((_, steps)) = self.look_source() else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let look = Look {
            name: name.to_string(),
            steps,
        };
        match self.looks.saved.iter_mut().find(|l| l.name == look.name) {
            Some(there) => *there = look,
            None => self.looks.saved.push(look),
        }
        match self.looks.write() {
            Ok(()) => self.say(trf!("Saved the look “{name}”.", name = name)),
            Err(error) => self.say(error.to_string()),
        }
    }

    pub fn delete_look(&mut self, at: usize) {
        let saved = at.checked_sub(Looks::READY);
        let Some(saved) = saved.filter(|&i| i < self.looks.saved.len()) else {
            return;
        };
        self.looks.saved.remove(saved);
        if let Err(error) = self.looks.write() {
            self.say(error.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Tool;
    use tandem_core::{Document, TextEngine};

    fn picture(editor: &mut Editor) -> LayerId {
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 8, 8);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[90u8; 8 * 8 * 4]).unwrap();
        }
        editor.add_image("photo.png", png, None).unwrap()
    }

    #[test]
    fn every_ready_look_is_made_of_real_tools() {
        let looks = Looks::default();
        for (at, (name, recipe)) in READY.iter().enumerate() {
            let steps = looks.steps(at).unwrap();
            assert_eq!(steps.len(), recipe.len(), "{name}");
            assert!(steps.iter().all(in_look), "{name}");
        }
    }

    #[test]
    fn a_saved_look_goes_to_other_pictures_in_place_of_theirs() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        editor.tool = Tool::Move;
        let first = picture(&mut editor);
        let second = picture(&mut editor);
        let blur = create_step("gaussian_blur", &json!({})).unwrap();
        let cool = create_step("temperature", &json!({"temperature": -40})).unwrap();
        for step in [blur, cool] {
            let step = Box::new(step);
            editor.run_step([Command::AddEdit { id: second, step }]);
        }

        editor.selection = vec![first];
        editor.apply_look(0);
        editor.save_look("  Summer ");
        assert_eq!(editor.looks.saved[0].name, "Summer");

        editor.selection = vec![second];
        editor.apply_look(Looks::READY);
        let edits = |editor: &Editor, id| {
            let layer = editor.doc.layer(id).unwrap();
            let steps = &layer.props(editor.active).edits.steps;
            steps.iter().map(|s| s.op.clone()).collect::<Vec<_>>()
        };
        // The blur stays; the old temperature gives way to the look.
        let mut wanted = edits(&editor, first);
        wanted.insert(0, create_step("gaussian_blur", &json!({})).unwrap().op);
        assert_eq!(edits(&editor, second), wanted);

        editor.undo();
        assert_eq!(edits(&editor, second).len(), 2);
        editor.delete_look(Looks::READY);
        assert!(editor.looks.saved.is_empty());
    }

    #[test]
    fn looks_are_read_back_from_their_file() {
        let folder = std::env::temp_dir().join(format!("kinwell-looks-{}", std::process::id()));
        let path = folder.join("looks.json");
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        editor.looks = Looks::load(Some(path.clone()));
        picture(&mut editor);
        editor.apply_look(2);
        editor.save_look("Loud");
        let read = Looks::load(Some(path));
        assert_eq!(read.saved.len(), 1);
        assert_eq!(read.saved[0].steps.len(), 3);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn copied_adjustments_replace_those_of_every_selected_picture() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        editor.tool = Tool::Move;
        let source = picture(&mut editor);
        let others = [picture(&mut editor), picture(&mut editor)];
        let add = |editor: &mut Editor, id, tool: &str, settings: Value| {
            let step = Box::new(create_step(tool, &settings).unwrap());
            editor.run_step([Command::AddEdit { id, step }]);
        };
        add(
            &mut editor,
            source,
            "temperature",
            json!({"temperature": -40}),
        );
        add(&mut editor, source, "gaussian_blur", json!({}));
        add(
            &mut editor,
            others[0],
            "temperature",
            json!({"temperature": 30}),
        );
        add(&mut editor, others[1], "gaussian_blur", json!({}));

        editor.selection = vec![source];
        assert!(editor.can_copy_adjustments());
        editor.copy_adjustments();
        editor.selection = others.to_vec();
        editor.paste_adjustments();

        let steps = |editor: &Editor, id| {
            let layer = editor.doc.layer(id).unwrap();
            let steps = layer.props(editor.active).edits.steps;
            steps.iter().map(|s| s.op.clone()).collect::<Vec<_>>()
        };
        let temperature = create_step("temperature", &json!({"temperature": -40})).unwrap();
        let blur = create_step("gaussian_blur", &json!({})).unwrap();
        // The source's blur stays with it, and each picture keeps its own.
        assert_eq!(
            steps(&editor, others[0]),
            std::slice::from_ref(&temperature.op)
        );
        assert_eq!(steps(&editor, others[1]), [blur.op, temperature.op]);
        editor.undo();
        assert_ne!(steps(&editor, others[0]), steps(&editor, source)[..1]);
    }

    #[test]
    fn a_picture_without_adjustments_has_nothing_to_copy() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let id = picture(&mut editor);
        editor.selection = vec![id];
        assert!(!editor.can_copy_adjustments());
        editor.copy_adjustments();
        assert!(editor.copied_adjustments.is_none());
    }
}
