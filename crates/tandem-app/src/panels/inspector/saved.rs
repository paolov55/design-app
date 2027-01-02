//! Colours, text styles and symbols saved by name in the design.

use eframe::egui::{self, RichText};
use tandem_core::{Command, LayerId, LayerKind, Props, Rgba, Swatch, TextStyle};
use tandem_i18n::{tr, trf};

use super::{heading, swatches};
use crate::editor::Editor;
use crate::palette;
use crate::panels::PanelState;
use crate::panels::widgets::called;
use crate::theme;

/// The saved colours of the design, to rename, change or forget, and the
/// colours it uses that are not saved yet.
pub(super) fn section(ui: &mut egui::Ui, editor: &mut Editor, state: &mut PanelState) {
    ui.separator();
    heading(ui, "Saved colours");
    let saved: Vec<Swatch> = editor.doc.swatches.clone();
    if !saved.is_empty() {
        let note = tr("Changing a saved colour changes it everywhere it is used.");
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
    if ui
        .button(tr("Import palette…"))
        .on_hover_text(tr("Save the colours of an Adobe .ase or .aco file"))
        .clicked()
    {
        palette::pick(editor);
    }
    style_list(ui, editor);
    symbol_list(ui, editor);
}

fn row(ui: &mut egui::Ui, editor: &mut Editor, state: &mut PanelState, swatch: &Swatch) {
    ui.horizontal(|ui| {
        let [r, g, b, _] = swatch.color;
        let mut rgb = [r, g, b];
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            change(editor, state, swatch.id, [rgb[0], rgb[1], rgb[2], 255]);
        }
        ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
            let what = tr("Forget this colour. The design keeps it where it is used.");
            if called(ui.add(theme::cross()), what)
                .on_hover_text(what)
                .clicked()
            {
                editor.run_step([Command::DeleteSwatch { id: swatch.id }]);
            }
            if let Some(name) = name_field(ui, &swatch.name) {
                editor.run_step([Command::SetSwatch {
                    id: swatch.id,
                    name: Some(name),
                    color: None,
                }]);
            }
        });
    });
}

/// A name to edit in place. Returns the new one once the person leaves it.
fn name_field(ui: &mut egui::Ui, current: &str) -> Option<String> {
    let id = ui.scope_id().with("name");
    let mut name = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| current.to_string());
    let response = ui.add(
        egui::TextEdit::singleline(&mut name)
            .id(id)
            .desired_width(ui.available_width()),
    );
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, name));
        return None;
    }
    ui.data_mut(|d| d.remove::<String>(id));
    (response.lost_focus() && name != current).then_some(name)
}

/// The text styles of the design, to rename or forget.
fn style_list(ui: &mut egui::Ui, editor: &mut Editor) {
    let styles: Vec<TextStyle> = editor.doc.text_styles.clone();
    if styles.is_empty() {
        return;
    }
    ui.add_space(8.0);
    heading(ui, "Text styles");
    for style in styles {
        ui.push_id(("style", style.id), |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
                    let what = tr("Forget this style. Text keeps its look.");
                    if called(ui.add(theme::cross()), what)
                        .on_hover_text(what)
                        .clicked()
                    {
                        editor.run_step([Command::DeleteTextStyle { style: style.id }]);
                    }
                    if let Some(name) = name_field(ui, &style.name) {
                        editor.run_step([Command::SetTextStyle {
                            style: style.id,
                            name: Some(name),
                            from: None,
                            values: Vec::new(),
                        }]);
                    }
                });
            });
            let about = format!("{} {}", style.font_family, style.font_size);
            ui.label(RichText::new(about).small().color(theme::DIM));
        });
    }
}

/// Copies placed from the panel sit a little away from where the symbol was
/// saved, so that they can be seen.
const PLACED_OFFSET: f32 = 40.0;

/// The symbols of the design, to place, rename or forget.
fn symbol_list(ui: &mut egui::Ui, editor: &mut Editor) {
    let symbols: Vec<(u64, String)> = (editor.doc.symbols.iter())
        .map(|s| (s.id, s.name.clone()))
        .collect();
    if symbols.is_empty() {
        return;
    }
    ui.add_space(8.0);
    heading(ui, "Symbols");
    for (symbol, current) in symbols {
        ui.push_id(("symbol", symbol), |ui| {
            ui.horizontal(|ui| {
                if ui
                    .button(tr("Place"))
                    .on_hover_text(tr("Add a linked copy to this design"))
                    .clicked()
                {
                    editor.selection = editor.run_step([Command::PlaceSymbol {
                        symbol,
                        offset: PLACED_OFFSET,
                    }]);
                }
                ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
                    let what = tr("Forget this symbol. Its copies stay as ordinary layers.");
                    if called(ui.add(theme::cross()), what)
                        .on_hover_text(what)
                        .clicked()
                    {
                        editor.run_step([Command::DeleteSymbol { symbol }]);
                    }
                    if let Some(name) = name_field(ui, &current) {
                        editor.run_step([Command::RenameSymbol { symbol, name }]);
                    }
                });
            });
        });
    }
}

