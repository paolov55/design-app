//! Right-click menus for the canvas and the layers list.

use eframe::egui::{self};
use tandem_core::{LayerId, LayerKind};
use tandem_i18n::{tr, trf};

use crate::editor::Editor;

use super::layers::{LABELS, label_tick};
use super::menu::item;
use super::*;

/// What the other design tools put under the right button: the clipboard, the
/// stacking order, grouping and visibility of what is selected. `under` is the
/// layers below the pointer on the canvas, topmost first.
pub fn context_menu(
    ui: &mut egui::Ui,
    editor: &Editor,
    under: &[LayerId],
    actions: &mut Vec<Action>,
) {
    let selected = !editor.selection.is_empty();
    select_layer(ui, editor, under, actions);
    let mut act = |ui: &mut egui::Ui, label: &str, keys: &str, on: bool, action: Action| {
        if item(ui, label, keys, on) {
            actions.push(action);
        }
    };
    if !selected {
        act(ui, "Paste", "Ctrl+V", true, Action::PasteClipboard);
        let keys = "Ctrl+Shift+V";
        act(ui, "Paste in place", keys, true, Action::PasteInPlace);
        act(ui, "Select all", "Ctrl+A", true, Action::SelectAll);
        ui.separator();
        act(
            ui,
            "Unlock all",
            "Ctrl+Alt+2",
            editor.any_locked(),
            Action::UnlockAll,
        );
        act(
            ui,
            "Show all",
            "Ctrl+Alt+3",
            editor.any_hidden(),
            Action::ShowAll,
        );
        ui.separator();
        act(ui, "Fit all formats", "Ctrl+0", true, Action::FitAll);
        return;
    }
    act(ui, "Cut", "Ctrl+X", true, Action::Cut);
    act(ui, "Copy", "Ctrl+C", true, Action::Copy);
    act(ui, "Paste", "Ctrl+V", true, Action::PasteClipboard);
    crate::mirror::menu_button(ui, tr("Paste special"), |ui| {
        let keys = "Ctrl+Shift+V";
        act(ui, "Paste in place", keys, true, Action::PasteInPlace);
        act(ui, "Paste in front", "Ctrl+F", true, Action::PasteFront);
        act(ui, "Paste in back", "Ctrl+B", true, Action::PasteBack);
    });
    act(ui, "Duplicate", "Ctrl+D", true, Action::Duplicate);
    act(ui, "Delete", tr("Del"), true, Action::Delete);
    let images_only = editor.selection.iter().all(|id| {
        editor
            .doc
            .layer(*id)
            .is_some_and(|l| l.kind == LayerKind::Image)
    });
    // Changing the photo is the most common thing to do to one.
    if images_only && editor.selection.len() == 1 {
        act(ui, "Replace image…", "", true, Action::ReplaceImage);
    }
    ui.separator();
    crate::mirror::menu_button(ui, tr("Arrange"), |ui| {
        act(ui, "Bring to front", "]", true, Action::Front);
        act(ui, "Bring forward", "Ctrl+]", true, Action::Forward);
        act(ui, "Send backward", "Ctrl+[", true, Action::Backward);
        act(ui, "Send to back", "[", true, Action::Back);
    });
    if editor.selection.len() > 1 {
        act(ui, "Group", "Ctrl+G", true, Action::Group);
    }
    if !editor.doc.whole_groups(&editor.selection).is_empty() {
        act(ui, "Ungroup", "Ctrl+Shift+G", true, Action::Ungroup);
    }
    if editor.selected_chart().is_some() {
        act(ui, "Edit chart…", "", true, Action::EditChart);
    }
    if editor.selected_table().is_some() {
        act(ui, "Edit table…", "", true, Action::EditTable);
    }
    act(ui, "Make symbol", "", true, Action::MakeSymbol);
    act(ui, "Hide or show", "Ctrl+Shift+H", true, Action::Hide);
    act(ui, "Lock or unlock", "Ctrl+Shift+L", true, Action::Lock);
    ui.separator();
    let clipped = editor
        .selection
        .iter()
        .any(|id| editor.doc.layer(*id).is_some_and(|l| l.clipped));
    if clipped {
        let keys = "Ctrl+Alt+7";
        act(ui, "Release clipping mask", keys, true, Action::ReleaseMask);
    } else {
        act(ui, "Make clipping mask", "Ctrl+7", true, Action::ClipMask);
    }
    // Text's outlines are asked for often; a shape's path less so.
    let text = editor.has_text_selected();
    if !images_only && text {
        let label = tr("Create outlines");
        act(ui, label, "Ctrl+Shift+O", true, Action::ConvertToPath);
    }
    crate::mirror::menu_button(ui, tr("More"), |ui| {
        crate::mirror::menu_button(ui, tr("Layer colour"), |ui| {
            let tick = label_tick(editor, None);
            act(ui, "No colour", tick, true, Action::LabelColor(None));
            for (label, name, _) in LABELS {
                let tick = label_tick(editor, Some(label));
                act(ui, name, tick, true, Action::LabelColor(Some(label)));
            }
        });
        act(ui, "Save to library", "", true, Action::SaveToLibrary);
        if images_only {
            let can_copy = editor.can_copy_adjustments();
            let copy = Action::CopyAdjustments;
            act(ui, "Copy adjustments", "", can_copy, copy);
            let can_paste = editor.copied_adjustments.is_some();
            let paste = Action::PasteAdjustments;
            act(ui, "Paste adjustments", "", can_paste, paste);
        }
        if !images_only && !text {
            let label = tr("Convert to path");
            act(ui, label, "Ctrl+Shift+O", true, Action::ConvertToPath);
        }
    });
    ui.separator();
    let reset = editor.can_reset();
    act(ui, "Reset own changes", "", reset, Action::ResetToShared);
    let own = editor.own_formats().contains(&editor.active);
    act(ui, "Apply to all formats", "", own, Action::ApplyToAll);
}

/// Photoshop's and Figma's way to reach a layer that others cover. Left out
/// when the only layer there is already selected.
fn select_layer(ui: &mut egui::Ui, editor: &Editor, under: &[LayerId], actions: &mut Vec<Action>) {
    let worth = match under {
        [] => false,
        [only] => !editor.selection.contains(only),
        _ => true,
    };
    if !worth {
        return;
    }
    crate::mirror::menu_button(ui, tr("Select layer"), |ui| {
        for &id in under {
            let Some(layer) = editor.doc.layer(id) else {
                continue;
            };
            // A layer's name is the person's own, so it is not translated.
            let name = if layer.locked {
                trf!("{name} (locked)", name = layer.name)
            } else {
                layer.name.clone()
            };
            let button = egui::Button::new(name)
                .selected(editor.selection.contains(&id))
                .min_size(egui::vec2(220.0, 0.0));
            if ui.add(button).clicked() {
                actions.push(Action::SelectLayer(id));
                ui.close();
            }
        }
    });
    ui.separator();
}
