//! Properties of the selection or of the active format.

use eframe::egui::{self, RichText, vec2};
use tandem_core::autolayout::{Direction, StackAlign};
use tandem_core::presets::PRESETS;
use tandem_core::raster_tools::Effect;
use tandem_core::vector_tools::arrange::Axis;
use tandem_core::vector_tools::boolean::BooleanOp;
use tandem_core::{
    ArrowKind, ArtShape, Brush, Cap, Color, ColorPoint, FillStyle, Freeform, Gradient,
    GradientKind, GroupBlend, GroupId, Join, LineProfile, LineStyle, PathOp, PatternFill, Props,
    StrokeAlign, TextWrap, ThreeD, Tip,
};
use tandem_core::{
    Blend, Command, LayerKind, Pattern, Prop, Rect as DocRect, Rgba, Scope, TextAlign, TextValign,
    Value,
};
use tandem_i18n::{noop, tr, trf};

use crate::canvas::Canvas;
use crate::editor::{Align as AlignTo, Editor};
use crate::icons::{Icon, Icons};
use crate::theme;

use super::*;

use super::image;

mod appearance;
mod layer_styles;
mod layouts;
pub use layer_styles::{EFFECTS, has_effect, toggle_effect};
mod library;
pub use layouts::Layouts;
pub use library::Shelf;
mod saved;

/// Marks a field whose value differs in this format.
pub(super) fn dot(ui: &egui::Ui, response: &egui::Response, on: bool) {
    if on {
        ui.painter().circle_filled(
            response.rect.right_top() + vec2(-3.0, 3.0),
            3.5,
            theme::LOCAL,
        );
    }
}

fn field(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    overridden: bool,
    suffix: &str,
) -> bool {
    field_showing(ui, label, value, range, overridden, suffix, false).changed()
}

/// A number field that says "Mixed" where the selection holds different
/// numbers; typing one gives it to all of them.
fn field_showing(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    overridden: bool,
    suffix: &str,
    mixed: bool,
) -> egui::Response {
    let response = crate::sums::tens(ui, value, 1.0, range.clone(), |ui, value| {
        let mut field = crate::sums::drag(value)
            .range(range)
            .speed(1.0)
            .max_decimals(1)
            .prefix(format!("{}  ", tr(label)))
            .suffix(suffix);
        if mixed {
            field = field.custom_formatter(|_, _| tr("Mixed").to_string());
        }
        ui.add_sized(vec2((ui.available_width()).min(120.0), 26.0), field)
    });
    dot(ui, &response, overridden);
    response
}

/// Whether the selected texts differ in size, as they are drawn in the format
/// showing.
pub(crate) fn mixed_sizes(editor: &Editor) -> bool {
    let format = editor.active;
    let mut sizes = (editor.selection.iter())
        .filter_map(|id| editor.doc.layer(*id))
        .filter(|layer| layer.kind == LayerKind::Text)
        .map(|layer| {
            let scale = layer.placements.get(&format).map_or(1.0, |p| p.scale);
            (layer.props(format).font_size * scale).round()
        });
    let first = sizes.next();
    sizes.any(|size| Some(size) != first)
}

/// The box around several layers. Moving or resizing it takes them all, as in
/// Photoshop, Illustrator and Figma.
fn several_layout(ui: &mut egui::Ui, editor: &mut Editor, sizing: &mut Option<Sizing>) {
    let format = editor.active;
    let ids: Vec<LayerId> = (editor.selection.iter())
        .copied()
        .filter(|id| {
            let layer = editor.doc.layer(*id);
            layer.is_some_and(|l| !l.locked && l.props(format).visible)
        })
        .collect();
    let bounds = (ids.iter())
        .filter_map(|id| editor.bounds(*id, format))
        .reduce(|a, b| a.union(&b));
    let Some(old) = bounds else {
        return;
    };
    let (mut x, mut y, mut w, mut h) = (old.x, old.y, old.w, old.h);
    let (mut moved, mut sized, mut held) = (false, false, false);
    pair(ui, |a, b| {
        moved |= field(a, "X", &mut x, -20000.0..=20000.0, false, "");
        moved |= field(b, "Y", &mut y, -20000.0..=20000.0, false, "");
    });
    pair(ui, |a, b| {
        let sides = [
            (a, noop("W##width"), &mut w),
            (b, noop("H##height"), &mut h),
        ];
        for (ui, label, value) in sides {
            let response = field_showing(ui, label, value, 1.0..=20000.0, false, "", false);
            sized |= response.changed();
            held |= response.has_focus() || response.dragged();
        }
    });
    if moved {
        let (dx, dy) = (x - old.x, y - old.y);
        editor.run(Command::MoveBy {
            ids: ids.clone(),
            dx,
            dy,
        });
    }
    if sized {
        // Each size typed is taken from the layers as they were before the
        // first, or "500" would go by way of a selection 5 wide.
        if sizing.as_ref().is_none_or(|s| s.ids != ids) {
            *sizing = Some(Sizing {
                ids: ids.clone(),
                base: Box::new(editor.doc.clone()),
                from: old,
            });
        }
        if let Some(start) = sizing {
            editor.replace((*start.base).clone());
            let factor = (w / start.from.w.max(1.0), h / start.from.h.max(1.0));
            editor.run(Command::Scale {
                ids,
                anchor: (0.0, 0.0),
                factor,
            });
        }
    } else if !held {
        *sizing = None;
    }
}

/// The text a blend mode is listed under: `Color` the mode is told apart from
/// a colour.
fn blend_name(mode: Blend) -> &'static str {
    match mode {
        Blend::Color => noop("Color##blend"),
        mode => mode.label(),
    }
}

/// Two number fields side by side.
fn pair(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui, &mut egui::Ui)) {
    let rtl = crate::mirror::rtl();
    ui.columns(2, |columns| {
        // egui lays columns from the left, so the first of the two takes the
        // right one where reading starts there.
        let (a, b) = columns.split_at_mut(1);
        let (first, second) = if rtl { (b, a) } else { (a, b) };
        add(&mut first[0], &mut second[0]);
    });
}

#[derive(Clone, Copy, PartialEq)]
enum FillKind {
    Solid,
    Linear,
    Radial,
    Pattern,
    Freeform,
}

/// The inside of a layer: one colour, a two-colour gradient or a picture.
fn fill_section(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    props: &Props,
    colour_overridden: bool,
    style_overridden: bool,
    actions: &mut Vec<Action>,
) {
    let current = match &props.fill_style {
        FillStyle::Gradient(g) => Some(g),
        FillStyle::Solid | FillStyle::Pattern(_) | FillStyle::Freeform(_) => None,
    };
    let kind = match &props.fill_style {
        FillStyle::Solid => FillKind::Solid,
        FillStyle::Gradient(g) if matches!(g.kind, GradientKind::Linear { .. }) => FillKind::Linear,
        FillStyle::Gradient(_) => FillKind::Radial,
        FillStyle::Pattern(_) => FillKind::Pattern,
        FillStyle::Freeform(_) => FillKind::Freeform,
    };
    let mut chosen = kind;
    ui.horizontal(|ui| {
        let label = ui.label(tr("Fill"));
        dot(ui, &label, style_overridden);
        choice(
            ui,
            "fill-kind",
            &mut chosen,
            &[
                (FillKind::Solid, tr("Solid")),
                (FillKind::Linear, tr("Linear")),
                (FillKind::Radial, tr("Radial")),
                (FillKind::Pattern, tr("Pattern")),
                (FillKind::Freeform, tr("Freeform")),
            ],
        );
    });

    // The colours a new gradient starts from, or the current ones.
    let ends = current.and_then(|g| Some((g.stops.first()?.color, g.stops.last()?.color)));
    let (start, end) = ends.unwrap_or_else(|| {
        let solid = if props.fill[3] > 0 {
            props.fill
        } else {
            [20, 20, 20, 255]
        };
        (Color(solid), Color([255, 255, 255, 255]))
    });
    if chosen != kind {
        let style = match chosen {
            FillKind::Solid => FillStyle::Solid,
            FillKind::Linear => FillStyle::Gradient(Gradient::linear(90.0, start, end)),
            FillKind::Radial => FillStyle::Gradient(Gradient::radial(start, end)),
            FillKind::Freeform => FillStyle::Freeform(Freeform::between(start, end)),
            // The picture last brought into the design, or else one from a file.
            FillKind::Pattern => {
                match editor.doc.assets.last().map(|a| a.0.id) {
                    Some(asset) => editor.set_pattern(asset),
                    None => actions.push(Action::PatternPicture),
                }
                return;
            }
        };
        editor.set_selected(Value::FillStyle(style));
        return;
    }
    if let FillStyle::Pattern(tile) = &props.fill_style {
        pattern_settings(ui, editor, *tile, actions);
        return;
    }
    if let FillStyle::Freeform(fill) = &props.fill_style {
        freeform_settings(ui, editor, fill);
        return;
    }

    let Some(gradient) = current else {
        if let Some(c) = color_row(ui, "Color", props.fill, colour_overridden) {
            editor.set_selected(Value::Fill(c));
        }
        return;
    };
    let mut changed = gradient.clone();
    if let Some(c) = color_row(ui, "Start", start.0, false)
        && let Some(stop) = changed.stops.first_mut()
    {
        stop.color = Color(c);
    }
    // The stops between, added on the canvas with the Gradient tool.
    let last = changed.stops.len().saturating_sub(1);
    for (i, stop) in changed.stops.iter_mut().enumerate().take(last).skip(1) {
        ui.push_id(i, |ui| {
            if let Some(c) = color_row(ui, "Color", stop.color.0, false) {
                stop.color = Color(c);
            }
        });
    }
    if let Some(c) = color_row(ui, "End", end.0, false)
        && let Some(stop) = changed.stops.last_mut()
    {
        stop.color = Color(c);
    }
    if let GradientKind::Linear { from, to } = gradient.kind {
        let mut angle = (to.y - from.y).atan2(to.x - from.x).to_degrees() as f32;
        if field(ui, "Angle", &mut angle, -180.0..=180.0, false, "°") {
            changed.kind = Gradient::linear(f64::from(angle), start, end).kind;
        }
    }
    if changed != *gradient {
        editor.set_selected(Value::FillStyle(FillStyle::Gradient(changed)));
    }
}

