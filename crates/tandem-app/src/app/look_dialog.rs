//! Image > Looks > Save as look: asks what to call it.

use super::dialog;
use eframe::egui;
use tandem_i18n::tr;

use super::*;

impl TandemApp {
    pub(super) fn look_dialog(&mut self, ctx: &egui::Context) {
        let Some(name) = &mut self.look_name else {
            return;
        };
        let mut save = false;
        let mut cancel = false;
        let enter = super::default_button::entered(ctx, "look");
        let modal = dialog::modal("look").show(ctx, |ui| {
            ui.set_width(280.0);
            dialog::title(ui, tr("Save as look"));
            ui.label(tr(
                "Keeps this picture's colour and light to give to other pictures.",
            ));
            ui.add_space(8.0);
            let field = egui::TextEdit::singleline(name).hint_text(tr("Name"));
            let field = ui.add(field);
            crate::panels::field_name(ui, &field, tr("Name"));
            // Typing can start at once; Enter leaves the field, which saves.
            if ui.memory(|m| m.focused().is_none()) && !enter {
                field.request_focus();
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let named = !name.trim().is_empty();
                save = ui.add_enabled(named, dialog::primary(tr("Save"))).clicked();
                cancel = ui.add(dialog::secondary(tr("Cancel"))).clicked();
            });
        });
        if save || (enter && !name.trim().is_empty()) {
            let name = std::mem::take(name);
            self.editor.save_look(&name);
            self.look_name = None;
        } else if cancel || modal.should_close() {
            self.look_name = None;
        }
    }
}
