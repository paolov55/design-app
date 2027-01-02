//! What the assistant changed: every format before and after, and one undo for
//! the whole of it, however many steps it took. For the prompt box that is one
//! request. A connected assistant has no requests the app can see, so it is
//! everything since the person last changed the design.

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions, vec2};
use tandem_core::render::render_format;
use tandem_core::{Document, FormatId, TextEngine};
use tandem_i18n::{tr, trf};

use crate::editor::Editor;
use crate::theme;

use super::host::AiHistory;

/// Longest side of a preview, in pixels.
const SIDE: f32 = 300.0;
/// Height the previews are shown at, in points.
const SHOWN: f32 = 110.0;
/// Most layer names given for one format.
const NAMED: usize = 5;

/// The design as a request found it.
pub struct Baseline {
    doc: Document,
    steps: usize,
    resets: u64,
}

impl Baseline {
    pub fn take(editor: &Editor, history: &mut AiHistory) -> Self {
        let (steps, resets) = history.position(editor);
        Self {
            doc: editor.doc.clone(),
            steps,
            resets,
        }
    }
}

struct Shot {
    name: String,
    /// `None` for a format the request added.
    before: Option<ColorImage>,
    after: ColorImage,
    /// The layers that are not as they were in this format.
    layers: Vec<String>,
    textures: Option<(Option<TextureHandle>, TextureHandle)>,
}

pub struct Review {
    shots: Vec<Shot>,
    /// The comments the request marked as done, each with its number.
    resolved: Vec<String>,
    steps: usize,
    /// The editor revision the request left behind.
    revision: u64,
}

/// Resting the pointer on a small preview shows it at its full size.
fn larger(preview: egui::Response, title: &str, texture: &TextureHandle) {
    preview.on_hover_ui(|ui| {
        let [w, h] = texture.resolution();
        ui.label(title);
        ui.add(egui::Image::new((texture.id(), vec2(w as f32, h as f32))));
    });
}

impl Baseline {
    /// Whether the person has not changed the design since it was taken.
    pub fn holds(&self, editor: &Editor, history: &mut AiHistory) -> bool {
        history.position(editor).1 == self.resets
    }

    /// Whether the assistant has made changes on top of it.
    pub fn changed(&self, editor: &Editor, history: &mut AiHistory) -> bool {
        self.holds(editor, history) && history.position(editor).0 > self.steps
    }
}

fn picture(doc: &Document, format: FormatId, text: &mut TextEngine) -> Option<ColorImage> {
    let size = doc.format(format)?;
    let factor = (SIDE / size.width.max(size.height).max(1) as f32).min(1.0);
    let pixmap = render_format(doc, format, text, factor)?;
    let size = [pixmap.width() as usize, pixmap.height() as usize];
    Some(ColorImage::from_rgba_premultiplied(size, pixmap.data()))
}

/// The names of the layers added, removed or changed in what `format` shows.
fn changed_layers(before: &Document, after: &Document, format: FormatId) -> Vec<String> {
    let new_or_changed = after.layers.iter().filter(|now| {
        before.layer(now.id).is_none_or(|was| {
            was.props(format) != now.props(format)
                || was.kind != now.kind
                || was.clipped != now.clipped
        })
    });
    let gone = (before.layers.iter()).filter(|was| after.layer(was.id).is_none());
    new_or_changed
        .chain(gone)
        .map(|layer| layer.name.clone())
        .collect()
}

fn resolved(before: &Document, after: &Document) -> Vec<String> {
    let newly = |c: &&tandem_core::Comment| c.done && before.comment(c.id).is_some_and(|b| !b.done);
    (after.comments.iter().filter(newly))
        .map(|c| format!("{}. {}", after.comment_number(c.id), c.text))
        .collect()
}

/// A short list: the first few names and how many more.
fn listed(names: &[String]) -> String {
    let first = names[..names.len().min(NAMED)].join(", ");
    match names.len().saturating_sub(NAMED) {
        0 => first,
        more => format!("{first} +{more}"),
    }
}

