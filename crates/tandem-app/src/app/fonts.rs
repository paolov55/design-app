//! Offers to replace fonts that a design uses and this computer lacks, as after
//! opening someone else's file.

use super::dialog;
use std::collections::BTreeMap;
use tandem_i18n::{tr, trf};

use eframe::egui;
use tandem_core::Command;

use crate::editor::Editor;

use super::*;

pub(super) struct MissingFonts {
    /// Each missing family, and what to use instead, once chosen.
    fonts: Vec<(String, Option<String>)>,
    filter: String,
}

/// The families that text in the design asks for and this computer lacks, each
/// with the number of layers using it.
fn missing(editor: &Editor) -> BTreeMap<String, usize> {
    let installed = editor.text.families();
    let mut found = editor.doc.font_families();
    found.retain(|family, _| !installed.contains(family));
    found
}

impl TandemApp {
    /// Call after layers from elsewhere have come in.
    pub(super) fn check_fonts(&mut self) {
        let fonts: Vec<_> = missing(&self.editor)
            .into_keys()
            .map(|family| (family, None))
            .collect();
        self.missing_fonts = (!fonts.is_empty()).then(|| MissingFonts {
            fonts,
            filter: String::new(),
        });
    }

    pub(super) fn missing_fonts_dialog(&mut self, ctx: &egui::Context) {
        // One thing at a time: what was imported is reported first.
        if self.importing.is_some() || self.import_notes.is_some() {
            return;
        }
        let Some(dialog) = &mut self.missing_fonts else {
            return;
        };
        let layers = missing(&self.editor);
        let families = self.editor.text.families();
        let (mut replace, mut keep) = (false, false);
        let modal = dialog::modal("missing-fonts").show(ctx, |ui| {
            ui.set_width(440.0);
            dialog::title(ui, tr("Some fonts are not installed"));
            ui.add_space(4.0);
            ui.label(tr(
                "Text in them shows in another font until you choose a replacement.",
            ));
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .max_height(280.0)
                .show(ui, |ui| {
                    for (at, (family, instead)) in dialog.fonts.iter_mut().enumerate() {
                        let used = layers.get(family.as_str()).copied().unwrap_or_default();
                        ui.label(if used == 1 {
                            trf!("{family}, on 1 text layer", family)
                        } else {
                            trf!("{family}, on {used} text layers", family, used)
                        });
                        egui::ComboBox::from_id_salt(("replacement", at))
                            .selected_text(instead.as_deref().unwrap_or(tr("Keep as it is")))
                            .width(ui.available_width() - 8.0)
                            .height(240.0)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show_ui(ui, |ui| {
                                let field = ui.add(
                                    egui::TextEdit::singleline(&mut dialog.filter)
                                        .hint_text(tr("Search fonts")),
                                );
                                crate::panels::field_name(ui, &field, tr("Search fonts"));
                                let wanted = dialog.filter.to_lowercase();
                                for name in families {
                                    if name.to_lowercase().contains(&wanted)
                                        && ui
                                            .selectable_label(instead.as_ref() == Some(name), name)
                                            .clicked()
                                    {
                                        *instead = Some(name.clone());
                                        ui.close();
                                    }
                                }
                            });
                        ui.add_space(8.0);
                    }
                });
            ui.horizontal(|ui| {
                let chosen = dialog.fonts.iter().any(|(_, instead)| instead.is_some());
                replace = ui
                    .add_enabled(chosen, dialog::primary(tr("Replace")))
                    .clicked();
                keep = ui.add(dialog::secondary(tr("Keep all"))).clicked();
            });
        });
        if replace {
            let commands: Vec<_> = dialog
                .fonts
                .drain(..)
                .filter_map(|(from, to)| Some(Command::ReplaceFont { from, to: to? }))
                .collect();
            self.editor.run_step(commands);
            self.missing_fonts = None;
        } else if keep || modal.should_close() {
            self.missing_fonts = None;
        }
    }
}
