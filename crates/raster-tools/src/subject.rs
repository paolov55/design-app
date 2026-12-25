//! Select Subject: what stands out sharp from a softer background, refined by colour.
//!
//! It is worked out on a copy at most [`SIDE`] pixels long, so a preview and the export
//! agree, and only the edge is decided again at full size. It does well on portraits and
//! products in front of a blurred or plain backdrop, and poorly where all is sharp.

use std::collections::VecDeque;

use crate::image::{Image, Mask, luma};

const SIDE: u32 = 400;
/// Colours are told apart in 16 steps a channel.
const COLOURS: usize = 4096;

fn colour(p: &[u8]) -> usize {
    (p[0] as usize / 16) * 256 + (p[1] as usize / 16) * 16 + p[2] as usize / 16
}

/// A picture's worth of values.
struct Grid {
    w: usize,
    h: usize,
}

impl Grid {
    /// The mean of the square of side `2 * r + 1` round each point, the rim repeated.
    fn mean(&self, values: &[f32], r: usize) -> Vec<f32> {
        let size = (2 * r + 1) as f32;
        let line = |from: &[f32], to: &mut [f32], n: usize, step: usize| {
            let at = |i: isize| from[i.clamp(0, n as isize - 1) as usize * step];
            let r = r as isize;
            let mut sum: f32 = (-r..=r).map(at).sum();
            for i in 0..n as isize {
                to[i as usize * step] = sum / size;
                sum += at(i + r + 1) - at(i - r);
            }
        };
        let mut across = vec![0.0; values.len()];
        for y in 0..self.h {
            line(&values[y * self.w..], &mut across[y * self.w..], self.w, 1);
        }
        let mut out = vec![0.0; values.len()];
        for x in 0..self.w {
            line(&across[x..], &mut out[x..], self.h, self.w);
        }
        out
    }

    /// Spreads from `seeds` over every joined point where `open`.
    fn flood(&self, seeds: impl IntoIterator<Item = usize>, open: &[bool]) -> Vec<bool> {
        let mut out = vec![false; open.len()];
        let mut queue = VecDeque::new();
        for i in seeds {
            if open[i] && !out[i] {
                out[i] = true;
                queue.push_back(i);
            }
        }
        while let Some(i) = queue.pop_front() {
            let (x, y) = (i % self.w, i / self.w);
            let next = [
                (x > 0).then(|| i - 1),
                (x + 1 < self.w).then(|| i + 1),
                (y > 0).then(|| i - self.w),
                (y + 1 < self.h).then(|| i + self.w),
            ];
            for j in next.into_iter().flatten() {
                if open[j] && !out[j] {
                    out[j] = true;
                    queue.push_back(j);
                }
            }
        }
        out
    }

    /// Fills the holes of `shape` and keeps its large pieces. A subject often runs off
    /// the bottom, so with `open_below` only the other three sides count as outside.
    fn solid(&self, shape: &[bool], open_below: bool) -> Vec<bool> {
        let (w, h) = (self.w, self.h);
        let rim = (0..w * h).filter(|&i| {
            let (x, y) = (i % w, i / w);
            x == 0 || y == 0 || x + 1 == w || (!open_below && y + 1 == h)
        });
        let not: Vec<bool> = shape.iter().map(|&v| !v).collect();
        let filled: Vec<bool> = self.flood(rim, &not).iter().map(|&v| !v).collect();
        let mut seen = vec![false; filled.len()];
        let mut pieces = Vec::new();
        for i in 0..filled.len() {
            if filled[i] && !seen[i] {
                let piece: Vec<usize> = self
                    .flood([i], &filled)
                    .iter()
                    .enumerate()
                    .filter_map(|(j, &v)| v.then_some(j))
                    .collect();
                piece.iter().for_each(|&j| seen[j] = true);
                pieces.push(piece);
            }
        }
        let largest = pieces.iter().map(Vec::len).max().unwrap_or(0);
        let mut out = vec![false; filled.len()];
        for piece in pieces.iter().filter(|p| p.len() * 5 >= largest) {
            piece.iter().for_each(|&j| out[j] = true);
        }
        out
    }
}

/// Where the line between the low and the high values falls (Otsu's method).
fn threshold(values: &[f32]) -> Option<f32> {
    let low = values.iter().copied().fold(f32::MAX, f32::min);
    let high = values.iter().copied().fold(f32::MIN, f32::max);
    if high - low < 1.0 {
        return None;
    }
    let step = (high - low) / 255.0;
    let mut counts = [0u32; 256];
    for &v in values {
        counts[((v - low) / step) as usize] += 1;
    }
    let total = values.len() as f64;
    let sum: f64 = counts
        .iter()
        .enumerate()
        .map(|(i, &n)| i as f64 * f64::from(n))
        .sum();
    let (mut below, mut under, mut best, mut at) = (0.0, 0.0, 0.0, 0);
    for (i, &n) in counts.iter().enumerate() {
        below += f64::from(n);
        under += i as f64 * f64::from(n);
        let above = total - below;
        if below > 0.0 && above > 0.0 {
            let apart = (sum * below / total - under).powi(2) / (below * above);
            if apart > best {
                (best, at) = (apart, i);
            }
        }
    }
    Some(low + (at + 1) as f32 * step)
}

