//! The tool buttons. Related tools share one button, as in Photoshop and
//! Illustrator, so that all of them fit a short window.

use eframe::egui::{self, Align2, FontId, Popup, RectAlign, SetOpenCommand, Shape, pos2, vec2};
use tandem_i18n::{noop, tr, trf};

use crate::editor::{Editor, Tool};
use crate::icons::{Icon, Icons};
use crate::theme;

use super::*;

struct Entry {
    tool: Tool,
    icon: Icon,
    name: &'static str,
    keys: &'static str,
}

const fn entry(tool: Tool, icon: Icon, name: &'static str, keys: &'static str) -> Entry {
    Entry {
        tool,
        icon,
        name,
        keys,
    }
}

/// One button each. An empty slot is a dividing line.
const SLOTS: &[&[Entry]] = &[
    &[
        entry(Tool::Move, Icon::Move, noop("Move"), "V"),
        entry(Tool::Rotate, Icon::Rotate, noop("Rotate"), "Shift+R"),
        entry(Tool::Scale, Icon::Scale, noop("Scale"), "Shift+S"),
        entry(Tool::Reflect, Icon::Reflect, noop("Reflect"), ""),
    ],
    &[
        entry(Tool::Node, Icon::DirectSelect, noop("Edit points"), "A"),
        entry(Tool::Lasso, Icon::Lasso, noop("Lasso"), ""),
        entry(Tool::MagicWand, Icon::MagicWand, noop("Magic wand"), "Y"),
    ],
    &[entry(Tool::Format, Icon::Format, noop("Format"), "F")],
    &[],
    &[entry(
        Tool::Image,
        Icon::Image,
        noop("Place image"),
        "Ctrl+Shift+K",
    )],
    &[
        entry(Tool::Crop, Icon::Crop, noop("Crop image"), "C"),
        entry(
            Tool::Area,
            Icon::SelectArea,
            noop("Select part of a picture"),
            "W",
        ),
    ],
    &[
        entry(Tool::Brush, Icon::Brush, noop("Brush"), "B"),
        entry(Tool::Eraser, Icon::Eraser, noop("Eraser"), "E"),
        entry(
            Tool::BlobBrush,
            Icon::BlobBrush,
            noop("Blob Brush"),
            "Shift+B",
        ),
    ],
    &[
        entry(Tool::Clone, Icon::Stamp, noop("Clone stamp"), "S"),
        entry(Tool::Heal, Icon::Heal, noop("Healing"), "J"),
    ],
    &[],
    &[
        entry(Tool::Pen, Icon::Pen, noop("Pen"), "P"),
        entry(Tool::Pencil, Icon::Pencil, noop("Pencil"), "Shift+P"),
        entry(
            Tool::Curvature,
            Icon::Curvature,
            noop("Curvature"),
            "Shift+`",
        ),
        entry(Tool::Smooth, Icon::Smooth, noop("Smooth"), ""),
        entry(Tool::PathEraser, Icon::PathEraser, noop("Path eraser"), ""),
        entry(Tool::Width, Icon::Width, noop("Width"), "Shift+W"),
    ],
    &[
        entry(Tool::Line, Icon::Line, noop("Line"), "L"),
        entry(Tool::Arc, Icon::Arc, noop("Arc"), ""),
        entry(Tool::Spiral, Icon::Spiral, noop("Spiral"), ""),
        entry(Tool::Grid, Icon::Grid, noop("Rectangular grid"), ""),
        entry(Tool::PolarGrid, Icon::PolarGrid, noop("Polar grid"), ""),
    ],
    &[
        entry(Tool::Rect, Icon::Rectangle, noop("Rectangle"), "R or M"),
        entry(Tool::Ellipse, Icon::Ellipse, noop("Ellipse"), "O"),
        entry(Tool::Polygon, Icon::Polygon, noop("Polygon"), ""),
        entry(Tool::Star, Icon::Star, noop("Star"), ""),
    ],
    &[
        entry(Tool::Knife, Icon::Knife, noop("Knife"), "K"),
        entry(Tool::Scissors, Icon::Cut, noop("Scissors"), "Shift+K"),
        entry(
            Tool::ShapeBuilder,
            Icon::ShapeBuilder,
            noop("Shape builder"),
            "Shift+M",
        ),
    ],
    &[entry(Tool::Text, Icon::Text, noop("Text"), "T")],
    &[],
    &[
        entry(Tool::Gradient, Icon::Gradient, noop("Gradient"), "G"),
        entry(
            Tool::PaintBucket,
            Icon::PaintBucket,
            noop("Paint bucket"),
            "Shift+G",
        ),
    ],
    &[
        entry(Tool::Eyedropper, Icon::Eyedropper, noop("Eyedropper"), "I"),
        entry(Tool::Measure, Icon::Measure, noop("Measure"), "Shift+I"),
        entry(Tool::Comment, Icon::Comment, noop("Comment"), "Shift+C"),
    ],
    &[entry(
        Tool::Hand,
        Icon::Hand,
        noop("Hand"),
        noop("H, or hold Space"),
    )],
    &[entry(Tool::Zoom, Icon::Zoom, noop("Zoom"), "Z")],
];

