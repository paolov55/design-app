//! Parametric ("live") shapes. Keep the [`Shape`] while it is still editable
//! and call [`Shape::to_path`] to draw it or to turn it into a free path.

use kurbo::{Arc, Point, Rect, Shape as _, Vec2};

use crate::{Anchor, AnchorKind, Path, Subpath};

/// Handle length for a quarter circle of radius 1.
pub const KAPPA: f64 = 0.552_284_749_830_793_6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CornerStyle {
    #[default]
    Round,
    InvertedRound,
    Chamfer,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ArcKind {
    /// Just the curve.
    #[default]
    Open,
    /// Closed through the centre.
    Pie,
    /// Closed by a straight line.
    Chord,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Shape {
    Rectangle {
        rect: Rect,
        /// Top-left, top-right, bottom-right, bottom-left.
        radii: [f64; 4],
        corner: CornerStyle,
    },
    Ellipse {
        rect: Rect,
    },
    Arc {
        rect: Rect,
        /// 0° points right; positive is clockwise.
        start_deg: f64,
        sweep_deg: f64,
        kind: ArcKind,
    },
    /// A donut. `inner` is the hole size as a fraction of the outer size.
    Ring {
        rect: Rect,
        inner: f64,
    },
    Polygon {
        center: Point,
        radius: f64,
        sides: u32,
        /// 0 puts a vertex at the top.
        rotation_deg: f64,
        corner_radius: f64,
    },
    Star {
        center: Point,
        outer: f64,
        inner: f64,
        points: u32,
        rotation_deg: f64,
        corner_radius: f64,
    },
    Line {
        from: Point,
        to: Point,
    },
    Spiral {
        center: Point,
        radius: f64,
        turns: f64,
        /// Radius multiplier per quarter turn going inwards, 0.5 to 0.99.
        decay: f64,
    },
    /// Rectangular grid of `columns` x `rows` cells.
    Grid {
        rect: Rect,
        columns: u32,
        rows: u32,
    },
    PolarGrid {
        rect: Rect,
        rings: u32,
        spokes: u32,
    },
}

impl Shape {
    pub fn rectangle(rect: Rect) -> Self {
        Shape::Rectangle {
            rect: rect.abs(),
            radii: [0.0; 4],
            corner: CornerStyle::Round,
        }
    }

    pub fn rounded_rectangle(rect: Rect, radius: f64) -> Self {
        Shape::Rectangle {
            rect: rect.abs(),
            radii: [radius; 4],
            corner: CornerStyle::Round,
        }
    }

    pub fn ellipse(rect: Rect) -> Self {
        Shape::Ellipse { rect: rect.abs() }
    }

    pub fn to_path(&self) -> Path {
        let one = |s: Subpath| Path::new(vec![s]);
        match *self {
            Shape::Rectangle {
                rect,
                radii,
                corner,
            } => one(rectangle(rect.abs(), radii, corner)),
            Shape::Ellipse { rect } => one(ellipse(rect.abs())),
            Shape::Arc {
                rect,
                start_deg,
                sweep_deg,
                kind,
            } => arc(rect.abs(), start_deg, sweep_deg, kind),
            Shape::Ring { rect, inner } => {
                let rect = rect.abs();
                let inner = inner.clamp(0.0, 0.999);
                let c = rect.center();
                let hole = Rect::from_center_size(c, (rect.width() * inner, rect.height() * inner));
                let mut hole = ellipse(hole);
                hole.reverse();
                Path::new(vec![ellipse(rect), hole])
            }
            Shape::Polygon {
                center,
                radius,
                sides,
                rotation_deg,
                corner_radius,
            } => {
                let n = sides.clamp(3, 1000);
                let pts = (0..n).map(|i| {
                    polar(
                        center,
                        radius,
                        rotation_deg - 90.0 + 360.0 * f64::from(i) / f64::from(n),
                    )
                });
                rounded(one(Subpath::polyline(pts, true)), corner_radius)
            }
            Shape::Star {
                center,
                outer,
                inner,
                points,
                rotation_deg,
                corner_radius,
            } => {
                let n = points.clamp(3, 500) * 2;
                let pts = (0..n).map(|i| {
                    let r = if i % 2 == 0 { outer } else { inner };
                    polar(
                        center,
                        r,
                        rotation_deg - 90.0 + 360.0 * f64::from(i) / f64::from(n),
                    )
                });
                rounded(one(Subpath::polyline(pts, true)), corner_radius)
            }
            Shape::Line { from, to } => one(Subpath::polyline([from, to], false)),
            Shape::Spiral {
                center,
                radius,
                turns,
                decay,
            } => one(spiral(center, radius, turns, decay)),
            Shape::Grid {
                rect,
                columns,
                rows,
            } => grid(rect.abs(), columns, rows),
            Shape::PolarGrid {
                rect,
                rings,
                spokes,
            } => polar_grid(rect.abs(), rings, spokes),
        }
    }
}

/// The rectangle a shape tool draws when dragging from `start` to `end`:
/// `square` is Shift, `from_center` is Alt.
pub fn drag_rect(start: Point, end: Point, square: bool, from_center: bool) -> Rect {
    let mut v = end - start;
    if square {
        let side = v.x.abs().max(v.y.abs());
        v = Vec2::new(side.copysign(v.x), side.copysign(v.y));
    }
    let a = if from_center { start - v } else { start };
    Rect::from_points(a, start + v)
}

fn polar(c: Point, r: f64, deg: f64) -> Point {
    c + Vec2::from_angle(deg.to_radians()) * r
}

fn rounded(mut p: Path, radius: f64) -> Path {
    if radius > 0.0 {
        crate::edit::round_corners(&mut p, radius, None);
    }
    p
}

fn rectangle(r: Rect, radii: [f64; 4], style: CornerStyle) -> Subpath {
    let mut radii = radii.map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 });
    // Shrink all radii together so neighbours never overlap (as CSS does).
    let (w, h) = (r.width(), r.height());
    let mut f: f64 = 1.0;
    for (len, a, b) in [(w, 0, 1), (h, 1, 2), (w, 2, 3), (h, 3, 0)] {
        let sum = radii[a] + radii[b];
        if sum > len && sum > 0.0 {
            f = f.min(len / sum);
        }
    }
    radii.iter_mut().for_each(|v| *v *= f);

    let corners = [
        Point::new(r.x0, r.y0),
        Point::new(r.x1, r.y0),
        Point::new(r.x1, r.y1),
        Point::new(r.x0, r.y1),
    ];
    // Travel direction of the side arriving at each corner.
    let dirs = [
        Vec2::new(0.0, -1.0),
        Vec2::new(1.0, 0.0),
        Vec2::new(0.0, 1.0),
        Vec2::new(-1.0, 0.0),
    ];
    let mut anchors: Vec<Anchor> = Vec::with_capacity(8);
    for i in 0..4 {
        let (c, rad, din, dout) = (corners[i], radii[i], dirs[i], dirs[(i + 1) % 4]);
        if rad < 1e-9 {
            anchors.push(Anchor::corner(c));
            continue;
        }
        let (start, end) = (c - din * rad, c + dout * rad);
        let (mut a, mut b) = (Anchor::corner(start), Anchor::corner(end));
        match style {
            CornerStyle::Round => {
                a.handle_out = Some(start + din * (rad * KAPPA));
                b.handle_in = Some(end - dout * (rad * KAPPA));
            }
            CornerStyle::InvertedRound => {
                a.handle_out = Some(start + dout * (rad * KAPPA));
                b.handle_in = Some(end - din * (rad * KAPPA));
            }
            CornerStyle::Chamfer => {}
        }
        a.detect_kind();
        b.detect_kind();
        anchors.push(a);
        anchors.push(b);
    }
    // Fully rounded sides leave two anchors on the same spot.
    let mut merged: Vec<Anchor> = Vec::with_capacity(anchors.len());
    for a in anchors {
        match merged.last_mut() {
            Some(last) if last.pos.distance(a.pos) < 1e-6 => last.handle_out = a.handle_out,
            _ => merged.push(a),
        }
    }
    if merged.len() > 2 && merged[0].pos.distance(merged[merged.len() - 1].pos) < 1e-6 {
        let last = merged.pop();
        merged[0].handle_in = last.and_then(|a| a.handle_in);
    }
    Subpath::new(merged, true)
}

