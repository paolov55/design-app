//! Cleaning the rim of a cut-out: pixels along the edge of a mask carry some of the
//! colour that was behind them, such as a green halo round an animal on grass. Each is
//! compared with the colour well inside the mask and the colour outside it, and what
//! leans toward the outside is taken away.

use rayon::prelude::*;

use crate::image::{Image, to_u8};

/// Colours closer than this say nothing about which side a pixel takes after.
const APART: f32 = 12.0;

/// Takes the colour behind a cut-out out of its rim. `coverage` is the mask, one byte
/// a pixel, and `radius` how far the spill reaches, in the image's pixels. Coverage is
/// not changed.
pub fn defringe(image: &mut Image, coverage: &[u8], radius: f32) {
    let (w, h) = (image.width as usize, image.height as usize);
    if w == 0 || h == 0 || coverage.len() != w * h || !radius.is_finite() {
        return;
    }
    let radius = radius.clamp(1.0, 200.0);
    // The colours on either side change slowly, so they are worked out on cells.
    let cell = ((radius / 3.0) as usize).max(1);
    let (cw, ch) = (w.div_ceil(cell), h.div_ceil(cell));
    let reach = (radius / cell as f32).ceil() as usize;

    let mut covered = vec![[0.0f32; 2]; cw * ch];
    for (y, row) in coverage.chunks_exact(w).enumerate() {
        for (x, &a) in row.iter().enumerate() {
            let c = &mut covered[y / cell * cw + x / cell];
            c[0] += f32::from(a);
            c[1] += 1.0;
        }
    }
    box_blur(&mut covered, cw, reach);
    // How solid the mask is around each cell, 0 to 255.
    let solid: Vec<f32> = covered.iter().map(|c| c[0] / c[1].max(1.0)).collect();

    // Red, green, blue and a count, of what is well inside and of what is outside.
    let mut inside = vec![[0.0f32; 4]; cw * ch];
    let mut outside = vec![[0.0f32; 4]; cw * ch];
    for (y, row) in image.data.chunks_exact(w * 4).enumerate() {
        for (x, p) in row.chunks_exact(4).enumerate() {
            let at = y / cell * cw + x / cell;
            let a = coverage[y * w + x];
            let side = if a >= 250 && solid[at] >= 250.0 {
                &mut inside[at]
            } else if a <= 5 && p[3] > 0 {
                &mut outside[at]
            } else {
                continue;
            };
            for c in 0..3 {
                side[c] += f32::from(p[c]);
            }
            side[3] += 1.0;
        }
    }
    box_blur(&mut inside, cw, reach * 3);
    box_blur(&mut outside, cw, reach * 3);

    image
        .data
        .par_chunks_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, p) in row.chunks_exact_mut(4).enumerate() {
                let a = coverage[y * w + x];
                let at = y / cell * cw + x / cell;
                if a == 0 || solid[at] >= 254.0 {
                    continue;
                }
                let colour = |side: &[[f32; 4]]| {
                    let sum = between(side, (cw, ch), x, y, cell);
                    (sum[3] > 1e-3).then(|| [0, 1, 2].map(|c| sum[c] / sum[3]))
                };
                let (Some(front), Some(back)) = (colour(&inside), colour(&outside)) else {
                    continue;
                };
                let seen = [0, 1, 2].map(|c| f32::from(p[c]));
                let clean = unspill(seen, front, back, f32::from(a) / 255.0);
                for c in 0..3 {
                    p[c] = to_u8(clean[c]);
                }
            }
        });
}

/// `seen` without what it has of `back` rather than `front`.
fn unspill(seen: [f32; 3], front: [f32; 3], back: [f32; 3], alpha: f32) -> [f32; 3] {
    let apart = [0, 1, 2].map(|c| back[c] - front[c]);
    let grey = |v: [f32; 3]| (v[0] + v[1] + v[2]) / 3.0;
    let hue = |v: [f32; 3]| v.map(|x| x - grey(v));
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // How strong the backdrop's hue is, and how much of it the subject has itself.
    let strength = dot(hue(back), hue(back)).sqrt();
    if strength >= APART {
        let toward = hue(back).map(|v| v / strength);
        let natural = dot(hue(front), toward).max(0.0);
        if strength - natural >= APART {
            // Take out what leans further to the backdrop's hue than the subject
            // does, and give back the subject's own. Light and dark stay, and so
            // does anything that does not lean that way, such as a pale whisker.
            let spill = (dot(hue(seen), toward) - natural).clamp(0.0, strength - natural);
            let share = spill / (strength - natural);
            let own = hue(front);
            return [0, 1, 2]
                .map(|c| seen[c] - spill * toward[c] + share * (own[c] - natural * toward[c]));
        }
    }
    if dot(apart, apart) >= APART * APART {
        // Only in lightness, as against a white wall: correct the see-through rim.
        let own = [0, 1, 2].map(|c| seen[c] - front[c]);
        let k = (dot(own, apart) / dot(apart, apart)).clamp(0.0, 1.0) * (1.0 - alpha);
        [0, 1, 2].map(|c| seen[c] - k * apart[c])
    } else {
        seen
    }
}

/// The cells read between their middles, at a pixel.
fn between(
    cells: &[[f32; 4]],
    (cw, ch): (usize, usize),
    x: usize,
    y: usize,
    cell: usize,
) -> [f32; 4] {
    let along = |v: usize, len: usize| {
        let at = ((v as f32 + 0.5) / cell as f32 - 0.5).clamp(0.0, (len - 1) as f32);
        let i = at as usize;
        (i, (i + 1).min(len - 1), at - i as f32)
    };
    let (x0, x1, tx) = along(x, cw);
    let (y0, y1, ty) = along(y, ch);
    [0, 1, 2, 3].map(|c| {
        let top = cells[y0 * cw + x0][c] * (1.0 - tx) + cells[y0 * cw + x1][c] * tx;
        let bottom = cells[y1 * cw + x0][c] * (1.0 - tx) + cells[y1 * cw + x1][c] * tx;
        top * (1.0 - ty) + bottom * ty
    })
}

/// Each value replaced by the sum of those within `r` of it, along both ways.
fn box_blur<const N: usize>(cells: &mut [[f32; N]], width: usize, r: usize) {
    let sum_line = |line: &[[f32; N]], out: &mut Vec<[f32; N]>| {
        // Sums up to each place, so any stretch is a difference of two.
        let mut upto = vec![[0.0f64; N]; line.len() + 1];
        for (i, v) in line.iter().enumerate() {
            upto[i + 1] = std::array::from_fn(|c| upto[i][c] + f64::from(v[c]));
        }
        out.clear();
        out.extend((0..line.len()).map(|i| {
            let (from, to) = (i.saturating_sub(r), (i + r + 1).min(line.len()));
            std::array::from_fn(|c| (upto[to][c] - upto[from][c]) as f32)
        }));
    };
    let mut out = Vec::new();
    for row in cells.chunks_exact_mut(width) {
        sum_line(row, &mut out);
        row.copy_from_slice(&out);
    }
    let height = cells.len() / width;
    let mut column = Vec::with_capacity(height);
    for x in 0..width {
        column.clear();
        column.extend((0..height).map(|y| cells[y * width + x]));
        sum_line(&column, &mut out);
        for (y, v) in out.iter().enumerate() {
            cells[y * width + x] = *v;
        }
    }
}
