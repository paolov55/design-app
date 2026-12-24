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

        if self.shortcuts_open {
            let modal = egui::Modal::new(egui::Id::unique("shortcuts")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(egui::RichText::new("Keyboard shortcuts").font(theme::semibold(14.0)));
                ui.label("Ctrl means Cmd on macOS.");
                egui::Grid::new("keys").striped(true).show(ui, |ui| {
                    for (keys, what) in [
                        ("Q", "All formats / this format (hold to switch briefly)"),
                        ("V, F, T, R, O", "Move, Format, Text, Rectangle, Ellipse"),
                        (
                            "A, P, Shift+P, L, K",
                            "Edit points, Pen, Pencil, Line, Knife",
                        ),
                        ("Shift+X", "Swap fill and line colours"),
                        ("Ctrl+Shift+O", "Create outlines from text or shapes"),
                        ("I, Alt+click", "Eyedropper, copy the whole style"),
                        ("Ctrl+7, Ctrl+Alt+7", "Make or release a clipping mask"),
                        ("H or Space, Z", "Pan, Zoom"),
                        ("Ctrl+Z, Ctrl+Shift+Z", "Undo, redo"),
                        ("Ctrl+C, X, V, D", "Copy, cut, paste, duplicate"),
                        ("Ctrl+Shift+C", "Copy the format as a picture"),
                        ("Alt+drag", "Drag a copy"),
                        ("Arrows, Shift+arrows", "Move 1 px, 10 px"),
                        ("Ctrl+], Ctrl+[", "Forward, backward"),
                        ("Ctrl+G, Ctrl+Shift+G", "Group, ungroup"),
                        ("Enter, Shift+Enter", "Go into or out of a group"),
                        ("1 to 9, 0", "Opacity 10% to 100%"),
                        ("N, Shift+N", "Next, previous format"),
                        ("Ctrl+0, Ctrl+1", "Fit all, actual size"),
                        ("Ctrl+R, Ctrl+;, Ctrl+'", "Rulers, guides, grid"),
                        ("Alt over a layer", "Show distances"),
                        ("Tab", "Show or hide panels"),
                        ("Ctrl+Shift+N", "New from template"),
                        ("Ctrl+Shift+E", "Export all formats"),
                    ] {
                        ui.label(keys);
                        ui.label(what);
                        ui.end_row();
                    }
                });
                ui.button("Close").clicked()
            });
            if modal.inner || modal.should_close() {
                self.shortcuts_open = false;
            }
        }
    }
}
