//! The status bar.

use eframe::egui::{self, Align, Layout, RichText};
use tandem_core::Scope;

use crate::canvas::Canvas;
use crate::editor::Editor;
use crate::theme;

use super::*;

pub fn status_bar(
    ui: &mut egui::Ui,
    editor: &Editor,
    canvas: &mut Canvas,
    actions: &mut Vec<Action>,
) {
    ui.horizontal_centered(|ui| {
        ui.menu_button(format!("{:.0}%", canvas.zoom * 100.0), |ui| {
            for (label, action) in [
                ("Zoom in", Action::ZoomIn),
                ("Zoom out", Action::ZoomOut),
                ("Actual size", Action::Zoom100),
                ("Fit all formats", Action::FitAll),
                ("Fit selection", Action::FitSelection),
            ] {
                if ui.button(label).clicked() {
                    actions.push(action);
                    ui.close();
                }
            }
        });
        ui.add_space(8.0);
        let recent = editor
            .status
            .as_ref()
            .filter(|(_, at)| at.elapsed().as_secs() < 5);
        let sentence = match recent {
            Some((message, _)) => message.clone(),
            None => match editor.scope {
                Scope::All => format!(
                    "Editing all {} formats. Press Q to edit one.",
                    editor.doc.formats.len()
                ),
                Scope::Format => format!(
                    "Editing {} only. Press Q to edit all formats.",
                    editor.format_name(editor.active)
                ),
            },
        };
        ui.label(RichText::new(sentence).color(theme::DIM));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let zones = if canvas.show_safe_zones { "on" } else { "off" };
            if ui.button(format!("Safe zones {zones}")).clicked() {
                actions.push(Action::ToggleSafeZones);
            }
            let snapping = if canvas.snapping { "on" } else { "off" };
            if ui.button(format!("Snapping {snapping}")).clicked() {
                actions.push(Action::ToggleSnapping);
            }
        });
    });
}