/// The name over a group, drawn above the button of the slot that starts with
/// this tool.
const LABELS: &[(Tool, &str)] = &[(Tool::Image, noop("Photo")), (Tool::Pen, noop("Vector"))];

/// The height the rail takes with buttons and gaps of these sizes.
fn height_of(size: f32, gap: f32) -> f32 {
    let dividers = SLOTS.iter().filter(|slot| slot.is_empty()).count() as f32;
    let buttons = SLOTS.len() as f32 - dividers;
    4.0 + buttons * (size + gap) + dividers * (6.0 + gap) + LABELS.len() as f32 * (15.0 + gap)
}

/// How long a press takes to open the other tools of a button, in seconds.
const HOLD: f64 = 0.3;

/// Every tool with its name and keys, for the command search.
pub(super) fn tools() -> impl Iterator<Item = (Tool, &'static str, &'static str)> {
    let entries = SLOTS.iter().flat_map(|slot| slot.iter());
    entries.map(|e| (e.tool, e.name, e.keys))
}

fn keys(ctx: &egui::Context, entry: &Entry) -> String {
    let keys = crate::keymap::shown_for(ctx, entry.keys, &Found::Tool(entry.tool));
    if cfg!(target_os = "macos") {
        keys.replace("Ctrl", "Cmd")
    } else {
        keys
    }
}

/// The tool a button shows: the one in hand if it is one of them, else the
/// one it was last used with.
fn shown(ui: &egui::Ui, slot: &'static [Entry], at: usize, current: Tool) -> &'static Entry {
    let id = egui::Id::unique(("tool-slot", at));
    if let Some(entry) = slot.iter().find(|e| e.tool == current) {
        ui.data_mut(|d| d.insert_temp(id, current));
        return entry;
    }
    let last = ui.data(|d| d.get_temp::<Tool>(id));
    slot.iter()
        .find(|e| Some(e.tool) == last)
        .unwrap_or(&slot[0])
}

fn pick(editor: &mut Editor, actions: &mut Vec<Action>, tool: Tool) {
    if tool == Tool::Image {
        actions.push(Action::PlaceImage);
    } else {
        editor.tool = tool;
    }
}

/// What Photoshop or Illustrator call a tool that has another name here.
fn elsewhere(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Node => Some(noop("Direct Selection")),
        Tool::Format => Some(noop("Artboard")),
        Tool::Area => Some(noop("Marquee, Lasso and Magic Wand")),
        _ => None,
    }
}

/// What hovering a button says: the tool, its keys and what else is under it.
fn tip(ctx: &egui::Context, slot: &[Entry], entry: &Entry) -> String {
    let mut tip = tr(entry.name).to_string();
    let shown = keys(ctx, entry);
    if !shown.is_empty() {
        tip = trf!("{tip} ({shown})", tip, shown);
    }
    if let Some(name) = elsewhere(entry.tool) {
        tip = trf!("{tip}\nAdobe's {name}", tip, name = tr(name));
    }
    let others: Vec<&str> = slot
        .iter()
        .filter(|e| e.tool != entry.tool)
        .map(|e| tr(e.name))
        .collect();
    if !others.is_empty() {
        let others = tandem_i18n::join(&others);
        tip = trf!("{tip}\nHold or right-click for {others}", tip, others);
    }
    tip
}

/// What Photoshop does on a double click of this tool's button.
fn double_click(tool: Tool) -> Option<(&'static str, Action)> {
    match tool {
        Tool::Hand => Some((noop("fit all"), Action::FitAll)),
        Tool::Zoom => Some((noop("actual size"), Action::Zoom100)),
        _ => None,
    }
}

/// A line of the list that opens beside a button with several tools.
fn choice(ui: &mut egui::Ui, icons: &mut Icons, entry: &Entry, on: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(210.0, 28.0), egui::Sense::click());
    super::widgets::named(&response, on, tr(entry.name));
    if on || response.hovered() {
        ui.painter().rect_filled(rect, 4.0, theme::ROW_ACTIVE);
    }
    // Laid out from left to right, and turned where reading starts at the right.
    let rtl = crate::mirror::rtl();
    let at = |x: f32| pos2(crate::mirror::flip_x(rtl, rect, x), rect.center().y);
    let icon_at = egui::Rect::from_center_size(at(rect.left() + 16.0), vec2(18.0, 18.0));
    icons.paint(ui.painter(), icon_at, entry.icon, 16.0, theme::TEXT);
    ui.painter().text(
        at(rect.left() + 34.0),
        crate::mirror::align(rtl, Align2::LEFT_CENTER),
        tr(entry.name),
        FontId::proportional(12.5),
        theme::TEXT,
    );
    ui.painter().text(
        at(rect.right() - 8.0),
        crate::mirror::align(rtl, Align2::RIGHT_CENTER),
        keys(ui.ctx(), entry),
        FontId::proportional(11.0),
        theme::DIM,
    );
    response.clicked()
}

