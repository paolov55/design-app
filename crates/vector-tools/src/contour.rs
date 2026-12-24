//! Outlines of a soft mask: where its values cross one half, found between the
//! pixels, then fitted with curves that keep the sharp corners.

use kurbo::{Point, Vec2};

use crate::freehand::fit_run;
use crate::{Anchor, AnchorKind, FillRule, Path, Subpath};

/// Settings for [`outlines`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContourOptions {
    /// Largest distance between a curve and the edge found, in pixels.
    pub tolerance: f64,
    /// A turn sharper than this stays a corner.
    pub corner_angle_deg: f64,
    /// Areas and holes smaller than this many square pixels are dropped.
    pub smallest: f64,
}

/// The outlines of the parts of a `width` by `height` field, row by row, that
/// are at least 0.5, in pixels. Holes are outlines too, so fill even-odd.
pub fn outlines(field: &[f32], width: usize, height: usize, options: ContourOptions) -> Path {
    let mut path = Path::new(Vec::new());
    path.fill_rule = FillRule::EvenOdd;
    if width == 0 || height == 0 || field.len() < width * height {
        return path;
    }
    let limit = options.corner_angle_deg.to_radians();
    for ring in rings(field, width, height) {
        if area(&ring).abs() < options.smallest {
            continue;
        }
        // A small shape, such as a letter, is followed more closely.
        let around = ring.len() as f64;
        let tolerance = options.tolerance.min((around / 300.0).max(1.0));
        let (ring, corners) = sharpened(&ring, tolerance * 3.0, limit);
        path.subpaths.extend(fitted(&ring, &corners, tolerance));
    }
    path
}

/// A stretch of a ring that is straight within `tolerance`, from each place a
/// run can start. Long ones only, so that a wide curve is not cut into facets.
fn straights(run: &[Point], tolerance: f64) -> Vec<(usize, usize)> {
    let long = tolerance * 24.0;
    // Tighter than the fit, or the start of a bend is taken along.
    let bend = tolerance.min(1.4);
    // Near the line everywhere, and not bowing to one side of it.
    let straight = |i: usize, j: usize| {
        let along = run[j] - run[i];
        let length = along.hypot();
        if length <= 0.0 {
            return false;
        }
        let mut sum = 0.0;
        for p in &run[i..=j] {
            let off = along.cross(*p - run[i]) / length;
            if off.abs() > bend {
                return false;
            }
            sum += off;
        }
        (sum / (j - i + 1) as f64).abs() < bend * 0.25
    };
    let mut found = Vec::new();
    let mut i = 0;
    while i + 1 < run.len() {
        let mut j = i + 1;
        let mut step = 8;
        while step > 0 {
            if j + step < run.len() && straight(i, j + step) {
                j += step;
                step *= 2;
            } else {
                step /= 2;
            }
        }
        if run[i].distance(run[j]) >= long {
            found.push((i, j));
            i = j;
        } else {
            i += 4;
        }
    }
    found
}

