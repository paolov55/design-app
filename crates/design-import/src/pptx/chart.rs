//! A PowerPoint chart, drawn as shapes and texts from the numbers the file
//! keeps with it.
//!
//! Columns, bars, lines, areas, pies, doughnuts, scatters, bubbles and radars
//! are drawn, close to how PowerPoint lays them out. The result is ordinary
//! artwork: its numbers can no longer be edited.

mod draw;

use std::collections::HashMap;

use super::paint::{Fill, Palette};
use super::xml::{self, Node};
use crate::types::*;

/// More series or points than this are left out: they would not be told apart.
const MAX_SERIES: usize = 24;
const MAX_POINTS: usize = 200;
/// Pixels in a typographic point.
const PT: f64 = 4.0 / 3.0;

pub(super) use draw::draw;

/// One piece of a drawn chart, in the chart's own pixels.
pub(super) enum Part {
    Shape {
        name: String,
        geometry: Geometry,
        fill: Option<Paint>,
        stroke: Option<Stroke>,
    },
    Words {
        text: String,
        area: Rect,
        align: TextAlign,
        /// Clockwise, around the middle of `area`, in radians.
        turn: f64,
        style: TextStyle,
        anchor: TextAnchor,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Column,
    Bar,
    Line,
    Area,
    Pie,
    Doughnut,
    Scatter,
    Bubble,
    Radar,
}

impl Kind {
    /// Drawn against a category and a value axis.
    fn upright(self) -> bool {
        matches!(self, Kind::Column | Kind::Line | Kind::Area)
    }

    fn round(self) -> bool {
        matches!(self, Kind::Pie | Kind::Doughnut)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Side,
    Stacked,
    Percent,
}

struct Series<'a> {
    name: String,
    index: usize,
    categories: Vec<String>,
    /// For scatters and bubbles, where each point is along the bottom.
    across: Vec<Option<f64>>,
    values: Vec<Option<f64>>,
    sizes: Vec<Option<f64>>,
    /// How the numbers are written in the file.
    format: String,
    node: Node<'a>,
    /// Points dressed on their own.
    points: HashMap<usize, Node<'a>>,
}

struct Plot<'a> {
    kind: Kind,
    grouping: Grouping,
    node: Node<'a>,
    series: Vec<Series<'a>>,
    axes: Vec<String>,
}

/// The kind of chart an element of the plot area draws, if it is one.
fn kind_of(node: Node<'_>) -> Option<Kind> {
    let sideways = || xml::child(node, "barDir").and_then(val) == Some("bar");
    Some(match node.tag_name().name() {
        "barChart" | "bar3DChart" if sideways() => Kind::Bar,
        "barChart" | "bar3DChart" => Kind::Column,
        "lineChart" | "line3DChart" => Kind::Line,
        "areaChart" | "area3DChart" => Kind::Area,
        "pieChart" | "pie3DChart" | "ofPieChart" => Kind::Pie,
        "doughnutChart" => Kind::Doughnut,
        "scatterChart" => Kind::Scatter,
        "bubbleChart" => Kind::Bubble,
        "radarChart" => Kind::Radar,
        _ => return None,
    })
}

fn val<'a>(node: Node<'a>) -> Option<&'a str> {
    xml::attr(node, "val")
}

/// The value of a child such as `<c:gapWidth val="150"/>`.
fn setting<'a>(node: Node<'a>, name: &str) -> Option<&'a str> {
    xml::child(node, name).and_then(val)
}

fn amount(node: Node<'_>, name: &str) -> Option<f64> {
    setting(node, name)?
        .trim()
        .trim_end_matches('%')
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite() && v.abs() < 1e15)
}

/// Whether an on-off child is there and on. Written bare, it is on.
fn on(node: Node<'_>, name: &str) -> bool {
    xml::child(node, name).is_some_and(|n| val(n).is_none_or(xml::flag))
}

