//! Quick properties of the tool and the selection.

use eframe::egui::{self, RichText};
use tandem_core::raster_tools::LiquifyMode;
use tandem_core::{FillStyle, LayerId, LayerKind, Props, TextAlign, Value};
use tandem_i18n::{noop, tr};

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
) {
    ui.horizontal_centered(|ui| {
        let hint = match editor.tool {
            Tool::Rotate => tr("Drag to rotate, Alt for a copy. Click to move the centre."),
            Tool::Scale => tr(
                "Drag to scale, Shift keeps proportions, Alt for a copy. Click to move the centre.",
            ),
            Tool::Reflect => {
                tr("Click to place the mirror line, drag to angle it. Alt for a copy.")
            }
            _ => "",
        };
        if !hint.is_empty() && !editor.selection.is_empty() {
            ui.label(RichText::new(hint).color(theme::DIM));
            return;
        }
        if matches!(editor.tool, Tool::Lasso | Tool::MagicWand) && !editor.selection.is_empty() {
            let hint = if editor.tool == Tool::Lasso {
                tr("Shift adds to the selection.")
            } else {
                tr("Shift adds, Alt takes away.")
            };
            ui.label(RichText::new(hint).color(theme::DIM));
        }
        if editor.tool == Tool::PaintBucket {
            ui.color_edit_button_srgb(&mut editor.brush.blob)
                .on_hover_text(tr("Alt+click on the canvas picks a colour"));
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
                Tool::Rotate => tr("Click a layer to rotate it."),
                Tool::Scale => tr("Click a layer to scale it."),
                Tool::Reflect => tr("Click a layer to mirror it."),
                Tool::Rect => {
                    tr("Drag to draw a rectangle. Shift for a square, Alt from the centre.")
                }
                Tool::Ellipse => {
                    tr("Drag to draw an ellipse. Shift for a circle, Alt from the centre.")
                }
                Tool::Text => tr("Click or drag inside a format to add text."),
                Tool::Node => {
                    tr("Click a path to edit its points. Double-click adds or bends a point.")
                }
                Tool::Pen => tr("Click for corners, drag for curves. Enter ends an open path."),
                Tool::Curvature => tr("Click for curves, Alt+click for corners. Enter ends."),
                Tool::Pencil => tr("Drag to draw freehand."),
                Tool::PaintBucket => tr("Click an area to fill it. Alt+click picks a colour."),
                Tool::Lasso => tr("Drag a loop round layers, or round points of a selected path."),
                Tool::MagicWand => tr("Click to select everything of that colour."),
                Tool::Smooth => tr("Drag along a path to smooth it."),
                Tool::Width => {
                    tr("Drag away from a line to widen it there. Delete removes a width.")
                }
                Tool::PathEraser => tr("Drag along a path to rub that part out."),
                Tool::Line => tr("Drag to draw a line. Shift for 45 degree steps."),
                Tool::Polygon => tr("Drag to draw a polygon. Shift keeps it even."),
                Tool::Star => tr("Drag to draw a star. Shift keeps it even."),
                Tool::Arc => tr("Drag to draw a quarter curve. Shift keeps it even."),
                Tool::Spiral => tr("Drag out from the centre. Up and down change the turns."),
                Tool::Grid => tr("Drag to draw a grid. Arrow keys change rows and columns."),
                Tool::PolarGrid => tr("Drag to draw rings and spokes. Arrow keys change them."),
                Tool::Crop => {
                    tr("Drag a handle, or draw a box on a picture, to keep only that part.")
                }
                Tool::Area => tr("Drag on a picture to select part of it."),
                Tool::Brush => tr("Drag on a picture. [ and ] change the size."),
                Tool::Eraser => tr("Drag on a picture or across shapes. [ and ] change the size."),
                Tool::Clone | Tool::Heal => tr("Drag on a picture. [ and ] change the size."),
                Tool::Knife => tr("Drag across a shape to cut it. Shift for a straight cut."),
                Tool::Scissors => tr("Click on an outline to cut it there."),
                Tool::ShapeBuilder => tr("Drag across shapes to merge them. Alt erases."),
                Tool::BlobBrush => tr("Drag to paint a filled shape."),
                Tool::Measure => tr("Drag to measure. Shift keeps to 45 degree steps."),
                Tool::Comment => tr("Click to pin a comment. Drag a pin to move it."),
                Tool::Gradient => {
                    tr("Select layers, then drag across them. Shift for 45 degree steps.")
                }
                Tool::Eyedropper => tr(
                    "Select what to paint, then click a colour. Alt+click takes the whole style.",
                ),
                Tool::Format => tr("Drag on the canvas to make a new format."),
                Tool::Hand => tr("Drag to move the view."),
                Tool::Zoom => tr("Click to zoom in, Alt+click to zoom out, or drag an area."),
                _ => tr("Nothing selected"),
            };
            ui.label(RichText::new(hint).color(theme::DIM));
            return;
        };
        // Selecting part of a picture has its own row; the layer's radius here would
        // read as the selection's.
        if editor.tool == Tool::Area && layer.kind == LayerKind::Image {
            return;
        }
        // Cropping has nothing to set here, only how it is done.
        if editor.tool == Tool::Crop && layer.kind == LayerKind::Image {
            let hint = tr("Drag a handle, or draw a box on a picture, to keep only that part.");
            ui.label(RichText::new(hint).color(theme::DIM));
            return;
        }
        let props = layer.props(format);
        let scale = layer.placements.get(&format).map_or(1.0, |p| p.scale);
        let kind = layer.kind;
        let props = editor.shown_style(props);
        // Pictures and adjustments have no fill of their own.
        let filled = !matches!(kind, LayerKind::Image | LayerKind::Adjustment);
        if filled && props.fill_style.asset().is_some() {
            ui.label(RichText::new(tr("Pattern fill")).color(theme::DIM));
        } else if filled && props.fill_style != FillStyle::Solid {
            ui.label(RichText::new(tr("Gradient fill")).color(theme::DIM));
        } else if filled {
            ui.label(RichText::new(tr("Fill")).color(theme::DIM));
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
            let mixed = crate::panels::inspector::mixed_sizes(editor);
            if number_showing(ui, tr("Size"), &mut size, 1.0..=2000.0, 1.0, "", mixed) {
                editor.set_selected(Value::FontSize(size / scale));
            }
            text_style(ui, editor, icons, &props);
        }
        if matches!(kind, LayerKind::Rect | LayerKind::Image) {
            let mut radius = props.corner_radius * scale;
            if number(ui, tr("Radius"), &mut radius, 0.0..=4000.0, 1.0, "") {
                editor.set_selected(Value::CornerRadius(radius / scale));
            }
        }
        let group = editor.selected_group().and_then(|id| editor.doc.group(id));
        let shown = group.map_or(props.opacity, |g| g.look_in(editor.active).opacity);
        let mut opacity = shown * 100.0;
        if number(ui, tr("Opacity"), &mut opacity, 0.0..=100.0, 1.0, "%") {
            editor.change_opacity(opacity / 100.0);
        }
    });
}

