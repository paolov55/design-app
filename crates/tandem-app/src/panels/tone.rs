//! Controls for the adjustments whose settings are more than a row of sliders:
//! levels and curves over a histogram, and the colour mixing tools.

use std::sync::{Arc, Weak};
use tandem_i18n::{noop, tr};

use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, pos2, vec2};
use tandem_core::Asset;
use tandem_core::raster_tools::adjust::curve_table;
use tandem_core::raster_tools::{Adjustment, Histogram, LevelsChannel, histogram};

const CHANNELS: [&str; 4] = ["RGB", noop("Red"), noop("Green"), noop("Blue")];
/// The whole picture, then the families of colour Hue/Saturation can change alone.
const COLOR_RANGES: [&str; 7] = [
    noop("All colours"),
    noop("Reds"),
    noop("Yellows"),
    noop("Greens"),
    noop("Cyans"),
    noop("Blues"),
    noop("Magentas"),
];
/// How close to a curve point a press has to be to take hold of it, in screen points.
const GRAB: f32 = 9.0;
/// Dragging a curve point this far off the graph removes it.
const DISCARD: f32 = 30.0;

/// Whether this module draws the settings of `adjustment`.
pub(super) fn has_editor(adjustment: &Adjustment) -> bool {
    matches!(
        adjustment,
        Adjustment::Levels { .. }
            | Adjustment::Curves { .. }
            | Adjustment::HueSaturation { .. }
            | Adjustment::ColorBalance { .. }
            | Adjustment::BlackAndWhite { .. }
            | Adjustment::GradientMap { .. }
            | Adjustment::ChannelMixer { .. }
    )
}

/// Draws the controls of `adjustment`. Returns it as changed, if it was.
/// `id` keeps what each edit's controls remember apart from the others'.
pub(super) fn adjustment_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    histogram: &dyn Fn(&egui::Ui) -> Arc<Histogram>,
    adjustment: &Adjustment,
) -> Option<Adjustment> {
    let mut new = adjustment.clone();
    match &mut new {
        Adjustment::Levels {
            rgb,
            red,
            green,
            blue,
        } => {
            let channel = tabs(ui, id, &CHANNELS);
            graph_strip(ui, &histogram(ui), channel);
            levels(ui, [rgb, red, green, blue].into_iter().nth(channel)?);
        }
        Adjustment::Curves {
            rgb,
            red,
            green,
            blue,
        } => {
            let channel = tabs(ui, id, &CHANNELS);
            let points = [rgb, red, green, blue].into_iter().nth(channel)?;
            curve(ui, id, points, &histogram(ui), channel);
            if ui.button(tr("Reset curve")).clicked() {
                points.clear();
            }
        }
        Adjustment::HueSaturation {
            hue,
            saturation,
            lightness,
            colorize,
            ranges,
        } => {
            // Colorize tints the whole picture, so there is no choosing colours then.
            let range = if *colorize {
                0
            } else {
                tabs(ui, id, &COLOR_RANGES)
            };
            match range.checked_sub(1).and_then(|at| ranges.get_mut(at)) {
                Some([hue, saturation, lightness]) => {
                    amount(ui, tr("Hue"), hue, -180.0, 180.0);
                    amount(ui, tr("Saturation"), saturation, -100.0, 100.0);
                    amount(ui, tr("Lightness"), lightness, -100.0, 100.0);
                }
                None => {
                    let (low, high) = if *colorize {
                        (0.0, 360.0)
                    } else {
                        (-180.0, 180.0)
                    };
                    amount(ui, tr("Hue"), hue, low, high);
                    amount(ui, tr("Saturation"), saturation, -100.0, 100.0);
                    amount(ui, tr("Lightness"), lightness, -100.0, 100.0);
                    if crate::mirror::checkbox(ui, colorize, tr("Colorize")).changed() && *colorize
                    {
                        // A tint with no colour in it would only grey the picture.
                        *hue = hue.rem_euclid(360.0);
                        if *saturation <= 0.0 {
                            *saturation = 25.0;
                        }
                    } else if !*colorize && *hue > 180.0 {
                        *hue -= 360.0;
                    }
                }
            }
        }
        Adjustment::ColorBalance {
            shadows,
            midtones,
            highlights,
            preserve_luminosity,
        } => {
            let range = tabs(ui, id, &[tr("Shadows"), tr("Midtones"), tr("Highlights")]);
            let values = [shadows, midtones, highlights].into_iter().nth(range)?;
            for (value, label) in values.iter_mut().zip([
                tr("Cyan / Red"),
                tr("Magenta / Green"),
                tr("Yellow / Blue"),
            ]) {
                percent(ui, label, value, -100.0, 100.0);
            }
            crate::mirror::checkbox(ui, preserve_luminosity, tr("Preserve luminosity"));
        }
        Adjustment::BlackAndWhite {
            reds,
            yellows,
            greens,
            cyans,
            blues,
            magentas,
            tint,
        } => {
            for (value, label) in [
                (reds, tr("Reds")),
                (yellows, tr("Yellows")),
                (greens, tr("Greens")),
                (cyans, tr("Cyans")),
                (blues, tr("Blues")),
                (magentas, tr("Magentas")),
            ] {
                percent(ui, label, value, -200.0, 300.0);
            }
            let mut tinted = tint.is_some();
            if crate::mirror::checkbox(ui, &mut tinted, tr("Tint")).changed() {
                *tint = tinted.then_some([225, 196, 160]);
            }
            if let Some(color) = tint {
                ui.color_edit_button_srgb(color);
            }
        }
        Adjustment::GradientMap { stops, reverse } => {
            ui.horizontal(|ui| {
                if let Some(first) = stops.first_mut() {
                    ui.color_edit_button_srgb(&mut first.1);
                    ui.label(tr("Shadows"));
                }
                if let Some(last) = stops.last_mut() {
                    ui.color_edit_button_srgb(&mut last.1);
                    ui.label(tr("Highlights"));
                }
            });
            crate::mirror::checkbox(ui, reverse, tr("Reverse"));
        }
        Adjustment::ChannelMixer {
            red,
            green,
            blue,
            monochrome,
        } => {
            crate::mirror::checkbox(ui, monochrome, tr("Monochrome"));
            let output = if *monochrome {
                0
            } else {
                tabs(
                    ui,
                    id,
                    &[tr("Red output"), tr("Green output"), tr("Blue output")],
                )
            };
            let row = [red, green, blue].into_iter().nth(output)?;
            for (value, label) in
                row.iter_mut()
                    .zip([tr("Red"), tr("Green"), tr("Blue"), tr("Constant")])
            {
                percent(ui, label, value, -200.0, 200.0);
            }
        }
        _ => return None,
    }
    (new != *adjustment).then_some(new)
}

