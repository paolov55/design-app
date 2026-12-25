//! Modal dialogs.

use eframe::egui::{self};
use tandem_core::Command;
use tandem_i18n::{tr, trf};

use crate::theme;

use super::default_button::entered;
use super::*;
use crate::panels;

impl TandemApp {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(leaving) = self.leaving.clone() {
            let mut choice = None;
            let enter = entered(ctx, "unsaved");
            let modal = egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
                ui.set_width(300.0);
                ui.label(
                    egui::RichText::new(trf!(
                        "Save changes to {title}?",
                        title = self.editor.title()
                    ))
                    .font(theme::semibold(14.0)),
                );
                ui.label(tr("Unsaved changes will be lost if you don't save them."));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(tr("Save")).clicked() {
                        choice = Some(Some(true));
                    }
                    if ui.button(tr("Don't save")).clicked() {
                        choice = Some(Some(false));
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        choice = Some(None);
                    }
                });
            });
            if choice.is_none() && modal.should_close() {
                choice = Some(None);
            } else if choice.is_none() && enter {
                choice = Some(Some(true));
            }
            match choice {
                Some(Some(true)) => {
                    self.leaving = None;
                    if self.save(false) {
                        self.leave(ctx, leaving);
                    }
                }
                Some(Some(false)) => {
                    self.leaving = None;
                    self.leave(ctx, leaving);
                }
                Some(None) => self.leaving = None,
                None => {}
            }
        }

        if let Some(custom) = &mut self.custom_format {
            let mut choice = None;
            let name_id = egui::Id::unique("custom-format-name");
            let opened = !panels::was_shown(ctx, name_id);
            let enter = entered(ctx, "custom-format");
            let modal = egui::Modal::new(egui::Id::unique("custom-format")).show(ctx, |ui| {
                ui.set_width(260.0);
                ui.label(egui::RichText::new(tr("New format")).font(theme::semibold(14.0)));
                let name = ui.add(egui::TextEdit::singleline(&mut custom.name).id(name_id));
                if opened {
                    // Typing right away names the format.
                    select_all(ui.ctx(), name_id, &custom.name);
                    name.request_focus();
                }
                ui.horizontal(|ui| {
                    ui.add(
                        crate::sums::drag(&mut custom.width)
                            .range(16..=8192)
                            .prefix("W  "),
                    );
                    ui.add(
                        crate::sums::drag(&mut custom.height)
                            .range(16..=8192)
                            .prefix("H  "),
                    );
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(tr("Add")).clicked() {
                        choice = Some(true);
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        choice = Some(false);
                    }
                });
            });
            if choice.is_none() && modal.should_close() {
                choice = Some(false);
            } else if choice.is_none() && enter {
                choice = Some(true);
            }
            if choice == Some(true) {
                let made = self.editor.run_step([Command::AddFormat {
                    name: custom.name.clone(),
                    width: custom.width,
                    height: custom.height,
                }]);
                if let Some(id) = made.first() {
                    self.editor.active = *id;
                    self.canvas.fit_requested = true;
                }
            }
            if choice.is_some() {
                self.custom_format = None;
            }
        }

        if self.shortcuts_open && shortcuts::window(ctx) {
            self.shortcuts_open = false;
        }
    }
}

/// Selects all of a text field, so that typing replaces what is there.
fn select_all(ctx: &egui::Context, field: egui::Id, text: &str) {
    let mut state = egui::TextEdit::load_state(ctx, field).unwrap_or_default();
    let end = egui::text::CCursor::new(text.chars().count());
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::default(),
            end,
        )));
    state.store(ctx, field);
}
