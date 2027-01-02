//! Where each piece of a chart goes.

use std::f64::consts::{PI, TAU};

use tandem_i18n::tr;

use super::super::paint::{Fill, Palette};
use super::super::xml::{self, Node};
use super::{
    Font, Grouping, Kind, MAX_SERIES, PT, Part, Plot, Series, amount, cached, kind_of, on, scale,
    series, setting, val, written,
};
use crate::types::*;

/// The gray of axes and gridlines the file does not color.
const LINE: Color = Color::rgb(137, 137, 137);

struct Sheet<'p> {
    /// The whole chart's width and height.
    size: (f64, f64),
    palette: Palette<'p>,
    font: Font,
    /// For a style of one color in shades: the theme color (0 for gray) and
    /// how many shades.
    shades: Option<(usize, usize)>,
    parts: Vec<Part>,
}

/// An entry of the legend: its name and how its mark is painted.
type Entry = (String, Option<Paint>, Option<Stroke>);

/// An axis as the file sets it up.
#[derive(Clone, Copy)]
struct Axis<'a> {
    node: Option<Node<'a>>,
}

impl<'a> Axis<'a> {
    fn child(&self, name: &str) -> Option<Node<'a>> {
        xml::child(self.node?, name)
    }

    fn shown(&self) -> bool {
        self.node.is_some_and(|n| !on(n, "delete"))
    }

    fn labelled(&self) -> bool {
        self.shown() && self.node.and_then(|n| setting(n, "tickLblPos")) != Some("none")
    }

    fn scaling(&self, name: &str) -> Option<f64> {
        amount(self.child("scaling")?, name)
    }

    fn reversed(&self) -> bool {
        self.child("scaling")
            .and_then(|s| setting(s, "orientation"))
            == Some("maxMin")
    }

    fn title(&self) -> Option<String> {
        words_of(self.child("title")?).filter(|t| !t.is_empty())
    }
}

/// A value axis with its ends worked out.
struct Ruler<'a> {
    axis: Axis<'a>,
    low: f64,
    high: f64,
    step: f64,
    format: String,
}

impl Ruler<'_> {
    fn ticks(&self) -> Vec<f64> {
        let count = ((self.high - self.low) / self.step + 1e-6).floor() as usize;
        (0..=count.min(100))
            .map(|i| self.low + self.step * i as f64)
            .collect()
    }

    /// How far along the axis a value is, from 0 to 1.
    fn share(&self, value: f64) -> f64 {
        let share = (value.clamp(self.low, self.high) - self.low) / (self.high - self.low);
        if self.axis.reversed() {
            1.0 - share
        } else {
            share
        }
    }

    fn label(&self, value: f64) -> String {
        // Steps such as 0.1 add up to numbers just off the round ones.
        let value = (value / self.step * 1e6).round() / 1e6 * self.step;
        written(value, &self.format)
    }
}

/// The words of a title: typed into the chart, or taken from its sheet.
fn words_of(title: Node<'_>) -> Option<String> {
    let text = xml::child(title, "tx")?;
    if let Some(rich) = xml::child(text, "rich") {
        let lines: Vec<String> = xml::elements(rich)
            .filter(|n| n.tag_name().name() == "p")
            .map(|p| {
                p.descendants()
                    .filter(|n| n.tag_name().name() == "t")
                    .filter_map(|n| n.text())
                    .collect()
            })
            .collect();
        return Some(lines.join("\n").trim().to_string());
    }
    cached(Some(text)).0.into_iter().flatten().next()
}

fn solid(color: Color, width: f64) -> Stroke {
    Stroke {
        paint: Paint::Solid(color),
        width,
        cap: LineCap::Butt,
        join: LineJoin::Round,
        miter_limit: 8.0,
        dash: Vec::new(),
        dash_offset: 0.0,
        align: StrokeAlign::Center,
    }
}

fn point(x: f64, y: f64) -> Point {
    Point { x, y }
}

/// Straight lines from each point to the next.
fn through(points: &[Point]) -> Vec<PathSegment> {
    points
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            if i == 0 {
                PathSegment::MoveTo(p)
            } else {
                PathSegment::LineTo(p)
            }
        })
        .collect()
}

fn closed(points: &[Point]) -> Geometry {
    let mut path = through(points);
    path.push(PathSegment::Close);
    Geometry::Path(path)
}

impl Sheet<'_> {
    fn theme_accent(&self, index: usize) -> Color {
        let name = format!("accent{}", index % 6 + 1);
        self.palette
            .theme_color(&name)
            .unwrap_or(Color::rgb(79, 129, 189))
    }

    /// The color the theme gives the series or slice at `index`.
    fn accent(&self, index: usize) -> Color {
        if let Some((base, count)) = self.shades {
            let color = match base {
                0 => Color::rgb(110, 110, 110),
                _ => self.theme_accent(base - 1),
            };
            let step = index % count.max(1);
            let light = if count > 1 {
                -0.25 + 0.9 * step as f64 / (count - 1) as f64
            } else {
                0.0
            };
            let to = if light < 0.0 { 0.0 } else { 255.0 };
            let mix = |v: u8| (f64::from(v) + (to - f64::from(v)) * light.abs()) as u8;
            return Color::rgb(mix(color.r), mix(color.g), mix(color.b));
        }
        let color = self.theme_accent(index);
        // Past six, the same colors again, darker then paler.
        let mix = |v: u8, to: f64| (f64::from(v) * 0.6 + to * 0.4) as u8;
        let toward = |to| Color::rgb(mix(color.r, to), mix(color.g, to), mix(color.b, to));
        match (index / 6) % 3 {
            0 => color,
            1 => toward(0.0),
            _ => toward(255.0),
        }
    }

    /// The fill `holder`'s shape properties ask for, or `usual`.
    fn fill(
        &self,
        holder: Option<Node<'_>>,
        usual: Option<Color>,
        size: (f64, f64),
    ) -> Option<Paint> {
        let properties = holder.and_then(|h| xml::child(h, "spPr"));
        match properties.and_then(|p| self.palette.fill(p)) {
            Some(Fill::Empty) => None,
            Some(Fill::Solid(color)) => Some(Paint::Solid(color)),
            Some(Fill::Gradient(g)) => self.palette.gradient(g, size.0.max(1.0), size.1.max(1.0)),
            _ => usual.map(Paint::Solid),
        }
    }

    /// The line `holder`'s shape properties ask for, or `usual`.
    fn line(&self, holder: Option<Node<'_>>, usual: Option<(Color, f64)>) -> Option<Stroke> {
        let line = holder
            .and_then(|h| xml::child(h, "spPr"))
            .and_then(|p| xml::child(p, "ln"));
        let width = line
            .and_then(|l| xml::number(l, "w"))
            .map(|w| (w / super::super::EMU_PER_PX).clamp(0.0, 100.0));
        match line.and_then(|l| self.palette.fill(l)) {
            Some(Fill::Empty) => None,
            Some(_) => {
                let mut stroke = self.palette.stroke(line, None)?;
                if width.is_none()
                    && let Some((_, usual)) = usual
                {
                    stroke.width = usual;
                }
                Some(stroke)
            }
            None => usual.map(|(color, usual)| solid(color, width.unwrap_or(usual))),
        }
    }

    fn shape(
        &mut self,
        name: &str,
        geometry: Geometry,
        fill: Option<Paint>,
        stroke: Option<Stroke>,
    ) {
        if fill.is_none() && stroke.is_none() {
            return;
        }
        self.parts.push(Part::Shape {
            name: name.to_string(),
            geometry,
            fill,
            stroke,
        });
    }

    fn rect(&mut self, name: &str, rect: Rect, fill: Option<Paint>, stroke: Option<Stroke>) {
        let geometry = Geometry::Rect {
            rect,
            rx: 0.0,
            ry: 0.0,
        };
        self.shape(name, geometry, fill, stroke);
    }

    fn segment(&mut self, from: Point, to: Point, stroke: Option<Stroke>) {
        let path = through(&[from, to]);
        self.shape(tr("Path"), Geometry::Path(path), None, stroke);
    }

    fn words(&mut self, text: &str, area: Rect, align: TextAlign, font: &Font) {
        self.turned(text, area, align, font, 0.0);
    }

    fn turned(&mut self, text: &str, area: Rect, align: TextAlign, font: &Font, turn: f64) {
        if text.is_empty() {
            return;
        }
        self.parts.push(Part::Words {
            text: text.to_string(),
            area,
            align,
            turn,
            style: font.style(),
            anchor: TextAnchor::Middle,
        });
    }

    /// Words that start at the top of their box, however many lines they take.
    fn hanging(&mut self, text: &str, area: Rect, font: &Font) {
        self.words(text, area, TextAlign::Center, font);
        if let Some(Part::Words { anchor, .. }) = self.parts.last_mut() {
            *anchor = TextAnchor::Top;
        }
    }

    /// Words centered on a point, with room to spare.
    fn centered(&mut self, text: &str, at: Point, font: &Font) {
        let width = text.lines().map(|l| font.width(l)).fold(0.0, f64::max) + font.size;
        let height = font.height() * text.lines().count().max(1) as f64;
        let area = Rect::new(at.x - width / 2.0, at.y - height / 2.0, width, height);
        self.words(text, area, TextAlign::Center, font);
    }
}