fn percent(ui: &mut egui::Ui, label: &str, value: &mut f32, min: f32, max: f32) {
    ui.add(
        egui::Slider::new(value, min..=max)
            .text(tr(label))
            .suffix("%")
            .max_decimals(0),
    );
}

/// A slider for a setting that is not a share of anything, such as degrees of hue.
fn amount(ui: &mut egui::Ui, label: &str, value: &mut f32, min: f32, max: f32) {
    ui.add(
        egui::Slider::new(value, min..=max)
            .text(label)
            .max_decimals(0),
    );
}

/// A row of choices that remembers which one is open.
fn tabs(ui: &mut egui::Ui, id: egui::Id, names: &[&str]) -> usize {
    let key = id.with("tab");
    let mut tab: usize = ui.data(|d| d.get_temp(key)).unwrap_or(0);
    ui.horizontal_wrapped(|ui| {
        for (i, name) in names.iter().enumerate() {
            ui.selectable_value(&mut tab, i, tr(name));
        }
    });
    ui.data_mut(|d| d.insert_temp(key, tab));
    tab.min(names.len() - 1)
}

/// How large a copy of a picture its tones are counted on.
const SAMPLE: u32 = 1600;

/// The histogram of the untouched picture, counted once per picture.
pub(super) fn histogram_of(ui: &egui::Ui, asset: &Arc<Asset>) -> Arc<Histogram> {
    type Cached = (Weak<Asset>, Arc<Histogram>);
    let key = egui::Id::unique(("histogram", Arc::as_ptr(asset) as usize));
    if let Some((owner, counts)) = ui.data(|d| d.get_temp::<Cached>(key))
        && owner.ptr_eq(&Arc::downgrade(asset))
    {
        return counts;
    }
    // A smaller copy has the same spread of tones, and counting it does not
    // hold up the click that selected the picture.
    let counts = Arc::new(histogram(&asset.sample(SAMPLE)));
    ui.data_mut(|d| d.insert_temp::<Cached>(key, (Arc::downgrade(asset), counts.clone())));
    counts
}

