//! What the assistant changed: every format before and after, and one undo for
//! the whole of it, however many steps it took. For the prompt box that is one
//! request. A connected assistant has no requests the app can see, so it is
//! everything since the person last changed the design.

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions, vec2};
use tandem_core::render::render_format;
use tandem_core::{Document, FormatId, TextEngine};
use tandem_i18n::tr;

use crate::editor::Editor;
use crate::theme;

use super::host::AiHistory;

/// Longest side of a preview, in pixels.
const SIDE: f32 = 300.0;
/// Height the previews are shown at, in points.
const SHOWN: f32 = 110.0;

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
    textures: Option<(Option<TextureHandle>, TextureHandle)>,
}

pub struct Review {
    shots: Vec<Shot>,
    steps: usize,
    /// The editor revision the request left behind.
    revision: u64,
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
                (before.as_ref() != Some(&after)).then_some(Shot {
                    name,
                    before,
                    after,
                    textures: None,
                })
            })
            .collect();
        Some(Self {
            shots,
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
        if self.shots.is_empty() {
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
                        ui.add(scaled(before)).on_hover_text(tr("Before"));
                    }
                    None => {
                        ui.label(egui::RichText::new(tr("New##version")).color(theme::DIM));
                    }
                }
                ui.label(egui::RichText::new("→").color(theme::DIM));
                ui.add(scaled(&textures.1)).on_hover_text(tr("After"));
            });
        }
    }
}