/// The values kept with a reference to the chart's sheet, in their places.
fn cached(node: Option<Node<'_>>) -> (Vec<Option<String>>, String) {
    let Some(node) = node else {
        return (Vec::new(), String::new());
    };
    let Some(cache) = node.descendants().find(|n| {
        matches!(
            n.tag_name().name(),
            "strCache" | "numCache" | "strLit" | "numLit" | "multiLvlStrCache"
        )
    }) else {
        return (Vec::new(), String::new());
    };
    let format = xml::child(cache, "formatCode")
        .and_then(|n| n.text())
        .unwrap_or_default()
        .to_string();
    // Categories in levels keep the innermost one first.
    let list = xml::child(cache, "lvl").unwrap_or(cache);
    let count = amount(cache, "ptCount").unwrap_or(0.0).max(0.0) as usize;
    let mut out = vec![None; count.min(MAX_POINTS)];
    for point in xml::elements(list).filter(|n| n.tag_name().name() == "pt") {
        let Some(at) = xml::number(point, "idx").map(|v| v.max(0.0) as usize) else {
            continue;
        };
        if at >= MAX_POINTS {
            continue;
        }
        if at >= out.len() {
            out.resize(at + 1, None);
        }
        out[at] = xml::child(point, "v")
            .and_then(|v| v.text())
            .map(str::to_string);
    }
    (out, format)
}

fn numbers(texts: &[Option<String>]) -> Vec<Option<f64>> {
    texts
        .iter()
        .map(|t| {
            t.as_ref()?
                .trim()
                .parse()
                .ok()
                .filter(|v: &f64| v.is_finite() && v.abs() < 1e15)
        })
        .collect()
}

fn series<'a>(node: Node<'a>, order: usize) -> Series<'a> {
    let text = xml::child(node, "tx");
    let (names, _) = cached(text);
    let name = names
        .into_iter()
        .flatten()
        .next()
        .or_else(|| {
            let v = xml::child(text?, "v")?.text()?;
            Some(v.to_string())
        })
        .unwrap_or_default();
    let (categories, category_format) = cached(xml::child(node, "cat"));
    let (across, _) = cached(xml::child(node, "xVal"));
    let (values, format) = cached(xml::child(node, "val").or_else(|| xml::child(node, "yVal")));
    let (sizes, _) = cached(xml::child(node, "bubbleSize"));
    let categories = categories
        .into_iter()
        .map(|c| {
            let c = c.unwrap_or_default();
            match c.parse::<f64>() {
                Ok(n) if is_date(&category_format) => date(n),
                Ok(n) => written(n, &category_format),
                Err(_) => c,
            }
        })
        .collect();
    let points = xml::elements(node)
        .filter(|n| n.tag_name().name() == "dPt")
        .take(MAX_POINTS)
        .filter_map(|p| Some((amount(p, "idx")?.max(0.0) as usize, p)))
        .collect();
    Series {
        name,
        index: amount(node, "idx").map_or(order, |v| v.max(0.0) as usize),
        categories,
        across: numbers(&across),
        values: numbers(&values),
        sizes: numbers(&sizes),
        format,
        node,
        points,
    }
}

fn is_date(format: &str) -> bool {
    let f = format.to_ascii_lowercase();
    !f.contains('[') && (f.contains('y') || (f.contains('d') && f.contains('m')))
}

/// A day counted from the end of 1899, as sheets keep dates.
fn date(serial: f64) -> String {
    // Days since 1970-01-01, then the civil calendar from them.
    let z = serial.clamp(0.0, 3_000_000.0) as i64 - 25569 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{month}/{day}/{year}")
}

