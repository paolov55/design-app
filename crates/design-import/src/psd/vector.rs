//! Shape layers: vector paths, fills and strokes.

use super::descriptor::{Descriptor, Value};
use super::pixels::{cmyk_to_rgb, lab_to_rgb};
use super::reader::Reader;
use crate::error::Result;
use crate::types::*;
use tandem_i18n::tr;

const MAX_KNOTS: usize = 200_000;

#[derive(Clone)]
pub(super) struct VectorPath {
    pub segments: Vec<PathSegment>,
    pub fill_rule: FillRule,
    /// Subpaths are subtracted or intersected, which a fill rule only mimics.
    pub boolean_operations: bool,
    /// Subpaths are merged: a line round the result would skip the inner edges.
    pub unions: bool,
    pub inverted: bool,
    pub disabled: bool,
}

#[derive(Default)]
struct Subpath {
    closed: bool,
    /// Incoming handle, anchor, outgoing handle.
    knots: Vec<[Point; 3]>,
}

/// Reads a `vmsk` or `vsms` block. Coordinates are stored as fractions of the
/// canvas.
pub(super) fn read_path(data: &[u8], width: f64, height: f64) -> Result<VectorPath> {
    let mut r = Reader::new(data);
    r.u32()?; // Version.
    let flags = r.u32()?;
    let mut subpaths: Vec<Subpath> = Vec::new();
    let mut boolean_operations = false;
    let mut unions = false;
    // Whether some subpath is a hole or overlap inside the previous one.
    let mut alternate = false;
    let mut knots = 0;
    let fixed = |v: i32| f64::from(v) / f64::from(1 << 24);
    while r.remaining() >= 26 && knots < MAX_KNOTS {
        let mut record = r.sub(26)?;
        match record.u16()? {
            kind @ (0 | 3) => {
                record.u16()?; // Number of knots.
                let operation = record.i16()?;
                // 0 excludes, 1 combines, 2 subtracts, 3 intersects and -1
                // continues the previous compound shape.
                match operation {
                    1 if !subpaths.is_empty() => unions = true,
                    2 => boolean_operations = true,
                    3 if !subpaths.is_empty() => boolean_operations = true,
                    0 | -1 if !subpaths.is_empty() => alternate = true,
                    _ => {}
                }
                subpaths.push(Subpath {
                    closed: kind == 0,
                    knots: Vec::new(),
                });
            }
            1 | 2 | 4 | 5 => {
                let mut point = || -> Result<Point> {
                    let y = fixed(record.i32()?) * height;
                    let x = fixed(record.i32()?) * width;
                    Ok(Point { x, y })
                };
                let knot = [point()?, point()?, point()?];
                if let Some(subpath) = subpaths.last_mut() {
                    subpath.knots.push(knot);
                    knots += 1;
                }
            }
            _ => {}
        }
    }

    let mut segments = Vec::new();
    for subpath in &subpaths {
        let Some(first) = subpath.knots.first() else {
            continue;
        };
        segments.push(PathSegment::MoveTo(first[1]));
        let mut previous = first;
        let mut curve = |from: &[Point; 3], to: &[Point; 3]| {
            let straight = near(from[2], from[1]) && near(to[0], to[1]);
            segments.push(if straight {
                PathSegment::LineTo(to[1])
            } else {
                PathSegment::CubicTo(from[2], to[0], to[1])
            });
        };
        for knot in &subpath.knots[1..] {
            curve(previous, knot);
            previous = knot;
        }
        if subpath.closed {
            curve(previous, first);
            segments.push(PathSegment::Close);
        }
    }
    Ok(VectorPath {
        segments,
        fill_rule: if alternate {
            FillRule::EvenOdd
        } else {
            FillRule::NonZero
        },
        boolean_operations,
        unions,
        inverted: flags & 1 != 0,
        disabled: flags & 4 != 0,
    })
}

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01
}

