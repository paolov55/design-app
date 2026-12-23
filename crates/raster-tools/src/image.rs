//! The two pixel buffers every tool works on: [`Image`] (RGBA8, straight alpha) and [`Mask`]
//! (8-bit coverage, used for selections and layer masks alike).

use rayon::prelude::*;

/// RGBA8 pixels in sRGB with **straight** (not premultiplied) alpha, row by row from the top.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}x{})", self.width, self.height)
    }
}

impl Image {
    /// A fully transparent image.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0; width as usize * height as usize * 4],
        }
    }

    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let data = rgba.repeat(width as usize * height as usize);
        Self {
            width,
            height,
            data,
        }
    }

    /// Wraps existing straight-alpha RGBA8 bytes. `None` if the length does not match.
    pub fn from_rgba8(width: u32, height: u32, data: Vec<u8>) -> Option<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        (data.len() == expected).then_some(Self {
            width,
            height,
            data,
        })
    }

    /// Builds an image from premultiplied-alpha bytes (what `tiny-skia` produces).
    pub fn from_premultiplied(width: u32, height: u32, mut data: Vec<u8>) -> Option<Self> {
        for p in data.chunks_exact_mut(4) {
            let a = p[3] as u32;
            if a != 0 && a != 255 {
                for c in &mut p[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        Self::from_rgba8(width, height, data)
    }

    /// Premultiplied-alpha copy of the bytes, ready to hand to `tiny-skia`.
    pub fn to_premultiplied(&self) -> Vec<u8> {
        let mut data = self.data.clone();
        for p in data.chunks_exact_mut(4) {
            let a = p[3] as u32;
            if a != 255 {
                for c in &mut p[..3] {
                    *c = ((*c as u32 * a + 127) / 255) as u8;
                }
            }
        }
        data
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    #[inline]
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.data[i],
            self.data[i + 1],
            self.data[i + 2],
            self.data[i + 3],
        ]
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        self.data[i..i + 4].copy_from_slice(&rgba);
    }

    /// Pixel at the nearest position inside the image; transparent if the image is empty.
    #[inline]
    pub fn pixel_clamped(&self, x: i64, y: i64) -> [u8; 4] {
        if self.is_empty() {
            return [0; 4];
        }
        let x = x.clamp(0, self.width as i64 - 1) as u32;
        let y = y.clamp(0, self.height as i64 - 1) as u32;
        self.pixel(x, y)
    }

    /// Bilinear sample at pixel-centre coordinates (`x + 0.5` is the middle of column `x`).
    /// Colours are weighted by alpha, and the edge pixels repeat outwards.
    pub fn sample(&self, x: f32, y: f32) -> [u8; 4] {
        if self.is_empty() || !x.is_finite() || !y.is_finite() {
            return [0; 4];
        }
        // Far outside is the same as just outside, and keeps the index arithmetic in range.
        let x = x.clamp(-1.0, self.width as f32 + 1.0);
        let y = y.clamp(-1.0, self.height as f32 + 1.0);
        let (fx, fy) = (x - 0.5, y - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let taps = [
            (self.pixel_clamped(x0, y0), (1.0 - tx) * (1.0 - ty)),
            (self.pixel_clamped(x0 + 1, y0), tx * (1.0 - ty)),
            (self.pixel_clamped(x0, y0 + 1), (1.0 - tx) * ty),
            (self.pixel_clamped(x0 + 1, y0 + 1), tx * ty),
        ];
        let mut acc = [0.0f32; 4];
        for (p, w) in taps {
            let wa = w * p[3] as f32;
            acc[0] += p[0] as f32 * wa;
            acc[1] += p[1] as f32 * wa;
            acc[2] += p[2] as f32 * wa;
            acc[3] += wa;
        }
        if acc[3] <= 0.0 {
            return [0; 4];
        }
        [
            to_u8(acc[0] / acc[3]),
            to_u8(acc[1] / acc[3]),
            to_u8(acc[2] / acc[3]),
            to_u8(acc[3]),
        ]
    }

    /// Calls `f(x, y, pixel)` for every pixel, rows in parallel.
    pub fn for_each_pixel(&mut self, f: impl Fn(u32, u32, &mut [u8]) + Sync) {
        if self.is_empty() {
            return;
        }
        let stride = self.width as usize * 4;
        self.data
            .par_chunks_mut(stride)
            .enumerate()
            .for_each(|(y, row)| {
                for (x, p) in row.chunks_exact_mut(4).enumerate() {
                    f(x as u32, y as u32, p);
                }
            });
    }

    /// Bytes held by the pixel buffer.
    pub fn byte_size(&self) -> usize {
        self.data.len()
    }
}

#[inline]
pub(crate) fn to_u8(v: f32) -> u8 {
    (v + 0.5).clamp(0.0, 255.0) as u8
}

/// `v` limited to `lo..=hi`, or `default` when it is NaN or infinite. Parameters arrive from
/// documents and AI prompts, so every tool passes them through this.
#[inline]
pub(crate) fn finite(v: f32, lo: f32, hi: f32, default: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        default
    }
}

/// An opacity or strength in 0..=1; NaN counts as 0, so it changes nothing.
#[inline]
pub(crate) fn unit(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

/// Rec. 601 luma of a straight RGB pixel, 0..=255.
#[inline]
pub fn luma(r: u8, g: u8, b: u8) -> f32 {
    0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32
}

/// 8-bit coverage: 0 is unselected or hidden, 255 fully selected or shown.
#[derive(Clone, PartialEq, Eq)]
pub struct Mask {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Mask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Mask({}x{})", self.width, self.height)
    }
}

impl Mask {
    pub fn new(width: u32, height: u32) -> Self {
        Self::filled(width, height, 0)
    }

    pub fn filled(width: u32, height: u32, value: u8) -> Self {
        Self {
            width,
            height,
            data: vec![value; width as usize * height as usize],
        }
    }

    /// The alpha channel of an image, as used to build selections from a layer.
    pub fn from_alpha(image: &Image) -> Self {
        let data = image.data.chunks_exact(4).map(|p| p[3]).collect();
        Self {
            width: image.width,
            height: image.height,
            data,
        }
    }

    #[inline]
    pub fn get(&self, x: u32, y: u32) -> u8 {
        self.data[y as usize * self.width as usize + x as usize]
    }

    #[inline]
    pub fn set(&mut self, x: u32, y: u32, v: u8) {
        self.data[y as usize * self.width as usize + x as usize] = v;
    }

    /// Calls `f(x, y, value)` for every pixel, rows in parallel.
    pub fn for_each(&mut self, f: impl Fn(u32, u32, &mut u8) + Sync) {
        if self.width == 0 {
            return;
        }
        self.data
            .par_chunks_mut(self.width as usize)
            .enumerate()
            .for_each(|(y, row)| {
                for (x, v) in row.iter_mut().enumerate() {
                    f(x as u32, y as u32, v);
                }
            });
    }

    /// Smallest `(x, y, width, height)` containing every non-zero value.
    pub fn bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..self.height {
            for x in 0..self.width {
                if self.get(x, y) != 0 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
        (x0 != u32::MAX).then(|| (x0, y0, x1 - x0, y1 - y0))
    }

    pub fn byte_size(&self) -> usize {
        self.data.len()
    }
}