/// A number as the sheet's format writes it, for the common formats.
fn written(value: f64, format: &str) -> String {
    let format = format.split(';').next().unwrap_or_default();
    let percent = format.contains('%');
    let value = if percent { value * 100.0 } else { value };
    let general = format.is_empty() || format.eq_ignore_ascii_case("general");
    let decimals = format.split_once('.').map_or(0, |(_, after)| {
        after.chars().take_while(|c| matches!(c, '0' | '#')).count()
    });
    let mut text = if general && !percent {
        let text = format!("{value:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        format!("{value:.*}", decimals.min(6))
    };
    if format.contains("#,#") || format.contains("#,0") {
        let (sign, rest) = text.split_at(usize::from(text.starts_with('-')));
        let (whole, part) = rest.split_at(rest.find('.').unwrap_or(rest.len()));
        let mut grouped = String::new();
        for (i, c) in whole.chars().enumerate() {
            if i > 0 && (whole.len() - i) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(c);
        }
        text = format!("{sign}{grouped}{part}");
    }
    if percent {
        text.push('%');
    } else if !format.contains("[$-")
        && let Some(money) = ["R$", "$", "€", "£"].iter().find(|m| format.contains(**m))
    {
        // "[$-409]" names a language, not a currency.
        let (sign, rest) = text.split_at(usize::from(text.starts_with('-')));
        text = format!("{sign}{money}{rest}");
    }
    text
}

/// How the words of one part of a chart are written.
#[derive(Clone)]
struct Font {
    family: String,
    size: f64,
    color: Color,
    bold: bool,
}

impl Font {
    /// These letters with what `node`'s text properties change.
    fn with(&self, node: Option<Node<'_>>, palette: Palette<'_>) -> Font {
        let mut font = self.clone();
        let Some(text) = node.and_then(|n| xml::child(n, "txPr").or_else(|| xml::child(n, "rich")))
        else {
            return font;
        };
        // What the paragraph says, then what its first words say.
        let first = |name: &str| text.descendants().find(|n| n.tag_name().name() == name);
        for properties in [first("defRPr"), first("rPr")].into_iter().flatten() {
            font.change(properties, palette);
        }
        font
    }

    fn change(&mut self, properties: Node<'_>, palette: Palette<'_>) {
        let font = self;
        if let Some(size) = xml::number(properties, "sz") {
            font.size = (size / 100.0 * PT).clamp(1.0, 500.0);
        }
        if let Some(bold) = xml::attr(properties, "b") {
            font.bold = xml::flag(bold);
        }
        if let Some(Fill::Solid(color)) = palette.fill(properties) {
            font.color = color;
        }
        if let Some(face) = xml::child(properties, "latin").and_then(|l| xml::attr(l, "typeface")) {
            font.family = match face {
                "+mn-lt" => palette.theme.minor_font.clone(),
                "+mj-lt" => palette.theme.major_font.clone(),
                other => other.into(),
            };
        }
    }

    /// About how wide a line of these letters is.
    fn width(&self, text: &str) -> f64 {
        text.chars().count() as f64 * self.size * if self.bold { 0.58 } else { 0.54 }
    }

    fn height(&self) -> f64 {
        self.size * 1.25
    }

    fn style(&self) -> TextStyle {
        TextStyle {
            font_family: self.family.clone(),
            postscript_name: None,
            size: self.size,
            weight: if self.bold { 700 } else { 400 },
            italic: false,
            color: Some(self.color),
            stroke: None,
            letter_spacing: 0.0,
            underline: false,
            strikethrough: false,
            rise: 0.0,
            small_caps: false,
            no_ligatures: false,
        }
    }
}

/// Steps for an axis from `low` to `high`: its two ends and the size of a step.
fn scale(low: f64, high: f64, steps: f64) -> (f64, f64, f64) {
    let (low, high) = if high - low > 1e-12 {
        (low, high)
    } else if high == 0.0 {
        (0.0, 1.0)
    } else {
        (low.min(0.0), high.max(0.0))
    };
    let rough = (high - low) / steps.max(1.0);
    let magnitude = 10f64.powf(rough.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .iter()
        .map(|m| m * magnitude)
        .find(|s| *s >= rough * 0.999)
        .unwrap_or(magnitude * 10.0);
    let first = (low / step).floor() * step;
    // Room above the tallest, unless it stops on a step of its own.
    let last = ((high + (high - low) * 0.03) / step).ceil() * step;
    (first, last.max(first + step), step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_the_sheet_says() {
        assert_eq!(written(8.200000000000001, "General"), "8.2");
        assert_eq!(written(0.25, "0%"), "25%");
        assert_eq!(written(1234567.5, "#,##0.00"), "1,234,567.50");
        assert_eq!(written(-1500.0, "\"$\"#,##0"), "-$1,500");
        assert_eq!(date(45658.0), "1/1/2025");
    }

    #[test]
    fn an_axis_ends_on_round_steps() {
        assert_eq!(scale(0.0, 8.2, 5.0), (0.0, 10.0, 2.0));
        assert!((scale(0.0, 0.0, 5.0).1 - 1.2).abs() < 1e-9);
        assert_eq!(scale(-3.0, 7.0, 5.0), (-4.0, 8.0, 2.0));
    }
}