impl Review {
    /// `None` if the request changed nothing, or the person worked on the design
    /// meanwhile, so that there is no longer one thing to take back.
    pub fn new(editor: &mut Editor, history: &mut AiHistory, from: &Baseline) -> Option<Self> {
        if !from.changed(editor, history) {
            return None;
        }
        let (steps, _) = history.position(editor);
        let formats: Vec<_> = editor
            .doc
            .formats
            .iter()
            .map(|f| (f.id, f.name.clone()))
            .collect();
        let shots = formats
            .into_iter()
            .filter_map(|(id, name)| {
                let after = picture(&editor.doc, id, &mut editor.text)?;
                let before = picture(&from.doc, id, &mut editor.text);
                (before.as_ref() != Some(&after)).then(|| Shot {
                    name,
                    before,
                    after,
                    layers: changed_layers(&from.doc, &editor.doc, id),
                    textures: None,
                })
            })
            .collect();
        Some(Self {
            shots,
            resolved: resolved(&from.doc, &editor.doc),
            steps: steps - from.steps,
            revision: editor.revision,
        })
    }

    /// Whether the design is still as the request left it.
    pub fn is_current(&self, editor: &Editor) -> bool {
        editor.revision == self.revision
    }

    pub fn undo(self, editor: &mut Editor, history: &mut AiHistory) {
        if self.is_current(editor) {
            history.undo_last(editor, self.steps);
            editor.say("Undone: the assistant's last changes");
        }
    }

    /// Draws the previews. Returns true when the person asks for the undo.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        if !self.resolved.is_empty() {
            ui.label(trf!(
                "Comments marked done: {number}",
                number = self.resolved.len()
            ));
            for comment in &self.resolved {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("✔").color(theme::SHARED));
                    ui.add(egui::Label::new(comment).truncate());
                });
            }
        }
        if self.shots.is_empty() && self.resolved.is_empty() {
            ui.label(egui::RichText::new(tr("Nothing looks different.")).color(theme::DIM));
        }
        for shot in &mut self.shots {
            let textures = shot.textures.get_or_insert_with(|| {
                let load = |image: &ColorImage| {
                    ui.ctx()
                        .load_texture("ai-review", image.clone(), TextureOptions::LINEAR)
                };
                (shot.before.as_ref().map(load), load(&shot.after))
            });
            let scaled = |texture: &TextureHandle| {
                let [w, h] = texture.resolution();
                let size = vec2(w as f32, h as f32) * (SHOWN / w.max(h).max(1) as f32);
                egui::Image::new((texture.id(), size))
            };
            ui.label(&shot.name);
            ui.horizontal(|ui| {
                match &textures.0 {
                    Some(before) => {
                        larger(ui.add(scaled(before)), tr("Before"), before);
                    }
                    None => {
                        ui.label(egui::RichText::new(tr("New##version")).color(theme::DIM));
                    }
                }
                // From the one before to the one after, whichever way they read.
                let to = if crate::mirror::rtl() { "←" } else { "→" };
                ui.label(egui::RichText::new(to).color(theme::DIM));
                larger(ui.add(scaled(&textures.1)), tr("After"), &textures.1);
            });
            if !shot.layers.is_empty() {
                let names = trf!("Changed: {layers}", layers = listed(&shot.layers));
                ui.add(egui::Label::new(egui::RichText::new(names).color(theme::DIM)).wrap());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Command, LayerKind, Props, Rect};

    #[test]
    fn what_changed_is_named_for_each_format_with_the_comments_done() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let format = editor.doc.formats[0].id;
        let other = editor.doc.formats[1].id;
        editor.run(Command::AddLayer {
            kind: LayerKind::Rect,
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            props: Box::new(Props::default()),
            name: Some("Card".into()),
        });
        let layer = editor.doc.layers[0].id;
        editor.run(Command::AddComment {
            format,
            x: 10.0,
            y: 10.0,
            text: "Brighter".into(),
        });
        let before = editor.doc.clone();
        assert!(changed_layers(&before, &editor.doc, format).is_empty());
        let id = editor.doc.comments[0].id;
        editor.run(Command::ResolveComment { id, done: true });
        assert_eq!(resolved(&before, &editor.doc), ["1. Brighter"]);
        assert!(resolved(&editor.doc, &editor.doc).is_empty());
        editor.run(Command::Delete { ids: vec![layer] });
        assert_eq!(changed_layers(&before, &editor.doc, format), ["Card"]);
        assert_eq!(changed_layers(&before, &editor.doc, other), ["Card"]);
        let many: Vec<String> = (1..=7).map(|n| n.to_string()).collect();
        assert_eq!(listed(&many), "1, 2, 3, 4, 5 +2");
    }
}
