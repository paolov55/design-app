//! Modal dialogs.

use super::dialog;
use eframe::egui::{self};
use tandem_core::Command;
use tandem_i18n::{tr, trf};

use super::default_button::entered;
use super::*;
use crate::panels;

impl TandemApp {
    fn changed_on_disk_dialog(&mut self, ctx: &egui::Context) {
        let Some(then) = self.changed_on_disk.clone() else {
            return;
        };
        // Some(true) replaces the file, Some(false) picks another name.
        let mut choice = None;
        let enter = entered(ctx, "changed-on-disk");
        let modal = dialog::modal("changed-on-disk").show(ctx, |ui| {
            ui.set_width(340.0);
            dialog::title(ui, tr("This file changed on disk"));
            let name = self.editor.title();
            ui.label(trf!(
                "Something else changed {name} since you opened or saved it. Saving over it loses those changes.",
                name
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(dialog::primary(tr("Save as…"))).clicked() {
                    choice = Some(Some(false));
                }
                if ui.add(dialog::secondary(tr("Replace"))).clicked() {
                    choice = Some(Some(true));
                }
                if ui.add(dialog::secondary(tr("Cancel"))).clicked() {
                    choice = Some(None);
                }
            });
        });
        if choice.is_none() && modal.should_close() {
            choice = Some(None);
        } else if choice.is_none() && enter {
            // The answer that loses nothing.
            choice = Some(Some(false));
        }
        let Some(choice) = choice else {
            return;
        };
        self.changed_on_disk = None;
        let Some(replace) = choice else {
            return;
        };
        if replace {
            self.editor.accept_outside_change();
        }
        if self.save(!replace) {
            if let Some(leaving) = then {
                self.leave(ctx, leaving);
            }
        } else if let Some((_, waiting)) = &mut self.save_failed {
            *waiting = then;
        }
    }

    fn save_failed_dialog(&mut self, ctx: &egui::Context) {
        let Some((why, then)) = self.save_failed.clone() else {
            return;
        };
        // True picks another place, false gives up.
        let mut choice = None;
        let enter = entered(ctx, "save-failed");
        let modal = dialog::modal("save-failed").show(ctx, |ui| {
            ui.set_width(340.0);
            dialog::title(ui, tr("Could not save"));
            ui.label(&why);
            ui.add_space(4.0);
            ui.label(tr("Your work is still open, and not saved yet."));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(dialog::primary(tr("Save as…"))).clicked() {
                    choice = Some(true);
                }
                if ui.add(dialog::secondary(tr("Cancel"))).clicked() {
                    choice = Some(false);
                }
            });
        });
        if choice.is_none() && modal.should_close() {
            choice = Some(false);
        } else if choice.is_none() && enter {
            choice = Some(true);
        }
        let Some(choice) = choice else {
            return;
        };
        self.save_failed = None;
        if !choice {
            return;
        }
        if self.save(true) {
            if let Some(leaving) = then {
                self.leave(ctx, leaving);
            }
        } else if let Some((_, waiting)) = &mut self.save_failed {
            *waiting = then;
        }
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(leaving) = self.leaving.clone() {
            let mut choice = None;
            let enter = entered(ctx, "unsaved");
            let modal = dialog::modal("unsaved").show(ctx, |ui| {
                ui.set_width(300.0);
                let name = self.editor.title();
                dialog::title(ui, trf!("Save changes to {title}?", title = name));
                ui.label(tr("Unsaved changes will be lost if you don't save them."));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(dialog::primary(tr("Save"))).clicked() {
                        choice = Some(Some(true));
                    }
                    if ui.add(dialog::secondary(tr("Don't save"))).clicked() {
                        choice = Some(Some(false));
                    }
                    if ui.add(dialog::secondary(tr("Cancel"))).clicked() {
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
                    } else if let Some(then) = &mut self.changed_on_disk {
                        *then = Some(leaving);
                    } else if let Some((_, then)) = &mut self.save_failed {
                        *then = Some(leaving);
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

        self.changed_on_disk_dialog(ctx);
        self.save_failed_dialog(ctx);

        if let Some(custom) = &mut self.custom_format {
            let mut choice = None;
            let name_id = egui::Id::unique("custom-format-name");
            let opened = !panels::was_shown(ctx, name_id);
            let enter = entered(ctx, "custom-format");
            let modal = dialog::modal("custom-format").show(ctx, |ui| {
                ui.set_width(260.0);
                dialog::title(ui, tr("New format"));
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
                    if ui.add(dialog::primary(tr("Add"))).clicked() {
                        choice = Some(true);
                    }
                    if ui.add(dialog::secondary(tr("Cancel"))).clicked() {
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