fn ellipse(r: Rect) -> Subpath {
    let c = r.center();
    let (rx, ry) = (r.width() / 2.0, r.height() / 2.0);
    let a = |pos: (f64, f64), out: (f64, f64)| Anchor::symmetric(pos, out);
    Subpath::new(
        vec![
            a((c.x, r.y0), (rx * KAPPA, 0.0)),
            a((r.x1, c.y), (0.0, ry * KAPPA)),
            a((c.x, r.y1), (-rx * KAPPA, 0.0)),
            a((r.x0, c.y), (0.0, -ry * KAPPA)),
        ],
        true,
    )
}

fn arc(r: Rect, start_deg: f64, sweep_deg: f64, kind: ArcKind) -> Path {
    if sweep_deg.abs() >= 360.0 {
        return Path::new(vec![ellipse(r)]);
    }
    let arc = Arc::new(
        r.center(),
        (r.width() / 2.0, r.height() / 2.0),
        start_deg.to_radians(),
        sweep_deg.to_radians(),
        0.0,
    );
    let mut bez = arc.to_path(0.01);
    match kind {
        ArcKind::Open => {}
        ArcKind::Pie => {
            bez.line_to(r.center());
            bez.close_path();
        }
        ArcKind::Chord => bez.close_path(),
    }
    Path::from_bez(&bez)
}