/// The colours of a freeform gradient.
fn freeform_settings(ui: &mut egui::Ui, editor: &mut Editor, fill: &Freeform) {
    let mut changed = fill.clone();
    for (i, point) in changed.points.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            if let Some(c) = color_row(ui, "Color", point.color.0, false) {
                point.color = Color(c);
            }
        });
    }
    ui.horizontal(|ui| {
        let room = changed.points.len() < Freeform::POINTS;
        if ui
            .add_enabled(room, egui::Button::new(tr("Add point")))
            .clicked()
            && let Some(last) = changed.points.last().copied()
        {
            // Half way to the middle of the box.
            changed.points.push(ColorPoint {
                x: (last.x + 0.5) / 2.0,
                y: (last.y + 0.5) / 2.0,
                color: last.color,
            });
        }
        let more = changed.points.len() > 1;
        if ui
            .add_enabled(more, egui::Button::new(tr("Remove point")))
            .clicked()
        {
            changed.points.pop();
        }
    });
    ui.weak(tr("Move the colours with the Gradient tool (G)."));
    if changed != *fill {
        editor.set_selected(Value::FillStyle(FillStyle::Freeform(changed)));
    }
}

/// Which picture tiles the shape, how large and which way up.
fn pattern_settings(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    tile: PatternFill,
    actions: &mut Vec<Action>,
) {
    let mut changed = tile;
    let pictures: Vec<(u64, String)> = (editor.doc.assets.iter())
        .map(|a| (a.0.id, a.0.name.clone()))
        .collect();
    let options: Vec<(u64, &str)> = pictures.iter().map(|p| (p.0, p.1.as_str())).collect();
    ui.horizontal(|ui| {
        ui.label(tr("Picture"));
        choice(ui, "pattern-picture", &mut changed.asset, &options);
    });
    if ui.button(tr("Picture from a file…")).clicked() {
        actions.push(Action::PatternPicture);
    }
    let mut percent = tile.scale * 100.0;
    if field(ui, "Scale", &mut percent, 1.0..=10_000.0, false, "%") {
        changed.scale = percent / 100.0;
    }
    field(ui, "Angle", &mut changed.angle, -180.0..=180.0, false, "°");
    if changed != tile {
        editor.set_selected(Value::FillStyle(FillStyle::Pattern(changed)));
    }
}

/// What follows the line of a shape or path: a pen, a stretched shape or
/// scattered ones.
fn brush_settings(ui: &mut egui::Ui, brush: &mut Brush) {
    let nib = Brush::Calligraphic {
        angle: 45.0,
        roundness: 0.2,
    };
    // The settings of the one in use stay with it in the list.
    let keep = |wanted: Brush| match (*brush, wanted) {
        (Brush::Calligraphic { .. }, Brush::Calligraphic { .. }) => *brush,
        (
            Brush::Scatter {
                spacing, jitter, ..
            },
            Brush::Scatter { tip, .. },
        ) => Brush::Scatter {
            tip,
            spacing,
            jitter,
        },
        _ => wanted,
    };
    let art = |shape| Brush::Art { shape };
    let tips = |tip| Brush::Scatter {
        tip,
        spacing: 1.5,
        jitter: 0.3,
    };
    let kinds = [
        (keep(Brush::None), tr("No brush")),
        (keep(nib), tr("Calligraphic")),
        (keep(art(ArtShape::DryBrush)), tr("Dry brush")),
        (keep(art(ArtShape::Ribbon)), tr("Ribbon")),
        (keep(art(ArtShape::Arrow)), tr("Arrow banner")),
        (keep(tips(Tip::Dot)), tr("Dots")),
        (keep(tips(Tip::Square)), tr("Squares")),
        (keep(tips(Tip::Star)), tr("Stars")),
        (keep(tips(Tip::Heart)), tr("Hearts")),
        (keep(tips(Tip::Leaf)), tr("Leaves")),
    ];
    choice(ui, "brush", brush, &kinds);
    match brush {
        Brush::Calligraphic { angle, roundness } => {
            let mut percent = *roundness * 100.0;
            pair(ui, |a, b| {
                field(a, "Angle", angle, -180.0..=180.0, false, "°");
                if field(b, "Roundness", &mut percent, 5.0..=100.0, false, "%") {
                    *roundness = percent / 100.0;
                }
            });
        }
        Brush::Scatter {
            spacing, jitter, ..
        } => {
            let (mut apart, mut vary) = (*spacing * 100.0, *jitter * 100.0);
            pair(ui, |a, b| {
                if field(a, "Spacing", &mut apart, 20.0..=2000.0, false, "%") {
                    *spacing = apart / 100.0;
                }
                if field(b, "Scatter", &mut vary, 0.0..=100.0, false, "%") {
                    *jitter = vary / 100.0;
                }
            });
        }
        Brush::None | Brush::Art { .. } => {}
    }
}

/// Ends, corners, placement, dashes and arrowheads of a line.
fn line_section(ui: &mut egui::Ui, line: &mut LineStyle, scale: f32, open: bool, overridden: bool) {
    pair(ui, |a, b| {
        choice(
            a,
            "cap",
            &mut line.cap,
            &[
                (Cap::Butt, tr("Flat ends")),
                (Cap::Round, tr("Round ends")),
                (Cap::Square, tr("Square ends")),
            ],
        );
        choice(
            b,
            "join",
            &mut line.join,
            &[
                (Join::Miter, tr("Sharp corners")),
                (Join::Round, tr("Round corners")),
                (Join::Bevel, tr("Cut corners")),
            ],
        );
    });
    let (mut dash, mut gap) = (line.dash * scale, line.gap * scale);
    pair(ui, |a, b| {
        if field(a, "Dash", &mut dash, 0.0..=1000.0, overridden, "") {
            line.dash = dash / scale;
            if line.gap <= 0.0 {
                line.gap = line.dash;
            }
        }
        b.add_enabled_ui(line.dash > 0.0, |b| {
            if field(b, "Gap", &mut gap, 0.0..=1000.0, false, "") {
                line.gap = gap / scale;
            }
        });
    });
    let mut profiles = vec![
        (LineProfile::Uniform, tr("Even width")),
        (LineProfile::TaperStart, tr("Taper start")),
        (LineProfile::TaperEnd, tr("Taper end")),
        (LineProfile::TaperBoth, tr("Taper both ends")),
        (LineProfile::Pinch, tr("Thin middle")),
    ];
    // Made with the Width tool; listed only so that it has a name.
    if matches!(line.profile, LineProfile::Custom(_)) {
        profiles.push((line.profile, tr("Custom widths")));
    }
    choice(ui, "profile", &mut line.profile, &profiles);
    brush_settings(ui, &mut line.brush);
    if open {
        let arrows = [
            (None, tr("No arrow")),
            (Some(ArrowKind::Triangle), tr("Triangle")),
            (Some(ArrowKind::Chevron), tr("Chevron")),
            (Some(ArrowKind::Circle), tr("Circle")),
            (Some(ArrowKind::Square), tr("Square")),
            (Some(ArrowKind::Diamond), tr("Diamond")),
            (Some(ArrowKind::Bar), tr("Bar")),
        ];
        ui.label(RichText::new(tr("Start and end")).small().color(theme::DIM));
        pair(ui, |a, b| {
            choice(a, "start-arrow", &mut line.start_arrow, &arrows);
            choice(b, "end-arrow", &mut line.end_arrow, &arrows);
        });
    } else {
        choice(
            ui,
            "align",
            &mut line.align,
            &[
                (StrokeAlign::Center, tr("Line centred")),
                (StrokeAlign::Inside, tr("Line inside")),
                (StrokeAlign::Outside, tr("Line outside")),
            ],
        );
    }
}

/// A drop-down over a few named values.
fn choice<T: Copy + PartialEq>(ui: &mut egui::Ui, id: &str, value: &mut T, options: &[(T, &str)]) {
    let label = options.iter().find(|o| o.0 == *value).map_or("", |o| o.1);
    egui::ComboBox::from_id_salt(id)
        .selected_text(tr(label))
        .width((ui.available_width() - 8.0).min(112.0))
        .show_ui(ui, |ui| {
            for (option, name) in options {
                ui.selectable_value(value, *option, tr(name));
            }
        });
}

fn hex(c: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

pub fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let digits = text.trim().trim_start_matches('#');
    if !digits.is_ascii() {
        return None;
    }
    let full: String = match digits.len() {
        3 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 => digits.into(),
        _ => return None,
    };
    let byte = |i: usize| u8::from_str_radix(&full[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// Choosing a colour while there is none makes it opaque, so that it shows.
pub(super) fn shown_again(before: Rgba, mut picked: Rgba) -> Rgba {
    if before[3] == 0 && picked[3] == 0 && picked[..3] != before[..3] {
        picked[3] = 255;
    }
    picked
}

/// Small squares of colours under a title. Returns the one clicked.
fn swatches(ui: &mut egui::Ui, title: &str, colors: &[Rgba], hint: &str) -> Option<Rgba> {
    pick_swatches(ui, title, colors, hint).0
}

/// The same squares, telling which was clicked and which right-clicked.
fn pick_swatches(
    ui: &mut egui::Ui,
    title: &str,
    colors: &[Rgba],
    hint: &str,
) -> (Option<Rgba>, Option<Rgba>) {
    let (mut clicked, mut other) = (None, None);
    ui.label(RichText::new(tr(title)).small().color(theme::DIM));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        for &[r, g, b, a] in colors {
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
            let edge = if response.hovered() {
                theme::TEXT
            } else {
                theme::DIM
            };
            ui.painter().rect(
                rect,
                3.0,
                egui::Color32::from_rgb(r, g, b),
                egui::Stroke::new(1.0, edge),
                egui::StrokeKind::Inside,
            );
            let what = trf!("{a}\n{hint}", a = hex([r, g, b, a]), hint = tr(hint));
            let response = called(response, &what).on_hover_text(what);
            if response.clicked() {
                clicked = Some([r, g, b, a]);
            }
            if response.secondary_clicked() {
                other = Some([r, g, b, a]);
            }
        }
    });
    (clicked, other)
}

/// Swatch and hex code for one color.
fn color_row(ui: &mut egui::Ui, label: &str, color: Rgba, overridden: bool) -> Option<Rgba> {
    let mut out = None;
    ui.horizontal(|ui| {
        let mut picked = color;
        if ui
            .color_edit_button_srgba_unmultiplied(&mut picked)
            .changed()
        {
            out = Some(shown_again(color, picked));
        }
        let name = ui.label(tr(label));
        dot(ui, &name, overridden);
        ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
            // The colour boxes of two layers, or of a layer and the
            // background, must not share what is being typed in them.
            let showing = ui.data(|d| d.get_temp::<egui::Id>(egui::Id::unique(SHOWING)));
            let id = ui.scope_id().with((label, "hex", showing));
            let shown = if color[3] == 0 {
                tr("None").to_string()
            } else {
                hex(color)
            };
            let mut text = ui
                .data(|d| d.get_temp::<String>(id))
                .unwrap_or_else(|| shown.clone());
            let response = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .id(id)
                    .desired_width(76.0),
            );
            // A press elsewhere leaves the box now, while the selection is
            // still the one typed for: the canvas changes it later on.
            if response.has_focus()
                && ui.input(|i| i.pointer.any_pressed())
                && !response.contains_pointer()
            {
                response.surrender_focus();
            }
            if response.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, text.clone()));
            } else {
                // Only what was typed: this stays true for a second frame.
                if response.lost_focus()
                    && text != shown
                    && let Some([r, g, b]) = parse_hex(&text)
                    && (color[3] == 0 || [r, g, b] != [color[0], color[1], color[2]])
                {
                    let alpha = if color[3] == 0 { 255 } else { color[3] };
                    out = Some([r, g, b, alpha]);
                }
                ui.data_mut(|d| d.remove::<String>(id));
            }
            if color[3] > 0
                && called(ui.add(theme::cross()), tr("No color"))
                    .on_hover_text(tr("No color"))
                    .clicked()
            {
                out = Some([color[0], color[1], color[2], 0]);
            }
        });
    });
    out
}

