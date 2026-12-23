//! Fast blurs shared by filters, masks and layer effects. Gaussian blur is approximated with
//! three box blurs, so its cost does not depend on the radius.

use rayon::prelude::*;

use crate::image::{Image, Mask};
use crate::transform::halve;

/// Box radii whose three successive passes approximate a Gaussian of standard deviation `sigma`.
fn gaussian_boxes(sigma: f32) -> [usize; 3] {
    let n = 3.0;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut wl = ideal.floor() as i64;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wl = wl.max(1);
    let w = wl as f32;
    let m = ((12.0 * sigma * sigma - n * w * w - 4.0 * n * w - 3.0 * n) / (-4.0 * w - 4.0)).round();
    let mut out = [0; 3];
    for (i, r) in out.iter_mut().enumerate() {
        let width = if (i as f32) < m { wl } else { wl + 2 };
        *r = ((width - 1) / 2) as usize;
    }
    out
}

/// One horizontal box pass over rows of `N` interleaved channels, repeating the edge values.
fn box_rows<const N: usize>(src: &[u16], dst: &mut [u16], width: usize, radius: usize) {
    let stride = width * N;
    let norm = 1.0 / (2 * radius + 1) as f32;
    let last = width - 1;
    // Columns where the window never leaves the row need no clamping.
    let inner_start = radius.min(width);
    let inner_end = width.saturating_sub(radius + 1).max(inner_start);
    dst.par_chunks_mut(stride)
        .zip(src.par_chunks(stride))
        .for_each(|(out, row)| {
            let mut sum = [0u64; N];
            for c in 0..N {
                sum[c] = row[c] as u64 * (radius as u64 + 1)
                    + (1..=radius)
                        .map(|x| row[x.min(last) * N + c] as u64)
                        .sum::<u64>();
            }
            let mut step = |x: usize, add: usize, sub: usize, out: &mut [u16]| {
                for c in 0..N {
                    out[x * N + c] = (sum[c] as f32 * norm + 0.5) as u16;
                    sum[c] = sum[c] + row[add * N + c] as u64 - row[sub * N + c] as u64;
                }
            };
            for x in 0..inner_start {
                step(x, (x + radius + 1).min(last), x.saturating_sub(radius), out);
            }
            for x in inner_start..inner_end {
                step(x, x + radius + 1, x - radius, out);
            }
            for x in inner_end..width {
                step(x, (x + radius + 1).min(last), x.saturating_sub(radius), out);
            }
        });
}

/// One horizontal pass with an explicit kernel, for radii too small for box blurs to imitate.
fn kernel_rows<const N: usize>(src: &[u16], dst: &mut [u16], width: usize, weights: &[f32]) {
    let stride = width * N;
    let r = weights.len() / 2;
    dst.par_chunks_mut(stride)
        .zip(src.par_chunks(stride))
        .for_each(|(out, row)| {
            for x in 0..width {
                let mut acc = [0.0f32; N];
                for (k, w) in weights.iter().enumerate() {
                    let i = (x + k).saturating_sub(r).min(width - 1) * N;
                    for c in 0..N {
                        acc[c] += row[i + c] as f32 * w;
                    }
                }
                for c in 0..N {
                    out[x * N + c] = (acc[c] + 0.5) as u16;
                }
            }
        });
}

/// Swaps rows and columns, a few columns at a time so memory is read in order.
fn transpose<const N: usize>(src: &[u16], dst: &mut [u16], width: usize, height: usize) {
    const BLOCK: usize = 16;
    dst.par_chunks_mut(height * N * BLOCK)
        .enumerate()
        .for_each(|(b, cols)| {
            let x0 = b * BLOCK;
            let count = cols.len() / (height * N);
            for y in 0..height {
                let row = &src[(y * width + x0) * N..(y * width + x0 + count) * N];
                for (k, p) in row.chunks_exact(N).enumerate() {
                    cols[(k * height + y) * N..(k * height + y) * N + N].copy_from_slice(p);
                }
            }
        });
}

enum Kernel {
    Boxes([usize; 3]),
    Weights(Vec<f32>),
}

