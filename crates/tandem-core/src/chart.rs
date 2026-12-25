//! Charts: column, bar, line, pie and donut graphs made from a list of numbers,
//! as ordinary shapes and texts in one group. Each format lays the chart out in
//! its own box, so a pie stays round and the words stay readable.

use serde::{Deserialize, Serialize};
use vector_tools::Shape;
use vector_tools::kurbo::{Arc as KArc, BezPath, Point, Rect as KRect};

use crate::adapt::{adapt, unit};
use crate::geom::Rect;
use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
use crate::outline::split;
use crate::props::{Props, Rgba, TextAlign, Value};
use crate::text::TextEngine;

/// The most numbers one chart may show.
pub const MAX_ITEMS: usize = 24;

/// How much of a donut is its hole.
const HOLE: f64 = 0.58;

/// Colours for charts in a design with none saved.
const PALETTE: [Rgba; 8] = [
    [47, 111, 237, 255],
    [242, 140, 40, 255],
    [46, 170, 112, 255],
    [224, 71, 89, 255],
    [138, 92, 214, 255],
    [24, 166, 184, 255],
    [232, 184, 30, 255],
    [112, 122, 138, 255],
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum ChartKind {
    /// Upright bars.
    #[default]
    Column,
    /// Bars lying down, for long names.
    Bar,
    Line,
    Pie,
    Donut,
}

/// One number of a chart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Datum {
    #[serde(default)]
    pub label: String,
    pub value: f64,
    /// How to write the value, such as "42%" or "R$ 1.500". The number itself
    /// if not given.
    #[serde(default)]
    pub shown: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Chart {
    #[serde(default)]
    pub kind: ChartKind,
    pub data: Vec<Datum>,
    #[serde(default = "yes")]
    pub show_values: bool,
    /// Used in turn. Pie and donut slices take one each; the other charts take
    /// the first for all. The design's saved colours if empty.
    #[serde(default)]
    pub colors: Vec<Rgba>,
    /// Black or white by the background if not given.
    #[serde(default)]
    pub text_color: Option<Rgba>,
}

fn yes() -> bool {
    true
}

/// Reads one chart item from each line: a name, then its number, separated by
/// a space, comma, semicolon, colon or tab (as pasted from a spreadsheet).
pub fn parse(input: &str) -> Result<Vec<Datum>, String> {
    let mut data = Vec::new();
    for line in input.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (label, shown) = divide(line);
        let value = number(shown).ok_or_else(|| format!("There is no number in \"{line}\"."))?;
        let label = label
            .trim_end_matches([' ', '\t', ',', ';', ':', '='])
            .to_string();
        data.push(Datum {
            label,
            value,
            shown: Some(shown.to_string()),
        });
    }
    Ok(data)
}

/// The name and the number of a line.
fn divide(line: &str) -> (&str, &str) {
    if let Some(at) = line.rfind(['\t', ';']) {
        return (line[..at].trim(), line[at + 1..].trim());
    }
    // The number is the last word, together with a currency sign before it.
    let (mut label, mut value) = match line.rfind([' ', ':', '=']) {
        Some(at) => (&line[..at], &line[at + 1..]),
        None => ("", line),
    };
    if let Some((rest, sign)) = label.trim_end().rsplit_once(' ')
        && ["R$", "$", "€", "£", "US$"].contains(&sign)
    {
        value = &line[rest.len() + 1..];
        label = rest;
    }
    // "Jan,12" has no space to divide it at.
    if label.is_empty()
        && let Some((name, after)) = value.split_once(',')
        && name.chars().any(char::is_alphabetic)
        && number(name).is_none()
    {
        return (name, after);
    }
    (label.trim(), value.trim())
}