/// Room kept for the panel's scroll bar while it is showing.
const SCROLL_BAR: f32 = 10.0;

/// The selection a size is being typed for, as it was before the first of it.
pub(crate) struct Sizing {
    ids: Vec<LayerId>,
    base: Box<Document>,
    from: DocRect,
}

/// Where the panel notes what it is showing, for `color_row`.
const SHOWING: &str = "inspector_showing";

pub fn inspector(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    // A floating scroll bar takes no room of its own and would cover the
    // right-hand labels and fields once the panel needs scrolling.
    ui.spacing_mut().scroll.floating_allocated_width = SCROLL_BAR;
    let showing = egui::Id::unique((&editor.selection, editor.active));
    ui.data_mut(|d| d.insert_temp(egui::Id::unique(SHOWING), showing));
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            if editor.tool == crate::editor::Tool::Comment {
                comments_list(ui, editor, canvas, actions);
            } else if editor.selection.is_empty() {
                format_inspector(ui, editor, canvas, &mut state.layouts);
                saved::section(ui, editor, state);
                library::kit(ui, editor, &mut state.library);
                recolour_section(ui, editor, state);
                library::section(ui, editor, &mut state.library);
            } else {
                state.recolour = None;
                layer_inspector(ui, editor, icons, state, actions);
            }
            crate::app::focus::follow(ui);
        });
}

/// Every comment of the design, while the Comment tool is in hand.
fn comments_list(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    actions: &mut Vec<Action>,
) {
    let open = editor.doc.comments.iter().filter(|c| !c.done).count();
    title(ui, tr("Comments"), &trf!("{number} open", number = open));
    ui.separator();
    if editor.doc.comments.is_empty() {
        let hint = tr("Click on a format to pin a comment.");
        ui.label(RichText::new(hint).color(theme::DIM));
        return;
    }
    let mut picked = None;
    for (i, comment) in editor.doc.comments.iter().enumerate() {
        let format = (editor.doc.format(comment.format)).map_or("", |f| f.name.as_str());
        let mut head = [(i + 1).to_string(), format.to_string()].join("  ");
        if comment.done {
            head = [head.as_str(), tr("Resolved")].join("  ·  ");
        }
        let row = crate::mirror::vertical(ui, |ui| {
            ui.label(RichText::new(&head).font(theme::semibold(12.0)));
            let strength = if comment.done {
                theme::DIM
            } else {
                theme::TEXT
            };
            let words = RichText::new(&comment.text).color(strength);
            ui.add(egui::Label::new(words).truncate());
        });
        let area = egui::Rect::from_min_size(
            row.response.rect.min,
            vec2(ui.available_width(), row.response.rect.height()),
        );
        let id = ui.scope_id().with(("comment", comment.id));
        let response = ui.interact(area, id, egui::Sense::click());
        response.widget_info(|| {
            let name = [head.as_str(), &comment.text].join(". ");
            egui::WidgetInfo::labeled(egui::Role::Button, true, name)
        });
        if response.hovered() {
            ui.painter().rect_stroke(
                area.expand(3.0),
                6.0,
                egui::Stroke::new(1.0, theme::DIM),
                egui::StrokeKind::Outside,
            );
        }
        if response.clicked() {
            picked = Some(comment.id);
        }
        ui.add_space(8.0);
    }
    if open > 0 && ui.button(tr("Let the AI handle them")).clicked() {
        // What is still being typed in a comment's card goes with it.
        canvas.settle_comment(editor);
        actions.push(Action::HandleComments);
    }
    if let Some(id) = picked {
        canvas.open_comment(editor, id);
    }
}

fn format_inspector(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    arrangements: &mut Layouts,
) {
    let id = editor.active;
    let Some(format) = editor.doc.format(id).cloned() else {
        return;
    };
    title(ui, &format.name, tr("Format"));
    scope_banner(ui, editor);
    ui.separator();
    heading(ui, "Size");
    let mut width = format.width as f32;
    let mut height = format.height as f32;
    let mut changed = false;
    pair(ui, |a, b| {
        changed |= field(a, "W##width", &mut width, 16.0..=8192.0, false, "");
        changed |= field(b, "H##height", &mut height, 16.0..=8192.0, false, "");
    });
    if changed {
        editor.run(Command::ResizeFormat {
            id,
            width: width as u32,
            height: height as u32,
        });
    }
    egui::ComboBox::from_id_salt("preset")
        .selected_text(tr("Presets"))
        .width(ui.available_width() - 8.0)
        .show_ui(ui, |ui| {
            for (name, w, h) in PRESETS {
                if ui
                    .button(trf!("{name}   {w} × {h}", name = tr(name), w, h))
                    .clicked()
                {
                    editor.run_step([Command::ResizeFormat {
                        id,
                        width: *w,
                        height: *h,
                    }]);
                    canvas.fit_requested = true;
                }
            }
        });
    layouts::section(ui, editor, arrangements);
    ui.separator();
    heading(ui, "Background");
    let color = editor.doc.background_of(id);
    if let Some(color) = color_row(ui, "Color", color, format.background.is_some()) {
        editor.run(Command::SetBackground { color });
    }
    let used = editor.design_colors();
    if let Some(color) = swatches(ui, "In this design", &used, "Use as background") {
        editor.run(Command::SetBackground { color });
    }
    if let Some(color) = saved::picker(ui, editor, tr("Use as background")) {
        editor.run(Command::SetBackground { color });
    }
    ui.add_space(12.0);
    let note = match editor.scope {
        Scope::All => tr("Background changes apply to every format."),
        Scope::Format => tr("Background changes apply to this format only."),
    };
    ui.label(RichText::new(note).small().color(theme::DIM));
}

/// Every colour of the design; changing one changes it wherever it is used.
/// Spacing and padding of the selected group, or the button that gives it them.
fn auto_layout_section(ui: &mut egui::Ui, editor: &mut Editor, actions: &mut Vec<Action>) {
    let found = editor.selected_stack().and_then(|group| {
        let layout = editor.doc.auto_layout_in(group, editor.active)?;
        Some((group, layout))
    });
    let Some((group, (mut stack, framed))) = found else {
        if editor.can_auto_layout() && ui.button(tr("Add auto layout")).clicked() {
            actions.push(Action::AutoLayout);
        }
        return;
    };
    let was = stack;
    ui.separator();
    heading(ui, "Auto layout");
    ui.horizontal(|ui| {
        ui.selectable_value(&mut stack.direction, Direction::Row, tr("Row"));
        ui.selectable_value(&mut stack.direction, Direction::Column, tr("Column"));
    });
    ui.horizontal(|ui| {
        for (name, align) in [
            (noop("Start"), StackAlign::Start),
            (noop("Center"), StackAlign::Center),
            (noop("End"), StackAlign::End),
        ] {
            ui.selectable_value(&mut stack.align, align, tr(name));
        }
    });
    let length = |ui: &mut egui::Ui, value: &mut f32, name: &str| {
        let field = crate::sums::drag(value)
            .range(0.0..=2000.0)
            .max_decimals(0)
            .prefix(format!("{}  ", tr(name)));
        ui.add(field);
    };
    length(ui, &mut stack.gap, noop("Gap"));
    if framed {
        ui.horizontal(|ui| {
            length(ui, &mut stack.pad_x, noop("Sides"));
            length(ui, &mut stack.pad_y, noop("Top, bottom"));
        });
    }
    crate::mirror::checkbox(ui, &mut stack.hug, tr("Texts as wide as their words"));
    if stack != was
        && let Err(error) = editor.set_stack(group, Some(stack))
    {
        editor.say(error);
    }
    if ui.button(tr("Remove auto layout")).clicked() {
        actions.push(Action::RemoveAutoLayout);
    }
}

fn recolour_section(ui: &mut egui::Ui, editor: &mut Editor, state: &mut PanelState) {
    if !egui::Popup::is_any_open(ui.ctx()) {
        state.recolour = None;
    }
    let shown = match &state.recolour {
        Some(r) => r.shown.clone(),
        None => editor.design_colors(),
    };
    ui.separator();
    heading(ui, "Recolour");
    let note = tr("Change a colour here to change it everywhere it is used.");
    ui.label(RichText::new(note).small().color(theme::DIM));
    let mut picked = None;
    // Rows are cut by hand: each button has its own id, which egui's own
    // wrapping does not see past.
    let step = ui.spacing().interact_size.x + ui.spacing().item_spacing.x;
    let per_row = ((ui.available_width() + ui.spacing().item_spacing.x) / step) as usize;
    let per_row = per_row.max(1);
    for (row, colors) in shown.chunks(per_row).enumerate() {
        ui.horizontal(|ui| {
            for (column, &[r, g, b, _]) in colors.iter().enumerate() {
                let index = row * per_row + column;
                let mut rgb = [r, g, b];
                ui.push_id(("recolour", index), |ui| {
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        picked = Some((index, [rgb[0], rgb[1], rgb[2], 255]));
                    }
                });
            }
        });
    }
    if !ui.input(|i| i.pointer.any_down())
        && let Some(r) = &mut state.recolour
    {
        r.drag = None;
    }
    if let Some((index, to)) = picked {
        // Every step of a drag starts over from where the drag began, so
        // passing over another colour does not merge the two.
        let drag = state
            .recolour
            .take()
            .filter(|r| r.index == index)
            .and_then(|r| r.drag);
        let (from, base) = drag.unwrap_or_else(|| (shown[index], Box::new(editor.doc.clone())));
        editor.replace((*base).clone());
        editor.run(Command::ReplaceColor { from, to });
        let mut shown = shown;
        shown[index] = to;
        state.recolour = Some(Recolour {
            shown,
            index,
            drag: Some((from, base)),
        });
    }
}