/// Draws the rail and returns the height it needs.
pub fn tool_rail(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    actions: &mut Vec<Action>,
) -> f32 {
    // Smaller buttons in a short window, and scrolling when even those do not fit.
    let room = ui.available_height();
    let (size, gap) = if room < height_of(36.0, 4.0) {
        (30.0, 2.0)
    } else {
        (36.0, 4.0)
    };
    let output = egui::ScrollArea::vertical()
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = gap;
                ui.add_space(4.0);
                for (at, slot) in SLOTS.iter().enumerate() {
                    if slot.is_empty() {
                        ui.separator();
                        continue;
                    }
                    if let Some((_, label)) = LABELS.iter().find(|l| l.0 == slot[0].tool) {
                        let text = egui::RichText::new(tr(label))
                            .font(theme::semibold(10.5))
                            .color(theme::DIM);
                        ui.label(text);
                    }
                    let entry = shown(ui, slot, at, editor.tool);
                    let selected = editor.tool == entry.tool;
                    let more = slot.len() > 1;
                    let mut tip = tip(ui.ctx(), slot, entry);
                    let view = double_click(entry.tool);
                    if let Some((what, _)) = &view {
                        tip = trf!("{tip}\nDouble-click: {what}", tip, what = tr(what));
                    }
                    let response = icons.button(ui, entry.icon, size, selected, &tip);
                    if !more {
                        if let Some((_, action)) = view
                            && response.double_clicked()
                        {
                            actions.push(action);
                        }
                        if response.clicked() {
                            pick(editor, actions, entry.tool);
                        }
                        continue;
                    }
                    // The corner mark that says there is more under the button.
                    let corner = response.rect.right_bottom() - vec2(3.0, 3.0);
                    ui.painter().add(Shape::convex_polygon(
                        vec![
                            corner,
                            pos2(corner.x - 5.0, corner.y),
                            pos2(corner.x, corner.y - 5.0),
                        ],
                        theme::DIM,
                        egui::Stroke::NONE,
                    ));
                    let held = response.is_pointer_button_down_on()
                        && ui.input(|i| {
                            i.pointer
                                .press_start_time()
                                .is_some_and(|from| i.time - from >= HOLD)
                        });
                    if response.is_pointer_button_down_on() {
                        ui.ctx().request_repaint();
                    }
                    // A click on the tool already in hand opens the list too.
                    let open =
                        held || response.secondary_clicked() || response.clicked() && selected;
                    if response.clicked() && !selected {
                        pick(editor, actions, entry.tool);
                    }
                    // The list opens towards the canvas.
                    let beside = if crate::mirror::rtl() {
                        RectAlign::LEFT_START
                    } else {
                        RectAlign::RIGHT_START
                    };
                    Popup::menu(&response)
                        .open_memory(open.then_some(SetOpenCommand::Bool(true)))
                        .align(beside)
                        .show(|ui| {
                            for entry in slot.iter() {
                                if choice(ui, icons, entry, editor.tool == entry.tool) {
                                    pick(editor, actions, entry.tool);
                                }
                            }
                        });
                }
            });
        });
    output.content_size.y
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window's smallest height, less the menu, context and status bars.
    const SHORTEST: f32 = 700.0 - crate::app::MENU_HEIGHT - 40.0 - 28.0;
    const WIDE: f32 = crate::app::RAIL_WIDTH;

    #[test]
    fn every_button_fits_the_smallest_window() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut editor = Editor::new(
            tandem_core::Document::new_social(),
            tandem_core::TextEngine::bundled_only(),
        );
        let mut icons = Icons::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                pos2(0.0, 0.0),
                vec2(WIDE, SHORTEST),
            )),
            ..Default::default()
        };
        let mut height = 0.0;
        let mut output = ctx.run_ui(input, |ui| {
            height = tool_rail(ui, &mut editor, &mut icons, &mut Vec::new());
        });
        output.textures_delta.clear();
        assert!(height <= SHORTEST, "{height} > {SHORTEST}");
    }

    #[test]
    fn every_tool_has_one_button() {
        let listed: Vec<Tool> = SLOTS
            .iter()
            .flat_map(|s| s.iter())
            .map(|e| e.tool)
            .collect();
        for (at, tool) in listed.iter().enumerate() {
            assert!(!listed[at + 1..].contains(tool), "{tool:?}");
        }
        assert_eq!(listed.len(), 42);
    }

    #[test]
    fn a_tooltip_names_what_else_is_under_the_button() {
        let slot = SLOTS
            .iter()
            .find(|s| s.first().is_some_and(|e| e.tool == Tool::Rect))
            .unwrap();
        let ctx = egui::Context::default();
        let said = tip(&ctx, slot, &slot[0]);
        assert!(
            said.ends_with("Hold or right-click for Ellipse, Polygon, Star"),
            "{said}"
        );
        let slot = SLOTS
            .iter()
            .find(|s| s.first().is_some_and(|e| e.tool == Tool::Node))
            .unwrap();
        assert!(tip(&ctx, slot, &slot[0]).contains("Adobe's Direct Selection"));
    }
}