/// Recognises a path that is exactly a rectangle, rounded rectangle or ellipse
/// so that it stays easy to edit. `origin` is Photoshop's record of the shape
/// tool that drew it (`vogk`).
pub(super) fn primitive(segments: &[PathSegment], origin: Option<&Descriptor>) -> Option<Geometry> {
    let list = origin?.list("keyDescriptorList");
    let [Value::Object(shape)] = list else {
        return None;
    };
    let kind = shape.number("keyOriginType")? as i32;
    let b = shape.object("keyOriginShapeBBox")?;
    let (left, top) = (b.number("Left")?, b.number("Top")?);
    let (right, bottom) = (b.number("Rght")?, b.number("Btom")?);
    let rect = Rect::new(left, top, right - left, bottom - top);

    // The record goes stale when the path is edited, so check that the
    // anchors still sit where such a shape would have them.
    let anchors: Vec<Point> = segments
        .iter()
        .filter_map(|s| match s {
            PathSegment::MoveTo(p) | PathSegment::LineTo(p) => Some(*p),
            PathSegment::CubicTo(_, _, p) | PathSegment::QuadTo(_, p) => Some(*p),
            PathSegment::Close => None,
        })
        .collect();
    let close = |a: f64, b: f64| (a - b).abs() < 1.0;
    let on_x = |p: &Point| close(p.x, left) || close(p.x, right);
    let on_y = |p: &Point| close(p.y, top) || close(p.y, bottom);
    let spans = anchors.iter().any(|p| close(p.x, left))
        && anchors.iter().any(|p| close(p.x, right))
        && anchors.iter().any(|p| close(p.y, top))
        && anchors.iter().any(|p| close(p.y, bottom));
    if !spans || rect.width <= 0.0 || rect.height <= 0.0 {
        return None;
    }
    match kind {
        1 if anchors.iter().all(|p| on_x(p) && on_y(p)) => Some(Geometry::Rect {
            rect,
            rx: 0.0,
            ry: 0.0,
        }),
        2 if anchors.iter().all(|p| on_x(p) || on_y(p)) => {
            let radii = shape.object("keyOriginRRectRadii")?;
            let r = radii.number("topLeft")?;
            // Different radius per corner: keep the path.
            ["topRight", "bottomLeft", "bottomRight"]
                .iter()
                .all(|k| radii.number(k).is_some_and(|v| close(v, r)))
                .then_some(Geometry::Rect { rect, rx: r, ry: r })
        }
        5 => {
            let center = Point {
                x: left + rect.width / 2.0,
                y: top + rect.height / 2.0,
            };
            anchors
                .iter()
                .all(|p| (close(p.x, center.x) && on_y(p)) || (close(p.y, center.y) && on_x(p)))
                .then_some(Geometry::Ellipse {
                    center,
                    rx: rect.width / 2.0,
                    ry: rect.height / 2.0,
                })
        }
        _ => None,
    }
}

/// A color object in any of Photoshop's color spaces.
pub(super) fn color(d: &Descriptor) -> Option<Color> {
    let n = |key| d.number(key);
    let byte = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    let [r, g, b] = if let (Some(r), Some(g), Some(b)) = (n("Rd"), n("Grn"), n("Bl")) {
        [byte(r), byte(g), byte(b)]
    } else if let (Some(r), Some(g), Some(b)) = (n("redFloat"), n("greenFloat"), n("blueFloat")) {
        [byte(r * 255.0), byte(g * 255.0), byte(b * 255.0)]
    } else if let Some(k) = n("Gry") {
        // Percentage of black.
        [byte(255.0 - k * 2.55); 3]
    } else if let (Some(c), Some(m), Some(y), Some(k)) = (n("Cyn"), n("Mgnt"), n("Ylw"), n("Blck"))
    {
        cmyk_to_rgb(
            c as f32 / 100.0,
            m as f32 / 100.0,
            y as f32 / 100.0,
            k as f32 / 100.0,
        )
    } else if let (Some(h), Some(s), Some(v)) = (n("H"), n("Strt"), n("Brgh")) {
        let (s, v) = ((s / 100.0).clamp(0.0, 1.0), (v / 100.0).clamp(0.0, 1.0));
        let h = h.rem_euclid(360.0) / 60.0;
        let f = |offset: f64| {
            let k = (offset + h) % 6.0;
            byte(255.0 * (v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)))
        };
        [f(5.0), f(3.0), f(1.0)]
    } else if let (Some(l), Some(a), Some(b)) = (n("Lmnc"), n("A"), n("B")) {
        lab_to_rgb(l as f32, a as f32, b as f32)
    } else {
        return None;
    };
    Some(Color::rgb(r, g, b))
}