fn prop_name(prop: Prop) -> &'static str {
    match prop {
        Prop::Visible => noop("Visibility"),
        Prop::TextStyle => noop("Text style"),
        Prop::Text => noop("Text"),
        Prop::Runs => noop("Word styles"),
        Prop::Asset => noop("Image"),
        Prop::Fill => noop("Fill"),
        Prop::Stroke | Prop::StrokeWidth => noop("Stroke"),
        Prop::CornerRadius => noop("Radius"),
        Prop::Opacity => noop("Opacity"),
        Prop::BlendMode => noop("Blend mode"),
        Prop::FontFamily => noop("Font"),
        Prop::FontSize => noop("Font size"),
        Prop::Bold => noop("Bold"),
        Prop::Weight => noop("Weight"),
        Prop::Qr => noop("QR code"),
        Prop::Stretch => noop("Width"),
        Prop::Italic => noop("Italic"),
        Prop::Underline => noop("Underline"),
        Prop::Strikethrough => noop("Strikethrough"),
        Prop::Align => noop("Alignment"),
        Prop::Valign => noop("Vertical alignment"),
        Prop::Outline => noop("Shape"),
        Prop::Appearance => noop("Extra fills and lines"),
        Prop::Edits => noop("Adjustments"),
        Prop::Framing => noop("Crop"),
        Prop::Focus => noop("Picture position"),
        Prop::Mask => noop("Mask"),
        Prop::OnPath => noop("Text path"),
        Prop::AreaText => noop("Text shape"),
        Prop::List => noop("List"),
        Prop::Wrap => noop("Text wrap"),
        Prop::ThreeD => noop("3D"),
        Prop::Features => noop("Type features"),
        Prop::Warp => noop("Warp"),
        Prop::Line => noop("Line style"),
        Prop::FillStyle => noop("Gradient"),
        Prop::LineHeight => noop("Line height"),
        Prop::Effects => noop("Effects"),
        Prop::Tracking => noop("Letter spacing"),
    }
}

/// What the panel is about, in large letters, and what kind of thing it is.
fn title(ui: &mut egui::Ui, name: &str, kind: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(name).font(theme::semibold(20.0)));
        if !kind.is_empty() {
            ui.label(RichText::new(kind).color(theme::DIM));
        }
    });
}

fn kind_name(kind: LayerKind) -> &'static str {
    match kind {
        LayerKind::Rect | LayerKind::Ellipse => noop("Shape"),
        LayerKind::Text => noop("Text"),
        LayerKind::Path => noop("Path"),
        LayerKind::Image => noop("Picture"),
        LayerKind::Adjustment => noop("Adjustment"),
    }
}

/// Says which formats an edit made now reaches.
fn scope_banner(ui: &mut egui::Ui, editor: &Editor) {
    let count = editor.doc.formats.len();
    if count < 2 {
        return;
    }
    let (link, color, text) = match editor.scope {
        Scope::All => (
            Link::Shared,
            theme::SHARED,
            trf!("Editing all {count} formats", count),
        ),
        Scope::Format => (
            Link::Own,
            theme::LOCAL,
            trf!(
                "Editing only {name}",
                name = editor.format_name(editor.active)
            ),
        ),
    };
    egui::Frame::new()
        .fill(theme::FIELD)
        .corner_radius(12.0)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (at, _) = ui.allocate_exact_size(vec2(10.0, 16.0), egui::Sense::hover());
                mark(ui.painter(), at.center(), link);
                ui.label(RichText::new(text).color(color));
            });
        });
}

/// The formats this layer was changed for, each with a way back.
fn own_changes(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    layer: &tandem_core::Layer,
    actions: &mut Vec<Action>,
) {
    let custom: Vec<_> = (editor.doc.formats.iter())
        .filter(|f| layer.is_custom(f.id))
        .filter_map(|f| {
            let placement = layer.placements.get(&f.id)?;
            let mut what: Vec<&str> = Vec::new();
            if placement.custom {
                what.push(tr("Position or size"));
            }
            for p in Prop::ALL {
                if placement.overrides.has(*p) && !what.contains(&tr(prop_name(*p))) {
                    what.push(tr(prop_name(*p)));
                }
            }
            Some((f.id, f.name.clone(), tandem_i18n::join(&what)))
        })
        .collect();
    if custom.is_empty() {
        return;
    }
    ui.add_space(4.0);
    heading(ui, "Own changes");
    let mut back = None;
    for (format, name, what) in &custom {
        ui.horizontal(|ui| {
            let (at, _) = ui.allocate_exact_size(vec2(8.0, 16.0), egui::Sense::hover());
            mark(ui.painter(), at.center(), Link::Own);
            ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
                let button = egui::Button::new(RichText::new(tr("Link")).small())
                    .fill(egui::Color32::TRANSPARENT)
                    .stroke(egui::Stroke::new(1.0, theme::OUTLINE))
                    .corner_radius(99.0);
                let tip = trf!(
                    "Reset own changes: {name} follows the other formats again",
                    name
                );
                if ui.add(button).on_hover_text(tip).clicked() {
                    back = Some(*format);
                }
                ui.with_layout(crate::mirror::near(crate::mirror::rtl()), |ui| {
                    let text = trf!("{name}: {what}", name, what);
                    ui.add(egui::Label::new(RichText::new(text)).wrap());
                });
            });
        });
    }
    if custom.iter().any(|c| c.0 == editor.active) {
        let name = editor.format_name(editor.active);
        let apply = RichText::new(trf!("Apply {name} to all", name)).color(theme::LOCAL);
        if ui.link(apply).clicked() {
            actions.push(Action::ApplyToAll);
        }
    }
    if let Some(format) = back {
        editor.commit();
        let target = tandem_core::Target {
            format,
            scope: editor.scope,
        };
        let command = Command::ResetToShared { id: layer.id };
        if let Err(error) = editor.apply_batch(&[(target, command)]) {
            editor.say(error);
        }
    }
}

/// The blend modes, with lines where Photoshop's menu has them.
fn blend_choices<T: PartialEq>(ui: &mut egui::Ui, value: &mut T, of: impl Fn(Blend) -> T) {
    for &mode in Blend::ALL {
        if matches!(
            mode,
            Blend::Darken | Blend::Lighten | Blend::Overlay | Blend::Difference | Blend::Hue
        ) {
            ui.separator();
        }
        ui.selectable_value(value, of(mode), tr(blend_name(mode)));
    }
}

/// The opacity and blending of a group as one object, in place of those of its
/// layers.
fn group_appearance(ui: &mut egui::Ui, editor: &mut Editor, id: GroupId) {
    let format = editor.active;
    let Some(group) = editor.doc.group(id) else {
        return;
    };
    let (name, look) = (group.name.clone(), group.look_in(format));
    let own = group.own_look.get(&format).copied();
    ui.label(RichText::new(trf!("{name}, as one object", name)).color(theme::DIM));
    let mut opacity = look.opacity * 100.0;
    let changed = field(
        ui,
        "Opacity",
        &mut opacity,
        0.0..=100.0,
        own.is_some_and(|o| o.opacity.is_some()),
        "%",
    );
    if changed {
        editor.change_opacity(opacity / 100.0);
    }
    let mut blend = look.blend;
    ui.horizontal(|ui| {
        let label = ui.label(tr("Blend##mode"));
        dot(ui, &label, own.is_some_and(|o| o.blend.is_some()));
        let shown = match blend {
            GroupBlend::PassThrough => noop("Pass through"),
            GroupBlend::Mode(mode) => blend_name(mode),
        };
        egui::ComboBox::from_id_salt("group-blend")
            .selected_text(tr(shown))
            .height(520.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut blend, GroupBlend::PassThrough, tr("Pass through"));
                blend_choices(ui, &mut blend, GroupBlend::Mode);
            });
    });
    if blend != look.blend {
        editor.run(Command::SetGroupLook {
            id,
            opacity: None,
            blend: Some(blend),
        });
    }
    if own.is_some() {
        let name = editor.format_name(format);
        let tip = trf!(
            "Reset own changes: {name} follows the other formats again",
            name
        );
        if ui.button(tr("Link")).on_hover_text(tip).clicked() {
            editor.run_step([Command::ResetGroupLook { id }]);
        }
    }
}

/// The opacity, corners and blending of the selected layers.
fn layer_appearance(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    layer: &tandem_core::Layer,
    props: &Props,
    placement: &tandem_core::Placement,
) {
    let over = |p: Prop| placement.overrides.has(p);
    let scale = placement.scale.max(0.001);
    let mut opacity = props.opacity * 100.0;
    let mut radius = props.corner_radius * scale;
    let round = matches!(layer.kind, LayerKind::Rect | LayerKind::Image);
    let (mut set_opacity, mut set_radius) = (false, false);
    pair(ui, |a, b| {
        set_opacity = field(
            a,
            "Opacity",
            &mut opacity,
            0.0..=100.0,
            over(Prop::Opacity),
            "%",
        );
        if round {
            set_radius = field(
                b,
                "Radius",
                &mut radius,
                0.0..=4000.0,
                over(Prop::CornerRadius),
                "",
            );
        }
    });
    if set_opacity {
        editor.set_selected(Value::Opacity(opacity / 100.0));
    }
    if set_radius {
        editor.set_selected(Value::CornerRadius(radius / scale));
    }
    let mut blend = props.blend;
    ui.horizontal(|ui| {
        let label = ui.label(tr("Blend##mode"));
        dot(ui, &label, over(Prop::BlendMode));
        egui::ComboBox::from_id_salt("blend")
            .selected_text(tr(blend_name(blend)))
            // Room for most of the list: there are 27 of them.
            .height(520.0)
            .show_ui(ui, |ui| {
                blend_choices(ui, &mut blend, |mode| mode);
            });
    });
    if blend != props.blend {
        editor.set_selected(Value::BlendMode(blend));
    }
}