/// What a series' labels say, if it has any.
#[derive(Clone, Copy, Default)]
struct Shown {
    value: bool,
    percent: bool,
    category: bool,
    series: bool,
}

fn shown(plot: &Plot<'_>, series: &Series<'_>, point: usize) -> (Shown, Option<String>) {
    let own = xml::child(series.node, "dLbls");
    let single = own.and_then(|o| {
        xml::elements(o)
            .filter(|n| n.tag_name().name() == "dLbl")
            .find(|n| amount(*n, "idx") == Some(point as f64))
    });
    if single.is_some_and(|s| on(s, "delete")) {
        return (Shown::default(), None);
    }
    let Some(settings) = single
        .filter(|s| xml::child(*s, "showVal").is_some())
        .or(own)
        .or_else(|| xml::child(plot.node, "dLbls"))
    else {
        return (Shown::default(), None);
    };
    let format = xml::child(settings, "numFmt")
        .and_then(|n| xml::attr(n, "formatCode"))
        .map(str::to_string);
    let shown = Shown {
        value: on(settings, "showVal"),
        percent: on(settings, "showPercent"),
        category: on(settings, "showCatName"),
        series: on(settings, "showSerName"),
    };
    (shown, format)
}

/// Where the file wants the labels of a series.
fn label_place<'a>(plot: &Plot<'a>, series: &Series<'a>) -> Option<&'a str> {
    xml::child(series.node, "dLbls")
        .or_else(|| xml::child(plot.node, "dLbls"))
        .and_then(|d| setting(d, "dLblPos"))
}

impl Sheet<'_> {
    fn label_font(&self, plot: &Plot<'_>, series: &Series<'_>) -> Font {
        self.font
            .with(xml::child(plot.node, "dLbls"), self.palette)
            .with(xml::child(series.node, "dLbls"), self.palette)
    }

    /// The words of the label of one point, empty if it has none.
    fn label(&self, plot: &Plot<'_>, series: &Series<'_>, point: usize, whole: f64) -> String {
        let (shown, format) = shown(plot, series, point);
        let Some(value) = series.values.get(point).copied().flatten() else {
            return String::new();
        };
        let mut parts = Vec::new();
        if shown.series {
            parts.push(series.name.clone());
        }
        if shown.category {
            parts.push(series.categories.get(point).cloned().unwrap_or_default());
        }
        let percent = shown.percent && plot.kind.round() && whole > 0.0;
        if shown.value {
            let format = format.as_deref().filter(|_| !percent);
            parts.push(written(value, format.unwrap_or(&series.format)));
        }
        if percent {
            parts.push(written(value.abs() / whole, "0%"));
        }
        parts.retain(|p| !p.is_empty());
        parts.join(if plot.kind.round() { "\n" } else { ", " })
    }
}

/// A point of a circle, the angle clockwise from twelve o'clock.
fn on_circle(center: Point, radius: f64, angle: f64) -> Point {
    point(
        center.x + radius * angle.sin(),
        center.y - radius * angle.cos(),
    )
}

/// Curves along a circle from one angle to another.
fn arc(path: &mut Vec<PathSegment>, center: Point, radius: f64, from: f64, to: f64) {
    let steps = ((to - from).abs() / (PI / 2.0)).ceil().max(1.0);
    let step = (to - from) / steps;
    let k = 4.0 / 3.0 * (step / 4.0).tan() * radius;
    for i in 0..steps as usize {
        let a = from + step * i as f64;
        let b = a + step;
        let (p, q) = (on_circle(center, radius, a), on_circle(center, radius, b));
        path.push(PathSegment::CubicTo(
            point(p.x + k * a.cos(), p.y + k * a.sin()),
            point(q.x - k * b.cos(), q.y - k * b.sin()),
            q,
        ));
    }
}

/// One slice of a pie, or its part of a ring.
fn slice(center: Point, inner: f64, outer: f64, from: f64, to: f64) -> Geometry {
    let mut path = vec![PathSegment::MoveTo(on_circle(center, outer, from))];
    arc(&mut path, center, outer, from, to);
    if to - from > TAU - 1e-6 {
        // All the way round: no sides, and the hole is a ring of its own.
        if inner > 0.0 {
            path.push(PathSegment::Close);
            path.push(PathSegment::MoveTo(on_circle(center, inner, to)));
            arc(&mut path, center, inner, to, from);
        }
    } else if inner > 0.0 {
        path.push(PathSegment::LineTo(on_circle(center, inner, to)));
        arc(&mut path, center, inner, to, from);
    } else {
        path.push(PathSegment::LineTo(center));
    }
    path.push(PathSegment::Close);
    Geometry::Path(path)
}

fn marker(symbol: &str, at: Point, size: f64) -> Geometry {
    let r = size / 2.0;
    let joined = |points: &[(f64, f64)]| {
        let points: Vec<Point> = points
            .iter()
            .map(|&(x, y)| point(at.x + x * r, at.y + y * r))
            .collect();
        closed(&points)
    };
    match symbol {
        "square" => Geometry::Rect {
            rect: Rect::new(at.x - r, at.y - r, size, size),
            rx: 0.0,
            ry: 0.0,
        },
        "diamond" => joined(&[(0.0, -1.2), (1.2, 0.0), (0.0, 1.2), (-1.2, 0.0)]),
        "triangle" => joined(&[(0.0, -1.2), (1.1, 0.9), (-1.1, 0.9)]),
        _ => Geometry::Ellipse {
            center: at,
            rx: r,
            ry: r,
        },
    }
}