fn channel_color(channel: usize) -> Color32 {
    match channel {
        1 => Color32::from_rgb(230, 80, 80),
        2 => Color32::from_rgb(80, 190, 90),
        3 => Color32::from_rgb(90, 130, 240),
        _ => Color32::from_gray(200),
    }
}

/// Paints the histogram of one channel into `rect`.
fn paint_histogram(painter: &egui::Painter, rect: Rect, counts: &Histogram, channel: usize) {
    let bins = match channel {
        1 => &counts.red,
        2 => &counts.green,
        3 => &counts.blue,
        _ => &counts.luma,
    };
    // A square root keeps small counts visible next to a large flat area.
    let peak = (bins.iter().copied().max().unwrap_or(0) as f32)
        .sqrt()
        .max(1.0);
    let color = channel_color(channel).gamma_multiply(0.35);
    let step = rect.width() / bins.len().max(1) as f32;
    for (i, &count) in bins.iter().enumerate() {
        let height = (count as f32).sqrt() / peak * rect.height();
        let x = rect.left() + i as f32 * step;
        painter.rect_filled(
            Rect::from_min_max(
                pos2(x, rect.bottom() - height),
                pos2(x + step, rect.bottom()),
            ),
            0.0,
            color,
        );
    }
}

fn graph_width(ui: &egui::Ui) -> f32 {
    (ui.available_width() - 12.0).clamp(120.0, 240.0)
}

