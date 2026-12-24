//! The pencil and smooth tools: turns a stream of pointer positions into a few
//! clean curves (Schneider's fitting algorithm).

use kurbo::{CubicBez, ParamCurve, ParamCurveDeriv, Point, Vec2};

use crate::{Anchor, AnchorKind, Path, Subpath};

/// Settings for [`fit`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitOptions {
    /// Largest allowed distance between the drawn points and the curve.
    pub tolerance: f64,
    /// A turn sharper than this stays a corner.
    pub corner_angle_deg: f64,
    /// Close the path if the stroke ends within this distance of its start.
    pub close_distance: f64,
}

impl Default for FitOptions {
    fn default() -> Self {
        FitOptions {
            tolerance: 2.5,
            corner_angle_deg: 60.0,
            close_distance: 8.0,
        }
    }
}

/// Fits curves through pointer positions. Returns `None` for fewer than two
/// distinct points.
pub fn fit(points: &[Point], opts: FitOptions) -> Option<Path> {
    let mut pts: Vec<Point> = Vec::with_capacity(points.len());
    for &p in points {
        if p.is_finite() && pts.last().is_none_or(|l| l.distance(p) > 0.5) {
            pts.push(p);
        }
    }
    if pts.len() < 2 {
        return None;
    }
    let closed = pts.len() > 3 && pts[0].distance(pts[pts.len() - 1]) <= opts.close_distance;
    if closed {
        let first = pts[0];
        *pts.last_mut()? = first;
    }

    let tol = opts.tolerance.max(0.05);
    let mut breaks = vec![0];
    breaks.extend(corners(&pts, opts.corner_angle_deg.to_radians(), tol * 3.0));
    breaks.push(pts.len() - 1);

    let mut curves = Vec::new();
    let mut corner_after = Vec::new();
    for w in breaks.windows(2) {
        let run = &pts[w[0]..=w[1]];
        let n = run.len();
        let t1 = unit(run[(n - 1).min(2)] - run[0]);
        let t2 = unit(run[n.saturating_sub(3)] - run[n - 1]);
        fit_run(run, t1, t2, tol, &mut curves, 0);
        corner_after.push(curves.len());
    }

    let mut anchors = vec![Anchor::corner(curves.first()?.p0)];
    for (k, c) in curves.iter().enumerate() {
        anchors.last_mut()?.handle_out = Some(c.p1);
        let mut a = Anchor {
            handle_in: Some(c.p2),
            ..Anchor::corner(c.p3)
        };
        // Joins made by splitting a smooth run are smooth.
        if !corner_after.contains(&(k + 1)) {
            a.kind = AnchorKind::Smooth;
        }
        anchors.push(a);
    }
    if closed && anchors.len() > 2 {
        let last = anchors.pop()?;
        anchors[0].handle_in = last.handle_in;
    }
    anchors.iter_mut().for_each(Anchor::tidy);
    Some(Path::new(vec![Subpath::new(anchors, closed)]))
}

fn unit(v: Vec2) -> Vec2 {
    let l = v.hypot();
    if l > 1e-12 { v / l } else { Vec2::ZERO }
}

/// Indices where the polyline turns sharply, measured over `reach` pixels.
fn corners(pts: &[Point], limit: f64, reach: f64) -> Vec<usize> {
    let n = pts.len();
    let mut turn = vec![0.0f64; n];
    for i in 1..n - 1 {
        let back = (0..i)
            .rev()
            .find(|&j| pts[j].distance(pts[i]) >= reach)
            .unwrap_or(0);
        let fwd = (i + 1..n)
            .find(|&j| pts[j].distance(pts[i]) >= reach)
            .unwrap_or(n - 1);
        let (a, b) = (unit(pts[i] - pts[back]), unit(pts[fwd] - pts[i]));
        turn[i] = a.cross(b).atan2(a.dot(b)).abs();
    }
    // Keep only the sharpest point of each neighbourhood.
    let mut out: Vec<usize> = Vec::new();
    for i in 1..n - 1 {
        if turn[i] < limit {
            continue;
        }
        match out.last_mut() {
            Some(last) if pts[*last].distance(pts[i]) < reach * 1.5 => {
                if turn[i] > turn[*last] {
                    *last = i;
                }
            }
            _ => out.push(i),
        }
    }
    out
}

