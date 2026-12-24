//! Colours saved by name in the design.

use eframe::egui::{self, Align, Layout, RichText};
use tandem_core::{Command, Rgba, Swatch};

use super::{heading, swatches};
use crate::editor::Editor;
use crate::panels::PanelState;
use crate::theme;

/// The saved colours of the design, to rename, change or forget, and the
/// colours it uses that are not saved yet.
pub(super) fn section(ui: &mut egui::Ui, editor: &mut Editor, state: &mut PanelState) {
    ui.separator();
    heading(ui, "Saved colours");
    let saved: Vec<Swatch> = editor.doc.swatches.clone();
    if !saved.is_empty() {
        let note = "Changing a saved colour changes it everywhere it is used.";
        ui.label(RichText::new(note).small().color(theme::DIM));
    }
    if !ui.input(|i| i.pointer.any_down()) {
        state.swatch_drag = None;
    }
    for swatch in saved {
        ui.push_id(("swatch", swatch.id), |ui| row(ui, editor, state, &swatch));
    }
    let mut unsaved = editor.design_colors();
    unsaved.retain(|c| editor.doc.swatch_of(*c).is_none());
    if !unsaved.is_empty()
        && let Some(color) = swatches(ui, "Click to save", &unsaved, "Save this colour")
    {
        editor.run_step([Command::AddSwatch {
            name: String::new(),
            color,
        }]);
    }
}

fn row(ui: &mut egui::Ui, editor: &mut Editor, state: &mut PanelState, swatch: &Swatch) {
    ui.horizontal(|ui| {
        let [r, g, b, _] = swatch.color;
        let mut rgb = [r, g, b];
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            change(editor, state, swatch.id, [rgb[0], rgb[1], rgb[2], 255]);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .small_button("✖")
                .on_hover_text("Forget this colour. The design keeps it where it is used.")
                .clicked()
            {
                editor.run_step([Command::DeleteSwatch { id: swatch.id }]);
            }
            let id = ui.scope_id().with("name");
            let mut name = ui
                .data(|d| d.get_temp::<String>(id))
                .unwrap_or_else(|| swatch.name.clone());
            let response = ui.add(
                egui::TextEdit::singleline(&mut name)
                    .id(id)
                    .desired_width(ui.available_width()),
            );
            if response.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, name));
            } else {
                if response.lost_focus() && name != swatch.name {
                    editor.run_step([Command::SetSwatch {
                        id: swatch.id,
                        name: Some(name),
                        color: None,
                    }]);
                }
                ui.data_mut(|d| d.remove::<String>(id));
            }
        });
    });
}

/// Every step of a drag in the picker starts over from where the drag began, so
/// passing over another colour does not merge the two.
fn change(editor: &mut Editor, state: &mut PanelState, id: u64, color: Rgba) {
    let base = match state.swatch_drag.take() {
        Some((dragged, base)) if dragged == id => base,
        _ => Box::new(editor.doc.clone()),
    };
    editor.replace((*base).clone());
    editor.run(Command::SetSwatch {
        id,
        name: None,
        color: Some(color),
    });
    state.swatch_drag = Some((id, base));
}

/// The saved colours as squares. Returns the one clicked.
pub(super) fn picker(ui: &mut egui::Ui, editor: &Editor, hint: &str) -> Option<Rgba> {
    let saved = &editor.doc.swatches;
    if saved.is_empty() {
        return None;
    }
    let colors: Vec<Rgba> = saved.iter().map(|s| s.color).collect();
    swatches(ui, "Saved", &colors, hint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Document, LayerKind, Props, Rect, TextEngine};

    #[test]
    fn dragging_past_another_colour_does_not_take_it_along() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let (red, blue) = ([200, 0, 0, 255], [0, 0, 200, 255]);
        let square = |fill| Props {
            fill,
            ..Props::default()
        };
        let at = Rect::new(0.0, 0.0, 9.0, 9.0);
        let a = editor.add_layer(LayerKind::Rect, at, square(red)).unwrap();
        let b = editor.add_layer(LayerKind::Rect, at, square(blue)).unwrap();
        let id = editor.run(Command::AddSwatch {
            name: "Red".into(),
            color: red,
        })[0];
        editor.commit();
        let mut state = PanelState::default();
        change(&mut editor, &mut state, id, blue);
        change(&mut editor, &mut state, id, [0, 90, 0, 255]);
        editor.commit();
        let fill = |editor: &Editor, layer| editor.doc.layer(layer).unwrap().shared.fill;
        assert_eq!(fill(&editor, a), [0, 90, 0, 255]);
        assert_eq!(fill(&editor, b), blue);

        // The whole drag is one step to undo.
        editor.undo();
        assert_eq!(fill(&editor, a), red);
        assert_eq!(editor.doc.swatch(id).unwrap().color, red);
    }
}