impl Sheet<'_> {
    /// The marks on the points of a line or scatter, if the series has them.
    fn markers(&mut self, plot: &Plot<'_>, series: &Series<'_>, points: &[Point]) {
        let own = xml::child(series.node, "marker");
        let usual = match plot.kind {
            Kind::Line => {
                xml::child(plot.node, "marker").is_some_and(|m| val(m).is_none_or(xml::flag))
            }
            Kind::Scatter => setting(plot.node, "scatterStyle")
                .is_none_or(|s| s.to_ascii_lowercase().contains("marker")),
            Kind::Radar => setting(plot.node, "radarStyle") == Some("marker"),
            _ => false,
        };
        let symbol = match own.and_then(|m| setting(m, "symbol")) {
            Some("none") => return,
            Some("auto") | None => {
                if !usual {
                    return;
                }
                ["diamond", "square", "triangle", "circle"][series.index % 4]
            }
            Some(symbol) => symbol,
        };
        let size = own.and_then(|m| amount(m, "size")).unwrap_or(5.0);
        let size = size.clamp(2.0, 72.0) * PT * 1.2;
        let color = self.accent(series.index);
        let fill = self.fill(own, Some(color), (size, size));
        let stroke = self.line(own, None);
        for at in points {
            let mark = marker(symbol, *at, size);
            self.shape(&series.name, mark, fill.clone(), stroke.clone());
        }
    }

    /// A line through the points, broken where a value is missing.
    fn polyline(&mut self, name: &str, points: &[Option<Point>], stroke: Option<Stroke>) {
        let mut path = Vec::new();
        let mut open = false;
        for at in points {
            match at {
                Some(at) if open => path.push(PathSegment::LineTo(*at)),
                Some(at) => path.push(PathSegment::MoveTo(*at)),
                None => {}
            }
            open = at.is_some();
        }
        if path.iter().any(|s| matches!(s, PathSegment::LineTo(_))) {
            self.shape(name, Geometry::Path(path), None, stroke);
        }
    }

    /// Labels above the points of a line or scatter.
    fn point_labels(
        &self,
        plot: &Plot<'_>,
        series: &Series<'_>,
        points: &[Option<Point>],
        totals: &[f64],
        labels: &mut Vec<(String, Point, Font)>,
    ) {
        let font = self.label_font(plot, series);
        for (i, at) in points.iter().enumerate() {
            let whole = totals.get(i).copied().unwrap_or(0.0);
            let label = self.label(plot, series, i, whole);
            if let Some(at) = at
                && !label.is_empty()
            {
                let at = point(at.x, at.y - font.height() * 0.7);
                labels.push((label, at, font.clone()));
            }
        }
    }

    fn pie(&mut self, plot: &Plot<'_>, area: Rect) {
        let center = point(area.x + area.width / 2.0, area.y + area.height / 2.0);
        let outer = (area.width.min(area.height) / 2.0 * 0.95).max(1.0);
        let ring_chart = plot.kind == Kind::Doughnut;
        let hole = if ring_chart {
            amount(plot.node, "holeSize")
                .unwrap_or(50.0)
                .clamp(0.0, 90.0)
                / 100.0
        } else {
            0.0
        };
        let rings = if ring_chart { plot.series.len() } else { 1 };
        let vary = xml::child(plot.node, "varyColors").is_none_or(|v| val(v).is_none_or(xml::flag));
        let start = amount(plot.node, "firstSliceAng")
            .unwrap_or(0.0)
            .clamp(0.0, 360.0)
            .to_radians();
        let band = outer * (1.0 - hole) / rings.max(1) as f64;
        for (ring, series) in plot.series.iter().take(rings).enumerate() {
            let whole: f64 = series.values.iter().flatten().map(|v| v.abs()).sum();
            if whole <= 0.0 || !whole.is_finite() {
                continue;
            }
            let pulled =
                |node: Node<'_>| amount(node, "explosion").map(|v| v.clamp(0.0, 400.0) / 100.0);
            let furthest = series
                .points
                .values()
                .filter_map(|p| pulled(*p))
                .chain(pulled(series.node))
                .fold(0.0, f64::max)
                .min(1.0);
            // Slices pulled out still fit in the same room.
            let shrink = 1.0 / (1.0 + furthest);
            let inner = (outer * hole + band * ring as f64) * shrink;
            let radius = (outer * hole + band * (ring + 1) as f64) * shrink;
            let mut angle = start;
            let mut labels = Vec::new();
            let font = self.label_font(plot, series);
            for (i, value) in series.values.iter().enumerate() {
                let Some(value) = value.map(f64::abs).filter(|v| *v > 0.0) else {
                    continue;
                };
                let end = angle + TAU * value / whole;
                let middle = (angle + end) / 2.0;
                let dressed = series.points.get(&i).copied();
                let away = dressed
                    .and_then(pulled)
                    .or_else(|| pulled(series.node))
                    .unwrap_or(0.0)
                    .min(1.0)
                    * radius;
                let from = on_circle(center, away, middle);
                let color = self.accent(if vary { i } else { series.index });
                let size = (radius * 2.0, radius * 2.0);
                let holder = dressed
                    .filter(|d| xml::child(*d, "spPr").is_some())
                    .or(Some(series.node));
                let fill = self.fill(holder, Some(color), size);
                let stroke = self.line(holder, None);
                let name = series.categories.get(i).cloned().unwrap_or_default();
                self.shape(&name, slice(from, inner, radius, angle, end), fill, stroke);
                let label = self.label(plot, series, i, whole);
                if !label.is_empty() {
                    let at = if label_place(plot, series) == Some("outEnd") {
                        radius + font.size * 1.5
                    } else if inner > 0.0 {
                        (inner + radius) / 2.0
                    } else {
                        radius * 0.65
                    };
                    labels.push((label, on_circle(from, at, middle)));
                }
                angle = end;
            }
            // Over all the slices, not under the next one.
            for (label, at) in labels {
                self.centered(&label, at, &font);
            }
        }
    }

    fn radar(&mut self, plot: &Plot<'_>, value: &Ruler<'_>, area: Rect) {
        let names = plot
            .series
            .first()
            .map(|s| s.categories.clone())
            .unwrap_or_default();
        let count = names
            .len()
            .max(
                plot.series
                    .iter()
                    .map(|s| s.values.len())
                    .max()
                    .unwrap_or(0),
            )
            .max(3);
        let center = point(area.x + area.width / 2.0, area.y + area.height / 2.0);
        let radius = (area.width.min(area.height) / 2.0 - self.font.height() * 1.5).max(1.0);
        let spoke =
            |i: usize, share: f64| on_circle(center, radius * share, TAU * i as f64 / count as f64);
        for tick in value.ticks() {
            let share = value.share(tick);
            let ring: Vec<Point> = (0..count).map(|i| spoke(i, share)).collect();
            self.shape(tr("Path"), closed(&ring), None, Some(solid(LINE, 1.0)));
        }
        for i in 0..count {
            self.segment(center, spoke(i, 1.0), Some(solid(LINE, 1.0)));
        }
        let filled = setting(plot.node, "radarStyle") == Some("filled");
        for series in &plot.series {
            let points: Vec<Point> = (0..count)
                .map(|i| {
                    let v = series.values.get(i).copied().flatten();
                    spoke(i, value.share(v.unwrap_or(value.low)))
                })
                .collect();
            let color = self.accent(series.index);
            let fill = filled
                .then(|| self.fill(Some(series.node), Some(color), (radius, radius)))
                .flatten();
            let stroke = self.line(Some(series.node), Some((color, 2.25 * PT)));
            self.shape(&series.name, closed(&points), fill, stroke);
            self.markers(plot, series, &points);
        }
        if value.axis.labelled() {
            let font = self.font.with(value.axis.node, self.palette);
            for tick in value.ticks() {
                let at = spoke(0, value.share(tick));
                let text = value.label(tick);
                let width = font.width(&text) + font.size;
                let frame = Rect::new(
                    at.x - width - font.size * 0.3,
                    at.y - font.height() / 2.0,
                    width,
                    font.height(),
                );
                self.words(&text, frame, TextAlign::Right, &font);
            }
        }
        let font = self.font.clone();
        for (i, name) in names.iter().enumerate() {
            let mut at = spoke(i, 1.0 + font.size / radius);
            at.x += (TAU * i as f64 / count as f64).sin() * font.width(name) / 2.0;
            self.centered(name, at, &font);
        }
    }
}

