//! Charts: column, bar, line, pie and donut graphs made from a list of numbers,
//! as ordinary shapes and texts in one group. Each format lays the chart out in
//! its own box, so a pie stays round and the words stay readable.
//!
//! The group keeps the numbers and each layer says which part it is, so that
//! the numbers can be changed later without losing how the parts were styled
//! or nudged.

use crate::model::numbered;
use std::collections::BTreeMap;
use tandem_i18n::{noop, tr, trf};

use serde::{Deserialize, Serialize};
use vector_tools::Shape;
use vector_tools::kurbo::{Arc as KArc, BezPath, Point, Rect as KRect};

use crate::adapt::{adapt, unit};
use crate::geom::Rect;
use crate::groups::GroupId;
use crate::model::{Document, FormatId, Layer, LayerId, LayerKind, Scope};
use crate::outline::split;
use crate::props::{Prop, Props, Rgba, TextAlign, Value};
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
        let value = number(shown).ok_or_else(|| trf!("There is no number in \"{line}\".", line))?;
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
    /// The numbers as lines that `parse` reads back, to change them by typing.
    pub fn lines(&self) -> String {
        let reads = |line: &str, d: &Datum| {
            parse(line)
                .is_ok_and(|p| p.len() == 1 && p[0].label == d.label && p[0].value == d.value)
        };
        let line = |d: &Datum| {
            let written = d.written();
            let spaced = format!("{} {written}", d.label);
            let apart = format!("{}; {written}", d.label);
            if reads(&spaced, d) {
                spaced.trim().to_string()
            } else if reads(&apart, d) {
                apart
            } else {
                format!("{}; {}", d.label, d.value)
            }
        };
        self.data.iter().map(line).collect::<Vec<_>>().join("\n")
    }

    fn check(&self) -> Result<(), String> {
        if self.data.is_empty() {
            return Err(tr("Type at least one number.").into());
        }
        if self.data.len() > MAX_ITEMS {
            return Err(trf!(
                "A chart shows at most {max} numbers.",
                max = MAX_ITEMS
            ));
        }
        if self.data.iter().any(|d| !(0.0..=1e15).contains(&d.value)) {
            return Err(tr("Chart numbers cannot be negative.").into());
        }
        if self.data.iter().all(|d| d.value == 0.0) {
            return Err(tr("At least one number must be above zero.").into());
        }
        if self.kind == ChartKind::Line && self.data.len() < 2 {
            return Err(tr("A line needs at least two numbers.").into());
        }
        Ok(())
    }
}

/// What a chart's group remembers, to draw it again with other numbers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChartData {
    pub chart: Chart,
    /// The box the chart was laid out in, in each format.
    pub boxes: BTreeMap<FormatId, Rect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Axis,
    Line,
    /// The column, bar, point or slice of one number.
    Mark,
    Value,
    Name,
    /// The colour chip beside a name under or beside a pie.
    Chip,
}

const ROLES: [(Role, &str); 6] = [
    (Role::Axis, "axis"),
    (Role::Line, "line"),
    (Role::Mark, "mark"),
    (Role::Value, "value"),
    (Role::Name, "name"),
    (Role::Chip, "chip"),
];

/// Which part of a chart something is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    role: Role,
    item: Option<usize>,
}

impl Key {
    const AXIS: Key = Key {
        role: Role::Axis,
        item: None,
    };
    const LINE: Key = Key {
        role: Role::Line,
        item: None,
    };

    fn of(role: Role, item: usize) -> Key {
        Key {
            role,
            item: Some(item),
        }
    }

    /// The form kept on a layer, such as "value:2".
    fn written(self) -> String {
        let role = ROLES.iter().find(|r| r.0 == self.role).map_or("", |r| r.1);
        match self.item {
            Some(item) => format!("{role}:{item}"),
            None => role.to_string(),
        }
    }

    fn read(text: &str) -> Option<Key> {
        let (role, item) = match text.split_once(':') {
            Some((role, item)) => (role, Some(item.parse().ok()?)),
            None => (text, None),
        };
        let role = ROLES.iter().find(|r| r.1 == role)?.0;
        Some(Key { role, item })
    }
}