/// What the selected layer's symbol is, and what can be done with it.
pub(super) fn symbol_row(ui: &mut egui::Ui, editor: &mut Editor, layer: LayerId) {
    let link = editor.doc.layer(layer).and_then(|l| l.link);
    let Some(symbol) = link.and_then(|k| editor.doc.symbol(k.symbol)) else {
        return;
    };
    let (id, name) = (symbol.id, symbol.name.clone());
    ui.label(RichText::new(trf!("Symbol: {name}", name)).color(theme::DIM));
    let mut swap = None;
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(tr("Update all copies"))
            .on_hover_text(tr("Make every copy of the symbol look like this one. \
                 Each keeps its place and size."))
            .clicked()
        {
            editor.run_step([Command::UpdateSymbol { layer }]);
        }
        if ui
            .button(tr("Break link"))
            .on_hover_text(tr("Make this copy ordinary layers"))
            .clicked()
        {
            editor.run_step([Command::DetachSymbol { ids: vec![layer] }]);
        }
        if editor.doc.symbols.len() > 1 {
            crate::mirror::menu_button(ui, tr("Replace with"), |ui| {
                for other in editor.doc.symbols.iter().filter(|s| s.id != id) {
                    if ui.button(&other.name).clicked() {
                        swap = Some(other.id);
                    }
                }
            });
        }
    });
    if let Some(symbol) = swap {
        editor.selection = editor.run_step([Command::SwapSymbol { layer, symbol }]);
        return;
    }
    variants(ui, editor, layer, id);
}

/// The variant this copy shows, another to choose, or its look to save as one.
/// Like any change, choosing one follows the "All formats" switch.
fn variants(ui: &mut egui::Ui, editor: &mut Editor, layer: LayerId, symbol: u64) {
    let Some(found) = editor.doc.symbol(symbol) else {
        return;
    };
    let names: Vec<String> = found.variants.iter().map(|v| v.name.clone()).collect();
    if !names.is_empty() {
        let current = editor.doc.shown_variant(layer, editor.active);
        let shown = match &current {
            Some(Some(name)) => name.clone(),
            Some(None) => tr("Default").to_string(),
            None => tr("Changed").to_string(),
        };
        let mut chosen = None;
        let mut forget = None;
        ui.horizontal(|ui| {
            ui.label(tr("Variant"));
            egui::ComboBox::from_id_salt("variant")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    let default = current == Some(None);
                    if ui.selectable_label(default, tr("Default")).clicked() {
                        chosen = Some(None);
                    }
                    for name in &names {
                        let this = matches!(&current, Some(Some(n)) if n == name);
                        if ui.selectable_label(this, name).clicked() {
                            chosen = Some(Some(name.clone()));
                        }
                    }
                });
            if let Some(Some(name)) = &current {
                let what = tr("Forget this variant");
                if called(ui.add(theme::cross()), what)
                    .on_hover_text(what)
                    .clicked()
                {
                    forget = Some(name.clone());
                }
            }
        });
        if let Some(name) = chosen {
            editor.run_step([Command::ShowVariant { layer, name }]);
        }
        if let Some(name) = forget {
            editor.run_step([Command::DeleteVariant { symbol, name }]);
        }
    }
    let kept = ui.scope_id().with((symbol, "new-variant"));
    let mut name = ui.data(|d| d.get_temp::<String>(kept)).unwrap_or_default();
    ui.horizontal(|ui| {
        let field = egui::TextEdit::singleline(&mut name)
            .hint_text(tr("Variant name"))
            .desired_width(120.0);
        let typed = ui.add(field);
        super::super::field_name(ui, &typed, tr("Variant name"));
        let entered = typed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let ready = !name.trim().is_empty();
        let save = ui
            .add_enabled(ready, egui::Button::new(tr("Save variant")))
            .on_hover_text(tr(
                "Keep how this copy looks now as a variant of the symbol",
            ));
        if ready && (entered || save.clicked()) {
            editor.run_step([Command::SaveVariant {
                layer,
                name: name.clone(),
            }]);
            let saved = editor.doc.symbol(symbol);
            if saved.is_some_and(|s| s.variants.iter().any(|v| v.name == name.trim())) {
                name.clear();
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(kept, name));
}

/// The style the selected text follows: choose another, save its look as a new
/// one, or bring the style and the text back together.
pub(super) fn style_row(ui: &mut egui::Ui, editor: &mut Editor, layer: LayerId, props: &Props) {
    ui.separator();
    heading(ui, "Text style");
    let current = editor.doc.text_style(props.text_style).cloned();
    let changed = current.as_ref().is_some_and(|s| !s.matches(props));
    let shown = match &current {
        Some(s) if changed => trf!("{name} (changed)", name = s.name),
        Some(s) => s.name.clone(),
        None => tr("None").to_string(),
    };
    let mut chosen = None;
    egui::ComboBox::from_id_salt("text style")
        .selected_text(shown)
        .width(ui.available_width() - 8.0)
        .show_ui(ui, |ui| {
            if ui.selectable_label(current.is_none(), tr("None")).clicked() {
                chosen = Some(0);
            }
            for s in &editor.doc.text_styles {
                if ui
                    .selectable_label(s.id == props.text_style, &s.name)
                    .clicked()
                {
                    chosen = Some(s.id);
                }
            }
        });
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(tr("Save as new"))
            .on_hover_text(tr(
                "Save this text's font, size, spacing and colour as a style",
            ))
            .clicked()
        {
            editor.run_step([Command::SaveTextStyle {
                layer,
                name: String::new(),
            }]);
        }
        let Some(style) = current.as_ref().filter(|_| changed) else {
            return;
        };
        if ui
            .button(tr("Update style"))
            .on_hover_text(tr("Give every text with this style the look of this one"))
            .clicked()
        {
            editor.run_step([Command::SetTextStyle {
                style: style.id,
                name: None,
                from: Some(layer),
                values: Vec::new(),
            }]);
        }
        if ui.button(tr("Reapply")).clicked() {
            chosen = Some(style.id);
        }
    });
    if let Some(style) = chosen {
        let ids = (editor.selection.iter().copied())
            .filter(|&id| (editor.doc.layer(id)).is_some_and(|l| l.kind == LayerKind::Text))
            .collect();
        editor.run_step([Command::ApplyTextStyle { ids, style }]);
    }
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