/// Lines and curves through a closed ring of points that starts at its first
/// corner, if it has any.
fn fitted(ring: &[Point], corners: &[usize], tolerance: f64) -> Option<Subpath> {
    let n = ring.len();
    if n < 4 {
        return None;
    }
    let mut points = ring.to_vec();
    points.push(ring[0]);
    let mut corners = corners.to_vec();
    corners.sort_unstable();
    let found = corners.clone();
    let is_corner = |i: usize| found.binary_search(&(i % n)).is_ok();
    // The pieces between places where the curve may break: corners, and the
    // two ends, or the middle of a ring with no corner to start from.
    let mut ends = corners.clone();
    ends.extend([0, n]);
    if corners.len() < 2 {
        ends.push(n / 2);
    }
    ends.sort_unstable();
    ends.dedup();
    // Each piece as (from, to, whether it is a straight line).
    let mut pieces: Vec<(usize, usize, bool)> = Vec::new();
    for w in ends.windows(2) {
        let mut done = w[0];
        for (i, j) in straights(&points[w[0]..=w[1]], tolerance) {
            let (mut i, mut j) = (w[0] + i, w[0] + j);
            // Where a bend leaves a straight side, the line has taken the start
            // of it along: that goes back to the curve.
            let back = tolerance * 9.0;
            let (from, to) = (points[i], points[j]);
            if !is_corner(i) {
                while i < j && points[i].distance(from) < back {
                    i += 1;
                }
            }
            if !is_corner(j) {
                while j > i && points[j].distance(to) < back {
                    j -= 1;
                }
            }
            if i >= j {
                continue;
            }
            if i > done {
                pieces.push((done, i, false));
            }
            pieces.push((i, j, true));
            done = j;
        }
        if done < w[1] {
            pieces.push((done, w[1], false));
        }
    }
    let unit = |v: Vec2| {
        let l = v.hypot();
        if l > 1e-9 { v / l } else { Vec2::ZERO }
    };
    // A few pixels along the ring, to even out its steps.
    let near = |i: usize, forward: bool| {
        let reach = tolerance * 4.0;
        let mut j = i;
        for _ in 0..n / 4 {
            j = if forward { j + 1 } else { j + n - 1 } % n;
            if ring[j].distance(ring[i % n]) >= reach {
                break;
            }
        }
        ring[j]
    };
    // The way the outline runs where one piece meets the next, seen from the
    // piece that leaves (`forward`) or arrives at `at`.
    let tangent = |index: usize, forward: bool| {
        let (from, to, _) = pieces[index];
        let at = if forward { from } else { to };
        let other = if forward {
            pieces[(index + pieces.len() - 1) % pieces.len()]
        } else {
            pieces[(index + 1) % pieces.len()]
        };
        if is_corner(at) {
            unit(near(at, forward) - points[at])
        } else if other.2 {
            let line = unit(points[other.1] - points[other.0]);
            if forward { line } else { -line }
        } else {
            let through = unit(near(at, true) - near(at, false));
            if forward { through } else { -through }
        }
    };
    let mut anchors = vec![Anchor::corner(points[0])];
    let mut smooth_at = Vec::new();
    for (index, &(from, to, line)) in pieces.iter().enumerate() {
        if line {
            anchors.push(Anchor::corner(points[to]));
        } else {
            let mut curves = Vec::new();
            let run = &points[from..=to];
            let (t1, t2) = (tangent(index, true), tangent(index, false));
            fit_run(run, t1, t2, tolerance, &mut curves, 0);
            for (k, c) in curves.iter().enumerate() {
                anchors.last_mut()?.handle_out = Some(c.p1);
                anchors.push(Anchor {
                    handle_in: Some(c.p2),
                    ..Anchor::corner(c.p3)
                });
                if k + 1 < curves.len() {
                    smooth_at.push(anchors.len() - 1);
                }
            }
        }
        if !is_corner(to) {
            smooth_at.push(anchors.len() - 1);
        }
    }
    for i in smooth_at {
        anchors[i].kind = AnchorKind::Smooth;
    }
    let last = anchors.pop()?;
    anchors[0].handle_in = last.handle_in;
    anchors[0].kind = last.kind;
    anchors.iter_mut().for_each(Anchor::tidy);
    (anchors.len() > 1).then(|| Subpath::new(anchors, true))
}

