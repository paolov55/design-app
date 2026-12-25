//! Changing just the part of a path that a stroke passes over, as with
//! Illustrator's Smooth and Path Eraser tools.

use kurbo::{BezPath, Line, ParamCurve, ParamCurveArclen, ParamCurveNearest, PathSeg, Point};

use crate::freehand::{FitOptions, fit};
use crate::{Path, Subpath};

/// How many times a touched stretch is averaged with its neighbours.
const PASSES: usize = 32;
/// The most points one segment is looked at in.
const MOST_SAMPLES: usize = 2000;

/// A point of a path: `at` is the segment's index plus the parameter in it.
#[derive(Clone, Copy)]
struct Sample {
    at: f64,
    point: Point,
}

/// Points along segments `first..=last`, no more than `step` apart.
fn samples(sub: &Subpath, first: usize, last: usize, step: f64) -> Vec<Sample> {
    let mut out: Vec<Sample> = Vec::new();
    for i in first..=last {
        let Some(segment) = sub.segment(i) else {
            continue;
        };
        let count = ((segment.arclen(0.1) / step).ceil() as usize).clamp(4, MOST_SAMPLES);
        // Each joint is taken once.
        for k in usize::from(!out.is_empty())..=count {
            let t = k as f64 / count as f64;
            out.push(Sample {
                at: i as f64 + t,
                point: segment.eval(t),
            });
        }
    }
    out
}

fn distance(point: Point, stroke: &[Point]) -> f64 {
    let lines = stroke.windows(2).map(|w| {
        Line::new(w[0], w[1])
            .nearest(point, 0.01)
            .distance_sq
            .sqrt()
    });
    let ends = stroke.iter().map(|p| p.distance(point));
    lines.chain(ends).fold(f64::INFINITY, f64::min)
}

/// Smooths the parts of `path` within `radius` of the stroke, leaving the
/// rest as it is. Says whether anything was touched.
pub fn smooth_along(path: &mut Path, stroke: &[Point], radius: f64) -> bool {
    let mut touched = false;
    for sub in &mut path.subpaths {
        touched |= smooth_subpath(sub, stroke, radius.max(0.5));
    }
    touched
}

fn smooth_subpath(sub: &mut Subpath, stroke: &[Point], radius: f64) -> bool {
    let count = sub.segment_count();
    let near = |sub: &Subpath, i: usize| {
        samples(sub, i, i, radius / 8.0)
            .iter()
            .any(|s| distance(s.point, stroke) <= radius)
    };
    let hit: Vec<bool> = (0..count).map(|i| near(sub, i)).collect();
    if !hit.contains(&true) {
        return false;
    }
    // A closed shape is opened at an untouched segment, if it has one, so the
    // touched stretch does not run over the end of the list.
    let closed = sub.closed;
    let turn = hit.iter().position(|h| !h).filter(|_| closed);
    let mut open = sub.clone();
    let mut hit = hit;
    if let Some(turn) = turn {
        open.anchors.rotate_left(turn);
        hit.rotate_left(turn);
    }
    if closed {
        open.anchors.extend(open.anchors.first().copied());
        open.closed = false;
    }
    let (Some(first), Some(last)) = (hit.iter().position(|h| *h), hit.iter().rposition(|h| *h))
    else {
        return false;
    };
    let mut points: Vec<Point> = samples(&open, first, last, radius / 8.0)
        .iter()
        .map(|s| s.point)
        .collect();
    let weights: Vec<f64> = points
        .iter()
        .map(|&p| (2.0 - distance(p, stroke) / radius).clamp(0.0, 1.0))
        .collect();
    for _ in 0..PASSES {
        let before = points.clone();
        for i in 1..points.len().saturating_sub(1) {
            let middle = before[i - 1].midpoint(before[i + 1]);
            points[i] = before[i].lerp(middle, weights[i]);
        }
    }
    let options = FitOptions {
        tolerance: radius / 12.0,
        close_distance: 0.0,
        ..FitOptions::default()
    };
    let Some(mut fitted) = fit(&points, options)
        .and_then(|p| p.subpaths.into_iter().next())
        .map(|s| s.anchors)
    else {
        return false;
    };
    // The ends of the stretch keep their places and their outer handles.
    let (start, end) = (open.anchors[first], open.anchors[last + 1]);
    if let Some(a) = fitted.first_mut() {
        a.pos = start.pos;
        a.handle_in = start.handle_in;
        a.detect_kind();
    }
    if let Some(a) = fitted.last_mut() {
        a.pos = end.pos;
        a.handle_out = end.handle_out;
        a.detect_kind();
    }
    open.anchors.splice(first..=last + 1, fitted);
    if closed {
        // Fold the repeated first point back into one.
        if let Some(repeat) = open.anchors.pop()
            && let Some(a) = open.anchors.first_mut()
        {
            a.handle_in = repeat.handle_in;
            a.detect_kind();
        }
        open.closed = true;
    }
    *sub = open;
    true
}

/// Removes the parts of `path` within `radius` of the stroke. What is left of
/// each subpath stays, as open pieces. Says whether anything was removed.
pub fn erase_along(path: &mut Path, stroke: &[Point], radius: f64) -> bool {
    let radius = radius.max(0.5);
    let mut touched = false;
    let mut kept = Vec::new();
    for sub in &path.subpaths {
        match erase_subpath(sub, stroke, radius) {
            Some(pieces) => {
                touched = true;
                kept.extend(pieces);
            }
            None => kept.push(sub.clone()),
        }
    }
    path.subpaths = kept;
    touched
}

