//! The scope switch and quick properties.

use eframe::egui::{self, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};
use tandem_core::raster_tools::LiquifyMode;
use tandem_core::{FillStyle, LayerKind, Props, Scope, TextAlign, Value};

use crate::editor::{Editor, Tool};
use crate::icons::{Icon, Icons};
use crate::image_edits::{AreaShape, HealKind};
use crate::theme;

use super::inspector::shown_again;
use super::*;

pub fn context_bar(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    ui.horizontal_centered(|ui| {
        // The scope switch comes first and never moves.
        let (rect, _) = ui.allocate_exact_size(vec2(272.0, 30.0), Sense::hover());
        ui.painter().rect_stroke(
            rect,
            7.0,
            Stroke::new(1.0, accent(editor.scope)),
            StrokeKind::Inside,
        );
        let half = vec2((rect.width() - 6.0) / 2.0, rect.height() - 6.0);
        for (i, (scope, icon, label)) in [
            (Scope::All, Icon::ScopeAll, "All formats"),
            (Scope::Format, Icon::ScopeOne, "This format"),
        ]
        .into_iter()
        .enumerate()
        {
            let at = Rect::from_min_size(rect.min + vec2(3.0 + i as f32 * half.x, 3.0), half);
            let response = ui.interact(at, ui.scope_id().with(("scope", i)), Sense::click());
            let on = editor.scope == scope;
            if on {
                ui.painter().rect_filled(at, 5.0, accent(scope));
            } else if response.hovered() {
                ui.painter().rect_filled(at, 5.0, theme::ROW_ACTIVE);
            }
            let color = if on { theme::ON_ACCENT } else { theme::DIM };
            let galley = ui
                .painter()
                .layout_no_wrap(label.into(), theme::semibold(12.0), color);
            let width = 16.0 + 6.0 + galley.size().x;
            let left = at.center().x - width / 2.0;
            let icon_at = Rect::from_min_size(pos2(left, at.center().y - 8.0), vec2(16.0, 16.0));
            icons.paint(ui.painter(), icon_at, icon, 16.0, color);
            ui.painter().galley(
                pos2(left + 22.0, at.center().y - galley.size().y / 2.0),
                galley,
                color,
            );
            if response.clicked() && !on {
                actions.push(Action::ToggleScope);
            }
        }
        ui.label(RichText::new("Q").small().color(theme::DIM))
            .on_hover_text("Tap Q to switch, or hold it to switch while held");
        ui.separator();

        let hint = match editor.tool {
            Tool::Rotate => "Drag to rotate, Alt for a copy. Click to move the centre.",
            Tool::Scale => {
                "Drag to scale, Shift keeps proportions, Alt for a copy. Click to move the centre."
            }
            Tool::Reflect => "Click to place the mirror line, drag to angle it. Alt for a copy.",
            _ => "",
        };
        if !hint.is_empty() && !editor.selection.is_empty() {
            ui.label(RichText::new(hint).color(theme::DIM));
            return;
        }
        if matches!(editor.tool, Tool::Lasso | Tool::MagicWand) && !editor.selection.is_empty() {
            let hint = if editor.tool == Tool::Lasso {
                "Shift adds to the selection."
            } else {
                "Shift adds, Alt takes away."
            };
            ui.label(RichText::new(hint).color(theme::DIM));
        }
        if editor.tool == Tool::PaintBucket {
            ui.color_edit_button_srgb(&mut editor.brush.blob)
                .on_hover_text("Alt+click on the canvas picks a colour");
            ui.separator();
        }
        shape_settings(ui, editor);
        area_settings(ui, editor);
        brush_settings(ui, editor);
        // With a brush in hand, the layer's own settings would read as the brush's.
        if matches!(
            editor.tool,
            Tool::Brush | Tool::Eraser | Tool::BlobBrush | Tool::Clone | Tool::Heal
        ) {
            return;
        }

        // The most used properties of the selection.
        let format = editor.active;
        let Some(layer) = editor
            .selection
            .first()
            .and_then(|id| editor.doc.layer(*id))
        else {
            let hint = match editor.tool {
                Tool::Rotate => "Click a layer to rotate it.",
                Tool::Scale => "Click a layer to scale it.",
                Tool::Reflect => "Click a layer to mirror it.",
                Tool::Rect => "Drag to draw a rectangle. Shift for a square, Alt from the centre.",
                Tool::Ellipse => {
                    "Drag to draw an ellipse. Shift for a circle, Alt from the centre."
                }
                Tool::Text => "Click or drag inside a format to add text.",
                Tool::Node => {
                    "Click a path to edit its points. Double-click adds or bends a point."
                }
                Tool::Pen => "Click for corners, drag for curves. Enter ends an open path.",
                Tool::Curvature => "Click for curves, Alt+click for corners. Enter ends.",
                Tool::Pencil => "Drag to draw freehand.",
                Tool::PaintBucket => "Click an area to fill it. Alt+click picks a colour.",
                Tool::Lasso => "Drag a loop round layers, or round points of a selected path.",
                Tool::MagicWand => "Click to select everything of that colour.",
                Tool::Smooth => "Drag along a path to smooth it.",
                Tool::Width => "Drag away from a line to widen it there. Delete removes a width.",
                Tool::PathEraser => "Drag along a path to rub that part out.",
                Tool::Line => "Drag to draw a line. Shift for 45 degree steps.",
                Tool::Polygon => "Drag to draw a polygon. Shift keeps it even.",
                Tool::Star => "Drag to draw a star. Shift keeps it even.",
                Tool::Arc => "Drag to draw a quarter curve. Shift keeps it even.",
                Tool::Spiral => "Drag out from the centre. Up and down change the turns.",
                Tool::Grid => "Drag to draw a grid. Arrow keys change rows and columns.",
                Tool::PolarGrid => "Drag to draw rings and spokes. Arrow keys change them.",
                Tool::Crop => "Drag over a picture to keep only that part.",
                Tool::Area => "Drag on a picture to select part of it.",
                Tool::Brush => "Drag on a picture. [ and ] change the size.",
                Tool::Eraser => "Drag on a picture or across shapes. [ and ] change the size.",
                Tool::Clone | Tool::Heal => "Drag on a picture. [ and ] change the size.",
                Tool::Knife => "Drag across a shape to cut it. Shift for a straight cut.",
                Tool::Scissors => "Click on an outline to cut it there.",
                Tool::ShapeBuilder => "Drag across shapes to merge them. Alt erases.",
                Tool::BlobBrush => "Drag to paint a filled shape.",
                Tool::Measure => "Drag to measure. Shift keeps to 45 degree steps.",
                Tool::Gradient => {
                    "Select layers, then drag across them. Shift for 45 degree steps."
                }
                Tool::Eyedropper => {
                    "Select what to paint, then click a colour. Alt+click takes the whole style."
                }
                Tool::Format => "Drag on the canvas to make a new format.",
                Tool::Hand => "Drag to move the view.",
                Tool::Zoom => "Click to zoom in, Alt+click to zoom out, or drag an area.",
                _ => "Nothing selected",
            };
            ui.label(RichText::new(hint).color(theme::DIM));
            return;
        };
        let props = layer.props(format);
        let scale = layer.placements.get(&format).map_or(1.0, |p| p.scale);
        let kind = layer.kind;
        let props = editor.shown_style(props);
        // Pictures and adjustments have no fill of their own.
        let filled = !matches!(kind, LayerKind::Image | LayerKind::Adjustment);
        if filled && props.fill_style.asset().is_some() {
            ui.label(RichText::new("Pattern fill").color(theme::DIM));
        } else if filled && props.fill_style != FillStyle::Solid {
            ui.label(RichText::new("Gradient fill").color(theme::DIM));
        } else if filled {
            ui.label(RichText::new("Fill").color(theme::DIM));
            let mut fill = props.fill;
            if ui.color_edit_button_srgba_unmultiplied(&mut fill).changed() {
                editor.set_selected(Value::Fill(shown_again(props.fill, fill)));
            }
        }
        if kind == LayerKind::Text {
            let (_, family) =
                state
                    .fonts
                    .picker(ui, "bar-font", 150.0, &props.font_family, &mut editor.text);
            if let Some(family) = family {
                editor.set_selected(Value::FontFamily(family));
            }
            let mut size = props.font_size * scale;
            if number(ui, "Size", &mut size, 1.0..=2000.0, 1.0, "") {
                editor.set_selected(Value::FontSize(size / scale));
            }
            text_style(ui, editor, icons, &props);
        }
        if matches!(kind, LayerKind::Rect | LayerKind::Image) {
            let mut radius = props.corner_radius * scale;
            if number(ui, "Radius", &mut radius, 0.0..=4000.0, 1.0, "") {
                editor.set_selected(Value::CornerRadius(radius / scale));
            }
        }
        let mut opacity = props.opacity * 100.0;
        if number(ui, "Opacity", &mut opacity, 0.0..=100.0, 1.0, "%") {
            editor.set_selected(Value::Opacity(opacity / 100.0));
        }
    });
}

