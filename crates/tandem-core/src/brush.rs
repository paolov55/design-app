//! Brushes that follow a line, as Illustrator's: a calligraphic nib, a shape
//! stretched along it, or small shapes scattered beside it. Each gives the
//! area the line covers, to be filled with the line's colour.

use std::f64::consts::{PI, TAU};

use vector_tools::Path;
use vector_tools::kurbo::{self, BezPath, PathEl, Point, Vec2};

use crate::props::{ArtShape, Brush, Tip};

/// The most shapes one line scatters.
const MOST_TIPS: usize = 2000;

/// The area `brush` covers along `path`, `width` pixels wide.
pub fn area(path: &Path, brush: Brush, width: f32) -> BezPath {
    let width = f64::from(width.clamp(0.0, 4000.0));
    let mut out = BezPath::new();
    if width <= 0.0 {
        return out;
    }
    let mut seed = 0;
    for line in lines(path, width) {
        match brush {
            Brush::None => {}
            Brush::Calligraphic { angle, roundness } => {
                nib(&mut out, &line, width, angle, roundness);
            }
            Brush::Art { shape } => art(&mut out, &line, width, shape),
            Brush::Scatter {
                tip,
                spacing,
                jitter,
            } => scatter(&mut out, &line, width, (tip, spacing, jitter), &mut seed),
        }
    }
    out
}

/// A run of straight edges, with how far along it each point is.
struct Line {
    points: Vec<Point>,
    along: Vec<f64>,
}

impl Line {
    fn length(&self) -> f64 {
        self.along.last().copied().unwrap_or(0.0)
    }

    /// The point `distance` along, and the way the line runs there.
    fn at(&self, distance: f64) -> (Point, Vec2) {
        let d = distance.clamp(0.0, self.length());
        let i = self
            .along
            .partition_point(|&a| a < d)
            .clamp(1, self.points.len() - 1);
        let (a, b) = (self.points[i - 1], self.points[i]);
        let span = (self.along[i] - self.along[i - 1]).max(1e-9);
        let t = (d - self.along[i - 1]) / span;
        (a.lerp(b, t), (b - a) / span)
    }
}

/// Every part of `path` as straight edges.
fn lines(path: &Path, width: f64) -> Vec<Line> {
    let mut out = Vec::new();
    let mut points: Vec<Point> = Vec::new();
    let mut done = |points: &mut Vec<Point>| {
        points.dedup_by(|a, b| a.distance(*b) < 1e-6);
        if points.len() > 1 {
            let mut along = vec![0.0];
            let mut total = 0.0;
            for pair in points.windows(2) {
                total += pair[0].distance(pair[1]);
                along.push(total);
            }
            out.push(Line {
                points: std::mem::take(points),
                along,
            });
        }
        points.clear();
    };
    // Fine enough that round lines stay round under a wide brush.
    let tolerance = (width / 200.0).clamp(0.05, 0.25);
    let mut first = Point::ZERO;
    kurbo::flatten(path.to_bez(), tolerance, |el| match el {
        PathEl::MoveTo(p) => {
            done(&mut points);
            first = p;
            points.push(p);
        }
        PathEl::LineTo(p) => points.push(p),
        PathEl::ClosePath => {
            points.push(first);
            done(&mut points);
        }
        PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
    });
    done(&mut points);
    out
}

/// Adds a closed shape, always the same way round, so that shapes lying over
/// each other join instead of cancelling.
fn polygon(out: &mut BezPath, mut points: Vec<Point>) {
    if points.len() < 3 {
        return;
    }
    let n = points.len();
    let area: f64 = (0..n)
        .map(|i| points[i].to_vec2().cross(points[(i + 1) % n].to_vec2()))
        .sum();
    if area < 0.0 {
        points.reverse();
    }
    out.move_to(points[0]);
    for &p in &points[1..] {
        out.line_to(p);
    }
    out.close_path();
}

/// The smallest convex shape round `points`.
fn hull(mut points: Vec<Point>) -> Vec<Point> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let turn = |o: Point, a: Point, b: Point| (a - o).cross(b - o);
    let half = |points: &mut dyn Iterator<Item = &Point>| {
        let mut out: Vec<Point> = Vec::new();
        for &p in points {
            while out.len() > 1 && turn(out[out.len() - 2], out[out.len() - 1], p) <= 0.0 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    };
    let mut lower = half(&mut points.iter());
    lower.extend(half(&mut points.iter().rev()));
    lower
}