/// The smallest and largest of what an axis has to show.
fn extent(plots: &[&Plot<'_>]) -> (f64, f64) {
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut see = |v: f64| {
        low = low.min(v);
        high = high.max(v);
    };
    for plot in plots {
        if plot.grouping == Grouping::Side {
            for series in &plot.series {
                series.values.iter().flatten().for_each(|v| see(*v));
            }
            continue;
        }
        let count = plot.series.iter().map(|s| s.values.len()).max();
        for i in 0..count.unwrap_or(0) {
            let at = |s: &Series<'_>| s.values.get(i).copied().flatten().unwrap_or(0.0);
            let up: f64 = plot.series.iter().map(at).filter(|v| *v > 0.0).sum();
            let down: f64 = plot.series.iter().map(at).filter(|v| *v < 0.0).sum();
            if plot.grouping == Grouping::Stacked {
                see(up);
                see(down);
            } else if up - down > 0.0 {
                see(up / (up - down));
                see(down / (up - down));
            }
        }
    }
    if low.is_finite() && high.is_finite() {
        (low, high)
    } else {
        (0.0, 1.0)
    }
}

fn ruler<'a>(
    axis: Axis<'a>,
    (mut low, mut high): (f64, f64),
    from_zero: bool,
    percent: bool,
    usual: &str,
    steps: f64,
) -> Ruler<'a> {
    // Values close together are told apart better without the zero.
    if low > 0.0 && (from_zero || low < high * 5.0 / 6.0) {
        low = 0.0;
    }
    if high < 0.0 && (from_zero || high > low * 5.0 / 6.0) {
        high = 0.0;
    }
    let (mut first, mut last, mut step) = scale(low, high, steps);
    if percent {
        (first, last, step) = (low.min(0.0), high.max(0.0), 0.2);
    }
    let (min, max) = (axis.scaling("min"), axis.scaling("max"));
    first = min.unwrap_or(first);
    last = max.unwrap_or(last);
    // Ends that all but meet would put everything at infinity.
    let least = first.abs().max(1.0) * 1e-9;
    if last - first <= least {
        last = first + 1.0;
    }
    if min.is_some() || max.is_some() {
        step = scale(first, last, steps).2;
    }
    if let Some(unit) = axis.node.and_then(|n| amount(n, "majorUnit"))
        && unit > (last - first) / 100.0
    {
        step = unit;
    }
    let format = axis
        .child("numFmt")
        .filter(|n| !xml::attr(*n, "sourceLinked").is_some_and(xml::flag))
        .and_then(|n| xml::attr(n, "formatCode"))
        .unwrap_or(usual);
    Ruler {
        axis,
        low: first,
        high: last,
        step,
        format: if percent { "0%".into() } else { format.into() },
    }
}

/// What a graph is set against, and where it goes on the chart.
struct Frame<'a> {
    plot: Rect,
    sideways: bool,
    /// How much of the other axis one name has.
    slot: f64,
    /// Lines and areas may start on the edge itself.
    edges: bool,
    /// The first name is at the far end.
    flipped: bool,
    count: usize,
    values: Ruler<'a>,
    others: Option<Ruler<'a>>,
    /// Where points are along the bottom of a scatter.
    across: Option<Ruler<'a>>,
}

impl Frame<'_> {
    /// Down a value axis, the values rise; across it, they run to the right.
    fn along(&self, ruler: &Ruler<'_>, v: f64) -> f64 {
        if self.sideways {
            self.plot.x + self.plot.width * ruler.share(v)
        } else {
            self.plot.y + self.plot.height * (1.0 - ruler.share(v))
        }
    }

    /// The middle of the place of the name at `i`.
    fn place(&self, i: usize) -> f64 {
        let (start, length) = if self.sideways {
            (self.plot.y, self.plot.height)
        } else {
            (self.plot.x, self.plot.width)
        };
        let from = if self.edges {
            length * i as f64 / (self.count - 1) as f64
        } else {
            self.slot * (i as f64 + 0.5)
        };
        start + if self.flipped { length - from } else { from }
    }

    /// A line across the graph at a value.
    fn level(&self, ruler: &Ruler<'_>, v: f64) -> (Point, Point) {
        let at = self.along(ruler, v);
        let plot = self.plot;
        if self.sideways {
            (point(at, plot.y), point(at, plot.y + plot.height))
        } else {
            (point(plot.x, at), point(plot.x + plot.width, at))
        }
    }
}

