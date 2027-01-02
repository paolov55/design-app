//! Named versions of a design, kept in its file, to go back to long after undo
//! has forgotten: File > Versions.

use super::dialog;
use std::time::{Duration, SystemTime};

use eframe::egui::{self, RichText};
use tandem_i18n::{tr, trf};

use super::TandemApp;
use super::default_button::entered;
use crate::{panels, theme};

/// What the window holds while it is open.
#[derive(Default)]
pub(super) struct Versions {
    pub(super) open: bool,
    name: String,
    /// The version whose removal was asked for once.
    removing: Option<usize>,
}

/// What a button of the window asks for.
enum Ask {
    Nothing,
    Save,
    Restore(usize),
    Remove(usize),
    Close,
}

impl TandemApp {
    pub(super) fn versions_dialog(&mut self, ctx: &egui::Context) {
        if !self.versions.open {
            return;
        }
        let form = &mut self.versions;
        let saved = &self.editor.doc.versions;
        let id = egui::Id::unique("versions");
        let opened = !panels::was_shown(ctx, id.with("field"));
        if opened {
            form.name = trf!("Version {number}", number = saved.len() + 1);
            form.removing = None;
        }
        let enter = entered(ctx, "versions");
        let full = saved.len() >= tandem_core::review::MAX_VERSIONS;
        let mut ask = Ask::Nothing;
        let modal = egui::Modal::new(id).frame(dialog::frame()).show(ctx, |ui| {
            ui.set_width(380.0);
            dialog::title(ui, tr("Versions"));
            let label = ui.label(tr("Name of this version"));
            ui.horizontal(|ui| {
                // As tall as the button beside it.
                let field = egui::TextEdit::singleline(&mut form.name)
                    .desired_width(240.0)
                    .min_size(egui::vec2(240.0, 32.0))
                    .align(egui::Align2::LEFT_CENTER);
                let field = ui.add(field).labelled_by(label.id);
                if opened {
                    field.request_focus();
                }
                let ready = !full && !form.name.trim().is_empty();
                let button = dialog::primary(tr("Save version"));
                if ui.add_enabled(ready, button).clicked() || ready && enter {
                    ask = Ask::Save;
                }
            });
            let help = if full {
                tr("This design has all the versions it can hold. Delete one to save another.")
            } else {
                tr("Versions are kept in the design's file. Save the file to keep them.")
            };
            ui.label(RichText::new(help).small().color(theme::DIM));
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    // The newest first.
                    for (i, version) in saved.iter().enumerate().rev() {
                        ui.horizontal(|ui| {
                            crate::mirror::vertical(ui, |ui| {
                                ui.set_width(180.0);
                                ui.add(egui::Label::new(&version.name).truncate());
                                let at =
                                    SystemTime::UNIX_EPOCH + Duration::from_secs(version.saved_at);
                                let age = super::recovery::age(at);
                                ui.label(RichText::new(age).small().color(theme::DIM));
                            });
                            if ui.button(tr("Restore")).clicked() {
                                ask = Ask::Restore(i);
                            }
                            // Undo does not bring a version back, so it is
                            // asked for twice.
                            let label = if form.removing == Some(i) {
                                tr("Delete for good?")
                            } else {
                                tr("Delete")
                            };
                            if ui.button(label).clicked() {
                                ask = Ask::Remove(i);
                            }
                        });
                    }
                });
            ui.add_space(8.0);
            if dialog::alone(ui, dialog::secondary(tr("Close"))).clicked() {
                ask = Ask::Close;
            }
        });
        match ask {
            Ask::Nothing => {}
            Ask::Save => {
                let name = form.name.trim().to_string();
                let now = SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                self.editor.save_version(&name, now);
                form.name = trf!(
                    "Version {number}",
                    number = self.editor.doc.versions.len() + 1
                );
                form.removing = None;
            }
            Ask::Restore(i) => {
                let name = self.editor.doc.versions.get(i).map(|v| v.name.clone());
                if self.editor.restore_version(i) {
                    form.open = false;
                    let name = name.unwrap_or_default();
                    let done = trf!("Restored {name}. Undo brings back what you had.", name);
                    self.editor.say(done);
                }
            }
            Ask::Remove(i) => {
                if form.removing == Some(i) {
                    self.editor.delete_version(i);
                    form.removing = None;
                } else {
                    form.removing = Some(i);
                }
            }
            Ask::Close => form.open = false,
        }
        if modal.should_close() {
            self.versions.open = false;
        }
    }
}
