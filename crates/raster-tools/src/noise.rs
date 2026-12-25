//! Reduce Noise: smooths the grain of a photo taken in poor light while keeping its edges.
//!
//! Brightness and colour are treated apart. Brightness goes through a guided filter over
//! a few pixels, which evens out what varies little and leaves what varies much; colour
//! is evened out more widely, but only where the brightness is flat.

use rayon::prelude::*;

use crate::image::{Image, to_u8};
use crate::select::mean;

/// Rows worked on at once, so a large photo does not need a large part of memory.
const BAND: usize = 256;

/// `luminance` and `colour` are 0..100; `scale` is the image's size relative to full
/// resolution. See-through pixels keep their alpha and do not colour their neighbours.
pub(crate) fn reduce(image: &Image, luminance: f32, colour: f32, scale: f32) -> Image {
    let mut out = image.clone();
    if image.is_empty() || (luminance <= 0.0 && colour <= 0.0) {
        return out;
    }
    let width = image.width as usize;
    let near = (2.0 * scale).round().clamp(1.0, 8.0) as usize;
    let wide = (8.0 * scale).round().clamp(1.0, 32.0) as usize;
    // Half size has already averaged away half the grain.
    let grain = scale.clamp(0.1, 1.0);
    let margin = 2 * near.max(wide) + 1;
    out.data
        .par_chunks_mut(width * 4 * BAND)
        .enumerate()
        .for_each(|(band, rows)| {
            let first = band * BAND;
            let top = first.saturating_sub(margin);
            let bottom = (first + rows.len() / (width * 4) + margin).min(image.height as usize);
            let pixels = &image.data[top * width * 4..bottom * width * 4];
            let weight: Vec<f32> = pixels
                .chunks_exact(4)
                .map(|p| f32::from(p[3]) / 255.0)
                .collect();
            // Brightness, then the two ways a colour differs from it.
            let mut luma = Vec::with_capacity(weight.len());
            let (mut blue, mut red) = (luma.clone(), luma.clone());
            for p in pixels.chunks_exact(4) {
                let [r, g, b] = [p[0], p[1], p[2]].map(f32::from);
                let y = 0.299 * r + 0.587 * g + 0.114 * b;
                luma.push(y);
                blue.push(b - y);
                red.push(r - y);
            }
            let smooth = if luminance > 0.0 {
                // Gentle at the low end, where detail matters; strong at the top for night shots.
                let part = luminance / 100.0;
                let sigma = part * (1.0 + part) * 24.0 * grain;
                Local::new(&luma, &weight, width, near).follow(&luma, sigma * sigma)
            } else {
                luma.clone()
            };
            if colour > 0.0 {
                let guide = Local::new(&smooth, &weight, width, wide);
                let amount = colour / 100.0;
                for plane in [&mut blue, &mut red] {
                    let even = guide.follow(plane, 100.0 * grain * grain);
                    for (v, e) in plane.iter_mut().zip(even) {
                        *v += (e - *v) * amount;
                    }
                }
            }
            let skip = (first - top) * width;
            for (i, p) in rows.chunks_exact_mut(4).enumerate() {
                let i = skip + i;
                if p[3] == 0 {
                    continue;
                }
                let (y, b, r) = (smooth[i], blue[i] + smooth[i], red[i] + smooth[i]);
                p[0] = to_u8(r);
                p[1] = to_u8((y - 0.299 * r - 0.114 * b) / 0.587);
                p[2] = to_u8(b);
            }
        });
    out
}

/// A guide's mean and spread around every pixel.
struct Local<'a> {
    guide: &'a [f32],
    weight: &'a [f32],
    width: usize,
    r: usize,
    total: Vec<f32>,
    mean: Vec<f32>,
    spread: Vec<f32>,
}

impl<'a> Local<'a> {
    fn new(guide: &'a [f32], weight: &'a [f32], width: usize, r: usize) -> Self {
        let total = mean(weight, width, r);
        let average = weighted(guide.iter().copied(), weight, &total, width, r);
        let square = weighted(guide.iter().map(|v| v * v), weight, &total, width, r);
        let spread = square
            .iter()
            .zip(&average)
            .map(|(s, m)| (s - m * m).max(0.0))
            .collect();
        Local {
            guide,
            weight,
            width,
            r,
            total,
            mean: average,
            spread,
        }
    }

    /// The guided filter: `plane` fitted around every pixel as `a * guide + b`. Where the
    /// guide varies by much less than `calm` the fit is flat, and `plane` is averaged.
    fn follow(&self, plane: &[f32], calm: f32) -> Vec<f32> {
        let (weight, total, width, r) = (self.weight, &self.total, self.width, self.r);
        let other = weighted(plane.iter().copied(), weight, total, width, r);
        let both = weighted(
            plane.iter().zip(self.guide).map(|(p, g)| p * g),
            weight,
            total,
            width,
            r,
        );
        let a: Vec<f32> = (0..plane.len())
            .map(|i| (both[i] - other[i] * self.mean[i]) / (self.spread[i] + calm.max(1e-3)))
            .collect();
        let b = (0..plane.len()).map(|i| other[i] - a[i] * self.mean[i]);
        let b = weighted(b, weight, total, width, r);
        let a = weighted(a.iter().copied(), weight, total, width, r);
        (0..plane.len())
            .map(|i| a[i] * self.guide[i] + b[i])
            .collect()
    }
}

/// The mean around every pixel, each counting as much as it is opaque.
fn weighted(
    values: impl Iterator<Item = f32>,
    weight: &[f32],
    total: &[f32],
    width: usize,
    r: usize,
) -> Vec<f32> {
    let product: Vec<f32> = values.zip(weight).map(|(v, w)| v * w).collect();
    let mut out = mean(&product, width, r);
    for (v, t) in out.iter_mut().zip(total) {
        *v = if *t > 1e-6 { *v / t } else { 0.0 };
    }
    out
}