impl Sheet<'_> {
    /// The columns or bars of one plot.
    fn bars(
        &mut self,
        current: &Plot<'_>,
        frame: &Frame<'_>,
        ruler: &Ruler<'_>,
        totals: &[f64],
        labels: &mut Vec<(String, Point, Font)>,
    ) {
        let stacked = current.grouping != Grouping::Side;
        let k = if stacked { 1 } else { current.series.len() } as f64;
        let room = amount(current.node, "gapWidth")
            .unwrap_or(150.0)
            .clamp(0.0, 500.0)
            / 100.0;
        let overlap = if stacked {
            1.0
        } else {
            amount(current.node, "overlap")
                .unwrap_or(0.0)
                .clamp(-100.0, 100.0)
                / 100.0
        };
        let span = k - (k - 1.0) * overlap;
        let thick = frame.slot / (span + room.clamp(0.0, 5.0));
        let vary = current.series.len() == 1 && on(current.node, "varyColors");
        let base = 0.0f64.clamp(ruler.low, ruler.high);
        let (mut up, mut down) = (vec![0.0; frame.count], vec![0.0; frame.count]);
        for (s, series) in current.series.iter().enumerate() {
            let font = self.label_font(current, series);
            let offset = if stacked {
                -thick / 2.0
            } else {
                -thick * span / 2.0 + thick * (1.0 - overlap) * s as f64
            };
            for i in 0..frame.count {
                let Some(value) = series.values.get(i).copied().flatten() else {
                    continue;
                };
                let v = match current.grouping {
                    Grouping::Percent if totals[i] > 0.0 => value / totals[i],
                    Grouping::Percent => 0.0,
                    _ => value,
                };
                let (from, to) = if !stacked {
                    (base, v)
                } else {
                    let sum = if v >= 0.0 { &mut up[i] } else { &mut down[i] };
                    let from = *sum;
                    *sum += v;
                    (from, *sum)
                };
                let (a, b) = (frame.along(ruler, from), frame.along(ruler, to));
                let side = if frame.flipped {
                    frame.place(i) - offset - thick
                } else {
                    frame.place(i) + offset
                };
                let bar = if frame.sideways {
                    Rect::new(a.min(b), side, (b - a).abs(), thick)
                } else {
                    Rect::new(side, a.min(b), thick, (b - a).abs())
                };
                let color = self.accent(if vary { i } else { series.index });
                let holder = series
                    .points
                    .get(&i)
                    .copied()
                    .filter(|d| xml::child(*d, "spPr").is_some())
                    .or(Some(series.node));
                let fill = self.fill(holder, Some(color), (bar.width, bar.height));
                let stroke = self.line(holder, None);
                self.rect(&series.name, bar, fill, stroke);
                let label = self.label(current, series, i, totals[i]);
                if label.is_empty() {
                    continue;
                }
                let middle = point(bar.x + bar.width / 2.0, bar.y + bar.height / 2.0);
                let within = matches!(
                    label_place(current, series),
                    Some("ctr" | "inEnd" | "inBase")
                );
                let outward = if b >= a { 1.0 } else { -1.0 };
                let at = if within || stacked {
                    middle
                } else if frame.sideways {
                    let out = font.width(&label) / 2.0 + font.size * 0.25;
                    point(b + outward * out, middle.y)
                } else {
                    // Upward is toward smaller numbers on screen.
                    point(middle.x, b + outward * font.height() / 2.0)
                };
                labels.push((label, at, font.clone()));
            }
        }
    }

    /// The lines or areas of one plot.
    fn lines(
        &mut self,
        current: &Plot<'_>,
        frame: &Frame<'_>,
        ruler: &Ruler<'_>,
        totals: &[f64],
        labels: &mut Vec<(String, Point, Font)>,
    ) {
        let stacked = current.grouping != Grouping::Side;
        let base = 0.0f64.clamp(ruler.low, ruler.high);
        let mut sums = vec![0.0; frame.count];
        for series in &current.series {
            let mut points = Vec::new();
            let mut below = Vec::new();
            for i in 0..frame.count {
                let value = series.values.get(i).copied().flatten();
                let value = value.map(|v| match current.grouping {
                    Grouping::Percent if totals[i] > 0.0 => v / totals[i],
                    Grouping::Percent => 0.0,
                    _ => v,
                });
                let from = sums[i];
                let to = if stacked {
                    sums[i] += value.unwrap_or(0.0);
                    Some(sums[i])
                } else {
                    value
                };
                let at = |v: f64| point(frame.place(i), frame.along(ruler, v));
                points.push(to.map(at));
                below.push(at(if stacked { from } else { base }));
            }
            let color = self.accent(series.index);
            let holder = Some(series.node);
            if current.kind == Kind::Area {
                let outline: Vec<Point> = points
                    .iter()
                    .zip(&below)
                    .map(|(p, b)| p.unwrap_or(*b))
                    .chain(below.iter().rev().copied())
                    .collect();
                let size = (frame.plot.width, frame.plot.height);
                let fill = self.fill(holder, Some(color), size);
                let stroke = self.line(holder, None);
                self.shape(&series.name, closed(&outline), fill, stroke);
            } else {
                let stroke = self.line(holder, Some((color, 2.25 * PT)));
                self.polyline(&series.name, &points, stroke);
                let marked: Vec<Point> = points.iter().flatten().copied().collect();
                self.markers(current, series, &marked);
            }
            self.point_labels(current, series, &points, totals, labels);
        }
    }

    /// The points or bubbles of a scatter.
    fn scatter(
        &mut self,
        current: &Plot<'_>,
        frame: &Frame<'_>,
        ruler: &Ruler<'_>,
        labels: &mut Vec<(String, Point, Font)>,
    ) {
        let Some(across) = &frame.across else {
            return;
        };
        let largest = current
            .series
            .iter()
            .flat_map(|s| s.sizes.iter().flatten())
            .fold(0.0f64, |a, b| a.max(b.abs()));
        for series in &current.series {
            let points: Vec<Option<Point>> = series
                .values
                .iter()
                .enumerate()
                .map(|(i, y)| {
                    let x = series.across.get(i).copied().flatten();
                    let x = x.unwrap_or((i + 1) as f64);
                    let x = frame.plot.x + frame.plot.width * across.share(x);
                    Some(point(x, frame.along(ruler, (*y)?)))
                })
                .collect();
            let color = self.accent(series.index);
            let holder = Some(series.node);
            if current.kind == Kind::Bubble {
                let scale = amount(current.node, "bubbleScale")
                    .unwrap_or(100.0)
                    .clamp(0.0, 300.0);
                let full = frame.plot.width.min(frame.plot.height) / 8.0 * scale / 100.0;
                for (i, at) in points.iter().enumerate() {
                    let size = series.sizes.get(i).copied().flatten();
                    let (Some(at), Some(size)) = (at, size) else {
                        continue;
                    };
                    let r = full * (size.abs() / largest.max(1e-9)).sqrt();
                    let circle = Geometry::Ellipse {
                        center: *at,
                        rx: r,
                        ry: r,
                    };
                    let fill = self.fill(holder, Some(color), (r * 2.0, r * 2.0));
                    let stroke = self.line(holder, None);
                    self.shape(&series.name, circle, fill, stroke);
                }
            } else {
                let dots = setting(current.node, "scatterStyle") == Some("marker");
                let usual = (!dots).then_some((color, 2.25 * PT));
                let stroke = self.line(holder, usual);
                self.polyline(&series.name, &points, stroke);
                let marked: Vec<Point> = points.iter().flatten().copied().collect();
                self.markers(current, series, &marked);
            }
            self.point_labels(current, series, &points, &[], labels);
        }
    }

    /// The ends and steps of a value axis for what is set against it.
    fn value_ruler<'a>(
        &self,
        axis: Axis<'a>,
        plots: &[&Plot<'_>],
        length: f64,
        sideways: bool,
    ) -> Ruler<'a> {
        let percent = plots.iter().any(|p| p.grouping == Grouping::Percent);
        let from_zero = plots
            .iter()
            .any(|p| matches!(p.kind, Kind::Column | Kind::Bar | Kind::Area));
        let usual = plots
            .first()
            .and_then(|p| p.series.first())
            .map_or("", |s| s.format.as_str());
        let font = self.font.with(axis.node, self.palette);
        // Numbers side by side need more room than numbers above each other.
        let apart = if sideways {
            font.size * 2.5
        } else {
            font.height() * 1.5
        };
        let steps = (length / apart).clamp(2.0, 10.0);
        ruler(axis, extent(plots), from_zero, percent, usual, steps)
    }

    /// Columns, bars, lines, areas and points set against two axes.
    fn graph(&mut self, plots: &[Plot<'_>], axes: &[Node<'_>], area: Rect, fixed: bool) {
        let Some(first) = plots.first() else {
            return;
        };
        let sideways = first.kind == Kind::Bar;
        let scatter = matches!(first.kind, Kind::Scatter | Kind::Bubble);
        let of = |plot: &Plot<'_>| -> Vec<Node<'_>> {
            plot.axes
                .iter()
                .filter_map(|id| {
                    axes.iter()
                        .find(|a| setting(**a, "axId") == Some(id.as_str()))
                        .copied()
                })
                .collect()
        };
        // A scatter counts along the bottom too; others have names there.
        let value_axis = |plot: &Plot<'_>| {
            let mut counting = of(plot)
                .into_iter()
                .filter(|a| a.tag_name().name() == "valAx");
            if scatter {
                let all: Vec<_> = counting.collect();
                all.iter()
                    .find(|a| matches!(setting(**a, "axPos"), Some("l" | "r")))
                    .or_else(|| all.get(1))
                    .copied()
            } else {
                counting.next()
            }
        };
        let main = Axis {
            node: value_axis(first),
        };
        let across_axis = Axis {
            node: of(first).into_iter().find(|a| {
                if scatter {
                    Some(*a) != main.node
                } else {
                    a.tag_name().name() != "valAx"
                }
            }),
        };
        let second = plots
            .iter()
            .filter_map(value_axis)
            .find(|a| Some(*a) != main.node)
            .map(|a| Axis { node: Some(a) });
        let longest = plots
            .iter()
            .flat_map(|p| &p.series)
            .max_by_key(|s| s.values.len().max(s.categories.len()));
        let count = longest.map_or(0, |s| s.values.len().max(s.categories.len()));
        let names: Vec<String> = (0..count.max(1))
            .map(|i| {
                longest
                    .and_then(|s| s.categories.get(i).cloned())
                    .filter(|c| !c.is_empty())
                    .unwrap_or_else(|| (i + 1).to_string())
            })
            .collect();
        let count = names.len();

        let secondary = |plot: &Plot<'_>| second.is_some() && value_axis(plot) != main.node;
        let own = |far: bool| -> Vec<&Plot<'_>> {
            plots.iter().filter(|p| secondary(p) == far).collect()
        };
        let length = if sideways { area.width } else { area.height };
        let values = self.value_ruler(main, &own(false), length, sideways);
        let others = second.map(|axis| self.value_ruler(axis, &own(true), length, sideways));
        let across = scatter.then(|| {
            let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
            for series in plots.iter().flat_map(|p| &p.series) {
                for i in 0..series.values.len() {
                    let x = series.across.get(i).copied().flatten();
                    let x = x.unwrap_or((i + 1) as f64);
                    low = low.min(x);
                    high = high.max(x);
                }
            }
            if !low.is_finite() {
                (low, high) = (0.0, 1.0);
            }
            let steps = (area.width / (self.font.size * 5.0)).clamp(2.0, 10.0);
            ruler(across_axis, (low, high), false, false, "", steps)
        });

        let widest = |sheet: &Sheet<'_>, ruler: &Ruler<'_>| {
            if !ruler.axis.labelled() {
                return 0.0;
            }
            let font = sheet.font.with(ruler.axis.node, sheet.palette);
            ruler
                .ticks()
                .iter()
                .map(|t| font.width(&ruler.label(*t)))
                .fold(0.0, f64::max)
        };
        let font = self.font.clone();
        let name_font = font.with(across_axis.node, self.palette);
        let value_font = font.with(main.node, self.palette);
        let gap = font.size * 0.5;
        // The titles of the axes take the outer edges.
        let (side_title, foot_title) = if sideways {
            (across_axis.title(), main.title())
        } else {
            (main.title(), across_axis.title())
        };
        // Names that are told to, or that cannot fit level, are turned.
        let longest_name = names.iter().map(|n| name_font.width(n)).fold(0.0, f64::max);
        let asked = across_axis
            .child("txPr")
            .and_then(|t| xml::child(t, "bodyPr"))
            .and_then(|b| xml::number(b, "rot"))
            .filter(|r| r.abs() <= 5_400_000.0)
            .map(|r| (r / 60_000.0).to_radians());
        let slot = area.width / count as f64;
        // Level names wrap between words; a word that does not fit turns them.
        let longest_word = names
            .iter()
            .flat_map(|n| n.split_whitespace())
            .map(|w| name_font.width(w))
            .fold(0.0, f64::max);
        let turn = match asked {
            _ if sideways || scatter => 0.0,
            Some(turn) => turn,
            None if longest_word <= slot * 1.05 && longest_name <= slot * 2.8 => 0.0,
            None if slot >= name_font.height() * 1.4 => -PI / 4.0,
            None => -PI / 2.0,
        };
        let turned = turn.abs() > 0.01;
        // How far turned names reach down.
        let reach = longest_name.min(area.height * 0.35);
        let mut plot = area;
        if !fixed {
            if side_title.is_some() {
                plot.x += font.height() + gap;
                plot.width -= font.height() + gap;
            }
            if foot_title.is_some() {
                plot.height -= font.height() + gap;
            }
            let (left, right, bottom) = if sideways {
                let left = if across_axis.labelled() {
                    longest_name.min(area.width * 0.35) + gap
                } else {
                    0.0
                };
                let bottom = if main.labelled() {
                    value_font.height() + gap
                } else {
                    0.0
                };
                (left, widest(self, &values) / 2.0, bottom)
            } else {
                let left = widest(self, &values);
                let right = others.as_ref().map_or(0.0, |o| widest(self, o));
                let slot = (area.width - left - right) / count as f64;
                let lines = if scatter {
                    1.0
                } else {
                    (longest_name / slot).ceil().clamp(1.0, 3.0)
                };
                let tall = if turned {
                    reach * turn.sin().abs() + name_font.height() * turn.cos()
                } else {
                    name_font.height() * lines
                };
                let bottom = if across_axis.labelled() {
                    tall + gap
                } else {
                    0.0
                };
                let beside = |w: f64| if w > 0.0 { w + gap } else { 0.0 };
                (beside(left), beside(right), bottom)
            };
            // Room for the label that sticks out above the top step.
            let top = value_font.height() / 2.0;
            plot = Rect::new(
                plot.x + left,
                plot.y + top,
                (plot.width - left - right).max(1.0),
                (plot.height - bottom - top).max(1.0),
            );
        }

        let edges = main.node.and_then(|n| setting(n, "crossBetween")) == Some("midCat")
            && count > 1
            && plots
                .iter()
                .all(|p| matches!(p.kind, Kind::Line | Kind::Area));
        let frame = Frame {
            plot,
            sideways,
            slot: if sideways { plot.height } else { plot.width } / count as f64,
            edges,
            // The first name is at the left, or at the bottom of lying bars.
            flipped: across_axis.reversed() != sideways,
            count,
            values,
            others,
            across,
        };

        if let Some(grid) = main.child("majorGridlines") {
            let stroke = self.line(Some(grid), Some((LINE, 1.0)));
            for tick in frame.values.ticks() {
                let (from, to) = frame.level(&frame.values, tick);
                self.segment(from, to, stroke.clone());
            }
        }

        let mut labels: Vec<(String, Point, Font)> = Vec::new();
        for current in plots {
            let ruler = match &frame.others {
                Some(other) if secondary(current) => other,
                _ => &frame.values,
            };
            let totals: Vec<f64> = (0..count)
                .map(|i| {
                    current
                        .series
                        .iter()
                        .filter_map(|s| s.values.get(i).copied().flatten())
                        .map(f64::abs)
                        .sum()
                })
                .collect();
            match current.kind {
                Kind::Column | Kind::Bar => {
                    self.bars(current, &frame, ruler, &totals, &mut labels);
                }
                Kind::Line | Kind::Area => {
                    self.lines(current, &frame, ruler, &totals, &mut labels);
                }
                Kind::Scatter | Kind::Bubble => {
                    self.scatter(current, &frame, ruler, &mut labels);
                }
                Kind::Pie | Kind::Doughnut | Kind::Radar => {}
            }
        }

        // The line the bars stand on.
        if across_axis.shown() {
            let stroke = self.line(across_axis.node, Some((LINE, 1.0)));
            let values = &frame.values;
            let (from, to) = frame.level(values, 0.0f64.clamp(values.low, values.high));
            self.segment(from, to, stroke);
        }
        for (label, at, font) in labels {
            self.centered(&label, at, &font);
        }

        // The numbers of the value axes.
        let rulers =
            std::iter::once((&frame.values, false)).chain(frame.others.as_ref().map(|o| (o, true)));
        for (ruler, far) in rulers {
            if !ruler.axis.labelled() {
                continue;
            }
            let font = self.font.with(ruler.axis.node, self.palette);
            if !sideways {
                let stroke = self.line(ruler.axis.node, None);
                let x = if far { plot.x + plot.width } else { plot.x };
                self.segment(point(x, plot.y), point(x, plot.y + plot.height), stroke);
            }
            for tick in ruler.ticks() {
                let text = ruler.label(tick);
                let width = font.width(&text) + font.size;
                let at = frame.along(ruler, tick);
                if sideways {
                    let top = plot.y + plot.height + gap / 2.0;
                    let spot = Rect::new(at - width / 2.0, top, width, font.height());
                    self.words(&text, spot, TextAlign::Center, &font);
                } else {
                    let (x, align) = if far {
                        (plot.x + plot.width + gap, TextAlign::Left)
                    } else {
                        (plot.x - gap - width, TextAlign::Right)
                    };
                    let spot = Rect::new(x, at - font.height() / 2.0, width, font.height());
                    self.words(&text, spot, align, &font);
                }
            }
        }
        // The names along the other one.
        if let Some(across) = &frame.across {
            if across.axis.labelled() {
                let y = plot.y + plot.height + gap + name_font.height() / 2.0;
                for tick in across.ticks() {
                    let x = plot.x + plot.width * across.share(tick);
                    self.centered(&across.label(tick), point(x, y), &name_font);
                }
            }
        } else if across_axis.labelled() {
            // Too many to read are shown one in every few.
            let needs = if sideways {
                name_font.height()
            } else {
                name_font.size * 2.5
            };
            let needs = if turned {
                name_font.height() * 0.9
            } else {
                needs
            };
            let every = (needs / frame.slot).ceil().max(1.0) as usize;
            for (i, name) in names.iter().enumerate().step_by(every) {
                if sideways {
                    let width = (plot.x - area.x - gap).max(font.size);
                    let spot = Rect::new(
                        plot.x - gap - width,
                        frame.place(i) - name_font.height() / 2.0,
                        width,
                        name_font.height(),
                    );
                    self.words(name, spot, TextAlign::Right, &name_font);
                } else if turned {
                    // The end nearest the axis stays under its place.
                    let width = reach + name_font.size;
                    let (sin, cos) = turn.sin_cos();
                    let (end, align) = if turn < 0.0 {
                        (1.0, TextAlign::Right)
                    } else {
                        (-1.0, TextAlign::Left)
                    };
                    let spot = Rect::new(
                        frame.place(i) - end * cos * width / 2.0 - width / 2.0,
                        plot.y + plot.height + gap / 2.0 + sin.abs() * width / 2.0
                            - name_font.height() / 2.0,
                        width,
                        name_font.height(),
                    );
                    self.turned(name, spot, align, &name_font, turn);
                } else {
                    let width = frame.slot * every as f64;
                    let lines = (name_font.width(name) / width).ceil().clamp(1.0, 3.0);
                    let spot = Rect::new(
                        frame.place(i) - width / 2.0,
                        plot.y + plot.height + gap,
                        width,
                        name_font.height() * lines,
                    );
                    self.hanging(name, spot, &name_font);
                }
            }
        }
        if let Some(title) = side_title {
            let middle = point(area.x + font.height() / 2.0, plot.y + plot.height / 2.0);
            let spot = Rect::new(
                middle.x - plot.height / 2.0,
                middle.y - font.height() / 2.0,
                plot.height,
                font.height(),
            );
            self.turned(&title, spot, TextAlign::Center, &font, -PI / 2.0);
        }
        if let Some(title) = foot_title {
            let top = area.y + area.height - font.height();
            let spot = Rect::new(plot.x, top, plot.width, font.height());
            self.words(&title, spot, TextAlign::Center, &font);
        }
    }

    fn entry(&mut self, (name, fill, stroke): &Entry, x: f64, y: f64, room: f64, font: &Font) {
        let mark = font.size * 0.65;
        let mut after = x + mark;
        match stroke {
            Some(stroke) if fill.is_none() => {
                after = x + mark * 1.5;
                self.segment(point(x, y), point(after, y), Some(stroke.clone()));
            }
            _ => {
                let square = Rect::new(x, y - mark / 2.0, mark, mark);
                self.rect(name, square, fill.clone(), None);
            }
        }
        let from = after + font.size * 0.3;
        let spot = Rect::new(
            from,
            y - font.height() / 2.0,
            (x + room - from).max(font.size),
            font.height(),
        );
        self.words(name, spot, TextAlign::Left, font);
    }

    /// Draws the legend and returns the room left for the graph.
    fn legend(&mut self, legend: Node<'_>, entries: &[Entry], area: Rect) -> Rect {
        let font = self.font.with(Some(legend), self.palette);
        let gap = font.size * 0.5;
        // The mark, the name and the space after it.
        let width_of = |e: &Entry| font.size * 2.5 + font.width(&e.0);
        let row = font.height() * 1.15;
        let position = setting(legend, "legendPos").unwrap_or("r");
        let by_hand = xml::path(legend, &["layout", "manualLayout"]).and_then(|m| {
            let part = |name: &str| amount(m, name).filter(|v| (0.0..=1.0).contains(v));
            Some((part("x")?, part("y")?, part("w"), part("h")))
        });
        if let Some((x, y, w, h)) = by_hand {
            return self.placed_legend(entries, area, (x, y, w, h), &font);
        }
        if matches!(position, "t" | "b") {
            // Rows of entries, each row centered.
            let mut rows: Vec<Vec<&Entry>> = vec![Vec::new()];
            let mut filled = 0.0;
            for entry in entries {
                let width = width_of(entry);
                if filled + width > area.width && filled > 0.0 {
                    rows.push(Vec::new());
                    filled = 0.0;
                }
                filled += width;
                if let Some(last) = rows.last_mut() {
                    last.push(entry);
                }
            }
            let height = row * rows.len() as f64;
            let top = if position == "t" {
                area.y
            } else {
                area.y + area.height - height
            };
            for (r, members) in rows.iter().enumerate() {
                let total: f64 = members.iter().map(|e| width_of(e)).sum();
                let mut x = area.x + (area.width - total).max(0.0) / 2.0;
                let y = top + row * (r as f64 + 0.5);
                for entry in members {
                    self.entry(entry, x, y, width_of(entry), &font);
                    x += width_of(entry);
                }
            }
            let y = if position == "t" {
                area.y + height + gap
            } else {
                area.y
            };
            Rect::new(area.x, y, area.width, (area.height - height - gap).max(1.0))
        } else {
            let widest = entries.iter().map(width_of).fold(0.0, f64::max);
            let width = widest.min(area.width * 0.4);
            let (x, from) = if position == "l" {
                (area.x, area.x + width + gap)
            } else {
                (area.x + area.width - width, area.x)
            };
            let top = area.y + ((area.height - row * entries.len() as f64) / 2.0).max(0.0);
            for (i, entry) in entries.iter().enumerate() {
                self.entry(entry, x, top + row * (i as f64 + 0.5), width, &font);
            }
            Rect::new(
                from,
                area.y,
                (area.width - width - gap).max(1.0),
                area.height,
            )
        }
    }

    /// A legend at a place set by hand, in shares of the chart.
    fn placed_legend(
        &mut self,
        entries: &[Entry],
        area: Rect,
        (x, y, w, h): (f64, f64, Option<f64>, Option<f64>),
        font: &Font,
    ) -> Rect {
        let (width, height) = self.size;
        let row = font.height() * 1.15;
        let width_of = |e: &Entry| font.size * 2.5 + font.width(&e.0);
        let widest = entries.iter().map(width_of).fold(0.0, f64::max);
        let all: f64 = entries.iter().map(width_of).sum();
        let (left, top) = (x * width, y * height);
        let wide = w.map_or(widest.max(all.min(width - left)), |w| w * width);
        let tall = h.map_or(row, |h| h * height);
        // A low box holds a row, a tall one a column.
        let across = tall < row * 1.8 || wide > tall * 2.5;
        let (mut at_x, mut at_y) = (left, top + row / 2.0);
        for entry in entries {
            let mut room = width_of(entry);
            if across && at_x + room > left + wide.max(room) + 1.0 {
                (at_x, at_y) = (left, at_y + row);
            }
            if !across {
                room = wide.max(font.size);
            }
            self.entry(entry, at_x, at_y, room, font);
            if across {
                at_x += room;
            } else {
                at_y += row;
            }
        }
        // The graph gives way to a legend along an edge.
        let mut left_over = area;
        let below = at_y + row / 2.0;
        if across && below < height * 0.3 && below > area.y {
            left_over.height = (area.y + area.height - below).max(1.0);
            left_over.y = below;
        } else if across && top > height * 0.7 {
            left_over.height = (top - area.y).max(1.0);
        } else if !across && left > width * 0.6 {
            left_over.width = (left - area.x).max(1.0);
        } else if !across && left + wide < width * 0.4 {
            left_over.width = (area.x + area.width - left - wide).max(1.0);
            left_over.x = left + wide;
        }
        left_over
    }

    /// What the legend lists: the slices of a pie, or else the series.
    fn entries(&self, plots: &[Plot<'_>], legend: Node<'_>) -> Vec<Entry> {
        let Some(first) = plots.first() else {
            return Vec::new();
        };
        let total: usize = plots.iter().map(|p| p.series.len()).sum();
        let by_point = first.kind.round()
            || (total == 1 && first.kind != Kind::Line && on(first.node, "varyColors"));
        let size = (10.0, 10.0);
        let mut entries = Vec::new();
        if by_point {
            if let Some(series) = first.series.first() {
                for i in 0..series.values.len().max(series.categories.len()) {
                    let holder = series
                        .points
                        .get(&i)
                        .copied()
                        .filter(|d| xml::child(*d, "spPr").is_some())
                        .unwrap_or(series.node);
                    let fill = self.fill(Some(holder), Some(self.accent(i)), size);
                    let name = series
                        .categories
                        .get(i)
                        .filter(|n| !n.is_empty())
                        .cloned()
                        .unwrap_or_else(|| (i + 1).to_string());
                    entries.push((name, fill, None));
                }
            }
        } else {
            for plot in plots {
                for series in &plot.series {
                    let color = self.accent(series.index);
                    let node = Some(series.node);
                    let lined = matches!(plot.kind, Kind::Line | Kind::Scatter)
                        || (plot.kind == Kind::Radar
                            && setting(plot.node, "radarStyle") != Some("filled"));
                    let line = lined
                        .then(|| self.line(node, Some((color, 2.25 * PT))))
                        .flatten();
                    let (fill, stroke) = if line.is_some() {
                        (None, line)
                    } else if lined {
                        // Only marks: a square of their color stands for them.
                        let mark = xml::child(series.node, "marker");
                        (self.fill(mark, Some(color), size), None)
                    } else {
                        (self.fill(node, Some(color), size), None)
                    };
                    entries.push((series.name.clone(), fill, stroke));
                }
            }
        }
        let hidden: Vec<usize> = xml::elements(legend)
            .filter(|n| n.tag_name().name() == "legendEntry" && on(*n, "delete"))
            .filter_map(|n| Some(amount(n, "idx")? as usize))
            .collect();
        entries
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !hidden.contains(i))
            .map(|(_, e)| e)
            .collect()
    }
}