/// Reads "1.500", "1,500.5", "12,5", "42%" or "R$ 30".
fn number(text: &str) -> Option<f64> {
    let kept: String = text
        .chars()
        .filter(|c| c.is_ascii_digit() || ['.', ',', '-'].contains(c))
        .collect();
    let dot = kept.rfind('.');
    let comma = kept.rfind(',');
    let decimal = match (dot, comma) {
        (Some(d), Some(c)) => Some(if d > c { '.' } else { ',' }),
        (Some(_), None) => Some('.'),
        (None, Some(_)) => Some(','),
        (None, None) => None,
    };
    // A lone separator before exactly three digits counts thousands.
    let decimal = decimal.filter(|&mark| {
        if dot.is_some() && comma.is_some() {
            return true;
        }
        let mut parts = kept.trim_start_matches('-').split(mark);
        let first = parts.next().unwrap_or_default();
        let rest: Vec<&str> = parts.collect();
        let thousands = !first.is_empty() && first != "0" && rest.iter().all(|p| p.len() == 3);
        !thousands
    });
    let plain: String = kept
        .chars()
        .filter_map(|c| match c {
            '.' | ',' if Some(c) == decimal => Some('.'),
            '.' | ',' => None,
            c => Some(c),
        })
        .collect();
    plain.parse().ok().filter(|v: &f64| v.is_finite())
}

impl Datum {
    fn written(&self) -> String {
        match &self.shown {
            Some(text) => text.clone(),
            None => {
                let text = format!("{:.2}", self.value);
                text.trim_end_matches('0').trim_end_matches('.').to_string()
            }
        }
    }
}

impl Chart {
    fn check(&self) -> Result<(), String> {
        if self.data.is_empty() {
            return Err("Type at least one number.".into());
        }
        if self.data.len() > MAX_ITEMS {
            return Err(format!("A chart shows at most {MAX_ITEMS} numbers."));
        }
        if self.data.iter().any(|d| !(0.0..=1e15).contains(&d.value)) {
            return Err("Chart numbers cannot be negative.".into());
        }
        if self.data.iter().all(|d| d.value == 0.0) {
            return Err("At least one number must be above zero.".into());
        }
        if self.kind == ChartKind::Line && self.data.len() < 2 {
            return Err("A line needs at least two numbers.".into());
        }
        Ok(())
    }
}

/// One shape or text of a chart, in pixels from the top left of its box.
struct Part {
    name: String,
    rect: Rect,
    what: What,
    /// The length that everything else about the part scales with.
    size: f32,
}

enum What {
    Box,
    Dot,
    /// A filled outline, stored in a unit box.
    Slice(vector_tools::Path),
    /// A line `size` wide along an outline.
    Line(vector_tools::Path),
    Text(String, TextAlign),
}

/// Which colour a part takes.
#[derive(Clone, Copy)]
enum Paint {
    Data(usize),
    Words,
    /// The words' colour, faint.
    Axis,
}

/// A format, the chart's box in it, and the parts laid out for that box.
type Elsewhere = (FormatId, Rect, Vec<(Part, Paint)>);

struct Layout<'a> {
    text: &'a mut TextEngine,
    parts: Vec<(Part, Paint)>,
}

