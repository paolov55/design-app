//! Shape elements and their bounding boxes.

use crate::types::{PathSegment, Point, Rect};
use svgtypes::{SimplePathSegment, SimplifyingPathParser};

/// Longest path kept, to bound memory on hostile input.
const MAX_SEGMENTS: usize = 500_000;

fn pt(x: f64, y: f64) -> Point {
    Point { x, y }
}

/// Parses path data. The second value is false when the data had an error;
/// SVG says to draw everything before it.
pub(super) fn path(d: &str) -> (Vec<PathSegment>, bool) {
    let mut out = Vec::new();
    for segment in SimplifyingPathParser::from(d) {
        let Ok(segment) = segment else {
            return (out, false);
        };
        out.push(match segment {
            SimplePathSegment::MoveTo { x, y } => PathSegment::MoveTo(pt(x, y)),
            SimplePathSegment::LineTo { x, y } => PathSegment::LineTo(pt(x, y)),
            SimplePathSegment::Quadratic { x1, y1, x, y } => {
                PathSegment::QuadTo(pt(x1, y1), pt(x, y))
            }
            SimplePathSegment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => PathSegment::CubicTo(pt(x1, y1), pt(x2, y2), pt(x, y)),
            SimplePathSegment::ClosePath => PathSegment::Close,
        });
        if out.len() >= MAX_SEGMENTS {
            return (out, false);
        }
    }
    (out, true)
}

pub(super) fn polygon(points: &str, close: bool) -> Vec<PathSegment> {
    let mut out: Vec<PathSegment> = svgtypes::PointsParser::from(points)
        .take(MAX_SEGMENTS)
        .enumerate()
        .map(|(i, (x, y))| {
            if i == 0 {
                PathSegment::MoveTo(pt(x, y))
            } else {
                PathSegment::LineTo(pt(x, y))
            }
        })
        .collect();
    if close && !out.is_empty() {
        out.push(PathSegment::Close);
    }
    out
}

/// Parameters in (0, 1) where a cubic's derivative is zero on one axis.
fn extrema(p0: f64, p1: f64, p2: f64, p3: f64) -> impl Iterator<Item = f64> {
    let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
    let b = 2.0 * (p0 - 2.0 * p1 + p2);
    let c = p1 - p0;
    let roots = if a.abs() < 1e-12 {
        [(b.abs() > 1e-12).then(|| -c / b), None]
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            [None, None]
        } else {
            let sq = disc.sqrt();
            [Some((-b + sq) / (2.0 * a)), Some((-b - sq) / (2.0 * a))]
        }
    };
    roots.into_iter().flatten().filter(|t| *t > 0.0 && *t < 1.0)
}

fn cubic(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
}

pub(crate) fn path_bounds(segments: &[PathSegment]) -> Option<Rect> {
    let mut min = pt(f64::INFINITY, f64::INFINITY);
    let mut max = pt(f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut add = |x: f64, y: f64| {
        min = pt(min.x.min(x), min.y.min(y));
        max = pt(max.x.max(x), max.y.max(y));
    };
    let mut cur = Point::default();
    let mut start = Point::default();
    for segment in segments {
        match *segment {
            PathSegment::MoveTo(p) => {
                start = p;
                cur = p;
            }
            PathSegment::LineTo(p) => {
                add(cur.x, cur.y);
                add(p.x, p.y);
                cur = p;
            }
            PathSegment::QuadTo(c, p) => {
                // Same curve written as a cubic.
                let c1 = pt(
                    cur.x + 2.0 / 3.0 * (c.x - cur.x),
                    cur.y + 2.0 / 3.0 * (c.y - cur.y),
                );
                let c2 = pt(p.x + 2.0 / 3.0 * (c.x - p.x), p.y + 2.0 / 3.0 * (c.y - p.y));
                add_cubic(&mut add, cur, c1, c2, p);
                cur = p;
            }
            PathSegment::CubicTo(c1, c2, p) => {
                add_cubic(&mut add, cur, c1, c2, p);
                cur = p;
            }
            PathSegment::Close => cur = start,
        }
    }
    (min.x <= max.x && min.y <= max.y)
        .then(|| Rect::new(min.x, min.y, max.x - min.x, max.y - min.y))
}

fn add_cubic(add: &mut impl FnMut(f64, f64), p0: Point, p1: Point, p2: Point, p3: Point) {
    add(p0.x, p0.y);
    add(p3.x, p3.y);
    for t in extrema(p0.x, p1.x, p2.x, p3.x).chain(extrema(p0.y, p1.y, p2.y, p3.y)) {
        add(
            cubic(p0.x, p1.x, p2.x, p3.x, t),
            cubic(p0.y, p1.y, p2.y, p3.y, t),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Geometry;

    #[test]
    fn curve_bounds_follow_the_curve_not_the_handles() {
        let (segments, ok) = path("M0 0 C0 100 100 100 100 0");
        assert!(ok);
        let b = Geometry::Path(segments).bounds().unwrap();
        assert_eq!((b.width, b.height), (100.0, 75.0));
    }
}
