//! Select Subject. A small network says where the subject is (the `ai-cutout`
//! feature, see the `subject-model` crate); where it finds nothing, or without it, the
//! subject is what stands out sharp from a softer background, refined by colour.
//!
//! Either way it is worked out on a small copy, so a preview and the export agree, and
//! only the edge is decided again at full size.

use std::collections::VecDeque;

use crate::image::{Image, Mask, luma};
use crate::select;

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
    fn mean(&self, values: &[f32], r: usize) -> Vec<f32> {
        select::mean(values, self.w, r)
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
/// Where the network sees the subject, as parts of the width and height.
#[cfg(feature = "ai-cutout")]
pub(crate) use network::focus;

pub fn subject(image: &Image) -> Mask {
    #[cfg(feature = "ai-cutout")]
    if let Some(mask) = network::subject(image) {
        return mask;
    }
    by_sharpness(image)
}

/// The same without the network: what is in focus, grown by colour.
pub fn by_sharpness(image: &Image) -> Mask {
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
    // Hair and fur end where the picture says, not in steps.
    select::refine(&mask, image, long as f32 / 125.0)
}

#[cfg(feature = "ai-cutout")]
mod network {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::sync::{Arc, Mutex, PoisonError};

    use subject_model::{SIDE, saliency};

    use crate::geom::Point;
    use crate::image::{Image, Mask};
    use crate::select;

    /// What the network saw in the last few pictures, newest last. A run takes
    /// around a second, and the same picture is asked about at several sizes.
    static SEEN: Mutex<Vec<(u64, Arc<Vec<f32>>)>> = Mutex::new(Vec::new());
    const KEPT: usize = 8;

    /// The picture squashed to the network's size, each point the mean of its block.
    fn squashed(image: &Image) -> Vec<[u8; 3]> {
        let side = SIDE as u32;
        let mut out = Vec::with_capacity(SIDE * SIDE);
        for y in 0..side {
            let (top, bottom) = (y * image.height / side, (y + 1) * image.height / side);
            for x in 0..side {
                let (left, right) = (x * image.width / side, (x + 1) * image.width / side);
                let mut sum = [0u32; 3];
                let mut n = 0;
                for sy in top..bottom.max(top + 1) {
                    for sx in left..right.max(left + 1) {
                        for (s, v) in sum.iter_mut().zip(image.pixel(sx, sy)) {
                            *s += u32::from(v);
                        }
                        n += 1;
                    }
                }
                out.push(sum.map(|s| (s / n) as u8));
            }
        }
        out
    }

    /// A rough likeness of the picture, the same for its full size and its previews.
    fn likeness(image: &Image, small: &[[u8; 3]]) -> u64 {
        const CELLS: usize = 16;
        let block = SIDE / CELLS;
        let mut hasher = DefaultHasher::new();
        (image.width * 100 / image.height.max(1)).hash(&mut hasher);
        for cy in 0..CELLS {
            for cx in 0..CELLS {
                let mut sum = [0u32; 3];
                for y in cy * block..(cy + 1) * block {
                    for x in cx * block..(cx + 1) * block {
                        for (s, v) in sum.iter_mut().zip(small[y * SIDE + x]) {
                            *s += u32::from(v);
                        }
                    }
                }
                sum.map(|s| (s / (block * block) as u32 / 8) as u8)
                    .hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    fn look(image: &Image) -> Option<Arc<Vec<f32>>> {
        let small = squashed(image);
        let key = likeness(image, &small);
        // Held while the network runs, so that two sizes do not both run it.
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, found)) = seen.iter().find(|(k, _)| *k == key) {
            return Some(found.clone());
        }
        let found = Arc::new(saliency(&small)?);
        if seen.len() == KEPT {
            seen.remove(0);
        }
        seen.push((key, found.clone()));
        Some(found)
    }

    /// What the network saw and the range of it, if there is a subject there.
    fn found(image: &Image) -> Option<(Arc<Vec<f32>>, f32, f32)> {
        if image.width < 8 || image.height < 8 {
            return None;
        }
        let found = look(image)?;
        let low = found.iter().copied().fold(f32::MAX, f32::min);
        let high = found.iter().copied().fold(f32::MIN, f32::max);
        (high >= 0.5 && high - low > 0.3).then_some((found, low, high))
    }

    /// The point a crop should keep in view: the middle of the subject across,
    /// and no lower than three tenths of the way down it, where heads are.
    pub fn focus(image: &Image) -> Option<Point> {
        let (found, low, high) = found(image)?;
        let mut columns = [0.0f32; SIDE];
        let mut rows = [0.0f32; SIDE];
        for (i, &v) in found.iter().enumerate() {
            let weight = ((v - low) / (high - low) - 0.5).max(0.0);
            columns[i % SIDE] += weight;
            rows[i / SIDE] += weight;
        }
        let total: f32 = rows.iter().sum();
        let middle = |sums: &[f32; SIDE]| {
            let moment: f32 = (0..SIDE).map(|i| (i as f32 + 0.5) * sums[i]).sum();
            moment / total / SIDE as f32
        };
        // Where a share of the subject lies above, so that a stray speck does
        // not count as its top or bottom.
        let down_to = |share: f32| {
            let mut above = 0.0;
            let row = rows.iter().position(|&v| {
                above += v;
                above >= share * total
            });
            row.unwrap_or(SIDE - 1) as f32 / SIDE as f32
        };
        let (top, bottom) = (down_to(0.02), down_to(0.98));
        (total > 0.0).then(|| {
            Point::new(
                middle(&columns),
                middle(&rows).min(top + 0.3 * (bottom - top)),
            )
        })
    }

    /// Nothing below `low`, everything above `high`, and a ramp between.
    fn firm(value: f32, low: f32, high: f32) -> u8 {
        (((value - low) / (high - low)).clamp(0.0, 1.0) * 255.0) as u8
    }

    /// `None` when the network cannot run or sees no subject.
    pub fn subject(image: &Image) -> Option<Mask> {
        let (found, low, high) = found(image)?;
        let at = |x: usize, y: usize| found[y.min(SIDE - 1) * SIDE + x.min(SIDE - 1)];
        let (fx, fy) = (
            SIDE as f32 / image.width as f32,
            SIDE as f32 / image.height as f32,
        );
        let mut mask = Mask::new(image.width, image.height);
        mask.for_each(|x, y, v| {
            let sx = ((x as f32 + 0.5) * fx - 0.5).max(0.0);
            let sy = ((y as f32 + 0.5) * fy - 0.5).max(0.0);
            let (ix, iy) = (sx as usize, sy as usize);
            let (tx, ty) = (sx - ix as f32, sy - iy as f32);
            let top = at(ix, iy) * (1.0 - tx) + at(ix + 1, iy) * tx;
            let bottom = at(ix, iy + 1) * (1.0 - tx) + at(ix + 1, iy + 1) * tx;
            let seen = (top * (1.0 - ty) + bottom * ty - low) / (high - low);
            // The network fades where it doubts, and a faded patch shows as a
            // ghost of the backdrop; a cut-out wants it in or out.
            *v = firm(seen, 0.35, 0.65);
        });
        let long = image.width.max(image.height) as f32;
        let mut mask = select::refine(&mask, image, long / 125.0);
        // The same for the glow left around the edge; hair keeps its softness.
        mask.for_each(|_, _, v| *v = firm(f32::from(*v) / 255.0, 0.2, 0.9));
        Some(mask)
    }
}