impl Kernel {
    /// `None` when the blur is too small to change anything.
    fn gaussian(sigma: f32, width: usize, height: usize) -> Option<Kernel> {
        if sigma.is_nan() || sigma < 0.2 || width == 0 || height == 0 {
            return None;
        }
        // Anything wider than the picture looks the same, and would only cost time.
        let sigma = sigma.min(width.max(height) as f32);
        if sigma >= 2.0 {
            return Some(Kernel::Boxes(gaussian_boxes(sigma)));
        }
        let r = (sigma * 3.0).ceil() as i32;
        let mut w: Vec<f32> = (-r..=r)
            .map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp())
            .collect();
        let sum: f32 = w.iter().sum();
        w.iter_mut().for_each(|v| *v /= sum);
        Some(Kernel::Weights(w))
    }

    fn pass<const N: usize>(&self, buf: &mut Vec<u16>, tmp: &mut Vec<u16>, width: usize) {
        match self {
            Kernel::Boxes(radii) => {
                for &r in radii.iter().filter(|&&r| r > 0) {
                    box_rows::<N>(buf, tmp, width, r);
                    std::mem::swap(buf, tmp);
                }
            }
            Kernel::Weights(w) => {
                kernel_rows::<N>(buf, tmp, width, w);
                std::mem::swap(buf, tmp);
            }
        }
    }
}

/// Blurs a `width` x `height` buffer of `N` channels along both axes.
fn blur_buffer<const N: usize>(buf: &mut Vec<u16>, width: usize, height: usize, kernel: &Kernel) {
    let mut tmp = vec![0u16; buf.len()];
    kernel.pass::<N>(buf, &mut tmp, width);
    transpose::<N>(buf, &mut tmp, width, height);
    std::mem::swap(buf, &mut tmp);
    kernel.pass::<N>(buf, &mut tmp, height);
    transpose::<N>(buf, &mut tmp, height, width);
    std::mem::swap(buf, &mut tmp);
}

/// Blurs in premultiplied space, so transparent pixels do not darken their neighbours.
fn blur_image_with(image: &Image, kernel: &Kernel) -> Image {
    let mut buf = vec![0u16; image.data.len()];
    buf.par_chunks_mut(4)
        .with_min_len(4096)
        .zip(image.data.par_chunks(4))
        .for_each(|(s, p)| {
            let a = p[3] as u32;
            for c in 0..3 {
                s[c] = ((p[c] as u32 * a * 257 + 127) / 255) as u16;
            }
            s[3] = (a * 257) as u16;
        });
    blur_buffer::<4>(
        &mut buf,
        image.width as usize,
        image.height as usize,
        kernel,
    );
    let mut out = Image::new(image.width, image.height);
    out.data
        .par_chunks_mut(4)
        .with_min_len(4096)
        .zip(buf.par_chunks(4))
        .for_each(|(p, s)| {
            let a = s[3] as u32;
            if a == 0 {
                return;
            }
            for c in 0..3 {
                p[c] = ((s[c] as u32 * 255 + a / 2) / a).min(255) as u8;
            }
            p[3] = ((a + 128) / 257) as u8;
        });
    out
}

/// Gaussian blur of an image with standard deviation `sigma` in pixels.
pub fn gaussian(image: &Image, sigma: f32) -> Image {
    match Kernel::gaussian(sigma, image.width as usize, image.height as usize) {
        Some(kernel) => blur_image_with(image, &kernel),
        None => image.clone(),
    }
}

/// Single box blur with the given radius in pixels.
pub fn boxed(image: &Image, radius: u32) -> Image {
    let radius = radius.min(image.width.max(image.height)) as usize;
    if radius == 0 || image.is_empty() {
        return image.clone();
    }
    blur_image_with(image, &Kernel::Boxes([radius, 0, 0]))
}

/// A blurred copy that only serves to measure what surrounds each pixel. Large radii are done at
/// quarter size, which looks the same there and is many times faster.
pub(crate) fn surroundings(image: &Image, sigma: f32) -> Image {
    if sigma.is_nan() || sigma < 8.0 || image.width < 8 || image.height < 8 {
        return gaussian(image, sigma);
    }
    let small = gaussian(&halve(&halve(image)), sigma / 4.0);
    let (fx, fy) = (
        small.width as f32 / image.width as f32,
        small.height as f32 / image.height as f32,
    );
    let mut out = Image::new(image.width, image.height);
    out.for_each_pixel(|x, y, p| {
        p.copy_from_slice(&small.sample((x as f32 + 0.5) * fx, (y as f32 + 0.5) * fy))
    });
    out
}

/// Gaussian blur of a mask, used for feathering, shadows and glows.
pub fn gaussian_mask(mask: &Mask, sigma: f32) -> Mask {
    let (w, h) = (mask.width as usize, mask.height as usize);
    let Some(kernel) = Kernel::gaussian(sigma, w, h) else {
        return mask.clone();
    };
    let mut buf: Vec<u16> = mask.data.iter().map(|&v| v as u16 * 257).collect();
    blur_buffer::<1>(&mut buf, w, h, &kernel);
    let data = buf
        .iter()
        .map(|&v| ((v as u32 + 128) / 257) as u8)
        .collect();
    Mask {
        width: mask.width,
        height: mask.height,
        data,
    }
}