/// The closed polylines round the parts at least 0.5, by marching squares.
fn rings(field: &[f32], width: usize, height: usize) -> Vec<Vec<Point>> {
    // One empty pixel all round closes every ring.
    let (w, h) = (width + 2, height + 2);
    let value = |x: usize, y: usize| -> f32 {
        if x == 0 || y == 0 || x > width || y > height {
            0.0
        } else {
            field[(y - 1) * width + x - 1]
        }
    };
    // An edge of the grid of pixel centres: right of (x, y) or below it.
    let right = |x: usize, y: usize| 2 * (y * w + x);
    let below = |x: usize, y: usize| 2 * (y * w + x) + 1;
    const NONE: usize = usize::MAX;
    // Where the ring goes from each edge it crosses.
    let mut next = vec![NONE; 2 * w * h];
    for y in 0..h - 1 {
        for x in 0..w - 1 {
            let corners = [
                value(x, y),
                value(x + 1, y),
                value(x + 1, y + 1),
                value(x, y + 1),
            ];
            let inside = corners
                .iter()
                .enumerate()
                .fold(0, |bits, (i, &v)| bits | (u8::from(v >= 0.5) << i));
            if inside == 0 || inside == 15 {
                continue;
            }
            let (t, r, b, l) = (right(x, y), below(x + 1, y), right(x, y + 1), below(x, y));
            // Where two corners face each other, the middle says whether they join.
            let joined = corners.iter().sum::<f32>() >= 2.0;
            // Bits: top left, top right, bottom right, bottom left.
            let segments: [Option<(usize, usize)>; 2] = match inside {
                1 => [Some((t, l)), None],
                2 => [Some((r, t)), None],
                3 => [Some((r, l)), None],
                4 => [Some((b, r)), None],
                5 if joined => [Some((t, r)), Some((b, l))],
                5 => [Some((t, l)), Some((b, r))],
                6 => [Some((b, t)), None],
                7 => [Some((b, l)), None],
                8 => [Some((l, b)), None],
                9 => [Some((t, b)), None],
                10 if joined => [Some((l, t)), Some((r, b))],
                10 => [Some((r, t)), Some((l, b))],
                11 => [Some((r, b)), None],
                12 => [Some((l, r)), None],
                13 => [Some((t, r)), None],
                _ => [Some((l, t)), None],
            };
            for (from, to) in segments.into_iter().flatten() {
                next[from] = to;
            }
        }
    }
    let crossing = |edge: usize| {
        let (x, y) = (edge / 2 % w, edge / 2 / w);
        let (x1, y1) = if edge.is_multiple_of(2) {
            (x + 1, y)
        } else {
            (x, y + 1)
        };
        let (a, b) = (value(x, y), value(x1, y1));
        let t = f64::from((0.5 - a) / (b - a)).clamp(0.0, 1.0);
        // Pixel centres are half a pixel in, and the margin one pixel.
        Point::new(
            x as f64 + (x1 - x) as f64 * t - 0.5,
            y as f64 + (y1 - y) as f64 * t - 0.5,
        )
    };
    let mut rings = Vec::new();
    for first in 0..next.len() {
        let mut edge = first;
        let mut ring = Vec::new();
        while next[edge] != NONE {
            ring.push(crossing(edge));
            edge = std::mem::replace(&mut next[edge], NONE);
        }
        if ring.len() > 2 {
            rings.push(ring);
        }
    }
    rings
}

fn area(ring: &[Point]) -> f64 {
    let ahead = ring.iter().cycle().skip(1);
    ring.iter()
        .zip(ahead)
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum::<f64>()
        / 2.0
}