pub(crate) fn fit_run(
    pts: &[Point],
    t1: Vec2,
    t2: Vec2,
    tol: f64,
    out: &mut Vec<CubicBez>,
    depth: u32,
) {
    let (p0, p3) = (pts[0], pts[pts.len() - 1]);
    if pts.len() == 2 {
        let d = p0.distance(p3) / 3.0;
        out.push(CubicBez::new(p0, p0 + t1 * d, p3 + t2 * d, p3));
        return;
    }
    let mut u = chord_params(pts);
    let mut curve = solve(pts, &u, t1, t2);
    let (mut err, mut split) = max_error(pts, &u, curve);
    if err > tol && err <= tol * 4.0 {
        for _ in 0..20 {
            reparameterise(pts, &mut u, curve);
            curve = solve(pts, &u, t1, t2);
            (err, split) = max_error(pts, &u, curve);
            if err <= tol {
                break;
            }
        }
    }
    if err <= tol || depth > 24 {
        out.push(curve);
        return;
    }
    let split = split.clamp(1, pts.len() - 2);
    let mut centre = unit(pts[split - 1] - pts[split + 1]);
    if centre == Vec2::ZERO {
        centre = unit(pts[split - 1] - pts[split]).turn_90();
    }
    fit_run(&pts[..=split], t1, centre, tol, out, depth + 1);
    fit_run(&pts[split..], -centre, t2, tol, out, depth + 1);
}

/// Curves through `pts` with the given end directions (`t2` points backwards).
pub(crate) fn fit_open(pts: &[Point], t1: Vec2, t2: Vec2, tolerance: f64) -> Vec<CubicBez> {
    let mut out = Vec::new();
    if pts.len() >= 2 {
        fit_run(pts, unit(t1), unit(t2), tolerance, &mut out, 0);
    }
    out
}

/// The single cubic with the given end tangents that best follows `pts`.
/// `t2` points backwards from the end.
pub(crate) fn fit_single(pts: &[Point], t1: Vec2, t2: Vec2) -> CubicBez {
    let (t1, t2) = (unit(t1), unit(t2));
    let mut u = chord_params(pts);
    let mut curve = solve(pts, &u, t1, t2);
    let mut best = (max_error(pts, &u, curve).0, curve);
    for _ in 0..40 {
        reparameterise(pts, &mut u, curve);
        curve = solve(pts, &u, t1, t2);
        let err = max_error(pts, &u, curve).0;
        if err < best.0 {
            best = (err, curve);
        }
    }
    best.1
}

fn chord_params(pts: &[Point]) -> Vec<f64> {
    let mut u = Vec::with_capacity(pts.len());
    let mut acc = 0.0;
    u.push(0.0);
    for w in pts.windows(2) {
        acc += w[0].distance(w[1]);
        u.push(acc);
    }
    if acc > 0.0 {
        u.iter_mut().for_each(|v| *v /= acc);
    }
    u
}

/// Least-squares handle lengths along the two fixed tangents.
fn solve(pts: &[Point], u: &[f64], t1: Vec2, t2: Vec2) -> CubicBez {
    let (p0, p3) = (pts[0], pts[pts.len() - 1]);
    let (mut c00, mut c01, mut c11, mut x0, mut x1) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (&p, &t) in pts.iter().zip(u) {
        let s = 1.0 - t;
        let (b0, b1, b2, b3) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
        let (a1, a2) = (t1 * b1, t2 * b2);
        c00 += a1.dot(a1);
        c01 += a1.dot(a2);
        c11 += a2.dot(a2);
        let rest = p.to_vec2() - p0.to_vec2() * (b0 + b1) - p3.to_vec2() * (b2 + b3);
        x0 += a1.dot(rest);
        x1 += a2.dot(rest);
    }
    let det = c00 * c11 - c01 * c01;
    let (mut l1, mut l2) = if det.abs() > 1e-9 {
        ((x0 * c11 - x1 * c01) / det, (c00 * x1 - c01 * x0) / det)
    } else {
        (0.0, 0.0)
    };
    let chord = p0.distance(p3);
    let length: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    if l1 < chord * 1e-6 || l2 < chord * 1e-6 || l1 > length * 2.0 || l2 > length * 2.0 {
        (l1, l2) = (chord / 3.0, chord / 3.0);
    }
    CubicBez::new(p0, p0 + t1 * l1, p3 + t2 * l2, p3)
}

fn max_error(pts: &[Point], u: &[f64], c: CubicBez) -> (f64, usize) {
    let mut worst = (0.0, pts.len() / 2);
    for (i, (&p, &t)) in pts.iter().zip(u).enumerate() {
        let d = c.eval(t).distance(p);
        if d > worst.0 {
            worst = (d, i);
        }
    }
    worst
}

/// One Newton step per point towards the nearest curve parameter.
fn reparameterise(pts: &[Point], u: &mut [f64], c: CubicBez) {
    let d1 = c.deriv();
    let d2 = d1.deriv();
    for (&p, t) in pts.iter().zip(u.iter_mut()) {
        let diff = c.eval(*t) - p;
        let v1 = d1.eval(*t).to_vec2();
        let v2 = d2.eval(*t).to_vec2();
        let den = v1.dot(v1) + diff.dot(v2);
        if den.abs() > 1e-12 {
            *t = (*t - diff.dot(v1) / den).clamp(0.0, 1.0);
        }
    }
}