impl Layout<'_> {
    fn measure(&mut self, words: &str, size: f32) -> f32 {
        let props = Props {
            text: words.to_string(),
            ..Props::default()
        };
        self.text
            .path(&props, size, 100_000.0)
            .map_or(0.0, |p| p.bounds().right())
    }

    fn widest<'s>(&mut self, words: impl IntoIterator<Item = &'s str>, size: f32) -> f32 {
        words
            .into_iter()
            .fold(0.0, |w, s| w.max(self.measure(s, size)))
    }

    /// The largest size up to `size` at which every one of `words` fits in
    /// `width` on one line.
    fn fit<'s>(&mut self, words: impl IntoIterator<Item = &'s str>, size: f32, width: f32) -> f32 {
        let widest = self.widest(words, size);
        if widest > width * 0.96 {
            size * width * 0.96 / widest
        } else {
            size
        }
    }

    fn push(&mut self, name: String, rect: Rect, what: What, size: f32, paint: Paint) {
        self.parts.push((
            Part {
                name,
                rect,
                what,
                size,
            },
            paint,
        ));
    }

    /// A line of text whose box starts at `at`.
    fn words(
        &mut self,
        name: String,
        words: &str,
        at: (f32, f32),
        w: f32,
        size: f32,
        align: TextAlign,
    ) {
        if !words.is_empty() {
            let rect = Rect::new(at.0, at.1, w, size * 1.2);
            let what = What::Text(words.to_string(), align);
            self.push(name, rect, what, size, Paint::Words);
        }
    }

    fn outline(
        &mut self,
        name: String,
        path: &vector_tools::Path,
        size: f32,
        paint: Paint,
        line: bool,
    ) {
        if let Some((unit, rect)) = split(path) {
            let what = if line {
                What::Line(unit)
            } else {
                What::Slice(unit)
            };
            self.push(name, rect, what, size, paint);
        }
    }

    /// Column and line charts: items side by side over a base line.
    fn upright(&mut self, chart: &Chart, w: f32, h: f32) {
        let n = chart.data.len();
        let base_size = (w.min(h) * 0.055).max(1.0);
        let slot = w / n as f32;
        let labels: Vec<&str> = chart.data.iter().map(|d| d.label.as_str()).collect();
        let values: Vec<String> = chart.data.iter().map(Datum::written).collect();
        let label_size = self.fit(labels.iter().copied(), base_size, slot);
        let value_size = self.fit(values.iter().map(String::as_str), base_size, slot);
        let under = if labels.iter().any(|l| !l.is_empty()) {
            label_size * 1.9
        } else {
            0.0
        };
        let over = if chart.show_values {
            value_size * 1.8
        } else {
            base_size * 0.5
        };
        let foot = h - under;
        let tall = (foot - over).max(1.0);
        let top = chart.data.iter().fold(0.0, |m, d| d.value.max(m));
        let rule = (base_size * 0.08).max(1.0);
        self.push(
            "Chart axis".into(),
            Rect::new(0.0, foot, w, rule),
            What::Box,
            rule,
            Paint::Axis,
        );

        let height = |d: &Datum| (d.value / top) as f32 * tall;
        if chart.kind == ChartKind::Line {
            let points = chart.data.iter().enumerate().map(|(i, d)| {
                Point::new(
                    f64::from((i as f32 + 0.5) * slot),
                    f64::from(foot - height(d)),
                )
            });
            let path =
                vector_tools::Path::new(vec![vector_tools::Subpath::polyline(points, false)]);
            let width = (base_size * 0.22).max(1.0);
            self.outline("Chart line".into(), &path, width, Paint::Data(0), true);
        }
        for (i, d) in chart.data.iter().enumerate() {
            let x = i as f32 * slot;
            let y = foot - height(d);
            let name = item_name(d, i);
            if chart.kind == ChartKind::Line {
                let dot = base_size * 0.65;
                let rect = Rect::new(x + (slot - dot) / 2.0, y - dot / 2.0, dot, dot);
                self.push(
                    format!("{name} point"),
                    rect,
                    What::Dot,
                    dot,
                    Paint::Data(0),
                );
            } else {
                let bar = slot * 0.64;
                let rect = Rect::new(x + (slot - bar) / 2.0, y, bar, (foot - y).max(1.0));
                self.push(
                    format!("{name} column"),
                    rect,
                    What::Box,
                    bar,
                    Paint::Data(0),
                );
            }
            if chart.show_values {
                let above = y - value_size * 1.6;
                self.words(
                    format!("{name} value"),
                    &values[i],
                    (x, above),
                    slot,
                    value_size,
                    TextAlign::Center,
                );
            }
            self.words(
                format!("{name} name"),
                &d.label,
                (x, foot + label_size * 0.5),
                slot,
                label_size,
                TextAlign::Center,
            );
        }
    }

    /// Bar charts: one row for each item, names on the left.
    fn lying(&mut self, chart: &Chart, w: f32, h: f32) {
        let slot = h / chart.data.len() as f32;
        let base_size = (w.min(h) * 0.055).min(slot * 0.55).max(1.0);
        let labels: Vec<&str> = chart.data.iter().map(|d| d.label.as_str()).collect();
        let values: Vec<String> = chart.data.iter().map(Datum::written).collect();
        let label_size = self.fit(labels.iter().copied(), base_size, w * 0.35);
        let value_size = self.fit(values.iter().map(String::as_str), base_size, w * 0.25);
        let gap = base_size * 0.5;
        let named = self.widest(labels.iter().copied(), label_size) * 1.05;
        let written = if chart.show_values {
            self.widest(values.iter().map(String::as_str), value_size) * 1.05 + 2.0
        } else {
            0.0
        };
        let left = if named > 0.0 { named + gap } else { 0.0 };
        let right = if chart.show_values {
            written + gap
        } else {
            0.0
        };
        let long = (w - left - right).max(1.0);
        let top = chart.data.iter().fold(0.0, |m, d| d.value.max(m));
        for (i, d) in chart.data.iter().enumerate() {
            let middle = (i as f32 + 0.5) * slot;
            let length = ((d.value / top) as f32 * long).max(1.0);
            let thick = slot * 0.64;
            let name = item_name(d, i);
            let rect = Rect::new(left, middle - thick / 2.0, length, thick);
            self.push(
                format!("{name} bar"),
                rect,
                What::Box,
                thick,
                Paint::Data(0),
            );
            self.words(
                format!("{name} name"),
                &d.label,
                (0.0, middle - label_size * 0.6),
                named + 2.0,
                label_size,
                TextAlign::Right,
            );
            if chart.show_values {
                self.words(
                    format!("{name} value"),
                    &values[i],
                    (left + length + gap, middle - value_size * 0.6),
                    written,
                    value_size,
                    TextAlign::Left,
                );
            }
        }
    }

    /// Pie and donut charts, with a key beside or under them.
    fn round(&mut self, chart: &Chart, w: f32, h: f32) {
        let n = chart.data.len() as f32;
        let entries: Vec<String> = chart
            .data
            .iter()
            .map(|d| match (d.label.is_empty(), chart.show_values) {
                (false, true) => format!("{}  {}", d.label, d.written()),
                (false, false) => d.label.clone(),
                (true, true) => d.written(),
                (true, false) => String::new(),
            })
            .collect();
        let keyed = entries.iter().any(|e| !e.is_empty());
        let beside = w >= h * 1.15;
        let mut size = (w.min(h) * 0.055).max(1.0);
        // Rows are 1.8 sizes tall; under the pie they may take half the box.
        size = size.min(h * if beside { 1.0 } else { 0.45 } / (n * 1.8));
        let (disc_x, disc_y, across, key_x, key_y, room);
        if !keyed {
            across = w.min(h);
            (disc_x, disc_y) = ((w - across) / 2.0, (h - across) / 2.0);
            (key_x, key_y, room) = (0.0, 0.0, 0.0);
        } else if beside {
            across = h.min(w * 0.58);
            (disc_x, disc_y) = (0.0, (h - across) / 2.0);
            key_x = across + size * 1.5;
            key_y = (h - n * size * 1.8) / 2.0;
            room = w - key_x - size * 1.4;
        } else {
            across = w.min(h - n * size * 1.8 - size);
            (disc_x, disc_y) = ((w - across) / 2.0, 0.0);
            key_y = across + size;
            let widest = self.widest(entries.iter().map(String::as_str), size) * 1.05;
            let row = widest.min(w - size * 1.4) + size * 1.4;
            key_x = (w - row) / 2.0;
            room = w - size * 1.4;
        }
        let words = self.fit(entries.iter().map(String::as_str), size, room.max(1.0));
        let across = across.max(1.0);

        let total: f64 = chart.data.iter().map(|d| d.value).sum();
        let square = KRect::new(
            f64::from(disc_x),
            f64::from(disc_y),
            f64::from(disc_x + across),
            f64::from(disc_y + across),
        );
        let hole = if chart.kind == ChartKind::Donut {
            HOLE
        } else {
            0.0
        };
        let mut from = -std::f64::consts::FRAC_PI_2;
        for (i, d) in chart.data.iter().enumerate() {
            let sweep = d.value / total * std::f64::consts::TAU;
            let name = item_name(d, i);
            if sweep > 0.0 {
                let path = sector(square, from, sweep, hole);
                self.outline(
                    format!("{name} slice"),
                    &path,
                    across,
                    Paint::Data(i),
                    false,
                );
            }
            from += sweep;
            if keyed {
                let y = key_y + i as f32 * size * 1.8;
                let chip = size * 0.9;
                let rect = Rect::new(key_x, y + (size * 1.8 - chip) / 2.0, chip, chip);
                self.push(format!("{name} key"), rect, What::Box, chip, Paint::Data(i));
                self.words(
                    format!("{name} name"),
                    &entries[i],
                    (key_x + size * 1.4, y + size * 0.9 - words * 0.6),
                    room.max(1.0),
                    words,
                    TextAlign::Left,
                );
            }
        }
    }
}

