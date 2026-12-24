//! Modal dialogs.

use eframe::egui::{self};
use tandem_core::Command;

use crate::theme;

use super::*;

impl TandemApp {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(leaving) = self.leaving.clone() {
            let mut choice = None;
            let modal = egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
                ui.set_width(300.0);
                ui.label(
                    egui::RichText::new(format!("Save changes to {}?", self.editor.title()))
                        .font(theme::semibold(14.0)),
                );
                ui.label("Unsaved changes will be lost if you don't save them.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        choice = Some(Some(true));
                    }
                    if ui.button("Don't save").clicked() {
                        choice = Some(Some(false));
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(None);
                    }
                });
            });
            if choice.is_none() && modal.should_close() {
                choice = Some(None);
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
            let modal = egui::Modal::new(egui::Id::unique("custom-format")).show(ctx, |ui| {
                ui.set_width(260.0);
                ui.label(egui::RichText::new("New format").font(theme::semibold(14.0)));
                ui.text_edit_singleline(&mut custom.name);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut custom.width)
                            .range(16..=8192)
                            .prefix("W  "),
                    );
                    ui.add(
                        egui::DragValue::new(&mut custom.height)
                            .range(16..=8192)
                            .prefix("H  "),
                    );
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Add").clicked() {
                        choice = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(false);
                    }
                });
            });
            if choice.is_none() && modal.should_close() {
                choice = Some(false);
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