fn layer_inspector(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    let format = editor.active;
    let id = editor.selection[0];
    let count = editor.selection.len();
    let Some(layer) = editor.doc.layer(id).cloned() else {
        return;
    };
    let Some(placement) = layer.placements.get(&format).cloned() else {
        return;
    };
    let props = editor.shown_style(layer.props(format));
    let over = |p: Prop| placement.overrides.has(p);
    let scale = placement.scale.max(0.001);

    if count > 1 {
        title(ui, &trf!("{count} layers", count), "");
    } else {
        title(ui, &layer.name, tr(kind_name(layer.kind)));
    }
    scope_banner(ui, editor);
    saved::symbol_row(ui, editor, id);
    if count == 1 {
        own_changes(ui, editor, &layer, actions);
    }
    // Under an id of its own: the first thing typed for one format adds the
    // rows above, which must not take the keyboard from the field.
    let apart = egui::UiBuilder::new().scope_id(egui::Id::unique("layer-properties"));
    ui.scope_builder(apart, |ui| {
        // A picture is adjusted more than it is laid out, so that comes first.
        // With other things selected beside it, lining them up does.
        let picture = layer.kind == LayerKind::Image;
        let is_picture = |id: &LayerId| {
            let layer = editor.doc.layer(*id);
            layer.is_some_and(|l| l.kind == LayerKind::Image)
        };
        let only_pictures = picture && editor.selection.iter().all(is_picture);
        // What is picked out inside a picture is what is being worked on.
        if picture {
            image::selection_first(ui, editor, &props, over);
        }
        if only_pictures {
            image::adjust_section(ui, editor, &props, over, actions);
        }

        ui.separator();
        heading(ui, "Align");
        ui.horizontal(|ui| {
            let buttons = [
                (AlignTo::Left, Icon::AlignLeft, tr("Align left")),
                (
                    AlignTo::HCenter,
                    Icon::AlignHcenter,
                    tr("Centre horizontally"),
                ),
                (AlignTo::Right, Icon::AlignRight, tr("Align right")),
                (AlignTo::Top, Icon::AlignTop, tr("Align top")),
                (
                    AlignTo::VCenter,
                    Icon::AlignVcenter,
                    tr("Centre vertically"),
                ),
                (AlignTo::Bottom, Icon::AlignBottom, tr("Align bottom")),
            ];
            for (how, icon, tip) in crate::mirror::as_placed(crate::mirror::rtl(), buttons) {
                if icons.button(ui, icon, 30.0, false, tip).clicked() {
                    actions.push(Action::Align(how));
                }
            }
        });

        if count > 2 {
            ui.horizontal(|ui| {
                for (axis, icon, tip) in [
                    (
                        Axis::Horizontal,
                        Icon::DistributeH,
                        tr("Distribute horizontally"),
                    ),
                    (
                        Axis::Vertical,
                        Icon::DistributeV,
                        tr("Distribute vertically"),
                    ),
                ] {
                    if icons.button(ui, icon, 30.0, false, tip).clicked() {
                        actions.push(Action::Distribute(axis));
                    }
                }
            });
        }
        if editor.can_combine() {
            heading(ui, "Pathfinder");
            ui.horizontal(|ui| {
                for (op, icon, tip) in [
                    (BooleanOp::Unite, Icon::PathUnite, tr("Unite")),
                    (
                        BooleanOp::Subtract,
                        Icon::PathSubtract,
                        tr("Subtract front"),
                    ),
                    (BooleanOp::Intersect, Icon::PathIntersect, tr("Intersect")),
                    (BooleanOp::Exclude, Icon::PathExclude, tr("Exclude overlap")),
                ] {
                    if icons.button(ui, icon, 30.0, false, tip).clicked() {
                        actions.push(Action::Combine(op));
                    }
                }
            });
        }

        if editor.selected_qr().is_some() && ui.button(tr("Edit QR code…")).clicked() {
            actions.push(Action::EditQr);
        }
        auto_layout_section(ui, editor, actions);

        if editor.text_and_path().is_some() {
            if ui.button(tr("Put text on path")).clicked() {
                actions.push(Action::TextOnPath);
            }
            if ui.button(tr("Flow text inside shape")).clicked() {
                actions.push(Action::TextInShape);
            }
        }
        if editor.blend_ends().is_some() {
            ui.horizontal(|ui| {
                ui.add(
                    crate::sums::drag(&mut editor.blend_steps)
                        .range(1..=tandem_core::cut::MAX_BLEND_STEPS)
                        .speed(0.2)
                        .prefix(tr("Steps  ")),
                );
                if ui.button(tr("Blend")).clicked() {
                    actions.push(Action::Blend);
                }
            });
        }

        if picture && !only_pictures {
            image::adjust_section(ui, editor, &props, over, actions);
        }

        ui.separator();
        ui.horizontal(|ui| {
            heading(ui, "Layout");
            ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
                let name = editor.format_name(format);
                ui.label(RichText::new(name).small().color(accent(editor.scope)));
            });
        });
        if count > 1 {
            several_layout(ui, editor, &mut state.sizing);
        } else if let Some(shown) = editor.rect(id, format) {
            let placed = placement.rect;
            let (mut x, mut y, mut w, mut h) = (shown.x, shown.y, shown.w, shown.h);
            let mut moved = false;
            pair(ui, |a, b| {
                moved |= field(a, "X", &mut x, -20000.0..=20000.0, placement.custom, "");
                moved |= field(b, "Y", &mut y, -20000.0..=20000.0, placement.custom, "");
            });
            pair(ui, |a, b| {
                moved |= field(a, "W##width", &mut w, 1.0..=20000.0, false, "");
                // Words and shapes bend as a live effect, which can be changed or taken off.
                let bends = match layer.kind {
                    // Lines set lower in their box leave its height to be chosen.
                    LayerKind::Text => {
                        !props.is_on_path() && !props.is_in_area() && props.seat() == 0.0
                    }
                    LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path => true,
                    LayerKind::Image | LayerKind::Adjustment => false,
                };
                if bends {
                    b.add_enabled_ui(false, |b| {
                        field(b, "H##height", &mut h, 1.0..=20000.0, false, "")
                    });
                } else {
                    moved |= field(b, "H##height", &mut h, 1.0..=20000.0, false, "");
                }
            });
            let mut degrees = placement.rotation;
            let mut rotated = false;
            pair(ui, |a, _| {
                rotated = field(a, "R", &mut degrees, -180.0..=180.0, placement.custom, "°");
            });
            if rotated {
                editor.run(Command::SetRotation { id, degrees });
            }
            if moved {
                let lines = !props.is_on_path() && !props.is_in_area();
                // A height that was not touched stays as it was stored.
                let grows = props.seat() == 0.0 || h == shown.h;
                let height = if layer.kind == LayerKind::Text && lines && grows {
                    placed.h
                } else {
                    h
                };
                editor.run(Command::SetRect {
                    id,
                    rect: DocRect::new(placed.x + x - shown.x, placed.y + y - shown.y, w, height),
                });
            }
            let unit = editor.doc.format(format).map_or(1.0, |f| f.unit());
            let mut percent = scale / unit * 100.0;
            let before = percent;
            if field(ui, "Scale", &mut percent, 5.0..=2000.0, false, "%") && before > 0.0 {
                scale_layer(editor, id, percent / before);
            }
        }

        if props.is_in_area() {
            ui.separator();
            heading(ui, tr("In shape"));
            let mut inset = props.area.inset;
            let mut top = props.area.top;
            let mut changed = field(ui, tr("Padding"), &mut inset, 0.0..=1000.0, false, "");
            changed |= crate::mirror::checkbox(ui, &mut top, tr("Start at the top")).changed();
            if changed {
                editor.run(Command::TextShapeOptions { id, inset, top });
            }
            if editor.text_overflows(id, format) {
                let note = noop("Some words do not fit. Enlarge the shape or shrink the text.");
                ui.colored_label(theme::LOCAL, tr(note));
            }
            if ui.button(tr("Release from shape")).clicked() {
                actions.push(Action::ReleaseTextShape);
            }
        }

        ui.separator();
        heading(ui, "Appearance");
        if let Some(group) = editor.selected_group() {
            group_appearance(ui, editor, group);
        } else {
            layer_appearance(ui, editor, &layer, &props, &placement);
        }
        if layer.kind == LayerKind::Adjustment {
            image::adjustment_layer_section(ui, editor, id, &props, over, actions);
            return;
        }
        if !layer.shared.qr.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(&props.qr).weak()).truncate());
            if ui.button(tr("Edit QR code…")).clicked() {
                actions.push(Action::EditQr);
            }
        }
        if layer.kind != LayerKind::Image {
            let (colour, style) = (over(Prop::Fill), over(Prop::FillStyle));
            fill_section(ui, editor, &props, colour, style, actions);
        }
        let stroke_shown = if props.stroke_width > 0.0 {
            props.stroke
        } else {
            [props.stroke[0], props.stroke[1], props.stroke[2], 0]
        };
        let picked = color_row(ui, "Stroke", stroke_shown, over(Prop::Stroke));
        if let Some(c) = picked {
            editor.set_selected(Value::Stroke(c));
            if c[3] > 0 && props.stroke_width <= 0.0 {
                editor.set_selected(Value::StrokeWidth(4.0));
            }
            if c[3] == 0 {
                editor.set_selected(Value::StrokeWidth(0.0));
            }
        }
        let used = editor.design_colors();
        let hint = tr("Click for the fill, Shift+click for the line");
        let clicked = swatches(ui, "In this design", &used, hint);
        if let Some(c) = saved::picker(ui, editor, hint).or(clicked) {
            if ui.input(|i| i.modifiers.shift) || layer.kind == LayerKind::Image {
                editor.set_line_color(c);
            } else {
                editor.set_selected(Value::FillStyle(FillStyle::Solid));
                editor.set_selected(Value::Fill(c));
            }
        }
        if props.stroke_width > 0.0 {
            let mut width = props.stroke_width * scale;
            if field(
                ui,
                "Width",
                &mut width,
                0.0..=500.0,
                over(Prop::StrokeWidth),
                "",
            ) {
                editor.set_selected(Value::StrokeWidth(width / scale));
            }
            if layer.kind != LayerKind::Text {
                let open = props
                    .outline
                    .as_ref()
                    .is_some_and(|p| p.subpaths.iter().any(|s| !s.closed));
                let mut line = props.line;
                let used = line != LineStyle::default();
                fold(ui, "Stroke options", used, |ui| {
                    line_section(ui, &mut line, scale, open, over(Prop::Line));
                });
                if line != props.line {
                    editor.set_selected(Value::Line(line));
                }
            }
        }

        if !matches!(layer.kind, LayerKind::Text | LayerKind::Image) {
            ui.separator();
            fold(ui, "Path", false, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        crate::sums::drag(&mut editor.offset)
                            .range(1.0..=500.0)
                            .prefix(tr("Offset  ")),
                    );
                    let outward = PathOp::Offset {
                        distance: editor.offset,
                    };
                    if ui.button(tr("Offset")).clicked() {
                        actions.push(Action::Reshape(outward));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for (label, op) in [
                        (tr("Outline stroke"), PathOp::OutlineStroke),
                        (tr("Simplify"), PathOp::Simplify { tolerance: 2.0 }),
                        (tr("Smooth"), PathOp::Smooth),
                    ] {
                        if ui.button(label).clicked() {
                            actions.push(Action::Reshape(op));
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.add(
                        crate::sums::drag(&mut editor.round)
                            .range(1.0..=500.0)
                            .prefix(tr("Radius  ")),
                    );
                    if ui.button(tr("Round corners")).clicked() {
                        let radius = editor.round;
                        actions.push(Action::Reshape(PathOp::RoundCorners { radius }));
                    }
                });
            });
        }

        appearance::section(ui, editor, &props, scale, over(Prop::Appearance));

        effects_section(ui, editor, &props, over(Prop::Effects));

        if tandem_core::threed::shows(ThreeD::START, layer.kind) {
            three_d_section(ui, editor, &props, over(Prop::ThreeD));
        }

        if layer.kind != LayerKind::Text {
            wrap_section(ui, editor, props.wrap, over(Prop::Wrap));
        }

        // Words and shapes bend as a live effect, which can be changed or taken off.
        let bends = match layer.kind {
            LayerKind::Text => !props.is_on_path() && !props.is_in_area(),
            LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path => true,
            LayerKind::Image | LayerKind::Adjustment => false,
        };
        if bends {
            ui.separator();
            fold(ui, "Warp", props.is_warped(), |ui| {
                let mut warp = props.warp;
                let mut percent = warp.bend * 100.0;
                let mut changed = false;
                ui.horizontal(|ui| {
                    choice(ui, "warp", &mut warp.shape, &WARPS);
                });
                // Picking a shape while straight bends it, so that it shows.
                if warp.shape != props.warp.shape && warp.bend == 0.0 {
                    warp.bend = editor.warp.1;
                    changed = true;
                } else if warp.shape != props.warp.shape {
                    changed = true;
                }
                if field(
                    ui,
                    "Bend",
                    &mut percent,
                    -100.0..=100.0,
                    over(Prop::Warp),
                    "%",
                ) {
                    warp.bend = percent / 100.0;
                    changed = true;
                }
                if props.is_warped() && ui.button(tr("Remove warp")).clicked() {
                    warp.bend = 0.0;
                    changed = true;
                }
                if changed {
                    editor.set_selected(Value::Warp(warp));
                }
            });
        }

        if props.is_on_path() {
            ui.separator();
            heading(ui, "On path");
            let mut on_path = props.on_path.clone();
            let mut offset = on_path.offset * 100.0;
            if field(
                ui,
                "Position",
                &mut offset,
                -100.0..=100.0,
                over(Prop::OnPath),
                "%",
            ) {
                on_path.offset = offset / 100.0;
            }
            crate::mirror::checkbox(ui, &mut on_path.flip, tr("Flip to the other side"));
            if on_path != props.on_path {
                editor.set_selected(Value::OnPath(on_path));
            }
            if ui.button(tr("Release from path")).clicked() {
                actions.push(Action::ReleaseTextPath);
            }
        }

        if layer.kind == LayerKind::Text {
            saved::style_row(ui, editor, id, &props);
            text_section(
                ui,
                editor,
                icons,
                state,
                &props,
                scale,
                &placement.overrides,
            );
        }
        if layer.kind == LayerKind::Image {
            ui.separator();
            heading(ui, "Image");
            if let Some(asset) = props.asset.and_then(|a| editor.doc.asset(a)) {
                ui.label(format!(
                    "{}  {}×{}",
                    asset.name,
                    asset.width(),
                    asset.height()
                ));
            }
            let button = ui.button(tr("Replace image…"));
            dot(ui, &button, over(Prop::Asset));
            if button.clicked() {
                actions.push(Action::ReplaceImage);
            }
            fold(ui, "Image trace", false, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        crate::sums::drag(&mut editor.trace_colors)
                            .range(2..=tandem_core::trace::MAX_COLORS)
                            .speed(0.1)
                            .prefix(tr("Colours  ")),
                    );
                    if ui.button(tr("Image trace")).clicked() {
                        let count = editor.trace_colors;
                        actions.push(Action::Trace(Trace::Colors { count }));
                    }
                });
                if ui.button(tr("Trace black and white")).clicked() {
                    let trace = Trace::BlackAndWhite { threshold: 128 };
                    actions.push(Action::Trace(trace));
                }
            });
            image::image_section(ui, editor, &props, over, actions);
        }
        repeat_section(ui, editor, actions);
    });
}

