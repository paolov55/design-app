//! The tool buttons.

use eframe::egui::{self};

use crate::editor::{Editor, Tool};
use crate::icons::{Icon, Icons};

use super::*;

const GROUPS: &[&[(Tool, Icon, &str)]] = &[
    &[
        (Tool::Move, Icon::Move, "Move (V)"),
        (Tool::Node, Icon::DirectSelect, "Edit points (A)"),
        (Tool::Format, Icon::Format, "Format (F)"),
    ],
    &[
        (Tool::Text, Icon::Text, "Text (T)"),
        (Tool::Pen, Icon::Pen, "Pen (P)"),
        (Tool::Pencil, Icon::Pencil, "Pencil (Shift+P)"),
        (Tool::Line, Icon::Line, "Line (L)"),
        (Tool::Rect, Icon::Rectangle, "Rectangle (R or M)"),
        (Tool::Ellipse, Icon::Ellipse, "Ellipse (O)"),
        (Tool::Polygon, Icon::Polygon, "Polygon"),
        (Tool::Star, Icon::Star, "Star"),
        (Tool::Knife, Icon::Knife, "Knife (K)"),
        (Tool::Image, Icon::Image, "Place image (Ctrl+Shift+K)"),
        (Tool::Crop, Icon::Crop, "Crop image (C)"),
        (Tool::Area, Icon::SelectArea, "Select part of a picture (W)"),
        (Tool::Brush, Icon::Brush, "Brush (B)"),
        (Tool::Eraser, Icon::Eraser, "Eraser (E)"),
        (Tool::Clone, Icon::Stamp, "Clone stamp (S)"),
        (Tool::Heal, Icon::Heal, "Healing (J)"),
    ],
    &[
        (Tool::Eyedropper, Icon::Eyedropper, "Eyedropper (I)"),
        (Tool::Hand, Icon::Hand, "Hand (H, or hold Space)"),
        (Tool::Zoom, Icon::Zoom, "Zoom (Z)"),
    ],
];

/// How the buttons are arranged in the height there is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RailLayout {
    columns: usize,
    size: f32,
    gap: f32,
}

impl RailLayout {
    /// One column of full buttons, then of smaller ones, then two columns,
    /// so that no tool is left out of sight in a short window.
    fn for_height(room: f32) -> Self {
        let layout = |columns, size, gap| Self { columns, size, gap };
        [layout(1, 32.0, 4.0), layout(1, 28.0, 2.0)]
            .into_iter()
            .find(|one| one.height() <= room)
            .unwrap_or(layout(2, 28.0, 2.0))
    }

    fn height(self) -> f32 {
        let rows: usize = GROUPS.iter().map(|g| g.len().div_ceil(self.columns)).sum();
        // egui's separator takes 6 points and is followed by the item gap.
        let separators = (GROUPS.len() - 1) as f32 * (6.0 + self.gap);
        4.0 + rows as f32 * (self.size + self.gap) + separators
    }

    fn row_width(self) -> f32 {
        self.columns as f32 * (self.size + self.gap) - self.gap
    }
}

/// The width the rail needs when it is `room` points tall.
pub fn tool_rail_width(room: f32) -> f32 {
    match RailLayout::for_height(room).columns {
        1 => 44.0,
        _ => 66.0,
    }
}

pub fn tool_rail(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    actions: &mut Vec<Action>,
) {
    let layout = RailLayout::for_height(ui.available_height());
    // Scrolling is left for windows too short even for two columns.
    egui::ScrollArea::vertical()
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| buttons(ui, editor, icons, actions, layout));
}

fn buttons(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    actions: &mut Vec<Action>,
    layout: RailLayout,
) {
    ui.spacing_mut().item_spacing = egui::Vec2::splat(layout.gap);
    ui.add_space(4.0);
    for (index, group) in GROUPS.iter().enumerate() {
        if index > 0 {
            ui.separator();
        }
        for row in group.chunks(layout.columns) {
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - layout.row_width()) / 2.0).max(0.0));
                for &(tool, icon, tip) in row {
                    let selected = editor.tool == tool;
                    if icons.button(ui, icon, layout.size, selected, tip).clicked() {
                        if tool == Tool::Image {
                            actions.push(Action::PlaceImage);
                        } else {
                            editor.tool = tool;
                        }
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Document, TextEngine};

    /// The height the rail is left with in the smallest window allowed.
    const SMALLEST: f32 = 600.0;

    #[test]
    fn every_tool_is_in_sight_in_the_smallest_window() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let mut icons = Icons::default();
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let layout = RailLayout::for_height(SMALLEST);
        let width = tool_rail_width(SMALLEST);
        let mut used = egui::Vec2::ZERO;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.allocate_ui(egui::vec2(width, SMALLEST), |ui| {
                ui.set_max_width(width);
                let drawn = ui.scope(|ui| {
                    buttons(ui, &mut editor, &mut icons, &mut Vec::new(), layout);
                });
                used = drawn.response.rect.size();
            });
        });
        output.textures_delta.clear();
        assert!(used.x <= width, "{} wide", used.x);
        assert!(used.y <= SMALLEST, "{} tall", used.y);
    }

    #[test]
    fn one_column_when_there_is_room() {
        assert_eq!(tool_rail_width(1000.0), 44.0);
        assert_eq!(RailLayout::for_height(1000.0).size, 32.0);
        assert_eq!(tool_rail_width(SMALLEST), 66.0);
    }
}
