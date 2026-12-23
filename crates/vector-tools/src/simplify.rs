//! Simplify and smooth: fewer anchors for the same shape, or a softer shape.

use kurbo::{ParamCurve, ParamCurveArclen, PathSeg, Point, Vec2};

use crate::path::{ACCURACY, SAME};
use crate::{Anchor, AnchorKind, Path, Subpath};

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SimplifyOptions {
    /// Largest distance the new path may stray from the old one.
    pub tolerance: f64,
    /// Anchors turning more sharply than this are kept as corners.
    pub corner_angle_deg: f64,
}

impl Default for SimplifyOptions {
    fn default() -> Self {
        SimplifyOptions {
            tolerance: 1.0,
            corner_angle_deg: 40.0,
        }
    }
}

/// Removes anchors the shape does not need. Corners stay exactly where they
/// were.
pub fn simplify(path: &Path, opts: SimplifyOptions) -> Path {
    Path {
        subpaths: path
            .subpaths
            .iter()
            .map(|s| simplify_subpath(s, opts))
            .collect(),
        fill_rule: path.fill_rule,
    }
}

/// Unit directions of travel at the start and end of a segment.
fn directions(s: PathSeg) -> (Vec2, Vec2) {
    let c = s.to_cubic();
    let pts = [c.p0, c.p1, c.p2, c.p3];
    let start = pts[1..]
        .iter()
        .map(|&p| p - c.p0)
        .find(|v| v.hypot() > SAME);
    let end = pts[..3]
        .iter()
        .rev()
        .map(|&p| c.p3 - p)
        .find(|v| v.hypot() > SAME);
    (
        start.map_or(Vec2::ZERO, |v| v.normalize()),
        end.map_or(Vec2::ZERO, |v| v.normalize()),
    )
}

fn turn(a: Vec2, b: Vec2) -> f64 {
    a.cross(b).atan2(a.dot(b)).abs()
}

fn simplify_subpath(s: &Subpath, opts: SimplifyOptions) -> Subpath {
    let segs: Vec<PathSeg> = s.segments().filter(|g| g.arclen(ACCURACY) > SAME).collect();
    let n = segs.len();
    if n < 2 {
        return s.clone();
    }
    let limit = opts.corner_angle_deg.to_radians();
    let tol = opts.tolerance.max(0.01);
    let is_corner =
        |i: usize| turn(directions(segs[(i + n - 1) % n]).1, directions(segs[i]).0) > limit;

    // Start a closed path at a corner if it has one.
    let first = if s.closed {
        (0..n).find(|&i| is_corner(i))
    } else {
        None
    };
    let order: Vec<PathSeg> = (0..n).map(|k| segs[(k + first.unwrap_or(0)) % n]).collect();
    let seam_smooth = s.closed && first.is_none();

    let mut runs: Vec<Vec<PathSeg>> = vec![Vec::new()];
    for (k, seg) in order.iter().enumerate() {
        if k > 0 && turn(directions(order[k - 1]).1, directions(*seg).0) > limit {
            runs.push(Vec::new());
        }
        if let Some(run) = runs.last_mut() {
            run.push(*seg);
        }
    }

    let mut out: Vec<Anchor> = vec![Anchor::corner(order[0].start())];
    for run in &runs {
        let mut t1 = directions(run[0]).0;
        let mut t2 = -directions(run[run.len() - 1]).1;
        if seam_smooth && runs.len() == 1 {
            let through = (t1 - t2).normalize();
            (t1, t2) = (through, -through);
        }
        let joint = out.len() - 1;
        fit_run(run, t1, t2, tol, &mut out);
        // Anchors added inside a run are smooth; run ends are corners.
        for a in out[joint + 1..].iter_mut() {
            a.kind = AnchorKind::Smooth;
        }
        if let Some(a) = out.last_mut() {
            a.kind = AnchorKind::Corner;
        }
    }
    if s.closed && out.len() > 2 {
        let last = out
            .pop()
            .unwrap_or_else(|| Anchor::corner(order[0].start()));
        out[0].handle_in = last.handle_in;
    }
    for a in &mut out {
        a.tidy();
        a.detect_kind();
    }
    Subpath::new(out, s.closed)
}

/// Appends the fitted run to `out`, whose last anchor is the start of the run.
fn fit_run(run: &[PathSeg], t1: Vec2, t2: Vec2, tol: f64, out: &mut Vec<Anchor>) {
    let start = run[0].start();
    let end = run[run.len() - 1].end();
    let chord = kurbo::Line::new(start, end);
    let mut pts: Vec<Point> = vec![start];
    let mut straight = start.distance(end) > SAME;
    for seg in run {
        let len = seg.arclen(ACCURACY);
        let steps = ((len / 3.0).ceil() as usize).clamp(8, 200);
        for i in 1..=steps {
            let p = seg.eval(i as f64 / steps as f64);
            use kurbo::ParamCurveNearest;
            straight &= chord.nearest(p, ACCURACY).distance_sq.sqrt() <= tol * 0.5;
            pts.push(p);
        }
    }
    if straight {
        out.push(Anchor::corner(end));
        return;
    }
    let pieces = crate::freehand::fit_open(&pts, t1, t2, tol);
    for c in pieces {
        if let Some(a) = out.last_mut() {
            a.handle_out = Some(c.p1);
        }
        out.push(Anchor {
            handle_in: Some(c.p2),
            ..Anchor::corner(c.p3)
        });
    }
}

/// The smooth tool: pulls handles towards a flowing curve through the anchors.
/// `strength` runs from 0 (unchanged) to 1.
pub fn smooth(path: &Path, strength: f64) -> Path {
    let k = strength.clamp(0.0, 1.0);
    let mut out = path.clone();
    for (s, src) in out.subpaths.iter_mut().zip(&path.subpaths) {
        let n = src.anchors.len();
        if n < 3 || k == 0.0 {
            continue;
        }
        for i in 0..n {
            let a = src.anchors[i];
            let prev = if i == 0 && !src.closed {
                a
            } else {
                src.anchors[(i + n - 1) % n]
            };
            let next = if i + 1 == n && !src.closed {
                a
            } else {
                src.anchors[(i + 1) % n]
            };
            let dir = next.pos - prev.pos;
            if dir.hypot() < SAME {
                continue;
            }
            let dir = dir.normalize();
            let blend = |old: Option<Point>, other: Point, sign: f64| {
                let target = a.pos + dir * (sign * a.pos.distance(other) / 3.0);
                Some(old.unwrap_or(a.pos).lerp(target, k))
            };
            let t = &mut s.anchors[i];
            t.handle_in = (i > 0 || src.closed)
                .then(|| blend(a.handle_in, prev.pos, -1.0))
                .flatten();
            t.handle_out = (i + 1 < n || src.closed)
                .then(|| blend(a.handle_out, next.pos, 1.0))
                .flatten();
            t.tidy();
            t.detect_kind();
        }
    }
    out
}

/// Object > Path > Add Anchor Points: a new anchor in the middle of every
/// segment, leaving the shape unchanged.
pub fn add_midpoints(path: &mut Path) {
    for si in 0..path.subpaths.len() {
        for seg in (0..path.subpaths[si].segment_count()).rev() {
            // Indices stay valid because we work from the end.
            let _ = crate::edit::insert_anchor(path, si, seg, 0.5);
        }
    }
}