/// Copies of the selection in a grid or around a circle.
fn repeat_section(ui: &mut egui::Ui, editor: &mut Editor, actions: &mut Vec<Action>) {
    ui.separator();
    fold(ui, "Repeat", false, |ui| {
        let number = |value, prefix| {
            crate::sums::drag(value)
                .range(1..=20)
                .speed(0.1)
                .prefix(prefix)
        };
        let (columns, rows, gap) = &mut editor.repeat_grid;
        ui.horizontal(|ui| {
            ui.add(number(columns, tr("Columns  ")));
            ui.add(number(rows, tr("Rows  ")));
        });
        ui.horizontal(|ui| {
            ui.add(
                crate::sums::drag(gap)
                    .range(-200.0..=1000.0)
                    .prefix(tr("Gap  ")),
            );
            if ui.button(tr("Grid")).clicked() {
                actions.push(Action::Repeat(Pattern::Grid {
                    columns: *columns,
                    rows: *rows,
                    gap: *gap,
                }));
            }
        });
        let (count, radius) = &mut editor.repeat_radial;
        ui.horizontal(|ui| {
            ui.add(
                crate::sums::drag(count)
                    .range(2..=72)
                    .speed(0.1)
                    .prefix(tr("Copies  ")),
            );
            ui.add(
                crate::sums::drag(radius)
                    .range(1.0..=4000.0)
                    .prefix(tr("Radius  ")),
            );
        });
        if ui.button(tr("Radial")).clicked() {
            actions.push(Action::Repeat(Pattern::Radial {
                count: *count,
                radius: *radius,
            }));
        }
    });
}

fn text_section(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    state: &mut PanelState,
    props: &tandem_core::Props,
    scale: f32,
    overrides: &tandem_core::props::Overrides,
) {
    let over = |p: Prop| overrides.has(p);
    ui.separator();
    heading(ui, "Text");
    let mut text = props.text.clone();
    let response = ui.add(
        egui::TextEdit::multiline(&mut text)
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    );
    dot(ui, &response, over(Prop::Text));
    if response.changed() {
        editor.set_selected(Value::Text(text));
    }

    let width = ui.available_width() - 8.0;
    let (combo, family) =
        state
            .fonts
            .picker(ui, "font", width, &props.font_family, &mut editor.text);
    dot(ui, &combo, over(Prop::FontFamily));
    if let Some(family) = family {
        editor.set_selected(Value::FontFamily(family));
    }

    let mut size = props.font_size * scale;
    let mut leading = props.line_height;
    let (mut set_size, mut set_leading) = (false, false);
    pair(ui, |a, b| {
        let mixed = mixed_sizes(editor);
        let own = over(Prop::FontSize);
        set_size =
            field_showing(a, noop("Size"), &mut size, 1.0..=2000.0, own, "", mixed).changed();
        let response = crate::sums::tens(b, &mut leading, 0.01, 0.5..=4.0, |ui, leading| {
            ui.add_sized(
                vec2(ui.available_width().min(120.0), 26.0),
                crate::sums::drag(leading)
                    .range(0.5..=4.0)
                    .speed(0.01)
                    .max_decimals(2)
                    .prefix(tr("Line  ")),
            )
        });
        dot(b, &response, over(Prop::LineHeight));
        set_leading = response.changed();
    });
    if set_size {
        editor.set_selected(Value::FontSize(size / scale));
    }
    if set_leading {
        editor.set_selected(Value::LineHeight(leading));
    }
    let mut list = props.list;
    ui.horizontal(|ui| {
        choice(ui, "list", &mut list, &super::menu::LISTS_MENU);
        if over(Prop::List) {
            let response = ui.label("");
            dot(ui, &response, true);
        }
    });
    if list != props.list {
        editor.set_selected(Value::List(list));
    }
    let mut features = props.features;
    let mut ligatures = !features.no_ligatures;
    let dotted = over(Prop::Features);
    let small = crate::mirror::checkbox(ui, &mut features.small_caps, tr("Small caps"));
    dot(ui, &small, dotted);
    crate::mirror::checkbox(ui, &mut features.alternates, tr("Stylistic alternates"));
    crate::mirror::checkbox(ui, &mut ligatures, tr("Ligatures"));
    features.no_ligatures = !ligatures;
    if features != props.features {
        editor.set_selected(Value::Features(features));
    }
    let mut tracking = props.tracking;
    let mut set_tracking = false;
    pair(ui, |a, _| {
        let range = -200.0..=1000.0;
        let overridden = over(Prop::Tracking);
        set_tracking = field(a, "Spacing", &mut tracking, range, overridden, "");
    });
    if set_tracking {
        editor.set_selected(Value::Tracking(tracking));
    }
    // A variable font takes any weight it has; others go to their nearest face.
    let axis = editor.text.weight_axis(&props.font_family);
    let (lightest, heaviest) = axis.unwrap_or((100, 900));
    let mut weight = match props.weight {
        0 if props.bold => 700,
        0 => 400,
        own => own,
    };
    let slider = egui::Slider::new(&mut weight, lightest..=heaviest)
        .step_by(if axis.is_some() { 1.0 } else { 100.0 })
        .text(tr("Weight"));
    let heavy = ui.add(slider);
    dot(ui, &heavy, over(Prop::Weight));
    if heavy.changed() {
        editor.set_selected(Value::Weight(weight));
        if props.bold {
            editor.set_selected(Value::Bold(false));
        }
    }
    let mut width = props.stretch * 100.0;
    let slider = egui::Slider::new(&mut width, 50.0..=200.0)
        .fixed_decimals(0)
        .suffix("%")
        .text(tr("Width"));
    let wide = ui.add(slider);
    dot(ui, &wide, over(Prop::Stretch));
    if wide.changed() {
        editor.set_selected(Value::Stretch(width / 100.0));
    }
    ui.horizontal(|ui| {
        let bold = icons.button(ui, Icon::Bold, 28.0, props.bold, tr("Bold (Ctrl+B)"));
        dot(ui, &bold, over(Prop::Bold));
        if bold.clicked() {
            editor.set_selected(Value::Bold(!props.bold));
        }
        let italic = icons.button(ui, Icon::Italic, 28.0, props.italic, tr("Italic (Ctrl+I)"));
        dot(ui, &italic, over(Prop::Italic));
        if italic.clicked() {
            editor.set_selected(Value::Italic(!props.italic));
        }
        let under = icons.button(
            ui,
            Icon::Underline,
            28.0,
            props.underline,
            tr("Underline (Ctrl+Shift+U)"),
        );
        dot(ui, &under, over(Prop::Underline));
        if under.clicked() {
            editor.set_selected(Value::Underline(!props.underline));
        }
        let struck = icons.button(
            ui,
            Icon::Strikethrough,
            28.0,
            props.strikethrough,
            tr("Strikethrough (Ctrl+Shift+/)"),
        );
        dot(ui, &struck, over(Prop::Strikethrough));
        if struck.clicked() {
            editor.set_selected(Value::Strikethrough(!props.strikethrough));
        }
    });
    ui.horizontal(|ui| {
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
            let button = icons.button(ui, icon, 28.0, props.align == align, tip);
            dot(ui, &button, over(Prop::Align) && props.align == align);
            if button.clicked() {
                editor.set_selected(Value::Align(align));
            }
        }
    });
    // Only text in a box can sit higher or lower in it.
    if !props.is_boxed() {
        return;
    }
    ui.horizontal(|ui| {
        for (valign, icon, tip) in VALIGNS {
            let on = props.valign == valign;
            let button = icons.button(ui, icon, 28.0, on, tr(tip));
            dot(ui, &button, over(Prop::Valign) && on);
            if button.clicked() {
                editor.set_selected(Value::Valign(valign));
            }
        }
    });
}

