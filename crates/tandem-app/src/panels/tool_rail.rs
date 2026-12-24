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
        Some((Tool::Image, Icon::Image, "Place image (Ctrl+Shift+K)")),
        Some((Tool::Crop, Icon::Crop, "Crop image (C)")),
        Some((Tool::Area, Icon::SelectArea, "Select part of a picture (W)")),
        None,
        Some((Tool::Eyedropper, Icon::Eyedropper, "Eyedropper (I)")),
        Some((Tool::Hand, Icon::Hand, "Hand (H, or hold Space)")),
        Some((Tool::Zoom, Icon::Zoom, "Zoom (Z)")),
    ];
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(4.0);
        for tool in tools {
            let Some((tool, icon, tip)) = tool else {
                ui.separator();
                continue;
            };
            if icons
                .button(ui, icon, 32.0, editor.tool == tool, tip)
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
}