/// The pieces left of `sub`, or None when the stroke misses it.
fn erase_subpath(sub: &Subpath, stroke: &[Point], radius: f64) -> Option<Vec<Subpath>> {
    let count = sub.segment_count();
    if count == 0 {
        return None;
    }
    let all = samples(sub, 0, count - 1, radius / 8.0);
    // The stretches that stay, as ranges of `Sample::at`.
    let mut stays: Vec<(f64, f64)> = Vec::new();
    let mut from: Option<f64> = None;
    let mut hit = false;
    for (i, sample) in all.iter().enumerate() {
        if distance(sample.point, stroke) <= radius {
            hit = true;
            if let Some(from) = from.take() {
                stays.push((from, all[i - 1].at));
            }
        } else if from.is_none() {
            from = Some(sample.at);
        }
    }
    if !hit {
        return None;
    }
    if let Some(from) = from {
        stays.push((from, count as f64));
    }
    let mut pieces: Vec<BezPath> = stays.iter().map(|&(a, b)| piece(sub, a, b)).collect();
    // On a closed shape the last stretch runs on into the first.
    let end = count as f64;
    if sub.closed
        && pieces.len() > 1
        && stays.first().is_some_and(|s| s.0 == 0.0)
        && stays.last().is_some_and(|s| s.1 == end)
        && let Some(mut last) = pieces.pop()
    {
        last.extend(pieces[0].elements().iter().skip(1).copied());
        pieces[0] = last;
    }
    let pieces = pieces
        .iter()
        .filter(|p| p.segments().map(|s| s.arclen(0.1)).sum::<f64>() > radius / 2.0)
        .flat_map(|p| Path::from_bez(p).subpaths)
        .collect();
    Some(pieces)
}

/// The curve of `sub` between two sample positions.
fn piece(sub: &Subpath, from: f64, to: f64) -> BezPath {
    let mut out = BezPath::new();
    for i in from.floor() as usize..to.ceil() as usize {
        let Some(segment) = sub.segment(i) else {
            continue;
        };
        let t0 = (from - i as f64).max(0.0);
        let t1 = (to - i as f64).min(1.0);
        if t1 - t0 < 1e-9 {
            continue;
        }
        let part = segment.subsegment(t0..t1);
        if out.elements().is_empty() {
            out.move_to(part.start());
        }
        match part {
            PathSeg::Line(l) => out.line_to(l.p1),
            PathSeg::Quad(q) => out.quad_to(q.p1, q.p2),
            PathSeg::Cubic(c) => out.curve_to(c.p1, c.p2, c.p3),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> Path {
        let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        Path::new(vec![Subpath::polyline(corners, true)])
    }

    #[test]
    fn erasing_the_middle_of_a_line_leaves_two_ends() {
        let line = Subpath::polyline([(0.0, 0.0), (100.0, 0.0)], false);
        let mut path = Path::new(vec![line]);
        assert!(!erase_along(&mut path, &[Point::new(50.0, 40.0)], 5.0));
        assert!(erase_along(&mut path, &[Point::new(50.0, 0.0)], 5.0));
        assert_eq!(path.subpaths.len(), 2);
        assert!((path.length() - 89.0).abs() < 2.0, "{}", path.length());
    }

    #[test]
    fn erasing_a_side_opens_a_closed_shape_in_one_piece() {
        let mut path = square();
        let stroke = [Point::new(40.0, 0.0), Point::new(60.0, 0.0)];
        assert!(erase_along(&mut path, &stroke, 5.0));
        assert_eq!(path.subpaths.len(), 1);
        assert!(!path.subpaths[0].closed);
        assert!((path.length() - 370.0).abs() < 3.0, "{}", path.length());
    }

    #[test]
    fn erasing_all_of_a_shape_leaves_nothing() {
        let mut path = square();
        let stroke: Vec<Point> = square().subpaths[0]
            .anchors
            .iter()
            .chain(square().subpaths[0].anchors.first())
            .map(|a| a.pos)
            .collect();
        assert!(erase_along(&mut path, &stroke, 8.0));
        assert!(path.is_empty());
    }

    #[test]
    fn smoothing_rounds_the_touched_corner_alone() {
        let mut path = square();
        assert!(smooth_along(&mut path, &[Point::new(100.0, 0.0)], 20.0));
        assert!(path.subpaths[0].closed);
        // The touched corner is cut off; the far one is where it was.
        assert!(path.nearest(Point::new(100.0, 0.0)).unwrap().distance > 4.0);
        assert!(path.nearest(Point::new(0.0, 100.0)).unwrap().distance < 0.5);
        assert!(!smooth_along(&mut path, &[Point::new(500.0, 500.0)], 20.0));
    }

    #[test]
    fn smoothing_flattens_a_wobbly_line_and_keeps_its_ends() {
        let wobble = (0..=20).map(|i| (f64::from(i) * 5.0, if i % 2 == 0 { 0.0 } else { 4.0 }));
        let mut path = Path::new(vec![Subpath::polyline(wobble, false)]);
        let stroke = [Point::new(0.0, 2.0), Point::new(100.0, 2.0)];
        assert!(smooth_along(&mut path, &stroke, 12.0));
        let sub = &path.subpaths[0];
        assert!(sub.anchors.len() < 10, "{}", sub.anchors.len());
        assert_eq!(sub.anchors[0].pos, Point::new(0.0, 0.0));
        assert_eq!(sub.anchors.last().unwrap().pos, Point::new(100.0, 0.0));
        let middle = path.nearest(Point::new(50.0, 2.0)).unwrap();
        assert!(middle.distance < 1.2, "{}", middle.distance);
    }
}