/// The buttons that sit text against the top, middle or bottom of its box.
pub(crate) const VALIGNS: [(TextValign, Icon, &str); 3] = [
    (
        TextValign::Top,
        Icon::TextValignTop,
        noop("Align text to top"),
    ),
    (
        TextValign::Middle,
        Icon::TextValignMiddle,
        noop("Align text to middle"),
    ),
    (
        TextValign::Bottom,
        Icon::TextValignBottom,
        noop("Align text to bottom"),
    ),
];

/// Layer effects. Sizes are design units, so each format gets them at its own
/// scale.
/// Depth and a turn in space, as Extrude and Rotate.
fn three_d_section(ui: &mut egui::Ui, editor: &mut Editor, props: &Props, overridden: bool) {
    ui.separator();
    fold(ui, "3D", props.three_d.is_on(), |ui| {
        let mut three = props.three_d;
        let mut on = three.is_on();
        let toggle = crate::mirror::checkbox(ui, &mut on, tr("Extrude and turn"));
        dot(ui, &toggle, overridden);
        if toggle.changed() {
            three = if on { ThreeD::START } else { ThreeD::default() };
        } else if on {
            let most = tandem_core::threed::MOST_TURN;
            field(
                ui,
                "Depth",
                &mut three.depth,
                0.0..=ThreeD::DEEPEST,
                false,
                "",
            );
            pair(ui, |a, b| {
                field(a, "Turn", &mut three.turn, -most..=most, false, "°");
                field(b, "Tilt", &mut three.tilt, -most..=most, false, "°");
            });
            let [r, g, b, _] = props.fill;
            let shown = tandem_core::threed::side_color(three, [r, g, b, 255]);
            if let Some(c) = color_row(ui, "Sides", shown, false) {
                // No colour of its own: the face's, in shadow.
                three.side = (c[3] > 0).then_some(Color(c));
            }
        }
        if three != props.three_d {
            editor.set_selected(Value::ThreeD(three));
        }
    });
}

/// Whether the words of texts keep clear of this object.
fn wrap_section(ui: &mut egui::Ui, editor: &mut Editor, mut wrap: TextWrap, overridden: bool) {
    ui.separator();
    fold(ui, "Text wrap", wrap.on, |ui| {
        let before = wrap;
        let toggle = crate::mirror::checkbox(ui, &mut wrap.on, tr("Wrap text around it"));
        dot(ui, &toggle, overridden);
        if wrap.on {
            field(ui, "Gap", &mut wrap.gap, 0.0..=500.0, false, "");
        }
        if wrap != before {
            editor.set_selected(Value::Wrap(wrap));
        }
    });
}

fn effects_section(ui: &mut egui::Ui, editor: &mut Editor, props: &Props, overridden: bool) {
    ui.separator();
    heading(ui, "Effects");
    let mut effects = props.effects.clone();

    let shadow = effects
        .iter()
        .position(|e| matches!(e, Effect::DropShadow(_)));
    let mut on = shadow.is_some();
    let toggle = crate::mirror::checkbox(ui, &mut on, tr("Drop shadow"));
    dot(ui, &toggle, overridden);
    if toggle.changed() {
        match shadow {
            Some(i) => {
                effects.remove(i);
            }
            None => effects.push(layer_styles::new_effect(0)),
        }
    } else if let Some(Effect::DropShadow(s)) = shadow.and_then(|i| effects.get_mut(i)) {
        effect_color(ui, "shadow", &mut s.color);
        let mut percent = s.opacity * 100.0;
        pair(ui, |a, b| {
            if field(a, "Opacity", &mut percent, 0.0..=100.0, false, "%") {
                s.opacity = percent / 100.0;
            }
            field(b, "Angle", &mut s.angle, -180.0..=180.0, false, "°");
        });
        pair(ui, |a, b| {
            field(a, "Distance", &mut s.distance, 0.0..=1000.0, false, "");
            field(b, "Blur##size", &mut s.size, 0.0..=250.0, false, "");
        });
    }

    let glow = effects
        .iter()
        .position(|e| matches!(e, Effect::OuterGlow(_)));
    let mut on = glow.is_some();
    if crate::mirror::checkbox(ui, &mut on, tr("Glow")).changed() {
        match glow {
            Some(i) => {
                effects.remove(i);
            }
            None => effects.push(layer_styles::new_effect(1)),
        }
    } else if let Some(Effect::OuterGlow(g)) = glow.and_then(|i| effects.get_mut(i)) {
        effect_color(ui, "glow", &mut g.color);
        let mut percent = g.opacity * 100.0;
        pair(ui, |a, b| {
            if field(a, "Opacity", &mut percent, 0.0..=100.0, false, "%") {
                g.opacity = percent / 100.0;
            }
            field(b, "Size", &mut g.size, 0.0..=250.0, false, "");
        });
    }

    layer_styles::more_effects(ui, &mut effects);

    if effects != props.effects {
        editor.set_selected(Value::Effects(effects));
    }
}

fn effect_color(ui: &mut egui::Ui, id: &str, color: &mut [u8; 3]) {
    ui.horizontal(|ui| {
        ui.push_id(id, |ui| ui.color_edit_button_srgb(color));
        ui.label(tr("Color"));
    });
}

/// The Scale field: the box and everything drawn in it grow about its middle,
/// as with the Scale tool.
fn scale_layer(editor: &mut Editor, id: LayerId, factor: f32) {
    editor.run(Command::Scale {
        ids: vec![id],
        anchor: (0.5, 0.5),
        factor: (factor, factor),
    });
}

#[cfg(test)]
mod scale_field_tests {
    use super::*;
    use tandem_core::{LayerKind, Props, Rect, TextEngine};

    #[test]
    fn the_scale_field_resizes_the_box_about_its_middle() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let id = editor
            .add_layer(
                LayerKind::Rect,
                Rect::new(100.0, 200.0, 80.0, 40.0),
                Props::default(),
            )
            .unwrap();
        let format = editor.active;
        let before = editor.doc.layer(id).unwrap().placements[&format].clone();
        scale_layer(&mut editor, id, 2.0);
        let after = editor.doc.layer(id).unwrap().placements[&format].clone();
        assert_eq!(after.rect, Rect::new(60.0, 180.0, 160.0, 80.0));
        assert_eq!(after.scale, before.scale * 2.0);
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::*;
    use tandem_core::{LayerKind, Props, Rect, TextEngine};

    #[test]
    fn the_scroll_bar_does_not_cover_labels() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        editor.add_layer(
            LayerKind::Rect,
            Rect::new(0.0, 0.0, 90.0, 90.0),
            Props::default(),
        );
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let (mut canvas, mut icons) = (Canvas::default(), Icons::default());
        let mut state = PanelState::default();
        let size = egui::vec2(236.0, 300.0);
        let mut right = 0.0_f32;
        // The bar appears a frame after the content is found to be too tall.
        for _ in 0..20 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.allocate_ui(size, |ui| {
                    ui.set_max_width(size.x);
                    right = ui.cursor().left() + size.x;
                    inspector(
                        ui,
                        &mut editor,
                        &mut canvas,
                        &mut icons,
                        &mut state,
                        &mut Vec::new(),
                    );
                });
            });
            output.textures_delta.clear();
            let text_right = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text.visual_bounding_rect().right()),
                    _ => None,
                })
                .fold(0.0, f32::max);
            if text_right > 0.0 && ctx.cumulative_frame_nr() > 3 {
                assert!(
                    text_right <= right - SCROLL_BAR,
                    "text reaches {text_right} of {right}"
                );
            }
        }
    }
}

#[cfg(test)]
mod recolour_tests {
    use super::*;
    use tandem_core::{LayerKind, Props, Rect, TextEngine};

