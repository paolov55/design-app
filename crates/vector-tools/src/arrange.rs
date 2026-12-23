//! Align, distribute and the transform tools. Align and distribute work on
//! bounding rectangles, so they apply to any object (text, images, paths) and
//! return one offset per object.

use kurbo::{Affine, Point, Rect, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Edge {
    Left,
    HCenter,
    Right,
    Top,
    VCenter,
    Bottom,
}

impl Edge {
    fn horizontal(self) -> bool {
        matches!(self, Edge::Left | Edge::HCenter | Edge::Right)
    }

    fn of(self, r: Rect) -> f64 {
        match self {
            Edge::Left => r.x0,
            Edge::HCenter => (r.x0 + r.x1) / 2.0,
            Edge::Right => r.x1,
            Edge::Top => r.y0,
            Edge::VCenter => (r.y0 + r.y1) / 2.0,
            Edge::Bottom => r.y1,
        }
    }

    fn offset(self, d: f64) -> Vec2 {
        if self.horizontal() {
            Vec2::new(d, 0.0)
        } else {
            Vec2::new(0.0, d)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AlignTo {
    Selection,
    Artboard(Rect),
    /// Index of the object that stays put.
    Key(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Axis {
    Horizontal,
    Vertical,
}

fn union(items: &[Rect]) -> Option<Rect> {
    items.iter().copied().reduce(|a, b| a.union(b))
}

/// Offsets that line the objects up.
pub fn align(items: &[Rect], edge: Edge, to: AlignTo) -> Vec<Vec2> {
    let target = match to {
        AlignTo::Selection => union(items),
        AlignTo::Artboard(r) => Some(r),
        AlignTo::Key(i) => items.get(i).copied(),
    };
    let Some(target) = target else {
        return vec![Vec2::ZERO; items.len()];
    };
    items
        .iter()
        .map(|&r| edge.offset(edge.of(target) - edge.of(r)))
        .collect()
}

/// Spaces one edge (or centre) of each object evenly; the two outermost stay.
pub fn distribute(items: &[Rect], edge: Edge) -> Vec<Vec2> {
    let mut out = vec![Vec2::ZERO; items.len()];
    if items.len() < 3 {
        return out;
    }
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| edge.of(items[a]).total_cmp(&edge.of(items[b])));
    let first = edge.of(items[order[0]]);
    let step = (edge.of(items[order[order.len() - 1]]) - first) / (order.len() - 1) as f64;
    for (k, &i) in order.iter().enumerate() {
        out[i] = edge.offset(first + step * k as f64 - edge.of(items[i]));
    }
    out
}

/// Makes the gaps between objects equal. With `gap` the gaps are exactly that,
/// starting from the first object (or the `key` object, which stays put).
/// Without it the outermost objects stay and the gaps share the room.
pub fn distribute_spacing(
    items: &[Rect],
    axis: Axis,
    gap: Option<f64>,
    key: Option<usize>,
) -> Vec<Vec2> {
    let mut out = vec![Vec2::ZERO; items.len()];
    if items.len() < 2 || (gap.is_none() && items.len() < 3) {
        return out;
    }
    let (lo, hi) = match axis {
        Axis::Horizontal => (Edge::Left, Edge::Right),
        Axis::Vertical => (Edge::Top, Edge::Bottom),
    };
    let size = |r: Rect| hi.of(r) - lo.of(r);
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| {
        (lo.of(items[a]) + hi.of(items[a])).total_cmp(&(lo.of(items[b]) + hi.of(items[b])))
    });
    let start = lo.of(items[order[0]]);
    let gap = gap.unwrap_or_else(|| {
        let end = hi.of(items[order[order.len() - 1]]);
        let used: f64 = items.iter().map(|&r| size(r)).sum();
        (end - start - used) / (items.len() - 1) as f64
    });
    let mut at = start;
    for &i in &order {
        out[i] = lo.offset(at - lo.of(items[i]));
        at += size(items[i]) + gap;
    }
    if let Some(k) = key.filter(|&k| k < items.len()) {
        let back = out[k];
        out.iter_mut().for_each(|v| *v -= back);
    }
    out
}

fn about(p: Point, m: Affine) -> Affine {
    Affine::translate(p.to_vec2()) * m * Affine::translate(-p.to_vec2())
}

/// Rotate tool: positive is clockwise on screen.
pub fn rotate(deg: f64, pivot: Point) -> Affine {
    about(pivot, Affine::rotate(deg.to_radians()))
}

/// Scale tool.
pub fn scale(sx: f64, sy: f64, pivot: Point) -> Affine {
    about(pivot, Affine::scale_non_uniform(sx, sy))
}

/// Shear tool; angles in degrees, each kept short of 90.
pub fn shear(x_deg: f64, y_deg: f64, pivot: Point) -> Affine {
    let t = |d: f64| d.clamp(-89.0, 89.0).to_radians().tan();
    about(pivot, Affine::new([1.0, t(y_deg), t(x_deg), 1.0, 0.0, 0.0]))
}

/// Reflect tool: mirrors across the line through `pivot` at `axis_deg`
/// (0 = horizontal line, so the object flips upside down).
pub fn reflect(axis_deg: f64, pivot: Point) -> Affine {
    let a = axis_deg.to_radians();
    about(
        pivot,
        Affine::rotate(a) * Affine::FLIP_Y * Affine::rotate(-a),
    )
}