/// Bold, italic, the lines and alignment, where other editors keep them.
fn text_style(ui: &mut egui::Ui, editor: &mut Editor, icons: &mut Icons, props: &Props) {
    if icons
        .button(ui, Icon::Bold, 26.0, props.bold, "Bold (Ctrl+B)")
        .clicked()
    {
        editor.set_selected(Value::Bold(!props.bold));
    }
    if icons
        .button(ui, Icon::Italic, 26.0, props.italic, "Italic (Ctrl+I)")
        .clicked()
    {
        editor.set_selected(Value::Italic(!props.italic));
    }
    if icons
        .button(
            ui,
            Icon::Underline,
            26.0,
            props.underline,
            "Underline (Ctrl+Shift+U)",
        )
        .clicked()
    {
        editor.set_selected(Value::Underline(!props.underline));
    }
    if icons
        .button(
            ui,
            Icon::Strikethrough,
            26.0,
            props.strikethrough,
            "Strikethrough (Ctrl+Shift+/)",
        )
        .clicked()
    {
        editor.set_selected(Value::Strikethrough(!props.strikethrough));
    }
    for (align, icon, tip) in [
        (TextAlign::Left, Icon::TextAlignLeft, "Align text left"),
        (TextAlign::Center, Icon::TextAlignCenter, "Centre text"),
        (TextAlign::Right, Icon::TextAlignRight, "Align text right"),
    ] {
        if icons
            .button(ui, icon, 26.0, props.align == align, tip)
            .clicked()
        {
            editor.set_selected(Value::Align(align));
        }
    }
}