    #[test]
    fn many_design_colours_wrap_inside_the_panel() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        for shade in 0..20 {
            let props = Props {
                fill: [shade * 12, 40, 90, 255],
                ..Props::default()
            };
            editor.add_layer(LayerKind::Rect, Rect::new(0.0, 0.0, 9.0, 9.0), props);
        }
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut state = PanelState::default();
        let mut used = egui::Vec2::ZERO;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.allocate_ui(egui::vec2(256.0, 600.0), |ui| {
                ui.set_max_width(256.0);
                recolour_section(ui, &mut editor, &mut state);
                used = ui.min_rect().size();
            });
        });
        output.textures_delta.clear();
        assert!(used.x <= 256.0, "{} wide", used.x);
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, accesskit, pos2, vec2};
    use tandem_core::{Document, LayerId, LayerKind, Props, Rect, TextEngine};

    use super::{PanelState, inspector, parse_hex};
    use crate::canvas::Canvas;
    use crate::editor::Editor;
    use crate::icons::Icons;

    const GREY: [u8; 4] = [34, 34, 34, 255];
    const ORANGE: [u8; 4] = [242, 138, 58, 255];
    const TEAL: [u8; 4] = [10, 181, 185, 255];
    /// A point of the window outside the panel, where the canvas would be.
    const CANVAS: Pos2 = pos2(100.0, 100.0);

    /// The properties panel beside a canvas that, when pressed, takes the
    /// keyboard and changes the selection, as the real one does.
    struct Window {
        ctx: egui::Context,
        editor: Editor,
        canvas: Canvas,
        icons: Icons,
        state: PanelState,
        /// What a press on the canvas selects.
        pressing_selects: Vec<LayerId>,
        /// Where the box holding the typed colour was last drawn.
        hex: Option<Pos2>,
    }

    impl Window {
        /// A window with a teal square and a grey one, the grey one selected.
        fn new() -> (Self, LayerId, LayerId) {
            let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
            let mut square = |fill, x| {
                let props = Props {
                    fill,
                    ..Default::default()
                };
                let rect = Rect::new(x, 10.0, 100.0, 100.0);
                let layer = editor.add_layer(LayerKind::Rect, rect, props).unwrap();
                editor.commit();
                layer
            };
            let (other, layer) = (square(TEAL, 200.0), square(GREY, 10.0));
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx);
            ctx.enable_accesskit();
            let mut window = Window {
                ctx,
                editor,
                canvas: Canvas::default(),
                icons: Icons::default(),
                state: PanelState::default(),
                pressing_selects: Vec::new(),
                hex: None,
            };
            window.frame(Vec::new());
            window.frame(Vec::new());
            (window, layer, other)
        }

        fn frame(&mut self, events: Vec<Event>) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(900.0, 3000.0))),
                events,
                ..Default::default()
            };
            let mut output = self.ctx.run_ui(input, |ui| {
                egui::Panel::right("inspector")
                    .exact_size(280.0)
                    .show(ui, |ui| {
                        inspector(
                            ui,
                            &mut self.editor,
                            &mut self.canvas,
                            &mut self.icons,
                            &mut self.state,
                            &mut Vec::new(),
                        );
                    });
                let pressed = ui.input(|i| {
                    i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| p.x < 600.0)
                });
                if pressed {
                    ui.memory_mut(|m| {
                        if let Some(id) = m.focused() {
                            m.surrender_focus(id);
                        }
                    });
                    self.editor.commit();
                    self.editor.selection = self.pressing_selects.clone();
                }
            });
            output.textures_delta.clear();
            let boxes = output.platform_output.accesskit_update;
            self.hex = boxes.and_then(|update| {
                let typed = |node: &accesskit::Node| {
                    node.role() == accesskit::Role::TextInput
                        && node.value().is_some_and(|v| v.starts_with('#'))
                };
                let (_, node) = update.nodes.iter().find(|(_, node)| typed(node))?;
                let at = node.bounds()?;
                Some(pos2(
                    ((at.x0 + at.x1) / 2.0) as f32,
                    ((at.y0 + at.y1) / 2.0) as f32,
                ))
            });
        }

        fn click(&mut self, pos: Pos2) {
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![Event::PointerMoved(pos), button(true)]);
            self.frame(vec![button(false)]);
            self.frame(Vec::new());
        }

        fn type_over(&mut self, text: &str) {
            let select_all = Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            };
            self.frame(vec![select_all]);
            self.frame(vec![Event::Text(text.into())]);
        }

        fn fill(&self, layer: LayerId) -> [u8; 4] {
            let format = self.editor.active;
            self.editor.doc.layer(layer).unwrap().props(format).fill
        }

        fn background(&self) -> [u8; 4] {
            self.editor.doc.background_of(self.editor.active)
        }
    }

    #[test]
    fn a_colour_box_left_alone_changes_nothing() {
        for select_other in [false, true] {
            let (mut window, layer, other) = Window::new();
            if select_other {
                window.pressing_selects = vec![other];
            }
            let (before, steps) = (window.background(), window.editor.history_steps().len());
            let hex = window.hex.expect("the layer has a colour box");
            window.click(hex);
            window.click(CANVAS);
            assert_eq!(window.background(), before);
            assert_eq!(window.fill(layer), GREY);
            assert_eq!(window.fill(other), TEAL);
            assert_eq!(window.editor.history_steps().len(), steps);
        }
    }

    #[test]
    fn a_typed_colour_goes_to_its_layer_when_the_canvas_is_clicked() {
        for select_other in [false, true] {
            let (mut window, layer, other) = Window::new();
            if select_other {
                window.pressing_selects = vec![other];
            }
            let (before, steps) = (window.background(), window.editor.history_steps().len());
            let hex = window.hex.unwrap();
            window.click(hex);
            window.type_over("#F28A3A");
            window.click(CANVAS);
            assert_eq!(window.fill(layer), ORANGE);
            assert_eq!(window.fill(other), TEAL);
            assert_eq!(window.background(), before);
            assert_eq!(window.editor.history_steps().len(), steps + 1);
        }
    }

    #[test]
    fn a_typed_colour_is_not_carried_to_what_gets_selected_next() {
        let (mut window, layer, other) = Window::new();
        let hex = window.hex.unwrap();
        window.click(hex);
        window.type_over("#F28A3A");
        // As a shortcut or the layer list would, with no press to warn of it.
        window.editor.selection = vec![other];
        window.frame(Vec::new());
        window.frame(vec![Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        window.frame(Vec::new());
        assert_eq!(window.fill(other), TEAL);
        assert_eq!(window.fill(layer), GREY);
    }

    #[test]
    fn hex_codes() {
        assert_eq!(parse_hex("#E8A34B"), Some([232, 163, 75]));
        assert_eq!(parse_hex("fff"), Some([255, 255, 255]));
        assert_eq!(parse_hex("nope"), None);
        assert_eq!(parse_hex("ação12"), None);
    }
}

#[cfg(test)]
mod typing_tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, accesskit};
    use tandem_core::{LayerKind, Props, Rect, TextEngine};

    /// The panel on its own, with what a screen reader would be told of it.
    struct Shown {
        ctx: egui::Context,
        editor: Editor,
        canvas: Canvas,
        icons: Icons,
        state: PanelState,
        nodes: Vec<(accesskit::NodeId, accesskit::Node)>,
    }

    impl Shown {
        fn frame(&mut self, events: Vec<Event>) {
            let screen = egui::Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1400.0));
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let Shown {
                ctx,
                editor,
                canvas,
                icons,
                state,
                nodes,
            } = self;
            let mut output = ctx.run_ui(input, |ui| {
                egui::Panel::right("inspector")
                    .default_size(280.0)
                    .show(ui, |ui| {
                        inspector(ui, editor, canvas, icons, state, &mut Vec::new());
                    });
            });
            output.textures_delta.clear();
            if let Some(update) = output.platform_output.accesskit_update {
                *nodes = update.nodes;
            }
        }

        /// Clicks the number field that holds `number`.
        fn click_field(&mut self, number: f64) {
            let bounds = (self.nodes.iter())
                .find(|(_, n)| {
                    n.role() == accesskit::Role::SpinButton && n.numeric_value() == Some(number)
                })
                .and_then(|(_, n)| n.bounds())
                .expect("a field with that number");
            let pos = Pos2::new(
                ((bounds.x0 + bounds.x1) / 2.0) as f32,
                ((bounds.y0 + bounds.y1) / 2.0) as f32,
            );
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![Event::PointerMoved(pos)]);
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            self.frame(Vec::new());
        }
    }

    fn shown(editor: Editor) -> Shown {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        ctx.enable_accesskit();
        let mut shown = Shown {
            ctx,
            editor,
            canvas: Canvas::default(),
            icons: Icons::default(),
            state: PanelState::default(),
            nodes: Vec::new(),
        };
        shown.frame(Vec::new());
        shown.frame(Vec::new());
        shown
    }

    /// Types figures into the field that was clicked, one frame apart.
    fn type_in(shown: &mut Shown, figures: &str) {
        for figure in figures.chars() {
            shown.frame(vec![Event::Text(figure.into())]);
            shown.frame(Vec::new());
        }
    }

    #[test]
    fn the_first_change_for_one_format_keeps_the_keyboard_in_the_field() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let rect = Rect::new(40.0, 50.0, 90.0, 80.0);
        let id = editor.add_layer(LayerKind::Rect, rect, Props::default());
        editor.commit();
        editor.selection = vec![id.unwrap()];
        editor.scope = Scope::Format;
        let mut shown = shown(editor);
        shown.click_field(40.0);
        // The first figure gives the format a change of its own.
        type_in(&mut shown, "123");
        let format = shown.editor.active;
        let x = shown.editor.rect(id.unwrap(), format).unwrap().x;
        assert_eq!(x, 123.0);
    }

    #[test]
    fn a_size_typed_for_several_layers_sizes_the_box_around_them() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let ids: Vec<LayerId> = [100.0, 500.0]
            .into_iter()
            .map(|x| {
                let rect = Rect::new(x, 100.0, 200.0, 100.0);
                editor.add_layer(LayerKind::Rect, rect, Props::default())
            })
            .map(Option::unwrap)
            .collect();
        editor.commit();
        editor.selection = ids;
        let mut shown = shown(editor);
        shown.click_field(600.0);
        type_in(&mut shown, "900");
        let format = shown.editor.active;
        let around = shown.editor.selection_bounds(format).unwrap();
        // 600 wide before; one layer beside the other, half as wide again.
        assert_eq!((around.x, around.w, around.h), (100.0, 900.0, 100.0));
    }
}