/// How likely each colour is to belong to the subject rather than the backdrop.
fn likelihood(colours: &[usize], subject: &[bool]) -> Vec<f32> {
    let mut inside = vec![0.0f32; COLOURS];
    let mut outside = vec![0.0f32; COLOURS];
    let (mut ins, mut outs) = (0.0, 0.0);
    for (&c, &s) in colours.iter().zip(subject) {
        if s {
            inside[c] += 1.0;
            ins += 1.0;
        } else {
            outside[c] += 1.0;
            outs += 1.0;
        }
    }
    inside
        .into_iter()
        .zip(outside)
        .map(|(i, o)| {
            let (i, o) = (i / f32::max(ins, 1.0), o / f32::max(outs, 1.0));
            (i + 1e-7) / (i + o + 2e-7)
        })
        .collect()
}

/// The pixels of the picture's subject; nothing where none stands out.
pub fn subject(image: &Image) -> Mask {
    let mut mask = Mask::new(image.width, image.height);
    let long = image.width.max(image.height);
    if image.width < 8 || image.height < 8 {
        return mask;
    }
    let shrink = (long as f32 / SIDE as f32).max(1.0);
    let w = ((image.width as f32 / shrink).round() as u32).max(8);
    let h = ((image.height as f32 / shrink).round() as u32).max(8);
    let grid = Grid {
        w: w as usize,
        h: h as usize,
    };
    // The small copy, each point the mean of the block it stands for.
    let mut small = Vec::with_capacity(grid.w * grid.h);
    for y in 0..h {
        let (top, bottom) = (y * image.height / h, (y + 1) * image.height / h);
        for x in 0..w {
            let (left, right) = (x * image.width / w, (x + 1) * image.width / w);
            let mut sum = [0u32; 3];
            let mut n = 0;
            for sy in top..bottom.max(top + 1) {
                for sx in left..right.max(left + 1) {
                    let p = image.pixel(sx, sy);
                    for (s, v) in sum.iter_mut().zip(p) {
                        *s += u32::from(v);
                    }
                    n += 1;
                }
            }
            small.push(sum.map(|s| (s / n) as u8));
        }
    }
    // Where there is detail: how fast the light changes, gathered over a neighbourhood.
    let light: Vec<f32> = small.iter().map(|p| luma(p[0], p[1], p[2])).collect();
    let light = grid.mean(&light, 1);
    let steps: Vec<f32> = (0..light.len())
        .map(|i| {
            let right = if (i + 1) % grid.w == 0 { i } else { i + 1 };
            let below = if i + grid.w < light.len() {
                i + grid.w
            } else {
                i
            };
            ((light[right] - light[i]).abs() + (light[below] - light[i]).abs()).min(30.0)
        })
        .collect();
    let detail = grid.mean(&steps, 7);
    let Some(line) = threshold(&detail) else {
        return mask;
    };
    let sharp: Vec<bool> = detail.iter().map(|&d| d > line).collect();
    let mut found = grid.solid(&sharp, false);
    // Learn the two sides' colours and decide again, a few times over.
    let colours: Vec<usize> = small.iter().map(|p| colour(p)).collect();
    let share =
        |shape: &[bool]| -> Vec<f32> { shape.iter().map(|&v| f32::from(u8::from(v))).collect() };
    for _ in 0..4 {
        let odds = likelihood(&colours, &found);
        let near = grid.mean(&share(&found), 12);
        let by_colour: Vec<f32> = colours.iter().map(|&c| odds[c]).collect();
        let by_colour = grid.mean(&by_colour, 3);
        let guess: Vec<bool> = by_colour
            .iter()
            .zip(&near)
            .map(|(c, n)| 0.6 * c + 0.4 * n > 0.5)
            .collect();
        // Close narrow gaps.
        let wider: Vec<bool> = grid
            .mean(&share(&guess), 3)
            .iter()
            .map(|&v| v > 0.02)
            .collect();
        let closed: Vec<bool> = grid
            .mean(&share(&wider), 3)
            .iter()
            .map(|&v| v > 0.98)
            .collect();
        found = grid.solid(&closed, true);
    }
    // Back to full size; the edge is decided again pixel by pixel.
    let odds = likelihood(&colours, &found);
    let soft = share(&found);
    let at = |x: usize, y: usize| soft[y.min(grid.h - 1) * grid.w + x.min(grid.w - 1)];
    let (fx, fy) = (
        w as f32 / image.width as f32,
        h as f32 / image.height as f32,
    );
    mask.for_each(|x, y, v| {
        let sx = ((x as f32 + 0.5) * fx - 0.5).max(0.0);
        let sy = ((y as f32 + 0.5) * fy - 0.5).max(0.0);
        let (ix, iy) = (sx as usize, sy as usize);
        let (tx, ty) = (sx - ix as f32, sy - iy as f32);
        let top = at(ix, iy) * (1.0 - tx) + at(ix + 1, iy) * tx;
        let bottom = at(ix, iy + 1) * (1.0 - tx) + at(ix + 1, iy + 1) * tx;
        let near = top * (1.0 - ty) + bottom * ty;
        let inside = if near <= 0.02 {
            false
        } else if near >= 0.98 {
            true
        } else {
            0.6 * odds[colour(&image.pixel(x, y))] + 0.4 * near > 0.5
        };
        *v = if inside { 255 } else { 0 };
    });
    mask
}
