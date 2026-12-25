//! The right side of the top bar, with the design's name in the middle.

use eframe::egui::{self, Align, Align2, Color32, Layout, RichText, Stroke, vec2};
use tandem_core::Scope;

use crate::editor::Editor;
use crate::icons::{Icon, Icons};
use crate::theme;
use tandem_i18n::{noop, tr, trf};

use super::*;

/// The height of the pill buttons.
const HEIGHT: f32 = 30.0;

/// Draws into what the menus left of the bar.
pub fn header(ui: &mut egui::Ui, editor: &Editor, icons: &mut Icons, actions: &mut Vec<Action>) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let (label, action) = match editor.scope {
            Scope::Format if editor.doc.formats.len() > 1 => (
                trf!("Export {name}", name = editor.format_name(editor.active)),
                Action::ExportFormat(editor.active),
            ),
            _ => (tr("Export all").to_string(), Action::ExportAll),
        };
        let text = RichText::new(label)
            .color(theme::ON_ACCENT)
            .font(theme::semibold(13.0));
        let export = egui::Button::new(text)
            .fill(theme::TEXT)
            .corner_radius(99.0)
            .min_size(vec2(96.0, HEIGHT));
        if ui.add(export).clicked() {
            actions.push(action);
        }
        let ask = egui::Button::new(RichText::new(tr("Ask AI")).font(theme::semibold(13.0)))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, theme::OUTLINE))
            .corner_radius(99.0)
            .min_size(vec2(72.0, HEIGHT));
        if ui.add(ask).clicked() {
            actions.push(Action::Assistant);
        }
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.x = 2.0;
        let command = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        for (icon, tip, keys, on, action) in [
            (
                Icon::Redo,
                noop("Redo"),
                "Shift+Z",
                editor.can_redo(),
                Action::Redo,
            ),
            (
                Icon::Undo,
                noop("Undo"),
                "Z",
                editor.can_undo(),
                Action::Undo,
            ),
            (
                Icon::Search,
                noop("Find any tool or command"),
                "K",
                true,
                Action::SearchCommands,
            ),
        ] {
            let shown = format!("{command}+{keys}");
            let tip = trf!("{tip} ({shown})", tip = tr(tip), shown);
            if quiet_button(ui, icons, icon, on, &tip) {
                actions.push(action);
            }
        }

        // The name sits in the middle of the window, or as near to it as the
        // menus and buttons allow.
        let room = ui.available_rect_before_wrap().shrink2(vec2(8.0, 0.0));
        if room.width() < 40.0 {
            return;
        }
        let mark = if editor.dirty { "  •" } else { "" };
        let name = format!("{}{mark}", editor.title());
        let font = egui::TextStyle::Body.resolve(ui.style());
        let width = ui
            .painter()
            .layout_no_wrap(name.clone(), font.clone(), theme::SOFT)
            .size()
            .x
            .min(room.width());
        let left = (ui.ctx().content_rect().center().x - width / 2.0)
            .clamp(room.left(), room.right() - width);
        ui.painter().with_clip_rect(room).text(
            egui::pos2(left, room.center().y),
            Align2::LEFT_CENTER,
            name,
            font,
            theme::SOFT,
        );
    });
}

/// An icon on its own, faint while there is nothing for it to do.
fn quiet_button(ui: &mut egui::Ui, icons: &mut Icons, icon: Icon, on: bool, tip: &str) -> bool {
    let sense = if on {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(HEIGHT, HEIGHT), sense);
    if on && response.hovered() {
        ui.painter().rect_filled(rect, 9.0, theme::ROW_ACTIVE);
    }
    let tint = if on { theme::TEXT } else { theme::OUTLINE };
    icons.paint(ui.painter(), rect, icon, 17.0, tint);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, tip));
    response.on_hover_text(tip).clicked() && on
}