/// Bold, italic, the lines and alignment, where other editors keep them.
fn text_style(ui: &mut egui::Ui, editor: &mut Editor, icons: &mut Icons, props: &Props) {
    if icons
        .button(ui, Icon::Bold, 26.0, props.bold, tr("Bold (Ctrl+B)"))
        .clicked()
    {
        editor.set_selected(Value::Bold(!props.bold));
    }
    if icons
        .button(ui, Icon::Italic, 26.0, props.italic, tr("Italic (Ctrl+I)"))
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
            tr("Underline (Ctrl+Shift+U)"),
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
            tr("Strikethrough (Ctrl+Shift+/)"),
        )
        .clicked()
    {
        editor.set_selected(Value::Strikethrough(!props.strikethrough));
    }
    let buttons = [
        (TextAlign::Left, Icon::TextAlignLeft, tr("Align text left")),
        (TextAlign::Center, Icon::TextAlignCenter, tr("Centre text")),
        (
            TextAlign::Right,
            Icon::TextAlignRight,
            tr("Align text right"),
        ),
    ];
    for (align, icon, tip) in crate::mirror::as_placed(crate::mirror::rtl(), buttons) {
        if icons
            .button(ui, icon, 26.0, props.align == align, tip)
            .clicked()
        {
            editor.set_selected(Value::Align(align));
        }
    }
    if !props.is_boxed() {
        return;
    }
    ui.separator();
    for (valign, icon, tip) in super::inspector::VALIGNS {
        if icons
            .button(ui, icon, 26.0, props.valign == valign, tr(tip))
            .clicked()
        {
            editor.set_selected(Value::Valign(valign));
        }
    }
}