/// What the selection tool draws.
fn area_settings(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.tool != Tool::Area {
        return;
    }
    for (shape, label) in [
        (AreaShape::Rectangle, "Rectangle"),
        (AreaShape::Ellipse, "Ellipse"),
        (AreaShape::Lasso, "Lasso"),
        (AreaShape::Quick, "Quick select"),
        (AreaShape::Wand, "Magic wand"),
        (AreaShape::Brush, "Paint"),
        (AreaShape::ColorRange, "Colour range"),
    ] {
        ui.selectable_value(&mut editor.area_shape, shape, label);
    }
    if editor.area_shape == AreaShape::ColorRange {
        let mut fuzziness = editor.fuzziness;
        if number(ui, "Fuzziness", &mut fuzziness, 1.0..=200.0, 1.0, "") {
            editor.set_fuzziness(fuzziness);
        }
    }
    if matches!(editor.area_shape, AreaShape::Brush | AreaShape::Quick) {
        number(ui, "Size", &mut editor.brush.size, 1.0..=2000.0, 1.0, "");
    }
    let tolerance = match editor.area_shape {
        AreaShape::Wand => Some(&mut editor.tolerance),
        AreaShape::Quick => Some(&mut editor.quick_tolerance),
        _ => None,
    };
    if let Some(tolerance) = tolerance {
        ui.add(
            crate::sums::drag(tolerance)
                .range(0..=255)
                .prefix("Tolerance  "),
        );
    }
    if editor.area_shape == AreaShape::Wand {
        ui.checkbox(&mut editor.contiguous, "Connected only")
            .on_hover_text("Off selects the colour everywhere in the picture");
    }
    if ui
        .button("Select subject")
        .on_hover_text("What stands out from a softer backdrop")
        .clicked()
    {
        editor.select_subject();
    }
    ui.label(RichText::new("Shift adds, Alt removes").color(theme::DIM));
    ui.separator();
}