fn spiral(center: Point, radius: f64, turns: f64, decay: f64) -> Subpath {
    let decay = decay.clamp(0.5, 0.99);
    let quarters = (turns.clamp(0.25, 50.0) * 4.0).round() as u32;
    let mut anchors = Vec::with_capacity(quarters as usize + 1);
    let mut r = radius.abs();
    let mut ang = 0.0f64;
    anchors.push(Anchor::corner(polar(center, r, ang)));
    for _ in 0..quarters {
        let next = r * decay;
        let (p0, p1) = (polar(center, r, ang), polar(center, next, ang + 90.0));
        let t0 = Vec2::from_angle((ang + 90.0).to_radians());
        let t1 = Vec2::from_angle((ang + 180.0).to_radians());
        if let Some(last) = anchors.last_mut() {
            last.handle_out = Some(p0 + t0 * (KAPPA * next));
            last.detect_kind();
        }
        anchors.push(Anchor {
            handle_in: Some(p1 - t1 * (KAPPA * r)),
            ..Anchor::corner(p1)
        });
        r = next;
        ang += 90.0;
    }
    if let Some(last) = anchors.last_mut() {
        last.kind = AnchorKind::Corner;
    }
    Subpath::new(anchors, false)
}

fn line(a: (f64, f64), b: (f64, f64)) -> Subpath {
    Subpath::polyline([a, b], false)
}

fn grid(r: Rect, columns: u32, rows: u32) -> Path {
    let (columns, rows) = (columns.clamp(1, 500), rows.clamp(1, 500));
    let mut subs = vec![rectangle(r, [0.0; 4], CornerStyle::Round)];
    for i in 1..columns {
        let x = r.x0 + r.width() * f64::from(i) / f64::from(columns);
        subs.push(line((x, r.y0), (x, r.y1)));
    }
    for i in 1..rows {
        let y = r.y0 + r.height() * f64::from(i) / f64::from(rows);
        subs.push(line((r.x0, y), (r.x1, y)));
    }
    Path::new(subs)
}

fn polar_grid(r: Rect, rings: u32, spokes: u32) -> Path {
    let (rings, spokes) = (rings.clamp(1, 500), spokes.min(500));
    let c = r.center();
    let mut subs: Vec<Subpath> = (1..=rings)
        .map(|i| {
            let f = f64::from(i) / f64::from(rings);
            ellipse(Rect::from_center_size(c, (r.width() * f, r.height() * f)))
        })
        .collect();
    for i in 0..spokes {
        let v = Vec2::from_angle(std::f64::consts::TAU * f64::from(i) / f64::from(spokes));
        let end = c + Vec2::new(v.x * r.width() / 2.0, v.y * r.height() / 2.0);
        subs.push(line((c.x, c.y), (end.x, end.y)));
    }
    Path::new(subs)
}