/// What the selection tool draws.
fn area_settings(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.tool != Tool::Area {
        return;
    }
    for (shape, label) in [
        (AreaShape::Rectangle, tr("Rectangle")),
        (AreaShape::Ellipse, tr("Ellipse")),
        (AreaShape::Lasso, tr("Lasso")),
        (AreaShape::Quick, tr("Quick select")),
        (AreaShape::Wand, tr("Magic wand")),
        (AreaShape::Brush, tr("Paint")),
        (AreaShape::ColorRange, tr("Colour range")),
    ] {
        ui.selectable_value(&mut editor.area_shape, shape, label);
    }
    if editor.area_shape == AreaShape::ColorRange {
        let mut fuzziness = editor.fuzziness;
        if number(ui, tr("Fuzziness"), &mut fuzziness, 1.0..=200.0, 1.0, "") {
            editor.set_fuzziness(fuzziness);
        }
    }
    if matches!(editor.area_shape, AreaShape::Brush | AreaShape::Quick) {
        number(
            ui,
            tr("Size"),
            &mut editor.brush.size,
            1.0..=2000.0,
            1.0,
            "",
        );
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
                .prefix(format!("{}  ", tr("Tolerance"))),
        );
    }
    if editor.area_shape == AreaShape::Wand {
        crate::mirror::checkbox(ui, &mut editor.contiguous, tr("Connected only"))
            .on_hover_text(tr("Off selects the colour everywhere in the picture"));
    }
    if ui
        .button(tr("Select subject"))
        .on_hover_text(tr("What stands out from a softer backdrop"))
        .clicked()
    {
        editor.select_subject();
    }
    ui.label(RichText::new(tr("Shift adds, Alt removes")).color(theme::DIM));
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
            (HealKind::Spot, tr("Spot healing")),
            (HealKind::Healing, tr("Healing")),
            (HealKind::Smudge, tr("Smudge")),
            (HealKind::RedEye, tr("Red eye")),
            (HealKind::Dodge, tr("Dodge")),
            (HealKind::Burn, tr("Burn")),
            (HealKind::Sponge, tr("Sponge")),
            (HealKind::Blur, tr("Blur")),
            (HealKind::Sharpen, tr("Sharpen")),
            (HealKind::Liquify, tr("Liquify")),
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
    let masking = editor.painted_mask();
    if let Some(id) = masking {
        mask_mode(ui, editor, id);
    }
    let brush = &mut editor.brush;
    let paint = match tool {
        // A mask has no colour: the brush shows and the eraser hides.
        Tool::Brush if masking.is_some() => None,
        Tool::Brush => Some(&mut brush.color),
        Tool::BlobBrush => Some(&mut brush.blob),
        _ => None,
    };
    if let Some(paint) = paint {
        ui.color_edit_button_srgb(paint)
            .on_hover_text(tr("Alt+click on the canvas picks a colour"));
    }
    number(ui, tr("Size"), &mut brush.size, 1.0..=2000.0, 1.0, "");
    if shapes {
        ui.separator();
        return;
    }
    let mut hardness = brush.hardness * 100.0;
    if number(ui, tr("Hardness"), &mut hardness, 0.0..=100.0, 1.0, "%") {
        brush.hardness = hardness / 100.0;
    }
    let healing = (tool == Tool::Heal).then_some(brush.heal);
    let mut opacity = brush.opacity * 100.0;
    let label = match healing {
        Some(HealKind::Smudge | HealKind::Blur | HealKind::Sharpen) => tr("Strength"),
        Some(HealKind::Dodge | HealKind::Burn) => tr("Exposure"),
        Some(HealKind::Sponge) => tr("Flow"),
        Some(HealKind::Liquify) => tr("Pressure"),
        _ => tr("Opacity"),
    };
    if number(ui, label, &mut opacity, 1.0..=100.0, 1.0, "%") {
        brush.opacity = opacity / 100.0;
    }
    if healing == Some(HealKind::Sponge) {
        crate::mirror::checkbox(ui, &mut brush.saturate, tr("Saturate"));
    }
    if copies {
        ui.label(RichText::new(tr("Alt+click sets what to copy")).color(theme::DIM));
    }
    ui.separator();
}

