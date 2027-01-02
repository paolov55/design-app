//! The status bar.

use eframe::egui::{self, Color32, RichText};
use tandem_core::Scope;
use tandem_i18n::{tr, trf};

use crate::canvas::Canvas;
use crate::editor::{Editor, NEW_LAYERS};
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
        // The note on new layers stays while they can still be kept here,
        // unless something else has to be said.
        let note = tr(NEW_LAYERS);
        let offer = editor.new_layers_here().is_some()
            && recent.is_none_or(|(message, _)| *message == note);
        let sentence = match recent {
            _ if offer => note.to_string(),
            Some((message, _)) => message.clone(),
            None => {
                let own: Vec<String> = (editor.own_formats().into_iter())
                    .filter(|f| *f != editor.active)
                    .map(|f| editor.format_name(f))
                    .collect();
                scope_sentence(
                    editor.scope,
                    editor.doc.formats.len(),
                    &editor.format_name(editor.active),
                    &own,
                )
            }
        };
        ui.label(RichText::new(sentence).color(theme::SOFT));
        if offer {
            let format = editor.format_name(editor.active);
            if ui.button(trf!("Only in {format}", format)).clicked() {
                actions.push(Action::KeepNewLayersHere);
            }
        }
        if tandem_core::photo::busy() {
            ui.add_space(8.0);
            ui.spinner();
            ui.label(RichText::new(tr("Working on the picture")).color(theme::DIM));
        }
        ui.add_space(8.0);
        crate::updates::notice(ui);
        ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
            let zoom = RichText::new(format!("{:.0}%", canvas.zoom * 100.0)).monospace();
            crate::mirror::menu_button(ui, zoom, |ui| {
                for (label, action) in [
                    (tr("Zoom in"), Action::ZoomIn),
                    (tr("Zoom out"), Action::ZoomOut),
                    (tr("Actual size"), Action::Zoom100),
                    (tr("Fit all formats"), Action::FitAll),
                    (tr("Fit selection"), Action::FitSelection),
                ] {
                    if ui.button(label).clicked() {
                        actions.push(action);
                        ui.close();
                    }
                }
            });
            if switch(ui, tr("Snapping"), canvas.snapping) {
                actions.push(Action::ToggleSnapping);
            }
            if switch(ui, tr("Safe zones"), canvas.show_safe_zones) {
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
    let state = if on {
        trf!("{label}: on", label)
    } else {
        trf!("{label}: off", label)
    };
    response.on_hover_text(state).clicked()
}

/// Says which formats a change will reach.
/// `own` names the other formats where the selection has its own version.
fn scope_sentence(scope: Scope, formats: usize, active: &str, own: &[String]) -> String {
    match scope {
        // With one format there is nothing to choose between.
        _ if formats == 1 => trf!(
            "Editing {active}. Add a format to design two at once.",
            active
        ),
        Scope::All if !own.is_empty() => {
            let own: Vec<&str> = own.iter().map(String::as_str).collect();
            trf!(
                "Editing all formats. {names}: own changes stay.",
                names = tandem_i18n::join(&own)
            )
        }
        Scope::All => trf!(
            "Editing all {formats} formats. Press Q to edit one.",
            formats
        ),
        Scope::Format => trf!(
            "Editing {active} only. Press Q to edit all formats.",
            active
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scope_sentence_counts_formats() {
        assert_eq!(
            scope_sentence(Scope::All, 1, "Feed", &[]),
            "Editing Feed. Add a format to design two at once."
        );
        assert_eq!(
            scope_sentence(Scope::All, 2, "Feed", &[]),
            "Editing all 2 formats. Press Q to edit one."
        );
        assert_eq!(
            scope_sentence(Scope::Format, 2, "Story", &[]),
            "Editing Story only. Press Q to edit all formats."
        );
        assert_eq!(
            scope_sentence(Scope::All, 2, "Feed", &["Story".to_string()]),
            "Editing all formats. Story: own changes stay."
        );
    }
}