/// Linear interpolation over `(position, value)` stops sorted by position.
fn sample<const N: usize>(stops: &[(f32, [f32; N])], at: f32) -> [f32; N] {
    let after = stops.iter().position(|s| s.0 >= at);
    match after {
        Some(0) => stops[0].1,
        None => stops.last().map_or([0.0; N], |s| s.1),
        Some(i) => {
            let (a, b) = (stops[i - 1], stops[i]);
            let t = if b.0 > a.0 {
                (at - a.0) / (b.0 - a.0)
            } else {
                1.0
            };
            std::array::from_fn(|c| a.1[c] + (b.1[c] - a.1[c]) * t)
        }
    }
}

/// Merges the separate color and transparency stops of a gradient.
pub(super) fn gradient_stops(gradient: &Descriptor) -> Option<Vec<GradientStop>> {
    let objects = |key| {
        gradient.list(key).iter().take(256).filter_map(|v| match v {
            Value::Object(d) => Some(d),
            _ => None,
        })
    };
    let position = |d: &Descriptor| (d.number("Lctn").unwrap_or(0.0) / 4096.0) as f32;
    let mut colors: Vec<(f32, [f32; 3])> = objects("Clrs")
        .map(|s| {
            // Stops set to "foreground" or "background" carry no color.
            let c = s.object("Clr").and_then(color).unwrap_or(Color::BLACK);
            (
                position(s),
                [f32::from(c.r), f32::from(c.g), f32::from(c.b)],
            )
        })
        .collect();
    let mut alphas: Vec<(f32, [f32; 1])> = objects("Trns")
        .map(|s| {
            (
                position(s),
                [(s.number("Opct").unwrap_or(100.0) / 100.0) as f32],
            )
        })
        .collect();
    if colors.is_empty() {
        return None;
    }
    colors.sort_by(|a, b| a.0.total_cmp(&b.0));
    alphas.sort_by(|a, b| a.0.total_cmp(&b.0));
    if alphas.is_empty() {
        alphas.push((0.0, [1.0]));
    }
    let mut positions: Vec<f32> = colors
        .iter()
        .map(|s| s.0)
        .chain(alphas.iter().map(|s| s.0))
        .collect();
    positions.sort_by(f32::total_cmp);
    positions.dedup();
    Some(
        positions
            .into_iter()
            .map(|p| {
                let [r, g, b] = sample(&colors, p).map(|v| v.round() as u8);
                let a = (sample(&alphas, p)[0].clamp(0.0, 1.0) * 255.0).round() as u8;
                GradientStop {
                    offset: p.clamp(0.0, 1.0),
                    color: Color { r, g, b, a },
                }
            })
            .collect(),
    )
}

pub(super) struct Fill {
    pub paint: Paint,
    /// Set when the paint only resembles the original.
    pub note: Option<&'static str>,
}

/// The fill described by a solid-color or gradient descriptor, laid over
/// `bounds`. `None` for patterns and anything unknown.
pub(super) fn fill(d: &Descriptor, bounds: Rect) -> Option<Fill> {
    if let Some(c) = d.object("Clr").and_then(color) {
        return Some(Fill {
            paint: Paint::Solid(c),
            note: None,
        });
    }
    let gradient = d.object("Grad")?;
    let mut stops = gradient_stops(gradient)?;
    if d.bool("Rvrs") == Some(true) {
        stops.reverse();
        for stop in &mut stops {
            stop.offset = 1.0 - stop.offset;
        }
    }
    let scale = d.number("Scl").map_or(1.0, |s| s / 100.0);
    let angle = d.number("Angl").unwrap_or(0.0).to_radians();
    let kind = d.enumeration("Type").unwrap_or("Lnr");
    let center = Point {
        x: bounds.x + bounds.width / 2.0,
        y: bounds.y + bounds.height / 2.0,
    };
    // Photoshop angles turn counter-clockwise.
    let (dx, dy) = (angle.cos(), -angle.sin());
    let note = match kind {
        "Lnr" | "Rdl"
            if d.object("Ofst").is_some_and(|o| {
                o.number("Hrzn") != Some(0.0) || o.number("Vrtc") != Some(0.0)
            }) =>
        {
            Some(tr("The position of a gradient was reset to the center."))
        }
        "Lnr" | "Rdl" | "Rflc"
            if matches!(
                d.enumeration("gradientsInterpolationMethod"),
                Some("Perc" | "Lnr")
            ) =>
        {
            Some(tr("Colors between gradient stops may differ slightly."))
        }
        "Lnr" | "Rdl" | "Rflc" => None,
        _ => Some(tr("This gradient style was replaced by a linear gradient.")),
    };
    let paint = if kind == "Rdl" {
        Paint::RadialGradient {
            center,
            focal: center,
            radius: bounds.width.max(bounds.height) / 2.0 * scale,
            stops,
            spread: Spread::Pad,
            transform: Transform::IDENTITY,
        }
    } else {
        // Long enough to reach the edges of the box at this angle.
        let half_w = bounds.width / 2.0;
        let half_h = bounds.height / 2.0;
        let reach = if dx.abs() * half_h >= dy.abs() * half_w {
            half_w / dx.abs()
        } else {
            half_h / dy.abs()
        } * scale;
        let reach = if reach.is_finite() { reach } else { 0.0 };
        // "Reflected" runs from the middle outwards in both directions.
        let (from, spread) = if kind == "Rflc" {
            (0.0, Spread::Reflect)
        } else {
            (reach, Spread::Pad)
        };
        Paint::LinearGradient {
            start: Point {
                x: center.x - dx * from,
                y: center.y - dy * from,
            },
            end: Point {
                x: center.x + dx * reach,
                y: center.y + dy * reach,
            },
            stops,
            spread,
            transform: Transform::IDENTITY,
        }
    };
    Some(Fill { paint, note })
}

