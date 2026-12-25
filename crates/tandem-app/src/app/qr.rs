//! The QR code window: a link or some words become a code on the design.

use eframe::egui;
use tandem_core::{Command, LayerId, Rect, Value};
use tandem_i18n::tr;

use crate::theme;

use super::*;

/// What the window holds. It stays after closing.
#[derive(Default)]
pub(crate) struct QrForm {
    pub open: bool,
    /// The code being changed, or none to add one.
    editing: Option<LayerId>,
    words: String,
    error: String,
}

impl crate::editor::Editor {
    /// Draws a code in the middle of the active format and selects it.
    pub(crate) fn add_qr(&mut self, text: &str) -> Result<(), String> {
        let Some(format) = self.doc.format(self.active) else {
            return Err(tr("There is no format to draw in.").into());
        };
        let (width, height) = format.size();
        let side = width.min(height) * 0.4;
        let rect = Rect::new((width - side) / 2.0, (height - side) / 2.0, side, side);
        let command = Command::AddQr {
            text: text.to_string(),
            rect,
        };
        let target = self.target();
        self.commit();
        self.selection = self.apply_batch(&[(target, command)])?;
        Ok(())
    }

    /// The QR code that a selected layer is, or is the background of.
    pub(crate) fn selected_qr(&self) -> Option<LayerId> {
        let code = |id: &LayerId| {
            let layer = self.doc.layer(*id);
            layer.is_some_and(|l| !l.shared.qr.is_empty())
        };
        self.selection.iter().copied().find(code)
    }

    /// Gives a code new words, in all formats or this one as the toolbar says.
    pub(crate) fn edit_qr(&mut self, id: LayerId, text: &str) -> Result<(), String> {
        let command = Command::Set {
            id,
            value: Value::Qr(text.to_string()),
        };
        let target = self.target();
        self.commit();
        self.apply_batch(&[(target, command)])?;
        Ok(())
    }
}

impl TandemApp {
    pub(super) fn open_edit_qr(&mut self) {
        let found = self.editor.selected_qr().and_then(|id| {
            let layer = self.editor.doc.layer(id)?;
            Some((id, layer.props(self.editor.active).qr))
        });
        let Some((id, words)) = found else {
            self.editor.say("Select a QR code first.");
            return;
        };
        self.qr = QrForm {
            open: true,
            editing: Some(id),
            words,
            error: String::new(),
        };
    }

    pub(super) fn open_qr(&mut self) {
        if self.qr.editing.take().is_some() {
            self.qr.words.clear();
        }
        self.qr.open = true;
        self.qr.error.clear();
    }

    pub(super) fn qr_dialog(&mut self, ctx: &egui::Context) {
        if !self.qr.open {
            return;
        }
        let enter = super::default_button::entered(ctx, "qr");
        let form = &mut self.qr;
        let mut add = false;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("qr")).show(ctx, |ui| {
            ui.set_width(360.0);
            let title = match form.editing {
                Some(_) => tr("Edit QR code"),
                None => tr("QR code"),
            };
            ui.label(egui::RichText::new(title).font(theme::semibold(14.0)));
            ui.add_space(8.0);
            ui.label(tr("Link or words"));
            let field = ui.add(
                egui::TextEdit::singleline(&mut form.words)
                    .hint_text("https://example.com")
                    .char_limit(tandem_core::qr::MAX_TEXT)
                    .desired_width(f32::INFINITY),
            );
            if ui.memory(|m| m.focused().is_none()) && !field.lost_focus() {
                field.request_focus();
            }
            ui.add_space(4.0);
            ui.weak(tr("Point a phone at it before you publish."));
            if !form.error.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &form.error);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let label = match form.editing {
                    Some(_) => tr("Update"),
                    None => tr("Add QR code"),
                };
                add = ui.button(label).clicked() || enter;
                close = ui.button(tr("Cancel")).clicked();
            });
        });
        if add {
            let done = match form.editing {
                Some(id) => self.editor.edit_qr(id, form.words.trim()),
                None => self.editor.add_qr(form.words.trim()),
            };
            match done {
                Ok(()) => close = true,
                Err(error) => form.error = error,
            }
        }
        if close || modal.should_close() {
            form.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::editor::Editor;

    #[test]
    fn a_code_is_added_retyped_and_undone() {
        let doc = tandem_core::Document::new_social();
        let mut editor = Editor::new(doc, tandem_core::TextEngine::bundled_only());
        editor.active = editor.doc.formats[0].id;
        let before = editor.doc.layers.len();
        editor.add_qr("https://example.com").unwrap();
        assert_eq!(editor.doc.layers.len(), before + 2);
        assert_eq!(editor.selection.len(), 2);
        let code = editor.selected_qr().unwrap();
        editor.edit_qr(code, "https://example.com/new").unwrap();
        let words = |e: &Editor| e.doc.layer(code).unwrap().shared.qr.clone();
        assert_eq!(words(&editor), "https://example.com/new");
        assert!(editor.edit_qr(code, "").is_err());
        editor.undo();
        assert_eq!(words(&editor), "https://example.com");
        editor.undo();
        assert_eq!(editor.doc.layers.len(), before);
    }
}