/// The plots of a plot area, or `None` if one is of a kind that is not drawn.
fn plots<'a>(area: Node<'a>) -> Option<Vec<Plot<'a>>> {
    let mut plots = Vec::new();
    let mut total = 0;
    for node in xml::elements(area) {
        if !node.tag_name().name().ends_with("Chart") {
            continue;
        }
        // Surfaces and stock charts would mislead drawn as something else.
        let kind = kind_of(node)?;
        let mut all: Vec<(f64, Node<'a>)> = xml::elements(node)
            .filter(|n| n.tag_name().name() == "ser")
            .enumerate()
            .map(|(i, n)| (amount(n, "order").unwrap_or(i as f64), n))
            .collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let list: Vec<Series<'a>> = all
            .into_iter()
            .take(MAX_SERIES.saturating_sub(total))
            .enumerate()
            .map(|(i, (_, n))| series(n, total + i))
            .collect();
        total += list.len();
        let grouping = match setting(node, "grouping") {
            Some("stacked") => Grouping::Stacked,
            Some("percentStacked") => Grouping::Percent,
            _ => Grouping::Side,
        };
        plots.push(Plot {
            kind,
            grouping,
            node,
            series: list,
            axes: xml::elements(node)
                .filter(|n| n.tag_name().name() == "axId")
                .filter_map(val)
                .map(str::to_string)
                .collect(),
        });
    }
    let empty = plots
        .iter()
        .all(|p| p.series.iter().all(|s| s.values.is_empty()));
    (!empty).then_some(plots)
}