/// Says that the strokes go into a mask, not onto the picture, and for a picture
/// how to get back.
fn mask_mode(ui: &mut egui::Ui, editor: &mut Editor, id: LayerId) {
    let hint = tr("Painting the mask: the brush shows, the eraser hides.");
    ui.label(RichText::new(hint).color(theme::TEXT));
    let picture = editor
        .doc
        .layer(id)
        .is_some_and(|l| l.kind == LayerKind::Image);
    if picture && ui.button(tr("Done")).clicked() {
        editor.masking = None;
    }
    ui.separator();
}

/// Push, swell, draw in or twirl.
fn liquify_mode(ui: &mut egui::Ui, mode: &mut LiquifyMode) {
    const MODES: [(LiquifyMode, &str); 5] = [
        (LiquifyMode::Push, noop("Push")),
        (LiquifyMode::Bloat, noop("Bloat")),
        (LiquifyMode::Pucker, noop("Pucker")),
        (LiquifyMode::TwirlRight, noop("Twirl right")),
        (LiquifyMode::TwirlLeft, noop("Twirl left")),
    ];
    let name = MODES.iter().find(|m| m.0 == *mode).map_or("", |m| m.1);
    egui::ComboBox::from_id_salt("liquify mode")
        .selected_text(tr(name))
        .show_ui(ui, |ui| {
            for (value, label) in MODES {
                ui.selectable_value(mode, value, tr(label));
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
        Tool::Polygon => ranged(ui, tr("Sides"), &mut shape.sides, 3),
        Tool::Grid => {
            ranged(ui, tr("Columns"), &mut shape.columns, 1);
            ranged(ui, tr("Rows"), &mut shape.rows, 1);
        }
        Tool::PolarGrid => {
            ranged(ui, tr("Rings"), &mut shape.rings, 1);
            ranged(ui, tr("Spokes"), &mut shape.spokes, 0);
        }
        Tool::Spiral => {
            number(ui, tr("Turns"), &mut shape.turns, 0.25..=20.0, 0.05, "");
            let mut decay = shape.decay * 100.0;
            if number(ui, tr("Decay"), &mut decay, 50.0..=99.0, 0.5, "%") {
                shape.decay = decay / 100.0;
            }
        }
        Tool::Star => {
            ranged(ui, tr("Points"), &mut shape.points, 3);
            let mut inner = shape.inner * 100.0;
            if number(ui, tr("Inner##radius"), &mut inner, 5.0..=95.0, 1.0, "%") {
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
    number_showing(ui, label, value, range, speed, suffix, false)
}

/// The same, saying "Mixed" where the selection holds different numbers.
fn number_showing(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
    suffix: &str,
    mixed: bool,
) -> bool {
    crate::sums::tens(ui, value, speed as f32, range.clone(), |ui, value| {
        let mut field = crate::sums::drag(value)
            .range(range)
            .speed(speed)
            .max_decimals(1)
            .prefix(format!("{label}  "))
            .suffix(suffix);
        if mixed {
            field = field.custom_formatter(|_, _| tr("Mixed").to_string());
        }
        ui.add(field)
    })
    .changed()
}