/// The outline described by a `vstk` block. Returns the stroke, whether the
/// shape is filled at all.
pub(super) fn stroke(d: &Descriptor, bounds: Rect, dpi: f64) -> (Option<Stroke>, bool) {
    let filled = d.bool("fillEnabled").unwrap_or(true);
    if d.bool("strokeEnabled") != Some(true) {
        return (None, filled);
    }
    let width = match d.get("strokeStyleLineWidth") {
        Some(Value::Unit([b'#', b'P', b'n', b't'], v)) => v * dpi / 72.0,
        Some(Value::Unit(_, v) | Value::Number(v)) => *v,
        _ => 1.0,
    };
    let Some(Fill { mut paint, .. }) = d.object("strokeStyleContent").and_then(|c| fill(c, bounds))
    else {
        return (None, filled);
    };
    let opacity = d
        .number("strokeStyleOpacity")
        .map_or(1.0, |o| (o / 100.0) as f32);
    match &mut paint {
        Paint::Solid(c) => *c = c.with_opacity(opacity),
        Paint::LinearGradient { stops, .. } | Paint::RadialGradient { stops, .. } => {
            for stop in stops {
                stop.color = stop.color.with_opacity(opacity);
            }
        }
        Paint::Pattern { .. } => {}
    }
    let ends = |key: &str, suffix: &str| d.enumeration(key).is_some_and(|v| v.ends_with(suffix));
    // Dash lengths are multiples of the line width.
    let mut dash: Vec<f64> = d
        .list("strokeStyleLineDashSet")
        .iter()
        .take(64)
        .filter_map(|v| match v {
            Value::Unit(_, n) | Value::Number(n) => Some(n * width),
            _ => None,
        })
        .collect();
    if dash.len() % 2 == 1 {
        dash.extend_from_within(..);
    }
    let align = if ends("strokeStyleLineAlignment", "Inside") {
        StrokeAlign::Inside
    } else if ends("strokeStyleLineAlignment", "Outside") {
        StrokeAlign::Outside
    } else {
        StrokeAlign::Center
    };
    let stroke = Stroke {
        paint,
        width: width.max(0.0),
        cap: if ends("strokeStyleLineCapType", "RoundCap") {
            LineCap::Round
        } else if ends("strokeStyleLineCapType", "SquareCap") {
            LineCap::Square
        } else {
            LineCap::Butt
        },
        join: if ends("strokeStyleLineJoinType", "RoundJoin") {
            LineJoin::Round
        } else if ends("strokeStyleLineJoinType", "BevelJoin") {
            LineJoin::Bevel
        } else {
            LineJoin::Miter
        },
        miter_limit: d.number("strokeStyleMiterLimit").unwrap_or(100.0),
        dash,
        dash_offset: d.number("strokeStyleLineDashOffset").unwrap_or(0.0),
        align,
    };
    (Some(stroke), filled)
}