/// What the brush, eraser, clone stamp and healing tools paint with.
fn brush_settings(ui: &mut egui::Ui, editor: &mut Editor) {
    let tool = editor.tool;
    if !matches!(
        tool,
        Tool::Brush | Tool::Eraser | Tool::BlobBrush | Tool::Clone | Tool::Heal
    ) {
        return;
    }
    if tool == Tool::Heal {
        for (kind, label) in [
            (HealKind::Spot, "Spot healing"),
            (HealKind::Healing, "Healing"),
            (HealKind::Smudge, "Smudge"),
            (HealKind::RedEye, "Red eye"),
            (HealKind::Dodge, "Dodge"),
            (HealKind::Burn, "Burn"),
            (HealKind::Sponge, "Sponge"),
            (HealKind::Blur, "Blur"),
            (HealKind::Sharpen, "Sharpen"),
            (HealKind::Liquify, "Liquify"),
        ] {
            ui.selectable_value(&mut editor.brush.heal, kind, label);
        }
        if editor.brush.heal == HealKind::Liquify {
            liquify_mode(ui, &mut editor.brush.liquify);
        }
    }
    // Shapes are cut and painted clean, so only the size counts.
    let shapes = tool == Tool::BlobBrush
        || tool == Tool::Eraser && !editor.reshapable_selection().is_empty();
    let copies = editor.copies();
    let brush = &mut editor.brush;
    let paint = match tool {
        Tool::Brush => Some(&mut brush.color),
        Tool::BlobBrush => Some(&mut brush.blob),
        _ => None,
    };
    if let Some(paint) = paint {
        ui.color_edit_button_srgb(paint)
            .on_hover_text("Alt+click on the canvas picks a colour");
    }
    number(ui, "Size", &mut brush.size, 1.0..=2000.0, 1.0, "");
    if shapes {
        ui.separator();
        return;
    }
    let mut hardness = brush.hardness * 100.0;
    if number(ui, "Hardness", &mut hardness, 0.0..=100.0, 1.0, "%") {
        brush.hardness = hardness / 100.0;
    }
    let healing = (tool == Tool::Heal).then_some(brush.heal);
    let mut opacity = brush.opacity * 100.0;
    let label = match healing {
        Some(HealKind::Smudge | HealKind::Blur | HealKind::Sharpen) => "Strength",
        Some(HealKind::Dodge | HealKind::Burn) => "Exposure",
        Some(HealKind::Sponge) => "Flow",
        Some(HealKind::Liquify) => "Pressure",
        _ => "Opacity",
    };
    if number(ui, label, &mut opacity, 1.0..=100.0, 1.0, "%") {
        brush.opacity = opacity / 100.0;
    }
    if healing == Some(HealKind::Sponge) {
        ui.checkbox(&mut brush.saturate, "Saturate");
    }
    if copies {
        ui.label(RichText::new("Alt+click sets what to copy").color(theme::DIM));
    }
    ui.separator();
}

/// Push, swell, draw in or twirl.
fn liquify_mode(ui: &mut egui::Ui, mode: &mut LiquifyMode) {
    const MODES: [(LiquifyMode, &str); 5] = [
        (LiquifyMode::Push, "Push"),
        (LiquifyMode::Bloat, "Bloat"),
        (LiquifyMode::Pucker, "Pucker"),
        (LiquifyMode::TwirlRight, "Twirl right"),
        (LiquifyMode::TwirlLeft, "Twirl left"),
    ];
    let name = MODES.iter().find(|m| m.0 == *mode).map_or("", |m| m.1);
    egui::ComboBox::from_id_salt("liquify mode")
        .selected_text(name)
        .show_ui(ui, |ui| {
            for (value, label) in MODES {
                ui.selectable_value(mode, value, label);
            }
        });
}

/// What the polygon and star tools will draw.
fn shape_settings(ui: &mut egui::Ui, editor: &mut Editor) {
    let shape = &mut editor.shape;
    let ranged = |ui: &mut egui::Ui, label: &str, value: &mut u32, least: u32| {
        ui.add(
            crate::sums::drag(value)
                .range(least..=60)
                .speed(0.1)
                .prefix(format!("{label}  ")),
        );
    };
    match editor.tool {
        Tool::Polygon => ranged(ui, "Sides", &mut shape.sides, 3),
        Tool::Grid => {
            ranged(ui, "Columns", &mut shape.columns, 1);
            ranged(ui, "Rows", &mut shape.rows, 1);
        }
        Tool::PolarGrid => {
            ranged(ui, "Rings", &mut shape.rings, 1);
            ranged(ui, "Spokes", &mut shape.spokes, 0);
        }
        Tool::Spiral => {
            number(ui, "Turns", &mut shape.turns, 0.25..=20.0, 0.05, "");
            let mut decay = shape.decay * 100.0;
            if number(ui, "Decay", &mut decay, 50.0..=99.0, 0.5, "%") {
                shape.decay = decay / 100.0;
            }
        }
        Tool::Star => {
            ranged(ui, "Points", &mut shape.points, 3);
            let mut inner = shape.inner * 100.0;
            if number(ui, "Inner", &mut inner, 5.0..=95.0, 1.0, "%") {
                shape.inner = inner / 100.0;
            }
        }
        _ => return,
    }
    ui.separator();
}

/// A labelled number that can be typed or dragged.
fn number(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
    suffix: &str,
) -> bool {
    ui.add(
        crate::sums::drag(value)
            .range(range)
            .speed(speed)
            .max_decimals(1)
            .prefix(format!("{label}  "))
            .suffix(suffix),
    )
    .changed()
}