fn item_name(d: &Datum, i: usize) -> String {
    if d.label.is_empty() {
        format!("Chart {}", i + 1)
    } else {
        d.label.chars().take(40).collect()
    }
}

/// A slice of the circle in `square`, with `hole` of its radius left out.
fn sector(square: KRect, from: f64, sweep: f64, hole: f64) -> vector_tools::Path {
    let center = square.center();
    let r = square.width() / 2.0;
    if sweep > std::f64::consts::TAU - 1e-6 {
        return if hole > 0.0 {
            Shape::Ring {
                rect: square,
                inner: hole,
            }
            .to_path()
        } else {
            Shape::ellipse(square).to_path()
        };
    }
    let at = |angle: f64, radius: f64| {
        Point::new(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        )
    };
    let mut path = BezPath::new();
    path.move_to(at(from, r));
    for el in KArc::new(center, (r, r), from, sweep, 0.0).append_iter(0.05) {
        path.push(el);
    }
    if hole > 0.0 {
        let inner = r * hole;
        path.line_to(at(from + sweep, inner));
        for el in KArc::new(center, (inner, inner), from + sweep, -sweep, 0.0).append_iter(0.05) {
            path.push(el);
        }
    } else {
        path.line_to(center);
    }
    path.close_path();
    vector_tools::Path::from_bez(&path)
}