/// One shape or text of a chart, in pixels.
struct Part {
    key: Key,
    name: String,
    rect: Rect,
    what: What,
    /// The length that everything else about the part scales with.
    size: f32,
}

impl What {
    fn words(&self) -> Option<String> {
        match self {
            What::Text(words, _) => Some(words.clone()),
            _ => None,
        }
    }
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

    fn push(&mut self, key: Key, name: String, rect: Rect, what: What, size: f32, paint: Paint) {
        self.parts.push((
            Part {
                key,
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
        (key, name): (Key, String),
        words: &str,
        at: (f32, f32),
        w: f32,
        size: f32,
        align: TextAlign,
    ) {
        if !words.is_empty() {
            let rect = Rect::new(at.0, at.1, w, size * 1.2);
            let what = What::Text(words.to_string(), align);
            self.push(key, name, rect, what, size, Paint::Words);
        }
    }

    fn outline(
        &mut self,
        key: Key,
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
            self.push(key, name, rect, what, size, paint);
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
            Key::AXIS,
            tr("Chart axis").into(),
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
            let line = tr("Chart line").into();
            self.outline(Key::LINE, line, &path, width, Paint::Data(0), true);
        }
        for (i, d) in chart.data.iter().enumerate() {
            let x = i as f32 * slot;
            let y = foot - height(d);
            let name = item_name(d, i);
            if chart.kind == ChartKind::Line {
                let dot = base_size * 0.65;
                let rect = Rect::new(x + (slot - dot) / 2.0, y - dot / 2.0, dot, dot);
                self.push(
                    Key::of(Role::Mark, i),
                    trf!("{name} point", name),
                    rect,
                    What::Dot,
                    dot,
                    Paint::Data(0),
                );
            } else {
                let bar = slot * 0.64;
                let rect = Rect::new(x + (slot - bar) / 2.0, y, bar, (foot - y).max(1.0));
                self.push(
                    Key::of(Role::Mark, i),
                    trf!("{name} column", name),
                    rect,
                    What::Box,
                    bar,
                    Paint::Data(0),
                );
            }
            if chart.show_values {
                let above = y - value_size * 1.6;
                self.words(
                    (Key::of(Role::Value, i), trf!("{name} value", name)),
                    &values[i],
                    (x, above),
                    slot,
                    value_size,
                    TextAlign::Center,
                );
            }
            self.words(
                (Key::of(Role::Name, i), trf!("{name} name", name)),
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
                Key::of(Role::Mark, i),
                trf!("{name} bar", name),
                rect,
                What::Box,
                thick,
                Paint::Data(0),
            );
            self.words(
                (Key::of(Role::Name, i), trf!("{name} name", name)),
                &d.label,
                (0.0, middle - label_size * 0.6),
                named + 2.0,
                label_size,
                TextAlign::Right,
            );
            if chart.show_values {
                self.words(
                    (Key::of(Role::Value, i), trf!("{name} value", name)),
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
                    Key::of(Role::Mark, i),
                    trf!("{name} slice", name),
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
                let key = trf!("{name} key", name);
                self.push(
                    Key::of(Role::Chip, i),
                    key,
                    rect,
                    What::Box,
                    chip,
                    Paint::Data(i),
                );
                self.words(
                    (Key::of(Role::Name, i), trf!("{name} name", name)),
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
        numbered(noop("Chart {number}"), i + 1)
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

fn lay(chart: &Chart, text: &mut TextEngine, w: f32, h: f32) -> Vec<(Part, Paint)> {
    let mut layout = Layout {
        text,
        parts: Vec::new(),
    };
    match chart.kind {
        ChartKind::Column | ChartKind::Line => layout.upright(chart, w, h),
        ChartKind::Bar => layout.lying(chart, w, h),
        ChartKind::Pie | ChartKind::Donut => layout.round(chart, w, h),
    }
    layout.parts
}

/// A chart laid out in every format, each in its own box, in format pixels.
struct Drawn {
    boxes: BTreeMap<FormatId, Rect>,
    parts: BTreeMap<FormatId, Vec<(Part, Paint)>>,
}

impl Drawn {
    fn new(chart: &Chart, boxes: BTreeMap<FormatId, Rect>, text: &mut TextEngine) -> Drawn {
        let parts = boxes
            .iter()
            .map(|(&f, r)| {
                let mut parts = lay(chart, text, r.w, r.h);
                for (part, _) in &mut parts {
                    part.rect = part.rect.translated(r.x, r.y);
                }
                (f, parts)
            })
            .collect();
        Drawn { boxes, parts }
    }

    fn find(&self, format: FormatId, key: Key) -> Option<&Part> {
        let parts = self.parts.get(&format)?;
        parts.iter().map(|(p, _)| p).find(|p| p.key == key)
    }

    /// The part in the home format, or in any if that one is gone.
    fn any(&self, home: FormatId, key: Key) -> Option<&Part> {
        self.find(home, key)
            .or_else(|| self.parts.keys().find_map(|&f| self.find(f, key)))
    }

    fn keys(&self, format: FormatId) -> Vec<(Key, Paint)> {
        let parts = self.parts.get(&format).into_iter().flatten();
        parts.map(|(p, paint)| (p.key, *paint)).collect()
    }
}

/// The colours a chart is drawn in.
struct Colors {
    data: Vec<Rgba>,
    words: Rgba,
}

impl Colors {
    fn get(&self, paint: Paint) -> Rgba {
        let [r, g, b, _] = self.words;
        match paint {
            Paint::Data(i) => self.data[i % self.data.len()],
            Paint::Words => self.words,
            Paint::Axis => [r, g, b, 90],
        }
    }
}

/// Puts the content of a part into `props` and says what kind of layer shows it.
fn fill_in(props: &mut Props, part: &Part) -> LayerKind {
    match &part.what {
        What::Box => LayerKind::Rect,
        What::Dot => LayerKind::Ellipse,
        What::Slice(outline) | What::Line(outline) => {
            props.outline = Some(outline.clone());
            LayerKind::Path
        }
        What::Text(string, _) => {
            props.text = string.clone();
            LayerKind::Text
        }
    }
}

/// Gives the other formats' outlines where they differ from the shared one.
fn set_outlines(layer: &mut Layer, key: Key, drawn: &Drawn) {
    let Some(shared) = layer.shared.outline.clone() else {
        return;
    };
    for (f, p) in layer.placements.iter_mut() {
        p.overrides.clear(Prop::Outline);
        if let Some(Part {
            what: What::Line(own) | What::Slice(own),
            ..
        }) = drawn.find(*f, key)
            && differs(&shared, own)
        {
            p.overrides.set(Value::Outline(Some(own.clone())));
        }
    }
}

/// The new place of each old item: the one with the same name, or else the one
/// in the same position.
fn follow(old: &[Datum], new: &[Datum]) -> Vec<Option<usize>> {
    let mut taken = vec![false; new.len()];
    let mut to: Vec<Option<usize>> = old
        .iter()
        .map(|o| {
            let same = (0..new.len())
                .find(|&i| !taken[i] && !o.label.is_empty() && new[i].label == o.label)?;
            taken[same] = true;
            Some(same)
        })
        .collect();
    for (i, to) in to.iter_mut().enumerate() {
        if to.is_none() && taken.get(i) == Some(&false) {
            taken[i] = true;
            *to = Some(i);
        }
    }
    to
}

fn median(mut values: Vec<f32>) -> Option<f32> {
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied()
}

/// Where the box of a chart is now, told from where its shapes are: `pairs`
/// holds where each was put in the box `was` and where it is. Medians, so that
/// a shape nudged on its own does not move the rest.
fn moved(was: Rect, pairs: &[(Rect, Rect)]) -> Rect {
    let scale = |side: fn(&Rect) -> f32| {
        let ratios = pairs
            .iter()
            .filter(|(e, _)| side(e) > 4.0)
            .map(|(e, a)| side(a) / side(e))
            .collect();
        median(ratios).filter(|s| *s > 0.01).unwrap_or(1.0)
    };
    let (sx, sy) = (scale(|r| r.w), scale(|r| r.h));
    let x = median(
        pairs
            .iter()
            .map(|(e, a)| a.x - (e.x - was.x) * sx)
            .collect(),
    );
    let y = median(
        pairs
            .iter()
            .map(|(e, a)| a.y - (e.y - was.y) * sy)
            .collect(),
    );
    Rect::new(
        x.unwrap_or(was.x),
        y.unwrap_or(was.y),
        was.w * sx,
        was.h * sy,
    )
}

impl Document {
    fn chart_colors(&self, chart: &Chart, format: FormatId) -> Colors {
        let data = if !chart.colors.is_empty() {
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
        Colors { data, words }
    }

    /// Adds the layer for one part, plainly styled, on top of the stack.
    fn add_part(
        &mut self,
        home: FormatId,
        key: Key,
        color: Rgba,
        drawn: &Drawn,
    ) -> Option<LayerId> {
        let part = drawn.find(home, key)?;
        let mut props = Props {
            fill: color,
            ..Props::default()
        };
        let kind = fill_in(&mut props, part);
        match &part.what {
            What::Line(_) => {
                props.fill = [color[0], color[1], color[2], 0];
                props.stroke = color;
                props.stroke_width = part.size;
            }
            What::Text(_, align) => {
                props.align = *align;
                props.font_size = part.size;
            }
            _ => {}
        }
        let scale = unit(self.format(home)?.size());
        let id = self.add_layer_here(kind, home, part.rect, props);
        let layer = self.layer_mut(id)?;
        layer.name = part.name.clone();
        layer.chart_part = Some(key.written());
        for (f, p) in layer.placements.iter_mut() {
            if let Some(there) = drawn.find(*f, key) {
                p.rect = there.rect;
                p.scale = scale * there.size / part.size.max(f32::MIN_POSITIVE);
            }
        }
        set_outlines(layer, key, drawn);
        Some(id)
    }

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
            return Err(tr("The chart needs a box of at least 20 by 20.").into());
        }
        let home_size = self
            .format(format)
            .ok_or(tr("The format disappeared"))?
            .size();
        let boxes = self
            .formats
            .iter()
            .map(|f| {
                let there = if f.id == format {
                    rect
                } else {
                    adapt(rect, home_size, f.size()).0
                };
                (f.id, there)
            })
            .collect();
        let drawn = Drawn::new(chart, boxes, text);
        let colors = self.chart_colors(chart, format);

        let mut made = Vec::new();
        for (key, paint) in drawn.keys(format) {
            let Some(id) = self.add_part(format, key, colors.get(paint), &drawn) else {
                continue;
            };
            if scope == Scope::Format {
                self.set_prop(id, format, Scope::All, Value::Visible(false));
                self.set_prop(id, format, Scope::Format, Value::Visible(true));
            }
            made.push(id);
        }
        // A chart has at least two parts, as its group needs.
        let group = self.group_layers(&made)?;
        let taken = self
            .groups
            .iter()
            .filter(|g| g.name.starts_with(tr("Chart")))
            .count();
        if let Some(group) = self.groups.iter_mut().find(|g| g.id == group) {
            group.name = match taken {
                0 => tr("Chart").into(),
                n => numbered(noop("Chart {number}"), n + 1),
            };
            group.chart = Some(Box::new(ChartData {
                chart: chart.clone(),
                boxes: drawn.boxes,
            }));
        }
        Ok(made)
    }

    /// Lays the other formats out again around a new chart, as is done for any
    /// new layer. Where one was arranged by hand the chart stays in its box.
    /// Not part of [`Document::add_chart`], whose caller holds the text engine
    /// that layout needs.
    pub(crate) fn make_room_for_chart(&mut self, made: &[LayerId], home: FormatId) {
        let Some(group) = made.first().and_then(|&id| self.chart_of(id)) else {
            return;
        };
        for format in self.formats.clone() {
            if format.id == home || !self.make_room(made, home, &format) {
                continue;
            }
            // The whole chart moved and scaled as one, so it keeps the shape
            // it has at home.
            let mut pairs = Vec::new();
            for &id in made {
                let Some(layer) = self.layer_mut(id) else {
                    continue;
                };
                let text = layer.kind == LayerKind::Text;
                let there = layer.placements.get(&home).map(|p| p.rect);
                let Some(p) = layer.placements.get_mut(&format.id) else {
                    continue;
                };
                p.overrides.clear(Prop::Outline);
                if let Some(there) = there.filter(|_| !text) {
                    pairs.push((there, p.rect));
                }
            }
            if let Some(data) = self
                .groups
                .iter_mut()
                .find(|g| g.id == group)
                .and_then(|g| g.chart.as_mut())
                && let Some(&was) = data.boxes.get(&home)
            {
                data.boxes.insert(format.id, moved(was, &pairs));
            }
        }
    }

    /// The chart group that `layer` belongs to, if it is in one.
    pub fn chart_of(&self, layer: LayerId) -> Option<GroupId> {
        self.group_path(layer)
            .into_iter()
            .rev()
            .find(|&g| self.group(g).is_some_and(|g| g.chart.is_some()))
    }

    /// Draws a chart again with other numbers or as another kind, where it now
    /// is in each format. Parts that stay keep their styling, and how far each
    /// was nudged; parts that were deleted stay deleted. Returns its layers.
    pub fn edit_chart(
        &mut self,
        group: GroupId,
        chart: &Chart,
        text: &mut TextEngine,
    ) -> Result<Vec<LayerId>, String> {
        chart.check()?;
        let data = self
            .group(group)
            .and_then(|g| g.chart.clone())
            .ok_or(tr("That is not a chart."))?;
        let members = self.group_members(group);
        let mut parts: Vec<(LayerId, Key)> = Vec::new();
        for &id in &members {
            let Some(layer) = self.layer(id) else {
                continue;
            };
            let Some(key) = layer.chart_part.as_deref().and_then(Key::read) else {
                continue;
            };
            if layer.locked {
                return Err(trf!("{name} is locked.", name = layer.name));
            }
            if layer.link.is_some() {
                return Err(tr("Detach the chart from its symbol first.").into());
            }
            parts.push((id, key));
        }
        let home = parts
            .first()
            .and_then(|&(id, _)| self.layer(id))
            .map(|l| l.home)
            .filter(|&f| self.format(f).is_some())
            .or_else(|| self.formats.first().map(|f| f.id))
            .ok_or(tr("There is no format to draw in."))?;
        if parts.is_empty() {
            return Err(tr("The chart has lost its parts.").into());
        }

        // Where the chart is now in each format.
        let known = data
            .boxes
            .iter()
            .find_map(|(&f, &r)| Some((r, self.format(f)?.size())));
        let mut boxes = BTreeMap::new();
        for format in &self.formats {
            let was = match (data.boxes.get(&format.id), known) {
                (Some(&r), _) => r,
                (None, Some((r, size))) => adapt(r, size, format.size()).0,
                (None, None) => Rect::new(0.0, 0.0, 800.0, 600.0),
            };
            let expected = lay(&data.chart, text, was.w, was.h);
            let pairs: Vec<(Rect, Rect)> = parts
                .iter()
                .filter_map(|&(id, key)| {
                    let (part, _) = expected.iter().find(|(p, _)| p.key == key)?;
                    let actual = self.layer(id)?.placements.get(&format.id)?.rect;
                    (!matches!(part.what, What::Text(..)))
                        .then(|| (part.rect.translated(was.x, was.y), actual))
                })
                .collect();
            boxes.insert(format.id, moved(was, &pairs));
        }
        let before = Drawn::new(&data.chart, boxes.clone(), text);
        let after = Drawn::new(chart, boxes, text);

        let items = follow(&data.chart.data, &chart.data);
        // Where an old part goes.
        let onward = |key: Key| match key.item {
            None => Some(key),
            Some(i) => items
                .get(i)
                .copied()
                .flatten()
                .map(|item| Key::of(key.role, item)),
        };
        let round = |c: &Chart| matches!(c.kind, ChartKind::Pie | ChartKind::Donut);
        let recolor = data.chart.colors != chart.colors || round(&data.chart) != round(chart);
        let reword = data.chart.text_color != chart.text_color;
        let colors = self.chart_colors(chart, home);
        let old_keys = before.keys(home);
        let new_keys = after.keys(home);

        let mut kept: Vec<LayerId> = Vec::new();
        let mut added: Vec<LayerId> = Vec::new();
        for &(key, paint) in &new_keys {
            let old = old_keys.iter().find(|k| onward(k.0) == Some(key));
            if let Some(&(old, _)) = old {
                // A part that was deleted by hand stays deleted.
                let Some(&(id, _)) = parts.iter().find(|p| p.1 == old) else {
                    continue;
                };
                self.redraw_part(id, old, key, &before, &after);
                let recolored = match paint {
                    Paint::Data(_) => recolor,
                    Paint::Words | Paint::Axis => reword,
                };
                if recolored {
                    self.paint_part(id, colors.get(paint));
                }
                kept.push(id);
                continue;
            }
            // A new part takes the look of one that does the same job.
            let like = parts
                .iter()
                .find(|p| p.1.role == key.role)
                .and_then(|&(id, k)| Some((self.layer(id)?.clone(), k)));
            let Some(id) = self.add_part(home, key, colors.get(paint), &after) else {
                continue;
            };
            if let Some((like, like_key)) = like {
                self.take_look(id, &like, like_key, &before);
                // Each slice has its own colour.
                if round(chart) && matches!(paint, Paint::Data(_)) {
                    self.paint_part(id, colors.get(paint));
                }
            }
            added.push(id);
        }

        // Parts with no place in the new chart. Copies of one that stays are
        // left as they are.
        let gone: Vec<LayerId> = parts
            .iter()
            .filter(|(_, key)| onward(*key).is_none_or(|k| !new_keys.iter().any(|n| n.0 == k)))
            .map(|p| p.0)
            .collect();
        // New parts go on top of the chart, not on top of the whole design.
        let new_layers = self.layers.split_off(self.layers.len() - added.len());
        let top = self
            .layers
            .iter()
            .rposition(|l| members.contains(&l.id))
            .ok_or(tr("The chart has lost its parts."))?;
        self.layers.splice(
            top + 1..top + 1,
            new_layers.into_iter().map(|mut l| {
                l.group = Some(group);
                l
            }),
        );
        self.layers.retain(|l| !gone.contains(&l.id));
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == group) {
            g.chart = Some(Box::new(ChartData {
                chart: chart.clone(),
                boxes: after.boxes,
            }));
        }
        kept.extend(added);
        Ok(kept)
    }

    /// Moves a part from where `before` had it to where `after` has it, keeping
    /// how far from there it had been nudged or resized.
    fn redraw_part(&mut self, id: LayerId, old: Key, new: Key, before: &Drawn, after: &Drawn) {
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        for (f, p) in layer.placements.iter_mut() {
            let (Some(a), Some(b)) = (before.find(*f, old), after.find(*f, new)) else {
                continue;
            };
            // A text takes its height from its lines.
            let taller = if matches!(b.what, What::Text(..)) {
                0.0
            } else {
                p.rect.h - a.rect.h
            };
            p.rect = Rect::new(
                b.rect.x + p.rect.x - a.rect.x,
                b.rect.y + p.rect.y - a.rect.y,
                (b.rect.w + p.rect.w - a.rect.w).max(1.0),
                (b.rect.h + taller).max(1.0),
            );
            p.scale *= b.size / a.size.max(f32::MIN_POSITIVE);
        }
        let Some(part) = after.any(layer.home, new) else {
            return;
        };
        let was = before.any(layer.home, old);
        if was.is_some_and(|w| w.name == layer.name) {
            layer.name = part.name.clone();
        }
        // Words changed by hand stay unless the number or name itself changed.
        if let Some(words) = part.what.words() {
            if was.and_then(|w| w.what.words()) != Some(words.clone()) {
                layer.shared.text = words;
                layer.shared.runs.clear();
                for p in layer.placements.values_mut() {
                    p.overrides.clear(Prop::Text);
                    p.overrides.clear(Prop::Runs);
                }
            }
        } else {
            layer.shared.outline = None;
            layer.kind = fill_in(&mut layer.shared, part);
        }
        layer.chart_part = Some(new.written());
        set_outlines(layer, new, after);
    }

    fn paint_part(&mut self, id: LayerId, color: Rgba) {
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        if layer.chart_part.as_deref().and_then(Key::read) == Some(Key::LINE) {
            layer.shared.stroke = color;
        } else {
            layer.shared.fill = color;
        }
        for p in layer.placements.values_mut() {
            p.overrides.clear(Prop::Fill);
            p.overrides.clear(Prop::Stroke);
        }
    }

    /// Styles a new part like `like`, keeping its own content and place.
    fn take_look(&mut self, id: LayerId, like: &Layer, like_key: Key, before: &Drawn) {
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        let own = std::mem::replace(&mut layer.shared, like.shared.clone());
        layer.shared.text = own.text;
        layer.shared.runs = own.runs;
        layer.shared.outline = own.outline;
        for (f, p) in layer.placements.iter_mut() {
            let Some(other) = like.placements.get(f) else {
                continue;
            };
            let outline = p.overrides.outline.take();
            p.overrides = other.overrides.clone();
            p.overrides.outline = outline;
            p.overrides.text = None;
            p.overrides.runs = None;
            // Text made bigger or smaller by hand stays so.
            if layer.kind == LayerKind::Text
                && let Some(part) = before.find(*f, like_key)
            {
                let by_hand = other.scale * like.shared.font_size / part.size.max(1.0);
                p.scale *= by_hand * own.font_size / like.shared.font_size.max(1.0);
            }
        }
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
    fn numbers_read_back_from_their_lines() {
        let mut chart = with(
            ChartKind::Bar,
            "Jan 12\nNew York: 1,500.5\nVendas R$ 1.500\n2025; 40\n7",
        );
        chart.data.push(Datum {
            label: "Area 51".into(),
            value: 2.5,
            shown: Some("two and a half".into()),
        });
        let back = parse(&chart.lines()).unwrap();
        let read = |d: &[Datum]| {
            d.iter()
                .map(|d| (d.label.clone(), d.value))
                .collect::<Vec<_>>()
        };
        assert_eq!(read(&back), read(&chart.data));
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

    fn edit(doc: &mut Document, format: FormatId, id: u64, chart: Chart) -> Vec<u64> {
        let group = doc.chart_of(id).unwrap();
        let target = Target {
            format,
            scope: Scope::All,
        };
        Command::EditChart { group, chart }
            .apply(doc, target)
            .unwrap()
    }

    fn with(kind: ChartKind, numbers: &str) -> Chart {
        Chart {
            data: parse(numbers).unwrap(),
            ..chart(kind)
        }
    }

    fn named<'a>(doc: &'a Document, name: &str) -> &'a Layer {
        doc.layers.iter().find(|l| l.name == name).unwrap()
    }

    fn close(a: Rect, b: Rect) -> bool {
        (a.x - b.x).abs() < 0.1
            && (a.y - b.y).abs() < 0.1
            && (a.w - b.w).abs() < 0.1
            && (a.h - b.h).abs() < 0.1
    }

    #[test]
    fn editing_with_the_same_numbers_changes_nothing() {
        let (mut doc, feed, _) = setup();
        for kind in [ChartKind::Column, ChartKind::Line, ChartKind::Donut] {
            let made = add(&mut doc, feed, chart(kind), Scope::All);
            let before = doc.layers.clone();
            let after = edit(&mut doc, feed, made[0], chart(kind));
            assert_eq!(after, made);
            for (a, b) in before.iter().zip(&doc.layers) {
                assert_eq!(a.shared, b.shared, "{}", a.name);
                for (f, p) in &a.placements {
                    let q = &b.placements[f];
                    assert!(close(p.rect, q.rect), "{}: {p:?} {q:?}", a.name);
                    assert!((p.scale - q.scale).abs() < 0.001, "{}", a.name);
                }
            }
        }
    }

    #[test]
    fn new_numbers_keep_the_styling_and_the_nudges() {
        let (mut doc, feed, story) = setup();
        let made = add(&mut doc, feed, chart(ChartKind::Column), Scope::All);
        let red = [200, 0, 0, 255];
        let bar = named(&doc, "Feb column").id;
        doc.layer_mut(bar).unwrap().shared.fill = red;
        let label = named(&doc, "Mar value").id;
        let was = doc.layer(label).unwrap().placements[&story].rect;
        let p = doc.layer_mut(label).unwrap().placements.get_mut(&story);
        p.unwrap().rect.x += 25.0;
        let axis = named(&doc, "Chart axis").id;
        doc.layers.retain(|l| l.id != axis);

        // February moves to the front and doubles; March stays.
        let numbers = with(ChartKind::Column, "Feb 60\nJan 12\nMar 18\nApr 6");
        edit(&mut doc, feed, made[1], numbers);

        assert_eq!(doc.layer(bar).unwrap().shared.fill, red);
        let jan = named(&doc, "Jan column").placements[&feed].rect;
        let feb = doc.layer(bar).unwrap().placements[&feed].rect;
        assert!((feb.h / jan.h - 5.0).abs() < 0.01 && feb.x < jan.x);
        let now = doc.layer(label).unwrap().placements[&story].rect;
        let unmoved = named(&doc, "Mar column").placements[&story].rect;
        let centred = unmoved.x + unmoved.w / 2.0 - now.w / 2.0;
        assert!((now.x - centred - 25.0).abs() < 1.0, "{was:?} {now:?}");
        // The axis that was deleted stays deleted, and April joins the group.
        assert!(!doc.layers.iter().any(|l| l.name == "Chart axis"));
        let april = named(&doc, "Apr column");
        assert_eq!(doc.chart_of(april.id), doc.chart_of(bar));
        assert_eq!(doc.layers.len(), 12);
    }

    #[test]
    fn a_chart_that_was_moved_is_redrawn_where_it_is() {
        let (mut doc, feed, story) = setup();
        let made = add(&mut doc, feed, chart(ChartKind::Bar), Scope::All);
        for &id in &made {
            let p = doc.layer_mut(id).unwrap().placements.get_mut(&story);
            let p = p.unwrap();
            p.rect = p.rect.translated(30.0, -200.0);
        }
        let bar = named(&doc, "Jan bar").id;
        let was = doc.layer(bar).unwrap().placements[&story].rect;
        edit(&mut doc, feed, bar, chart(ChartKind::Bar));
        assert!(close(doc.layer(bar).unwrap().placements[&story].rect, was));
    }

    #[test]
    fn removed_numbers_go_and_the_kind_can_change() {
        let (mut doc, feed, story) = setup();
        let made = add(&mut doc, feed, chart(ChartKind::Column), Scope::All);
        let after = edit(
            &mut doc,
            feed,
            made[0],
            with(ChartKind::Pie, "Jan 1\nMar 3"),
        );
        // A slice, a key and a name for each.
        assert_eq!(after.len(), 6);
        assert_eq!(doc.layers.len(), 6);
        let slices: Vec<&Layer> = after
            .iter()
            .map(|&id| doc.layer(id).unwrap())
            .filter(|l| l.kind == LayerKind::Path)
            .collect();
        assert_eq!(slices.len(), 2);
        assert_ne!(slices[0].shared.fill, slices[1].shared.fill);
        for f in [feed, story] {
            let r = slices[1].placements[&f].rect;
            assert!(r.w > 0.0 && r.h > 0.0);
        }
        // And back to columns, all of one colour again.
        edit(&mut doc, feed, after[0], chart(ChartKind::Column));
        let fills: Vec<Rgba> = doc
            .layers
            .iter()
            .filter(|l| l.name.ends_with("column"))
            .map(|l| l.shared.fill)
            .collect();
        assert_eq!(fills, [PALETTE[0]; 3]);
    }

    #[test]
    fn a_copy_of_a_chart_is_edited_on_its_own() {
        let (mut doc, feed, _) = setup();
        let made = add(&mut doc, feed, chart(ChartKind::Column), Scope::All);
        let clip = doc.copy(&made);
        let copies = doc.paste(&clip, 40.0);
        assert_ne!(doc.chart_of(copies[0]), doc.chart_of(made[0]));
        let height = |doc: &Document, ids: &[u64]| {
            ids.iter()
                .map(|&id| doc.layer(id).unwrap())
                .find(|l| l.name.starts_with("Jan column"))
                .map(|l| l.placements[&feed].rect.h)
                .unwrap()
        };
        let original = height(&doc, &made);
        let after = edit(
            &mut doc,
            feed,
            copies[0],
            with(ChartKind::Column, "Jan 30\nFeb 30"),
        );
        assert!(height(&doc, &after) > original * 2.0);
        assert_eq!(height(&doc, &made), original);
    }
}