/// What a flat or oval pen held at `angle` degrees leaves behind it.
fn nib(out: &mut BezPath, line: &Line, width: f64, angle: f32, roundness: f32) {
    let angle = f64::from(if angle.is_finite() { angle } else { 0.0 }).to_radians();
    let round = f64::from(roundness).clamp(0.05, 1.0);
    let (sin, cos) = angle.sin_cos();
    let shape: Vec<Vec2> = (0..16)
        .map(|i| {
            let (y, x) = (f64::from(i) * TAU / 16.0).sin_cos();
            let (x, y) = (x * width / 2.0, y * width / 2.0 * round);
            Vec2::new(x * cos - y * sin, x * sin + y * cos)
        })
        .collect();
    for pair in line.points.windows(2) {
        let both = pair.iter().flat_map(|&p| shape.iter().map(move |&v| p + v));
        polygon(out, hull(both.collect()));
    }
}

/// Half the width of an art shape `u` of the way along, above and below the
/// line, as shares of the line's width.
fn edges(shape: ArtShape, u: f64, length: f64, width: f64) -> (f64, f64) {
    match shape {
        ArtShape::DryBrush => {
            // Swells at once and thins towards the end, with ragged edges.
            let body = 0.5 * (PI * u).sin().max(0.0).powf(0.35) * (1.0 - 0.45 * u);
            let ragged = |k: f64| 1.0 + 0.18 * (u * k).sin() * (u * k * 0.37).cos();
            let count = length / width.max(1.0);
            (
                body * ragged(count * 9.0),
                body * ragged(count * 13.0 + 2.0),
            )
        }
        // A band with a notch cut from each end.
        ArtShape::Ribbon => (0.5, 0.5),
        ArtShape::Arrow => {
            // A shaft, then a head as long as it is wide.
            let head = (1.0 - width * 1.6 / length.max(1.0)).max(0.3);
            if u < head {
                (0.22, 0.22)
            } else {
                let half = 0.9 * (1.0 - u) / (1.0 - head);
                (half, half)
            }
        }
    }
}

/// An art shape stretched over the whole of `line`.
fn art(out: &mut BezPath, line: &Line, width: f64, shape: ArtShape) {
    let length = line.length();
    let steps = ((length / (width / 6.0).max(2.0)) as usize).clamp(8, 1500);
    let mut places: Vec<f64> = (0..=steps).map(|i| i as f64 / steps as f64).collect();
    if shape == ArtShape::Arrow {
        // The head's corners, where the width jumps.
        let head = (1.0 - width * 1.6 / length.max(1.0)).max(0.3);
        places.extend([head - 1e-6, head]);
        places.sort_by(f64::total_cmp);
    }
    // A notch is as deep as a third of the width, or of a short line.
    let notch = (width * 0.35).min(length / 4.0);
    let side = |u: f64, sign: f64| {
        let (above, below) = edges(shape, u, length, width);
        let (p, way) = line.at(u * length);
        let half = if sign > 0.0 { above } else { below };
        p + Vec2::new(-way.y, way.x) * (sign * half * width)
    };
    // One piece between each pair of places, so that sharp bends do not turn
    // the shape inside out and leave holes.
    for pair in places.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        polygon(
            out,
            vec![side(a, 1.0), side(b, 1.0), side(b, -1.0), side(a, -1.0)],
        );
    }
    if shape == ArtShape::Ribbon {
        // Tails beyond each end, swallow-cut.
        for (end, outward) in [(0.0, -1.0), (length, 1.0)] {
            let (p, way) = line.at(end);
            let normal = Vec2::new(-way.y, way.x) * (width / 2.0);
            let tip = way * (outward * notch);
            polygon(out, vec![p + normal, p + normal + tip, p]);
            polygon(out, vec![p - normal, p, p - normal + tip]);
        }
    }
}

