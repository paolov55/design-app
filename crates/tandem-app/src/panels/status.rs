//! The status bar.

use eframe::egui::{self, Align, Color32, Layout, RichText};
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
        ui.add_space(6.0);
        let recent = editor
            .status
            .as_ref()
            .filter(|(_, at)| at.elapsed().as_secs() < 5);
        let sentence = match recent {
            Some((message, _)) => message.clone(),
            None => scope_sentence(
                editor.scope,
                editor.doc.formats.len(),
                &editor.format_name(editor.active),
            ),
        };
        ui.label(RichText::new(sentence).color(theme::SOFT));
        if tandem_core::photo::busy() {
            ui.add_space(8.0);
            ui.spinner();
            ui.label(RichText::new("Working on the picture").color(theme::DIM));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let zoom = RichText::new(format!("{:.0}%", canvas.zoom * 100.0)).monospace();
            ui.menu_button(zoom, |ui| {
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
            if switch(ui, "Snapping", canvas.snapping) {
                actions.push(Action::ToggleSnapping);
            }
            if switch(ui, "Safe zones", canvas.show_safe_zones) {
                actions.push(Action::ToggleSafeZones);
            }
        });
    });
}

/// A pill that is filled while what it names is on.
fn switch(ui: &mut egui::Ui, label: &str, on: bool) -> bool {
    let fill = if on {
        theme::ROW_ACTIVE
    } else {
        Color32::TRANSPARENT
    };
    let ink = if on { theme::TEXT } else { theme::DIM };
    let button = egui::Button::new(RichText::new(label).color(ink))
        .fill(fill)
        .corner_radius(99.0)
        .selected(false);
    let response = ui.add(button);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
    let state = if on { "on" } else { "off" };
    response
        .on_hover_text(format!("{label}: {state}"))
        .clicked()
}

/// Says which formats a change will reach.
fn scope_sentence(scope: Scope, formats: usize, active: &str) -> String {
    match scope {
        // With one format there is nothing to choose between.
        _ if formats == 1 => format!("Editing {active}. Add a format to design two at once."),
        Scope::All => format!("Editing all {formats} formats. Press Q to edit one."),
        Scope::Format => format!("Editing {active} only. Press Q to edit all formats."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scope_sentence_counts_formats() {
        assert_eq!(
            scope_sentence(Scope::All, 1, "Feed"),
            "Editing Feed. Add a format to design two at once."
        );
        assert_eq!(
            scope_sentence(Scope::All, 2, "Feed"),
            "Editing all 2 formats. Press Q to edit one."
        );
        assert_eq!(
            scope_sentence(Scope::Format, 2, "Story"),
            "Editing Story only. Press Q to edit all formats."
        );
    }
}