impl Document {
    /// Draws a chart into `rect` of `format` and the matching box of every
    /// other format. Returns its layers, which make one group.
    pub fn add_chart(
        &mut self,
        chart: &Chart,
        rect: Rect,
        format: FormatId,
        scope: Scope,
        text: &mut TextEngine,
    ) -> Result<Vec<LayerId>, String> {
        chart.check()?;
        let finite = [rect.x, rect.y, rect.w, rect.h]
            .iter()
            .all(|v| v.is_finite());
        if !finite || rect.w < 20.0 || rect.h < 20.0 {
            return Err("The chart needs a box of at least 20 by 20.".into());
        }
        let home_size = self.format(format).ok_or("The format disappeared")?.size();
        let mut lay = |w: f32, h: f32| {
            let mut layout = Layout {
                text: &mut *text,
                parts: Vec::new(),
            };
            match chart.kind {
                ChartKind::Column | ChartKind::Line => layout.upright(chart, w, h),
                ChartKind::Bar => layout.lying(chart, w, h),
                ChartKind::Pie | ChartKind::Donut => layout.round(chart, w, h),
            }
            layout.parts
        };
        let home = lay(rect.w, rect.h);
        // The same parts, in the same order, laid out in each other format.
        let others: Vec<Elsewhere> = self
            .formats
            .iter()
            .filter(|f| f.id != format)
            .map(|f| {
                let (there, _) = adapt(rect, home_size, f.size());
                (f.id, there, lay(there.w, there.h))
            })
            .collect();

        let colors: Vec<Rgba> = if !chart.colors.is_empty() {
            chart.colors.clone()
        } else if self.swatches.len() >= 2 {
            self.swatches.iter().map(|s| s.color).collect()
        } else {
            PALETTE.to_vec()
        };
        let words = chart.text_color.unwrap_or_else(|| {
            let [r, g, b, _] = self.background_of(format);
            let light = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
            if light > 140.0 {
                [30, 30, 30, 255]
            } else {
                [255, 255, 255, 255]
            }
        });
        let scale = unit(home_size);

        let mut made = Vec::new();
        for (k, (part, paint)) in home.into_iter().enumerate() {
            let color = match paint {
                Paint::Data(i) => colors[i % colors.len()],
                Paint::Words => words,
                Paint::Axis => [words[0], words[1], words[2], 90],
            };
            let placed = part.rect.translated(rect.x, rect.y);
            let mut props = Props {
                fill: color,
                ..Props::default()
            };
            let kind = match &part.what {
                What::Box => LayerKind::Rect,
                What::Dot => LayerKind::Ellipse,
                What::Slice(outline) => {
                    props.outline = Some(outline.clone());
                    LayerKind::Path
                }
                What::Line(outline) => {
                    props.outline = Some(outline.clone());
                    props.fill = [color[0], color[1], color[2], 0];
                    props.stroke = color;
                    props.stroke_width = part.size;
                    LayerKind::Path
                }
                What::Text(string, align) => {
                    props.text = string.clone();
                    props.align = *align;
                    props.font_size = part.size;
                    LayerKind::Text
                }
            };
            let id = self.add_layer_here(kind, format, placed, props);
            let Some(layer) = self.layer_mut(id) else {
                continue;
            };
            layer.name = part.name;
            for (f, there, parts) in &others {
                let (Some((other, _)), Some(p)) = (parts.get(k), layer.placements.get_mut(f))
                else {
                    continue;
                };
                p.rect = other.rect.translated(there.x, there.y);
                p.scale = scale * other.size / part.size.max(f32::MIN_POSITIVE);
                if let (What::Line(a), What::Line(b)) | (What::Slice(a), What::Slice(b)) =
                    (&part.what, &other.what)
                    && differs(a, b)
                {
                    p.overrides.set(Value::Outline(Some(b.clone())));
                }
            }
            if scope == Scope::Format {
                self.set_prop(id, format, Scope::All, Value::Visible(false));
                self.set_prop(id, format, Scope::Format, Value::Visible(true));
            }
            made.push(id);
        }
        if made.len() > 1 {
            let group = self.group_layers(&made)?;
            let taken = self
                .groups
                .iter()
                .filter(|g| g.name.starts_with("Chart"))
                .count();
            if let Some(group) = self.groups.iter_mut().find(|g| g.id == group) {
                group.name = match taken {
                    0 => "Chart".into(),
                    n => format!("Chart {}", n + 1),
                };
            }
        }
        Ok(made)
    }
}