/// The ring with its corners made sharp again, starting at the sharpest one,
/// and where those corners are.
///
/// Edges found between pixels cut every corner off, which would bend the sides
/// next to it. So the points near a corner give way to the place where the two
/// sides, carried on, would meet.
fn sharpened(ring: &[Point], reach: f64, limit: f64) -> (Vec<Point>, Vec<usize>) {
    let n = ring.len();
    // The first point at least `reach` from `i`, going `step` round the ring.
    let away = |i: usize, step: usize| {
        let mut j = i;
        for _ in 0..n / 2 {
            j = (j + step) % n;
            if ring[j].distance(ring[i]) >= reach {
                break;
            }
        }
        j
    };
    let turn: Vec<f64> = (0..n)
        .map(|i| {
            let a = ring[i] - ring[away(i, n - 1)];
            let b = ring[away(i, 1)] - ring[i];
            a.cross(b).atan2(a.dot(b)).abs()
        })
        .collect();
    // The sharpest first, each keeping others out of its neighbourhood.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| turn[b].total_cmp(&turn[a]));
    let start = order[0];
    // Marked by place along the ring, so that noisy pictures, with thousands
    // of corners in one outline, stay quick.
    let mut corners: Vec<usize> = Vec::new();
    let mut taken = vec![false; n];
    let mut is_corner = vec![false; n];
    for i in order {
        if turn[i] < limit {
            break;
        }
        if taken[i] {
            continue;
        }
        corners.push(i);
        is_corner[i] = true;
        for step in [1, n - 1] {
            let mut j = i;
            for _ in 0..n / 2 {
                j = (j + step) % n;
                if ring[j].distance(ring[i]) > reach * 1.5 {
                    break;
                }
                taken[j] = true;
            }
        }
    }
    let mut out: Vec<Option<Point>> = ring.iter().copied().map(Some).collect();
    for &c in &corners {
        // Halfway to the next corner is as far as a side can be trusted.
        let room = |step: usize| {
            (1..n)
                .find(|&k| is_corner[(c + k * step) % n])
                .map_or(n / 2, |k| k / 2)
        };
        // Two points of the side, past the rounding.
        let side = |step: usize| {
            let along = (1..=room(step)).map(|k| ring[(c + k * step) % n]);
            let mut beyond = along
                .skip_while(|p| p.distance(ring[c]) < reach * 0.7)
                .take_while(|p| p.distance(ring[c]) <= reach * 3.0);
            let near = beyond.next()?;
            Some((near, beyond.last()?))
        };
        let (Some((a, far_a)), Some((b, far_b))) = (side(n - 1), side(1)) else {
            continue;
        };
        let (u, v) = (far_a - a, far_b - b);
        let across = u.cross(v);
        if across.abs() < 0.2 * u.hypot() * v.hypot() {
            continue;
        }
        let meet = a + u * ((b - a).cross(v) / across);
        if meet.distance(ring[c]) > reach {
            continue;
        }
        for step in [1, n - 1] {
            for k in 1..=room(step) {
                let j = (c + k * step) % n;
                if ring[j].distance(ring[c]) >= reach * 0.7 {
                    break;
                }
                out[j] = None;
            }
        }
        out[c] = Some(meet);
    }
    let first = corners.first().copied().unwrap_or(start);
    let mut ring = Vec::with_capacity(n);
    let mut found = Vec::new();
    for k in 0..n {
        let i = (first + k) % n;
        let Some(p) = out[i] else { continue };
        if is_corner[i] {
            found.push(ring.len());
        }
        ring.push(p);
    }
    (ring, found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPTIONS: ContourOptions = ContourOptions {
        tolerance: 1.0,
        corner_angle_deg: 55.0,
        smallest: 8.0,
    };

    /// A field with soft edges from a distance to the outside of a shape.
    fn field(side: usize, outside: impl Fn(f64, f64) -> f64) -> Vec<f32> {
        (0..side * side)
            .map(|i| {
                let (x, y) = ((i % side) as f64 + 0.5, (i / side) as f64 + 0.5);
                (0.5 - outside(x, y)).clamp(0.0, 1.0) as f32
            })
            .collect()
    }

    #[test]
    fn a_ring_comes_out_as_two_round_outlines() {
        let ring = field(200, |x, y| {
            let d = (x - 100.0).hypot(y - 100.0);
            (d - 80.0).max(50.0 - d)
        });
        let path = outlines(&ring, 200, 200, OPTIONS);
        assert_eq!(path.subpaths.len(), 2);
        for sub in &path.subpaths {
            assert!(sub.closed);
            assert!(sub.anchors.len() <= 12, "{}", sub.anchors.len());
            // Every point of the curve keeps its distance from the middle.
            for segment in sub.segments() {
                use kurbo::ParamCurve;
                let radii = [0.0, 0.25, 0.5, 0.75]
                    .map(|t| segment.eval(t).distance(Point::new(100.0, 100.0)));
                assert!(
                    radii
                        .iter()
                        .all(|r| (r - 80.0).abs() < 1.2 || (r - 50.0).abs() < 1.2),
                    "{radii:?}"
                );
            }
        }
        assert!(path.contains(Point::new(100.0, 35.0)));
        assert!(!path.contains(Point::new(100.0, 100.0)));
    }

    #[test]
    fn grain_is_traced_without_taking_long() {
        // Every pixel of its own mind, which makes very long, jagged rings.
        let mut seed = 1u32;
        let grain: Vec<f32> = (0..512 * 512)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed % 100) as f32 / 99.0
            })
            .collect();
        let start = std::time::Instant::now();
        assert!(!outlines(&grain, 512, 512, OPTIONS).subpaths.is_empty());
        // Generous, for a debug build on a busy machine.
        assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
    }

    #[test]
    fn a_square_keeps_its_corners_and_specks_are_dropped() {
        let square = field(100, |x, y| {
            let body = (x - 50.0).abs().max((y - 50.0).abs()) - 30.0;
            let speck = (x - 5.0).abs().max((y - 5.0).abs()) - 1.0;
            body.min(speck)
        });
        let path = outlines(&square, 100, 100, OPTIONS);
        assert_eq!(path.subpaths.len(), 1);
        assert_eq!(path.subpaths[0].anchors.len(), 4);
        let bounds = path.bounds().unwrap();
        assert!(
            (bounds.x0 - 20.0).abs() < 0.8 && (bounds.x1 - 80.0).abs() < 0.8,
            "{bounds:?} {:?}",
            path.subpaths[0].anchors
        );
    }
}
