//! Tells the simple shapes apart in an outline, which is all some files keep
//! of them.

use tandem_core::vector_tools::kurbo::{BezPath, PathEl, Point, Rect, Vec2};

/// How far along from an end to a corner the handles of a quarter circle sit.
const HANDLE: f64 = 0.552_284_8;

pub(crate) struct Found {
    pub ellipse: bool,
    /// The box before turning.
    pub rect: Rect,
    pub radius: f64,
    /// Degrees clockwise about the middle of the box.
    pub turn: f64,
}

enum Side {
    Straight(Point, Point),
    Curve(Point, Point, Point, Point),
}

/// The one closed outline of `path` as its sides, without those of no length.
fn sides(path: &BezPath) -> Option<Vec<Side>> {
    let mut sides = Vec::new();
    let (mut start, mut at, mut closed) = (None, Point::ZERO, false);
    for element in path.elements() {
        // Nothing may follow the end of the outline.
        if closed {
            return None;
        }
        match *element {
            PathEl::MoveTo(p) if start.is_none() => (start, at) = (Some(p), p),
            PathEl::LineTo(p) if start.is_some() => {
                if p.distance(at) > 0.01 {
                    sides.push(Side::Straight(at, p));
                }
                at = p;
            }
            PathEl::CurveTo(a, b, p) if start.is_some() => {
                sides.push(Side::Curve(at, a, b, p));
                at = p;
            }
            PathEl::ClosePath => closed = true,
            _ => return None,
        }
        if sides.len() > 8 {
            return None;
        }
    }
    let start = start?;
    if at.distance(start) > 0.01 {
        // An open line is no shape.
        if !closed {
            return None;
        }
        sides.push(Side::Straight(at, start));
    }
    Some(sides)
}

/// A rectangle at any angle, a rectangle with round corners, or an ellipse.
pub(crate) fn recognise(path: &BezPath) -> Option<Found> {
    let sides = sides(path)?;
    turned(&sides).or_else(|| rounded(&sides))
}

fn turned(sides: &[Side]) -> Option<Found> {
    let [
        Side::Straight(p, q),
        Side::Straight(_, r),
        Side::Straight(_, s),
        Side::Straight(..),
    ] = sides
    else {
        return None;
    };
    let (p, q, r, s) = (*p, *q, *r, *s);
    let (along, down) = (q - p, r - q);
    let (w, h) = (along.hypot(), down.hypot());
    let tol = (w.min(h) * 0.002).max(0.05);
    // Square corners, and the far sides as long as the near ones.
    if w <= tol || h <= tol || (along.dot(down) / w).abs() > tol || (p + down).distance(s) > tol {
        return None;
    }
    let middle = p.midpoint(r);
    Some(Found {
        ellipse: false,
        rect: Rect::from_center_size(middle, (w, h)),
        radius: 0.0,
        turn: along.atan2().to_degrees(),
    })
}

/// Four quarter circles, with or without straight sides between them.
fn rounded(sides: &[Side]) -> Option<Found> {
    let ends = sides.iter().flat_map(|s| match s {
        Side::Straight(a, b) | Side::Curve(a, _, _, b) => [*a, *b],
    });
    let rect = ends
        .map(|p| Rect::from_points(p, p))
        .reduce(|a, b| a.union(b))?;
    let tol = (rect.width().min(rect.height()) * 0.004).max(0.05);
    if rect.width() <= tol || rect.height() <= tol {
        return None;
    }
    let near = |a: Point, b: Point| a.distance(b) <= tol;
    let corners = [
        Point::new(rect.x0, rect.y0),
        Point::new(rect.x1, rect.y0),
        Point::new(rect.x1, rect.y1),
        Point::new(rect.x0, rect.y1),
    ];
    let mut reaches: Vec<Vec2> = Vec::new();
    let mut seen = [false; 4];
    for side in sides {
        match side {
            Side::Straight(a, b) => {
                let along = |u: f64, v: f64, edge: f64| (u - edge).abs() + (v - edge).abs() <= tol;
                if !(along(a.x, b.x, rect.x0)
                    || along(a.x, b.x, rect.x1)
                    || along(a.y, b.y, rect.y0)
                    || along(a.y, b.y, rect.y1))
                {
                    return None;
                }
            }
            Side::Curve(a, c, d, b) => {
                let (a, c, d, b) = (*a, *c, *d, *b);
                // The corner this quarter turns round shares a line with each
                // of its ends.
                let (i, corner) = corners.iter().enumerate().find(|(_, k)| {
                    ((a.x - k.x).abs() <= tol && (b.y - k.y).abs() <= tol)
                        || ((a.y - k.y).abs() <= tol && (b.x - k.x).abs() <= tol)
                })?;
                if seen[i] || !near(c, a.lerp(*corner, HANDLE)) || !near(d, b.lerp(*corner, HANDLE))
                {
                    return None;
                }
                seen[i] = true;
                for end in [a, b] {
                    let v = end - *corner;
                    reaches.push(Vec2::new(v.x.abs(), v.y.abs()));
                }
            }
        }
    }
    if seen != [true; 4] {
        return None;
    }
    // How far the curves reach along the top and bottom, and down the sides.
    let reach = |pick: fn(&Vec2) -> f64| -> Option<f64> {
        let all: Vec<f64> = reaches.iter().map(pick).filter(|v| *v > tol).collect();
        let first = *all.first()?;
        all.iter()
            .all(|v| (v - first).abs() <= tol)
            .then_some(first)
    };
    let (rx, ry) = (reach(|v| v.x)?, reach(|v| v.y)?);
    let full = (rx - rect.width() / 2.0).abs() <= tol && (ry - rect.height() / 2.0).abs() <= tol;
    if full && sides.len() == 4 {
        return Some(Found {
            ellipse: true,
            rect,
            radius: 0.0,
            turn: 0.0,
        });
    }
    ((rx - ry).abs() <= tol).then_some(Found {
        ellipse: false,
        rect,
        radius: rx,
        turn: 0.0,
    })
}

#[cfg(test)]
mod tests {
    use tandem_core::vector_tools::kurbo::{Affine, Ellipse, RoundedRect, Shape as _};

    use super::*;

    fn closed(mut path: BezPath) -> BezPath {
        if path.elements().last() != Some(&PathEl::ClosePath) {
            path.close_path();
        }
        path
    }

    #[test]
    fn plain_shapes_are_told_from_other_outlines() {
        let oval = closed(Ellipse::new((50.0, 40.0), (30.0, 20.0), 0.0).to_path(0.5));
        let found = recognise(&oval).unwrap();
        assert!(found.ellipse);
        assert!((found.rect.width() - 60.0).abs() < 0.1);

        let card = closed(RoundedRect::new(0.0, 0.0, 200.0, 100.0, 16.0).to_path(0.5));
        let found = recognise(&card).unwrap();
        assert!(!found.ellipse);
        assert!((found.radius - 16.0).abs() < 0.2, "{}", found.radius);

        let square = Rect::new(0.0, 0.0, 80.0, 40.0).to_path(0.1);
        let found = recognise(&(Affine::rotate(0.5) * square)).unwrap();
        assert!((found.turn - 0.5f64.to_degrees()).abs() < 0.01);
        assert!((found.rect.width() - 80.0).abs() < 0.01);

        let mut wedge = BezPath::new();
        wedge.move_to((0.0, 0.0));
        wedge.line_to((100.0, 0.0));
        wedge.line_to((80.0, 50.0));
        wedge.line_to((0.0, 50.0));
        wedge.close_path();
        assert!(recognise(&wedge).is_none());
    }
}
