//! Right-click menus for the canvas and the layers list.

use eframe::egui::{self};
use tandem_core::LayerKind;
use tandem_i18n::tr;

use crate::editor::Editor;

use super::menu::item;
use super::*;

/// What the other design tools put under the right button: the clipboard, the
/// stacking order, grouping and visibility of what is selected.
pub fn context_menu(ui: &mut egui::Ui, editor: &Editor, actions: &mut Vec<Action>) {
    let selected = !editor.selection.is_empty();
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
    let keys = "Ctrl+Shift+V";
    act(ui, "Paste in place", keys, true, Action::PasteInPlace);
    act(ui, "Paste in front", "Ctrl+F", true, Action::PasteFront);
    act(ui, "Paste in back", "Ctrl+B", true, Action::PasteBack);
    act(ui, "Duplicate", "Ctrl+D", true, Action::Duplicate);
    act(ui, "Delete", tr("Del"), true, Action::Delete);
    ui.separator();
    ui.menu_button(tr("Arrange"), |ui| {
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
    act(ui, "Save to library", "", true, Action::SaveToLibrary);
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
    let images_only = editor.selection.iter().all(|id| {
        editor
            .doc
            .layer(*id)
            .is_some_and(|l| l.kind == LayerKind::Image)
    });
    if !images_only {
        let label = if editor.has_text_selected() {
            tr("Create outlines")
        } else {
            tr("Convert to path")
        };
        act(ui, label, "Ctrl+Shift+O", true, Action::ConvertToPath);
    }
    ui.separator();
    act(ui, "Reset to shared", "", true, Action::ResetToShared);
    act(ui, "Apply to all formats", "", true, Action::ApplyToAll);
}
