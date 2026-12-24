//! The tool buttons.

use eframe::egui::{self};

use crate::editor::{Editor, Tool};
use crate::icons::{Icon, Icons};

use super::*;

pub fn tool_rail(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    actions: &mut Vec<Action>,
) {
    let tools = [
        Some((Tool::Move, Icon::Move, "Move (V)")),
        Some((Tool::Node, Icon::DirectSelect, "Edit points (A)")),
        Some((Tool::Format, Icon::Format, "Format (F)")),
        None,
        Some((Tool::Text, Icon::Text, "Text (T)")),
        Some((Tool::Pen, Icon::Pen, "Pen (P)")),
        Some((Tool::Pencil, Icon::Pencil, "Pencil (Shift+P)")),
        Some((Tool::Line, Icon::Line, "Line (L)")),
        Some((Tool::Rect, Icon::Rectangle, "Rectangle (R or M)")),
        Some((Tool::Ellipse, Icon::Ellipse, "Ellipse (O)")),
        Some((Tool::Polygon, Icon::Polygon, "Polygon")),
        Some((Tool::Star, Icon::Star, "Star")),
        Some((Tool::Knife, Icon::Knife, "Knife (K)")),
        Some((
            Tool::ShapeBuilder,
            Icon::ShapeBuilder,
            "Shape builder (Shift+M)",
        )),
        Some((Tool::Image, Icon::Image, "Place image (Ctrl+Shift+K)")),
        Some((Tool::Crop, Icon::Crop, "Crop image (C)")),
        Some((Tool::Area, Icon::SelectArea, "Select part of a picture (W)")),
        Some((Tool::Brush, Icon::Brush, "Brush (B)")),
        Some((Tool::Eraser, Icon::Eraser, "Eraser (E)")),
        Some((Tool::Clone, Icon::Stamp, "Clone stamp (S)")),
        Some((Tool::Heal, Icon::Heal, "Healing (J)")),
        None,
        Some((Tool::Eyedropper, Icon::Eyedropper, "Eyedropper (I)")),
        Some((Tool::Hand, Icon::Hand, "Hand (H, or hold Space)")),
        Some((Tool::Zoom, Icon::Zoom, "Zoom (Z)")),
    ];
    // Smaller buttons in a short window, and scrolling when even those do not fit.
    let room = ui.available_height();
    let (size, gap) = if room < tools.len() as f32 * 36.0 {
        (28.0, 2.0)
    } else {
        (32.0, 4.0)
    };
    egui::ScrollArea::vertical()
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = gap;
                ui.add_space(4.0);
                for tool in tools {
                    let Some((tool, icon, tip)) = tool else {
                        ui.separator();
                        continue;
                    };
                    if icons
                        .button(ui, icon, size, editor.tool == tool, tip)
                        .clicked()
                    {
                        if tool == Tool::Image {
                            actions.push(Action::PlaceImage);
                        } else {
                            editor.tool = tool;
                        }
                    }
                }
            });
        });
}
