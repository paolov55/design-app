//! Strokes: caps, joins, dashes, alignment, arrowheads, variable width, and
//! "outline stroke".

use kurbo::{
    BezPath, ParamCurve, ParamCurveArclen, ParamCurveDeriv, PathSeg, Point, Shape as _, Vec2,
};

use crate::boolean::{self, BooleanOp};
use crate::path::{ACCURACY, SAME};
use crate::{Error, Path, Result, Subpath};

/// Accuracy of generated outlines, in pixels.
const TOLERANCE: f64 = 0.01;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Cap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Join {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// Where the stroke sits relative to a closed path. Open paths are always
/// centred.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Align {
    #[default]
    Center,
    Inside,
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum ArrowKind {
    Triangle,
    Chevron,
    Circle,
    Square,
    Diamond,
    Bar,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Arrowhead {
    pub kind: ArrowKind,
    /// Size relative to the stroke width; 1.0 is the normal size.
    pub scale: f64,
}

/// A point of a variable-width profile.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct WidthPoint {
    /// Position along the path, 0 to 1.
    pub at: f64,
    /// Multiplier of the stroke width.
    pub width: f64,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct StrokeStyle {
    pub width: f64,
    pub cap: Cap,
    pub join: Join,
    pub miter_limit: f64,
    /// Alternating dash and gap lengths; empty means solid.
    pub dashes: Vec<f64>,
    pub dash_offset: f64,
    pub align: Align,
    pub start_arrow: Option<Arrowhead>,
    pub end_arrow: Option<Arrowhead>,
    /// Width-tool profile; empty means constant width. Dashes are ignored when
    /// a profile is set.
    pub profile: Vec<WidthPoint>,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        StrokeStyle {
            width: 1.0,
            cap: Cap::Butt,
            join: Join::Miter,
            miter_limit: 4.0,
            dashes: Vec::new(),
            dash_offset: 0.0,
            align: Align::Center,
            start_arrow: None,
            end_arrow: None,
            profile: Vec::new(),
        }
    }
}

impl StrokeStyle {
    pub fn new(width: f64) -> Self {
        StrokeStyle {
            width,
            ..Default::default()
        }
    }

    /// The matching kurbo settings, for renderers that stroke on their own.
    pub fn to_kurbo(&self) -> kurbo::Stroke {
        let cap = match self.cap {
            Cap::Butt => kurbo::Cap::Butt,
            Cap::Round => kurbo::Cap::Round,
            Cap::Square => kurbo::Cap::Square,
        };
        let join = match self.join {
            Join::Miter => kurbo::Join::Miter,
            Join::Round => kurbo::Join::Round,
            Join::Bevel => kurbo::Join::Bevel,
        };
        let mut s = kurbo::Stroke::new(self.width)
            .with_caps(cap)
            .with_join(join)
            .with_miter_limit(self.miter_limit);
        if self.dashes.iter().sum::<f64>() > 0.0 && self.dashes.iter().all(|d| *d >= 0.0) {
            s = s.with_dashes(self.dash_offset, self.dashes.iter().copied());
        }
        s
    }
}

/// Fill geometry that paints the stroke. Fill it with the **non-zero** rule.
/// This is the fast route for drawing; pieces may overlap each other. Use
/// [`outline`] for editable geometry.
pub fn render_outline(path: &Path, style: &StrokeStyle) -> Result<BezPath> {
    if !path.is_finite() || !style.width.is_finite() {
        return Err(Error::NotFinite);
    }
    if style.width <= 0.0 || path.is_empty() {
        return Ok(BezPath::new());
    }
    let aligned = style.align != Align::Center && path.subpaths.iter().all(|s| s.closed);
    if aligned {
        let wide = StrokeStyle {
            width: style.width * 2.0,
            align: Align::Center,
            ..style.clone()
        };
        let band = Path::from_bez(&body(path, &wide));
        let how = match style.align {
            Align::Inside => BooleanOp::Intersect,
            _ => BooleanOp::Subtract,
        };
        return Ok(boolean::boolean(&band, path, how)?.to_bez());
    }

    // Every added piece must wind like the stroker's output, or non-zero
    // filling would cut holes where pieces overlap.
    let sign = winding_sign();
    let mut heads = BezPath::new();
    let mut trimmed = path.clone();
    for s in &mut trimmed.subpaths {
        if s.closed || s.segment_count() == 0 {
            continue;
        }
        for (arrow, at_start) in [(style.start_arrow, true), (style.end_arrow, false)] {
            if let Some(a) = arrow {
                if !at_start {
                    s.reverse();
                }
                add_arrow(&mut heads, s, a, style.width, sign);
                if !at_start {
                    s.reverse();
                }
            }
        }
    }
    let mut out = body(&trimmed, style);
    out.extend(heads);
    Ok(out)
}

/// Object > Expand / Outline Stroke: the stroke as one clean editable shape.
pub fn outline(path: &Path, style: &StrokeStyle) -> Result<Path> {
    let raw = Path::from_bez(&render_outline(path, style)?);
    boolean::unite(&[raw])
}

fn body(path: &Path, style: &StrokeStyle) -> BezPath {
    if !style.profile.is_empty() {
        let mut out = BezPath::new();
        for s in &path.subpaths {
            variable(&mut out, s, style);
        }
        return out;
    }
    let line = path.to_bez();
    let mut settings = style.to_kurbo();
    // Tiny dashes along a long line would be millions of pieces, more than
    // there is memory for. They read as a solid line anyway.
    let repeat: f64 = settings.dash_pattern.iter().sum();
    if repeat > 0.0 && line.perimeter(0.5) > repeat * MAX_DASHES {
        settings.dash_pattern.clear();
    }
    kurbo::stroke(line, &settings, &Default::default(), TOLERANCE)
}

/// The most times a dash pattern is repeated along one path.
const MAX_DASHES: f64 = 50_000.0;

/// Removes `length` of arc from the start of an open subpath.
pub(crate) fn trim_start(s: &mut Subpath, mut length: f64) {
    while length > 0.0 && s.segment_count() > 0 {
        let Some(seg) = s.segment(0) else { return };
        let len = seg.arclen(ACCURACY);
        if len <= length {
            // Keep at least a sliver so the line still has a direction.
            if s.segment_count() == 1 {
                length = len * 0.999;
                continue;
            }
            s.anchors.remove(0);
            s.anchors[0].handle_in = None;
            length -= len;
            continue;
        }
        let t = seg.inv_arclen(length, ACCURACY);
        match seg {
            PathSeg::Cubic(c) => {
                let rest = c.subsegment(t..1.0);
                s.anchors[0].pos = rest.p0;
                s.anchors[0].handle_out = Some(rest.p1);
                s.anchors[1].handle_in = Some(rest.p2);
            }
            other => s.anchors[0].pos = other.eval(t),
        }
        s.anchors[0].handle_in = None;
        return;
    }
}

fn winding_sign() -> f64 {
    let line = kurbo::Line::new((0.0, 0.0), (10.0, 0.0)).to_path(TOLERANCE);
    let st = kurbo::Stroke::new(2.0).with_caps(kurbo::Cap::Butt);
    kurbo::stroke(line, &st, &Default::default(), TOLERANCE)
        .area()
        .signum()
}

/// Appends a single closed loop, turned to wind with `sign`.
fn push(out: &mut BezPath, mut piece: BezPath, sign: f64) {
    if piece.area() * sign < 0.0 {
        piece = piece.reverse_subpaths();
    }
    out.extend(piece);
}

/// Adds an arrowhead at the start of `s` and shortens the line under it.
fn add_arrow(out: &mut BezPath, s: &mut Subpath, a: Arrowhead, width: f64, sign: f64) {
    let Some(seg) = s.segment(0) else { return };
    let c = seg.to_cubic();
    let tip = c.p0;
    let size = width * 4.0 * a.scale.max(0.0);
    if size <= 0.0 {
        return;
    }
    // Aim at the point one arrow length along the line, so curves look right.
    let total = seg.arclen(ACCURACY);
    let base = seg.eval(seg.inv_arclen(size.min(total), ACCURACY));
    let mut dir = tip - base;
    if dir.hypot() < SAME {
        dir = tip - c.p3;
    }
    if dir.hypot() < SAME {
        return;
    }
    let d = dir.normalize();
    let n = d.turn_90();
    let p = |along: f64, across: f64| tip - d * along + n * across;
    let polygon = |out: &mut BezPath, pts: &[Point]| {
        let mut piece = BezPath::new();
        piece.move_to(pts[0]);
        pts[1..].iter().for_each(|&q| piece.line_to(q));
        piece.close_path();
        push(out, piece, sign);
    };
    let shorten = match a.kind {
        ArrowKind::Triangle => {
            polygon(out, &[tip, p(size, size * 0.5), p(size, -size * 0.5)]);
            size * 0.9
        }
        ArrowKind::Chevron => {
            let line = [p(size, size * 0.6), tip, p(size, -size * 0.6)];
            let mut v = BezPath::new();
            v.move_to(line[0]);
            v.line_to(line[1]);
            v.line_to(line[2]);
            let st = kurbo::Stroke::new(width).with_caps(kurbo::Cap::Round);
            push(
                out,
                kurbo::stroke(v, &st, &Default::default(), TOLERANCE),
                sign,
            );
            width * 0.5
        }
        ArrowKind::Circle => {
            push(
                out,
                kurbo::Circle::new(p(size * 0.4, 0.0), size * 0.4).to_path(TOLERANCE),
                sign,
            );
            size * 0.6
        }
        ArrowKind::Square => {
            let h = size * 0.35;
            polygon(out, &[p(0.0, h), p(0.0, -h), p(2.0 * h, -h), p(2.0 * h, h)]);
            h
        }
        ArrowKind::Diamond => {
            let h = size * 0.45;
            polygon(out, &[tip, p(h, -h), p(2.0 * h, 0.0), p(h, h)]);
            h
        }
        ArrowKind::Bar => {
            let h = size * 0.5;
            let t = width * 0.5;
            polygon(out, &[p(-t, h), p(-t, -h), p(t, -h), p(t, h)]);
            0.0
        }
    };
    trim_start(s, shorten);
}

fn profile_at(profile: &[WidthPoint], at: f64) -> f64 {
    let mut before: Option<&WidthPoint> = None;
    let mut after: Option<&WidthPoint> = None;
    for p in profile {
        if p.at <= at && before.is_none_or(|b| p.at >= b.at) {
            before = Some(p);
        }
        if p.at >= at && after.is_none_or(|a| p.at < a.at) {
            after = Some(p);
        }
    }
    match (before, after) {
        (Some(a), Some(b)) if b.at - a.at > 1e-9 => {
            a.width + (b.width - a.width) * (at - a.at) / (b.at - a.at)
        }
        (Some(p), _) | (_, Some(p)) => p.width,
        _ => 1.0,
    }
    .max(0.0)
}

/// Direction of a segment at `t`.
fn tangent(seg: PathSeg, t: f64) -> Vec2 {
    let v = match seg {
        PathSeg::Line(l) => l.p1 - l.p0,
        other => other.to_cubic().deriv().eval(t).to_vec2(),
    };
    if v.hypot() >= SAME {
        return v;
    }
    seg.eval((t + 1e-3).min(1.0)) - seg.eval((t - 1e-3).max(0.0))
}

/// Stroke with a width that changes along the path, built from short straight
/// steps (finer than a pixel at 100 %).
fn variable(out: &mut BezPath, s: &Subpath, style: &StrokeStyle) {
    let lengths: Vec<f64> = s.segments().map(|g| g.arclen(ACCURACY)).collect();
    let total: f64 = lengths.iter().sum();
    if total <= SAME {
        return;
    }
    let mut left: Vec<Point> = Vec::new();
    let mut right: Vec<Point> = Vec::new();
    // Where the direction turns sharply a disc fills the outer notch.
    let mut joints: Vec<(Point, f64)> = Vec::new();
    let mut done = 0.0;
    let mut previous: Option<Vec2> = None;
    let mut first: Option<Vec2> = None;
    for (seg, &len) in s.segments().zip(&lengths) {
        if len <= SAME {
            continue;
        }
        let steps = ((len / 2.0).ceil() as usize).clamp(4, 512);
        for i in 0..=steps {
            let along = len * i as f64 / steps as f64;
            let t = match i {
                0 => 0.0,
                i if i == steps => 1.0,
                _ => seg.inv_arclen(along, ACCURACY),
            };
            let tan = tangent(seg, t);
            if tan.hypot() < SAME {
                continue;
            }
            let dir = tan.normalize();
            let pos = seg.eval(t);
            let half = style.width * profile_at(&style.profile, (done + along) / total) / 2.0;
            if i == 0 {
                first.get_or_insert(dir);
                if previous.is_some_and(|p| p.dot(dir) < 0.996) {
                    joints.push((pos, half));
                }
            }
            previous = Some(dir);
            let n = dir.turn_90() * half;
            left.push(pos + n);
            right.push(pos - n);
        }
        done += len;
    }
    if left.len() < 2 {
        return;
    }
    if s.closed
        && let (Some(a), Some(b), Some(anchor)) = (previous, first, s.anchors.first())
        && a.dot(b) < 0.996
    {
        joints.push((
            anchor.pos,
            style.width * profile_at(&style.profile, 0.0) / 2.0,
        ));
    }
    // Run up one side and back down the other. A closed path gives two loops
    // wound opposite ways, which non-zero filling turns into a band.
    let loop_of = |points: &mut dyn Iterator<Item = Point>| {
        let mut l = BezPath::new();
        if let Some(p) = points.next() {
            l.move_to(p);
        }
        for p in points {
            l.line_to(p);
        }
        l.close_path();
        l
    };
    let sign = if s.closed {
        let a = loop_of(&mut left.iter().copied());
        let b = loop_of(&mut right.iter().rev().copied());
        let sign = if a.area().abs() >= b.area().abs() {
            a.area()
        } else {
            b.area()
        }
        .signum();
        out.extend(a);
        out.extend(b);
        sign
    } else {
        let l = loop_of(&mut left.iter().copied().chain(right.iter().rev().copied()));
        let sign = l.area().signum();
        out.extend(l);
        sign
    };
    if style.cap == Cap::Round && !s.closed {
        for (a, b) in [
            (left[0], right[0]),
            (left[left.len() - 1], right[right.len() - 1]),
        ] {
            joints.push((a.midpoint(b), a.distance(b) / 2.0));
        }
    }
    for (centre, r) in joints {
        if r > SAME {
            push(out, kurbo::Circle::new(centre, r).to_path(TOLERANCE), sign);
        }
    }
}