/// A number from 0 to 1 that is the same every time for the same `n`.
fn chance(n: u64) -> f64 {
    let mut x = n.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((x ^ (x >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
}

/// The outline of a scattered shape, one unit across, about its middle.
fn tip_shape(tip: Tip) -> Vec<Vec2> {
    let ring = |n: u32, radius: &dyn Fn(u32) -> f64| {
        (0..n)
            .map(|i| {
                let (y, x) = (f64::from(i) * TAU / f64::from(n) - PI / 2.0).sin_cos();
                Vec2::new(x, y) * radius(i)
            })
            .collect::<Vec<_>>()
    };
    match tip {
        Tip::Dot => ring(20, &|_| 0.5),
        Tip::Square => vec![
            Vec2::new(-0.45, -0.45),
            Vec2::new(0.45, -0.45),
            Vec2::new(0.45, 0.45),
            Vec2::new(-0.45, 0.45),
        ],
        Tip::Star => ring(10, &|i| if i % 2 == 0 { 0.55 } else { 0.23 }),
        Tip::Heart => (0..32)
            .map(|i| {
                let t = f64::from(i) * TAU / 32.0;
                let x = 16.0 * t.sin().powi(3);
                let y = 13.0 * t.cos()
                    - 5.0 * (2.0 * t).cos()
                    - 2.0 * (3.0 * t).cos()
                    - (4.0 * t).cos();
                Vec2::new(x, -y) / 32.0
            })
            .collect(),
        Tip::Leaf => {
            let edge = |i: u32, sign: f64| {
                let u = f64::from(i) / 12.0;
                Vec2::new(u - 0.5, sign * 0.27 * (PI * u).sin())
            };
            let top = (0..12).map(|i| edge(i, -1.0));
            top.chain((1..=12).rev().map(|i| edge(i, 1.0))).collect()
        }
    }
}

/// Copies of a tip every so often along `line`, each a little off as `jitter`
/// says.
fn scatter(
    out: &mut BezPath,
    line: &Line,
    width: f64,
    (tip, spacing, jitter): (Tip, f32, f32),
    seed: &mut u64,
) {
    let length = line.length();
    let step = f64::from(spacing).clamp(0.2, 20.0) * width;
    let jitter = f64::from(jitter).clamp(0.0, 1.0);
    if !step.is_finite() || step <= 0.0 {
        return;
    }
    // Round a closed line the tips are shared out evenly, so that the last does
    // not land on the first.
    let closed = line.points[0].distance(line.points[line.points.len() - 1]) < 1e-6;
    let (step, count) = if closed {
        let count = ((length / step).round() as usize).clamp(1, MOST_TIPS);
        (length / count as f64, count)
    } else {
        (step, ((length / step) as usize + 1).min(MOST_TIPS))
    };
    let shape = tip_shape(tip);
    for i in 0..count {
        let mut roll = || {
            *seed += 1;
            chance(*seed) * 2.0 - 1.0
        };
        let (p, way) = line.at(i as f64 * step);
        let normal = Vec2::new(-way.y, way.x);
        let size = width * (1.0 + 0.5 * jitter * roll());
        let centre = p + normal * (jitter * roll() * width);
        let turn = way.y.atan2(way.x) + jitter * roll() * PI;
        let (sin, cos) = turn.sin_cos();
        let points = shape.iter().map(|v| {
            let v = *v * size;
            centre + Vec2::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
        });
        polygon(out, points.collect());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vector_tools::kurbo::Shape;

    fn straight() -> Path {
        let mut bez = BezPath::new();
        bez.move_to((0.0, 0.0));
        bez.line_to((300.0, 0.0));
        Path::from_bez(&bez)
    }

    #[test]
    fn a_flat_nib_is_thin_one_way_and_wide_the_other() {
        let flat = Brush::Calligraphic {
            angle: 0.0,
            roundness: 0.1,
        };
        let along = area(&straight(), flat, 40.0).bounding_box();
        assert!(along.height() < 6.0 && along.width() > 330.0, "{along:?}");
        let upright = Brush::Calligraphic {
            angle: 90.0,
            roundness: 0.1,
        };
        let across = area(&straight(), upright, 40.0).bounding_box();
        assert!(across.height() > 38.0, "{across:?}");
    }

    #[test]
    fn art_shapes_stretch_from_end_to_end() {
        for shape in [ArtShape::DryBrush, ArtShape::Ribbon, ArtShape::Arrow] {
            let covered = area(&straight(), Brush::Art { shape }, 30.0);
            let bounds = covered.bounding_box();
            assert!(bounds.x0 < 5.0 && bounds.x1 > 295.0, "{shape:?} {bounds:?}");
            assert!(covered.contains(Point::new(150.0, 0.0)), "{shape:?}");
        }
    }

    #[test]
    fn scattered_tips_keep_their_places_and_their_distance() {
        let brush = Brush::Scatter {
            tip: Tip::Dot,
            spacing: 3.0,
            jitter: 0.5,
        };
        let drawn = area(&straight(), brush, 20.0);
        let tips = drawn
            .elements()
            .iter()
            .filter(|e| matches!(e, PathEl::MoveTo(_)));
        assert_eq!(tips.count(), 6);
        assert_eq!(drawn, area(&straight(), brush, 20.0));
    }
}