/// The pieces of the chart in `space`, in a box of the given size, or `None`
/// for a kind of chart that is not drawn.
pub(in super::super) fn draw(
    space: Node<'_>,
    palette: Palette<'_>,
    (width, height): (f64, f64),
    usual: f64,
) -> Option<Vec<Part>> {
    let chart = xml::child(space, "chart")?;
    let area = xml::child(chart, "plotArea")?;
    let mut plots = plots(area)?;
    let first = plots.first()?;
    let font = Font {
        family: palette.theme.minor_font.clone(),
        size: usual * PT,
        color: palette.theme_color("tx1").unwrap_or(Color::BLACK),
        bold: false,
    }
    .with(Some(space), palette);
    // Styles count in eights: gray, many colors, then one theme color each.
    let style = space
        .descendants()
        .filter(|n| n.tag_name().name() == "style")
        .filter_map(|n| val(n)?.parse::<usize>().ok())
        .find(|s| (1..=48).contains(s));
    let shades = style.and_then(|s| match (s - 1) % 8 {
        1 => None,
        0 => Some(0),
        n => Some(n - 1),
    });
    let count = if first.kind.round() {
        first.series.first().map_or(1, |s| s.values.len())
    } else {
        plots.iter().map(|p| p.series.len()).sum()
    };
    let mut sheet = Sheet {
        palette,
        font,
        shades: shades.map(|base| (base, count)),
        size: (width, height),
        parts: Vec::new(),
    };

    let background = sheet.fill(Some(space), None, (width, height));
    let border = sheet.line(Some(space), None);
    let whole = Rect::new(0.0, 0.0, width, height);
    sheet.rect(tr("Rectangle"), whole, background, border);

    let pad = (width.min(height) * 0.025).clamp(2.0, 16.0);
    let mut room = Rect::new(
        pad,
        pad,
        (width - pad * 2.0).max(1.0),
        (height - pad * 2.0).max(1.0),
    );

    let total: usize = plots.iter().map(|p| p.series.len()).sum();
    let only = first
        .series
        .first()
        .map(|s| s.name.clone())
        .filter(|n| total == 1 && !n.is_empty());
    let title = xml::child(chart, "title");
    let text = match title {
        // A title left empty shows the usual words.
        Some(title) => words_of(title)
            .or(only)
            .or_else(|| Some(tr("Chart Title").to_string())),
        // A chart of one series is titled by its name unless told not to.
        None => xml::child(chart, "autoTitleDeleted")
            .filter(|n| !val(*n).is_none_or(xml::flag))
            .and(only),
    };
    if let Some(text) = text.filter(|t| !t.is_empty()) {
        let mut heading = sheet.font.clone();
        heading.size *= 1.2;
        heading.bold = true;
        let typed = title.map(|t| xml::child(t, "tx").unwrap_or(t));
        let heading = heading.with(title, palette).with(typed, palette);
        let lines: f64 = text
            .lines()
            .map(|l| (heading.width(l) / room.width).ceil().max(1.0))
            .sum();
        let tall = heading.height() * lines.min(4.0);
        let spot = Rect::new(room.x, room.y, room.width, tall);
        sheet.words(&text, spot, TextAlign::Center, &heading);
        room.y += tall + pad;
        room.height = (room.height - tall - pad).max(1.0);
    }

    if let Some(legend) = xml::child(chart, "legend") {
        let entries = sheet.entries(&plots, legend);
        if !entries.is_empty() {
            room = sheet.legend(legend, &entries, room);
        }
    }

    // A place for the graph that was set by hand.
    let manual = xml::path(area, &["layout", "manualLayout"]).and_then(|m| {
        let part = |name: &str| amount(m, name).filter(|v| (0.0..=1.0).contains(v));
        let rect = Rect::new(
            part("x")? * width,
            part("y")? * height,
            part("w")? * width,
            part("h")? * height,
        );
        Some((rect, setting(m, "layoutTarget") == Some("inner")))
    });
    // A graph drawn in depth is set differently; flat, it finds its own place.
    let deep = xml::elements(area).any(|n| n.tag_name().name().ends_with("3DChart"));
    let manual = manual.filter(|_| !deep);
    let fixed = matches!(manual, Some((_, true)));
    if let Some((rect, _)) = manual {
        room = rect;
    }

    let first_kind = first.kind;
    if first_kind.round() {
        sheet.pie(first, room);
    } else if first_kind == Kind::Radar {
        let axis = Axis {
            node: xml::child(area, "valAx"),
        };
        let usual = first.series.first().map_or("", |s| s.format.as_str());
        let value = ruler(axis, extent(&[first]), true, false, usual, 5.0);
        sheet.radar(first, &value, room);
    } else {
        // Lying bars or upright graphs, as the first one goes.
        plots.retain(|p| {
            if first_kind.upright() {
                p.kind.upright()
            } else {
                p.kind == first_kind
            }
        });
        let axes: Vec<Node<'_>> = xml::elements(area)
            .filter(|n| n.tag_name().name().ends_with("Ax"))
            .collect();
        sheet.graph(&plots, &axes, room, fixed);
    }
    Some(sheet.parts)
}
