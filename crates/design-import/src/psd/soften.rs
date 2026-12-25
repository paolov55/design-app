//! The density and feather settings of a layer mask, which Photoshop keeps
//! apart from the painted pixels.

use crate::types::Mask;

/// Feather radii past this would pad a mask beyond any sensible size.
const MAX_FEATHER: f64 = 500.0;

/// The radius to use, for a value read from a file.
pub(super) fn radius(feather: f64) -> f64 {
    if feather.is_finite() {
        feather.clamp(0.0, MAX_FEATHER)
    } else {
        0.0
    }
}

/// How far a feathered edge reaches past the painted mask, in pixels.
pub(super) fn reach(feather: f64) -> u32 {
    let [a, b, c] = boxes(radius(feather));
    (a + b + c) as u32
}

/// Radii of three box blurs that together are close to a Gaussian blur.
fn boxes(sigma: f64) -> [usize; 3] {
    // The widths whose variances add up to the Gaussian's.
    let ideal = (4.0 * sigma * sigma + 1.0).sqrt();
    let mut low = ideal.floor() as usize;
    if low.is_multiple_of(2) {
        low = low.saturating_sub(1).max(1);
    }
    let l = low as f64;
    let narrow = ((12.0 * sigma * sigma - 3.0 * l * l - 12.0 * l - 9.0) / (-4.0 * l - 4.0))
        .round()
        .clamp(0.0, 3.0) as usize;
    std::array::from_fn(|i| if i < narrow { low / 2 } else { low / 2 + 1 })
}

/// Blurs the mask. The result is larger by `reach` on every side, so the
/// faded edge is not cut off; the caller has checked that size. `canvas` is the
/// document's size: paint that runs to its edge carries on past it, as
/// Photoshop has it, rather than fading there.
pub(super) fn feather(mask: &mut Mask, sigma: f64, canvas: (u32, u32)) {
    let pad = reach(sigma) as usize;
    let (from_w, from_h) = (mask.width as usize, mask.height as usize);
    let (w, h) = (from_w + 2 * pad, from_h + 2 * pad);
    // Which painted column or row a padded one takes its value from.
    let source = |i: usize, len: usize, start: i32, canvas: u32| match i.checked_sub(pad) {
        None => (start <= 0).then_some(0),
        Some(i) if i < len => Some(i),
        Some(_) => (i64::from(start) + len as i64 >= i64::from(canvas)).then(|| len - 1),
    };
    let columns: Vec<_> = (0..w)
        .map(|x| source(x, from_w, mask.x, canvas.0))
        .collect();
    let mut data = vec![mask.default_value; w * h];
    for (y, row) in data.chunks_exact_mut(w).enumerate() {
        if let Some(from) = source(y, from_h, mask.y, canvas.1) {
            for (value, x) in row.iter_mut().zip(&columns) {
                if let Some(x) = x {
                    *value = mask.data[from * from_w + x];
                }
            }
        }
    }
    let mut line = vec![0; w.max(h)];
    for r in boxes(radius(sigma)).into_iter().filter(|r| *r > 0) {
        for row in data.chunks_exact_mut(w) {
            line[..w].copy_from_slice(row);
            box_blur(&line[..w], r, |x, v| row[x] = v);
        }
        for x in 0..w {
            for y in 0..h {
                line[y] = data[y * w + x];
            }
            box_blur(&line[..h], r, |y, v| data[y * w + x] = v);
        }
    }
    mask.x = mask.x.saturating_sub(pad as i32);
    mask.y = mask.y.saturating_sub(pad as i32);
    mask.width = w as u32;
    mask.height = h as u32;
    mask.data = data;
}

/// The mean of the `2r + 1` values around each one; the ends of the line carry
/// on past it.
fn box_blur(line: &[u8], r: usize, mut put: impl FnMut(usize, u8)) {
    let last = line.len() as isize - 1;
    let at = |i: isize| u32::from(line[i.clamp(0, last) as usize]);
    let r = r as isize;
    let width = 2 * r as u32 + 1;
    let mut sum: u32 = (-r..=r).map(at).sum();
    for i in 0..line.len() {
        put(i, ((sum + width / 2) / width) as u8);
        let i = i as isize;
        sum = sum + at(i + r + 1) - at(i - r);
    }
}

/// Lets the hidden parts show through: at density 0 the mask hides nothing.
pub(super) fn thin(mask: &mut Mask, density: u8) {
    let thinned = |v: u8| 255 - ((u32::from(255 - v) * u32::from(density) + 127) / 255) as u8;
    for v in &mut mask.data {
        *v = thinned(*v);
    }
    mask.default_value = thinned(mask.default_value);
}