fn graph_strip(ui: &mut egui::Ui, counts: &Histogram, channel: usize) {
    let (rect, _) = ui.allocate_exact_size(vec2(graph_width(ui), 64.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, Color32::from_gray(28));
    paint_histogram(&painter, rect, counts, channel);
}

fn levels(ui: &mut egui::Ui, channel: &mut LevelsChannel) {
    let slider = |ui: &mut egui::Ui, value: &mut f32, min: f32, max: f32, label: &str| {
        ui.add(
            egui::Slider::new(value, min..=max)
                .text(label)
                .max_decimals(0),
        );
    };
    let top = channel.in_white - 2.0;
    slider(ui, &mut channel.in_black, 0.0, top.max(0.0), tr("Shadows"));
    ui.add(
        egui::Slider::new(&mut channel.gamma, 0.1..=9.99)
            .text(tr("Midtones"))
            .logarithmic(true)
            .max_decimals(2),
    );
    let bottom = channel.in_black + 2.0;
    slider(
        ui,
        &mut channel.in_white,
        bottom.min(255.0),
        255.0,
        tr("Highlights"),
    );
    slider(ui, &mut channel.out_black, 0.0, 255.0, tr("Output black"));
    slider(ui, &mut channel.out_white, 0.0, 255.0, tr("Output white"));
}

/// The curve graph: press to add a point, drag to move it, and drag it off the
/// graph or double-click it to remove it.
fn curve(
    ui: &mut egui::Ui,
    id: egui::Id,
    points: &mut Vec<(f32, f32)>,
    counts: &Histogram,
    channel: usize,
) {
    let size = graph_width(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, tr("Curves")));
    let to_screen = |p: (f32, f32)| {
        pos2(
            rect.left() + p.0 / 255.0 * rect.width(),
            rect.bottom() - p.1 / 255.0 * rect.height(),
        )
    };
    let from_screen = |p: Pos2| {
        (
            ((p.x - rect.left()) / rect.width() * 255.0).clamp(0.0, 255.0),
            ((rect.bottom() - p.y) / rect.height() * 255.0).clamp(0.0, 255.0),
        )
    };
    let mut shown = points.clone();
    if shown.is_empty() {
        shown = vec![(0.0, 0.0), (255.0, 255.0)];
    }
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    let near = |shown: &[(f32, f32)], at: Pos2| {
        shown
            .iter()
            .map(|&p| to_screen(p).distance(at))
            .enumerate()
            .filter(|(_, d)| *d <= GRAB)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    };

    // The point being held: `None` inside once it has been dragged off.
    let key = id.with("held");
    let mut held: Option<Option<usize>> = ui.data(|d| d.get_temp(key)).flatten();
    let pointer = response.interact_pointer_pos();
    let mut edited = false;
    if response.double_clicked() {
        if let Some(i) = pointer.and_then(|at| near(&shown, at))
            && i > 0
            && i + 1 < shown.len()
        {
            shown.remove(i);
            edited = true;
        }
        held = None;
    } else if response.is_pointer_button_down_on()
        && let Some(at) = pointer
    {
        match held {
            None => {
                let i = near(&shown, at).unwrap_or_else(|| {
                    let p = from_screen(at);
                    let i = shown.partition_point(|q| q.0 < p.0);
                    shown.insert(i, p);
                    edited = true;
                    i
                });
                held = Some(Some(i));
            }
            Some(Some(i)) if i < shown.len() && response.dragged() => {
                let inner = i > 0 && i + 1 < shown.len();
                if inner && !rect.expand(DISCARD).contains(at) {
                    shown.remove(i);
                    held = Some(None);
                } else {
                    let p = from_screen(at);
                    let low = if i > 0 { shown[i - 1].0 + 1.0 } else { 0.0 };
                    let high = shown.get(i + 1).map_or(255.0, |q| q.0 - 1.0);
                    shown[i] = (p.0.min(high).max(low), p.1);
                }
                edited = true;
            }
            Some(_) => {}
        }
    } else {
        held = None;
    }
    ui.data_mut(|d| d.insert_temp(key, held));

    // Room for the points in the corners.
    let painter = ui.painter_at(rect.expand(4.0));
    painter.rect_filled(rect, 2.0, Color32::from_gray(28));
    paint_histogram(&painter, rect, counts, channel);
    let grid = Stroke::new(1.0, Color32::from_gray(60));
    for quarter in 1..4 {
        let t = quarter as f32 / 4.0;
        painter.vline(rect.left() + t * rect.width(), rect.y_range(), grid);
        painter.hline(rect.x_range(), rect.top() + t * rect.height(), grid);
    }
    painter.line_segment([rect.left_bottom(), rect.right_top()], grid);
    let table = curve_table(&shown);
    let line: Vec<Pos2> = table
        .iter()
        .enumerate()
        .map(|(x, y)| to_screen((x as f32, y * 255.0)))
        .collect();
    painter.add(egui::Shape::line(
        line,
        Stroke::new(1.5, channel_color(channel)),
    ));
    for &p in &shown {
        painter.circle_filled(to_screen(p), 3.5, Color32::WHITE);
    }
    response.on_hover_text(tr(
        "Drag to bend the curve. Double-click a point to remove it.",
    ));
    if edited {
        *points = shown;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::raster_tools::{Op, create_step};

    fn photo() -> Arc<Asset> {
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 8, 4);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[128u8; 8 * 4 * 4])
                .unwrap();
        }
        Arc::new(Asset::decode("photo.png", png).unwrap())
    }

    /// Every editor draws and, left alone, changes nothing.
    #[test]
    fn showing_an_editor_changes_nothing() {
        let asset = photo();
        let ctx = egui::Context::default();
        for tool in [
            "levels",
            "curves",
            "color_balance",
            "black_and_white",
            "gradient_map",
            "channel_mixer",
        ] {
            let settings = if tool == "gradient_map" {
                serde_json::json!({ "stops": [[0.0, [0, 0, 0]], [1.0, [255, 255, 255]]] })
            } else {
                serde_json::Value::Null
            };
            let Op::Adjust(adjustment) = create_step(tool, &settings).unwrap().op else {
                panic!("{tool} is not an adjustment");
            };
            assert!(has_editor(&adjustment), "{tool}");
            for _ in 0..2 {
                let mut output = ctx.run_ui(Default::default(), |ui| {
                    let id = egui::Id::unique(tool);
                    assert_eq!(
                        adjustment_editor(ui, id, &|ui| histogram_of(ui, &asset), &adjustment),
                        None
                    );
                });
                output.textures_delta.clear();
            }
        }
    }
}
