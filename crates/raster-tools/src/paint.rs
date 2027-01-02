//! Brush strokes, stored as points so they stay editable and resolution independent. The same
//! stroke drives painting, erasing, mask painting, cloning, healing, dodge and burn.

use serde::{Deserialize, Serialize};

use crate::geom::Point;
use crate::image::{Mask, finite, to_u8, unit};

/// Largest brush diameter in source pixels, as in Photoshop.
pub(crate) const MAX_SIZE: f32 = 5000.0;
const MAX_DABS: usize = 200_000;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brush {
    /// Diameter in source pixels.
    pub size: f32,
    /// 0 is fully soft, 1 has a crisp edge.
    pub hardness: f32,
    /// Ceiling for the whole stroke, 0..1.
    pub opacity: f32,
    /// How much each dab adds, 0..1; dabs build up within a stroke until `opacity`.
    pub flow: f32,
    /// Distance between dabs as a fraction of the size.
    pub spacing: f32,
    pub pressure_size: bool,
    pub pressure_opacity: bool,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            size: 40.0,
            hardness: 0.8,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.1,
            pressure_size: true,
            pressure_opacity: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StrokePoint {
    pub x: f32,
    pub y: f32,
    /// Pen pressure 0..1; mice report 1.
    #[serde(default = "full")]
    pub pressure: f32,
}

fn full() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stroke {
    pub brush: Brush,
    pub points: Vec<StrokePoint>,
}

/// A single brush imprint, in the pixels of the image being painted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dab {
    pub center: Point,
    pub radius: f32,
    pub alpha: f32,
}

impl Stroke {
    pub fn new(brush: Brush, points: impl IntoIterator<Item = (f32, f32)>) -> Self {
        let points = points
            .into_iter()
            .map(|(x, y)| StrokePoint {
                x,
                y,
                pressure: 1.0,
            })
            .collect();
        Self { brush, points }
    }

    /// Evenly spaced dabs along the path, scaled by `scale`.
    pub fn dabs(&self, scale: f32) -> Vec<Dab> {
        let b = &self.brush;
        let scale = finite(scale, 1e-3, 64.0, 1.0);
        let size = finite(b.size, 0.0, MAX_SIZE, Brush::default().size);
        let flow = unit(b.flow);
        // What the spacing asks for, and what is worth drawing at this scale.
        let wanted = (size * finite(b.spacing, 0.02, 10.0, 0.1)).max(0.5);
        let step = wanted.max(0.5 / scale);
        // Fewer dabs on a preview, each a bit stronger, so it builds up like the export.
        let flow = if step > wanted {
            1.0 - (1.0 - flow).powf(step / wanted)
        } else {
            flow
        };
        let dab = |x: f32, y: f32, pressure: f32| {
            let p = if pressure.is_nan() {
                1.0
            } else {
                pressure.clamp(0.0, 1.0)
            };
            let size = size * if b.pressure_size { p } else { 1.0 };
            let alpha = flow * if b.pressure_opacity { p } else { 1.0 };
            Dab {
                center: Point::new(x * scale, y * scale),
                radius: (size * scale / 2.0).max(0.25),
                alpha,
            }
        };
        let mut points = self
            .points
            .iter()
            .filter(|p| p.x.is_finite() && p.y.is_finite());
        let Some(&first) = points.next() else {
            return Vec::new();
        };
        let mut out = vec![dab(first.x, first.y, first.pressure)];
        let mut travelled = 0.0;
        let mut a = first;
        for &c in points {
            let len = (c.x - a.x).hypot(c.y - a.y);
            if len.is_finite() && len > 0.0 {
                let mut d = step - travelled;
                while d <= len && out.len() < MAX_DABS {
                    let t = d / len;
                    out.push(dab(
                        a.x + (c.x - a.x) * t,
                        a.y + (c.y - a.y) * t,
                        a.pressure + (c.pressure - a.pressure) * t,
                    ));
                    d += step;
                }
                travelled = len - (d - step);
            }
            a = c;
        }
        out
    }

    /// The area the stroke covers on a `width` x `height` image that is `scale` times the source.
    pub fn coverage(&self, width: u32, height: u32, scale: f32) -> Mask {
        let mut mask = Mask::new(width, height);
        let hardness = unit(self.brush.hardness);
        let ceiling = unit(self.brush.opacity);
        let dabs = self.dabs(scale);
        let span = |d: &Dab| {
            let lo = |v: f32, max: u32| ((v - d.radius - 1.0).max(0.0) as u32).min(max);
            let hi = |v: f32, max: u32| ((v + d.radius + 2.0).max(0.0) as u32).min(max);
            (
                lo(d.center.x, width),
                lo(d.center.y, height),
                hi(d.center.x, width),
                hi(d.center.y, height),
            )
        };
        // Accumulate only inside the stroke's bounding box, so a small stroke on a big photo is cheap.
        let (mut bx0, mut by0, mut bx1, mut by1) = (width, height, 0, 0);
        for d in &dabs {
            let (x0, y0, x1, y1) = span(d);
            if x0 < x1 && y0 < y1 {
                (bx0, by0, bx1, by1) = (bx0.min(x0), by0.min(y0), bx1.max(x1), by1.max(y1));
            }
        }
        if bx0 >= bx1 || by0 >= by1 {
            return mask;
        }
        let bw = (bx1 - bx0) as usize;
        let mut acc = vec![0.0f32; bw * (by1 - by0) as usize];
        for d in &dabs {
            let r = d.radius;
            let (x0, y0, x1, y1) = span(d);
            // At least one pixel of falloff keeps hard brushes anti-aliased.
            let soft = (r * (1.0 - hardness)).max(1.0);
            for y in y0..y1 {
                for x in x0..x1 {
                    let dist = (x as f32 + 0.5 - d.center.x).hypot(y as f32 + 0.5 - d.center.y);
                    let t = ((r + 0.5 - dist) / soft).clamp(0.0, 1.0);
                    if t > 0.0 {
                        let a = t * t * (3.0 - 2.0 * t) * d.alpha;
                        let v = &mut acc[(y - by0) as usize * bw + (x - bx0) as usize];
                        *v += a * (1.0 - *v);
                    }
                }
            }
        }
        for (i, row) in acc.chunks_exact(bw).enumerate() {
            let start = (by0 as usize + i) * width as usize + bx0 as usize;
            for (out, &v) in mask.data[start..start + bw].iter_mut().zip(row) {
                *out = to_u8(v.min(1.0) * ceiling * 255.0);
            }
        }
        mask
    }
}