/// Whether two unit outlines are visibly different.
fn differs(a: &vector_tools::Path, b: &vector_tools::Path) -> bool {
    let anchors = |p: &vector_tools::Path| {
        p.subpaths
            .iter()
            .flat_map(|s| s.anchors.iter().map(|a| a.pos))
            .collect::<Vec<_>>()
    };
    let (a, b) = (anchors(a), anchors(b));
    a.len() != b.len() || a.iter().zip(&b).any(|(p, q)| p.distance(*q) > 0.002)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};

    fn setup() -> (Document, FormatId, FormatId) {
        let doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        (doc, feed, story)
    }

    fn chart(kind: ChartKind) -> Chart {
        Chart {
            kind,
            data: parse("Jan 12\nFeb 30\nMar 18").unwrap(),
            show_values: true,
            colors: Vec::new(),
            text_color: None,
        }
    }

    fn add(doc: &mut Document, format: FormatId, chart: Chart, scope: Scope) -> Vec<u64> {
        let rect = Rect::new(140.0, 240.0, 800.0, 600.0);
        Command::AddChart { chart, rect }
            .apply(doc, Target { format, scope })
            .unwrap()
    }

    #[test]
    fn lines_are_read_as_names_and_numbers() {
        let read = |s| {
            let d = parse(s).unwrap().remove(0);
            (d.label, d.value, d.shown.unwrap())
        };
        let is = |s, label: &str, value: f64, shown: &str| {
            assert_eq!(read(s), (label.into(), value, shown.into()), "{s}");
        };
        is("Jan 12", "Jan", 12.0, "12");
        is("Jan,12", "Jan", 12.0, "12");
        is("Jan, 12,5", "Jan", 12.5, "12,5");
        is("New York: 1,500.5", "New York", 1500.5, "1,500.5");
        is("Vendas R$ 1.500", "Vendas", 1500.0, "R$ 1.500");
        is("Sim\t42%", "Sim", 42.0, "42%");
        is("2025; 0,125", "2025", 0.125, "0,125");
        is("7", "", 7.0, "7");
        assert!(parse("just words").is_err());
    }

    #[test]
    fn a_column_chart_grows_with_its_numbers_in_every_format() {
        let (mut doc, feed, story) = setup();
        let made = add(&mut doc, feed, chart(ChartKind::Column), Scope::All);
        // An axis, and a column, a value and a name for each of three.
        assert_eq!(made.len(), 10);
        let group = doc.layer(made[0]).unwrap().group;
        assert!(group.is_some());
        assert!(made.iter().all(|&id| doc.layer(id).unwrap().group == group));
        for f in [feed, story] {
            let heights: Vec<f32> = doc
                .layers
                .iter()
                .filter(|l| l.name.ends_with("column"))
                .map(|l| l.placements[&f].rect.h)
                .collect();
            assert!((heights[1] / heights[0] - 2.5).abs() < 0.01, "{heights:?}");
            assert!(heights[2] > heights[0] && heights[2] < heights[1]);
        }
    }

    #[test]
    fn a_pie_stays_round_in_every_format() {
        let (mut doc, feed, story) = setup();
        for kind in [ChartKind::Pie, ChartKind::Donut] {
            let mut one = chart(kind);
            one.data.truncate(1);
            let whole = add(&mut doc, feed, one, Scope::All);
            for f in [feed, story] {
                let r = doc.layer(whole[0]).unwrap().placements[&f].rect;
                assert!((r.w - r.h).abs() < 0.5, "{r:?}");
            }
        }
        let made = add(&mut doc, feed, chart(ChartKind::Pie), Scope::All);
        // A slice, a key and a name for each.
        assert_eq!(made.len(), 9);
    }

    #[test]
    fn a_chart_for_one_format_is_hidden_in_the_others() {
        let (mut doc, feed, story) = setup();
        let made = add(&mut doc, story, chart(ChartKind::Line), Scope::Format);
        for id in made {
            let layer = doc.layer(id).unwrap();
            assert!(layer.props(story).visible);
            assert!(!layer.props(feed).visible);
        }
    }

    #[test]
    fn every_kind_draws_and_bad_numbers_do_not() {
        let (mut doc, feed, _) = setup();
        for kind in [
            ChartKind::Column,
            ChartKind::Bar,
            ChartKind::Line,
            ChartKind::Pie,
            ChartKind::Donut,
        ] {
            let mut many = chart(kind);
            many.data = (0..MAX_ITEMS)
                .map(|i| Datum {
                    label: format!("A rather long name {i}"),
                    value: i as f64,
                    shown: None,
                })
                .collect();
            let made = add(&mut doc, feed, many, Scope::All);
            assert!(made.len() > MAX_ITEMS);
        }
        let mut bad = chart(ChartKind::Pie);
        bad.data[0].value = -1.0;
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        let rect = Rect::new(0.0, 0.0, 500.0, 500.0);
        assert!(
            Command::AddChart { chart: bad, rect }
                .apply(&mut doc, target)
                .is_err()
        );
    }
}
