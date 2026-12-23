//! Type on a path. The crate has no fonts: give it each glyph's advance width
//! and it returns where to draw each glyph, or bends glyph outlines.
//!
//! Glyph coordinates here are y-down with the origin at the left end of the
//! baseline. Flip the y axis of font outlines that are y-up.

use kurbo::{
    Affine, BezPath, ParamCurve, ParamCurveArclen, ParamCurveDeriv, PathEl, PathSeg, Point, Vec2,
};

use crate::Subpath;
use crate::path::{ACCURACY, SAME};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum GlyphStyle {
    /// Glyphs turn with the path (Illustrator's "Rainbow").
    #[default]
    Rotate,
    /// Glyphs stay upright.
    Upright,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TextPathOptions {
    /// Extra distance from the aligned position (dragging the start bracket).
    pub start: f64,
    pub align: TextAlign,
    /// Positive raises the text above the path.
    pub baseline_shift: f64,
    pub letter_spacing: f64,
    /// Puts the text on the other side, running the other way.
    pub flip: bool,
    pub style: GlyphStyle,
}

/// Where one glyph goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphPlacement {
    /// Index into the advances given to [`layout`].
    pub index: usize,
    /// Maps glyph coordinates to the document.
    pub transform: Affine,
    pub angle_deg: f64,
}

/// A path measured by length.
struct Track {
    segs: Vec<(PathSeg, f64)>,
    length: f64,
    closed: bool,
}

impl Track {
    fn new(path: &Subpath, flip: bool) -> Track {
        let mut path = path.clone();
        if flip {
            path.reverse();
        }
        let segs: Vec<(PathSeg, f64)> = path
            .segments()
            .map(|s| (s, s.arclen(ACCURACY)))
            .filter(|s| s.1 > SAME)
            .collect();
        let length = segs.iter().map(|s| s.1).sum();
        Track {
            segs,
            length,
            closed: path.closed,
        }
    }

    /// Point and unit direction at a distance. Closed paths wrap around; open
    /// paths continue straight past their ends.
    fn at(&self, d: f64) -> (Point, Vec2) {
        let d = if self.closed {
            d.rem_euclid(self.length)
        } else {
            d
        };
        let mut left = d;
        for (i, &(seg, len)) in self.segs.iter().enumerate() {
            if left <= len || i + 1 == self.segs.len() {
                let t = if left <= 0.0 {
                    0.0
                } else if left >= len {
                    1.0
                } else {
                    seg.inv_arclen(left, ACCURACY)
                };
                let c = seg.to_cubic();
                let mut v = match seg {
                    PathSeg::Line(l) => l.p1 - l.p0,
                    _ => c.deriv().eval(t).to_vec2(),
                };
                if v.hypot() < SAME {
                    v = c.eval((t + 1e-3).min(1.0)) - c.eval((t - 1e-3).max(0.0));
                }
                let v = v.normalize();
                let over = if left < 0.0 {
                    left
                } else {
                    (left - len).max(0.0)
                };
                return (seg.eval(t) + v * over, v);
            }
            left -= len;
        }
        (Point::ZERO, Vec2::new(1.0, 0.0))
    }

    /// Distance where a run of this width begins.
    fn origin(&self, width: f64, opts: TextPathOptions) -> f64 {
        opts.start
            + match opts.align {
                TextAlign::Start => 0.0,
                TextAlign::Center => (self.length - width) / 2.0,
                TextAlign::End => self.length - width,
            }
    }
}

/// Places a run of glyphs along the path. Glyphs that do not fit are left out
/// (the overflow Illustrator marks with a "+").
pub fn layout(path: &Subpath, advances: &[f64], opts: TextPathOptions) -> Vec<GlyphPlacement> {
    let track = Track::new(path, opts.flip);
    if track.segs.is_empty() {
        return Vec::new();
    }
    let width: f64 = advances.iter().sum::<f64>()
        + opts.letter_spacing * advances.len().saturating_sub(1) as f64;
    let origin = track.origin(width, opts);
    let mut x = 0.0;
    let mut out = Vec::with_capacity(advances.len());
    for (index, &adv) in advances.iter().enumerate() {
        let mid = origin + x + adv / 2.0;
        let used = x + adv;
        x += adv + opts.letter_spacing;
        let fits = if track.closed {
            used <= track.length + SAME
        } else {
            mid >= -SAME && mid <= track.length + SAME
        };
        if !fits {
            continue;
        }
        let (p, dir) = track.at(mid);
        let angle = match opts.style {
            GlyphStyle::Rotate => dir.atan2(),
            GlyphStyle::Upright => 0.0,
        };
        let transform = Affine::translate(p.to_vec2())
            * Affine::rotate(angle)
            * Affine::translate((-adv / 2.0, -opts.baseline_shift));
        out.push(GlyphPlacement {
            index,
            transform,
            angle_deg: angle.to_degrees(),
        });
    }
    out
}

/// Bends an outline so its baseline follows the path, keeping letters joined on
/// tight curves. `x` is the glyph's position within the run and `run_width` the
/// whole run's width.
pub fn warp(
    glyph: &BezPath,
    path: &Subpath,
    x: f64,
    run_width: f64,
    opts: TextPathOptions,
) -> BezPath {
    let track = Track::new(path, opts.flip);
    if track.segs.is_empty() {
        return glyph.clone();
    }
    let origin = track.origin(run_width, opts) + x;
    let map = |p: Point| {
        let (on, dir) = track.at(origin + p.x);
        on + dir.turn_90() * (p.y - opts.baseline_shift)
    };
    let mut out = BezPath::new();
    let mut last = Point::ZERO;
    let mut start = Point::ZERO;
    let line = |out: &mut BezPath, a: Point, b: Point| {
        let steps = ((b.x - a.x).abs() / 4.0).ceil().clamp(1.0, 256.0) as usize;
        for i in 1..=steps {
            out.line_to(map(a.lerp(b, i as f64 / steps as f64)));
        }
    };
    for &el in glyph.elements() {
        match el {
            PathEl::MoveTo(p) => {
                out.move_to(map(p));
                (last, start) = (p, p);
            }
            PathEl::LineTo(p) => {
                line(&mut out, last, p);
                last = p;
            }
            PathEl::QuadTo(c, p) => {
                out.quad_to(map(c), map(p));
                last = p;
            }
            PathEl::CurveTo(c1, c2, p) => {
                out.curve_to(map(c1), map(c2), map(p));
                last = p;
            }
            PathEl::ClosePath => {
                if last != start {
                    line(&mut out, last, start);
                }
                out.close_path();
                last = start;
            }
        }
    }
    out
}

/// Distance along the path of the point nearest to `p`, for dragging the start
/// bracket.
pub fn distance_at(path: &Subpath, p: Point) -> f64 {
    use kurbo::ParamCurveNearest;
    let mut best = (f64::INFINITY, 0.0);
    let mut done = 0.0;
    for seg in path.segments() {
        let n = seg.nearest(p, ACCURACY);
        if n.distance_sq < best.0 {
            best = (
                n.distance_sq,
                done + seg.subsegment(0.0..n.t).arclen(ACCURACY),
            );
        }
        done += seg.arclen(ACCURACY);
    }
    best.1
}
