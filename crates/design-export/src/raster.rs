//! Finished pixels, 8-bit sRGB RGBA with straight (not premultiplied) alpha.

use crate::error::ExportError;
use tandem_i18n::trf;

/// Largest side accepted, in pixels.
pub const MAX_SIDE: u32 = 30_000;
/// Largest pixel count accepted (about 16k x 16k).
pub const MAX_PIXELS: u64 = 268_435_456;

#[derive(Clone, PartialEq, Eq)]
pub struct Raster {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl std::fmt::Debug for Raster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Raster({} x {})", self.width, self.height)
    }
}

pub(crate) fn check_size(width: u32, height: u32) -> Result<(), ExportError> {
    if width == 0
        || height == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(ExportError::Invalid(trf!(
            "{width} x {height} px is not a size that can be exported",
            width,
            height
        )));
    }
    Ok(())
}

impl Raster {
    /// Straight-alpha RGBA, row by row from the top, `width * height * 4` bytes.
    pub fn from_rgba8(width: u32, height: u32, data: Vec<u8>) -> Result<Self, ExportError> {
        check_size(width, height)?;
        let expected = width as usize * height as usize * 4;
        if data.len() != expected {
            return Err(ExportError::Invalid(trf!(
                "expected {expected} bytes of RGBA for {width} x {height}, got {got}",
                expected,
                width,
                height,
                got = data.len()
            )));
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    /// Premultiplied RGBA, which is what `tiny-skia`'s `Pixmap::data` holds.
    pub fn from_premultiplied_rgba8(
        width: u32,
        height: u32,
        mut data: Vec<u8>,
    ) -> Result<Self, ExportError> {
        for p in data.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            if a != 0 && a != 255 {
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        Self::from_rgba8(width, height, data)
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// The strip `width` pixels wide that starts at column `left`.
    pub fn columns(&self, left: u32, width: u32) -> Result<Raster, ExportError> {
        if left.saturating_add(width) > self.width {
            return Err(ExportError::Invalid(trf!(
                "columns {left} to {right} are outside a picture {width} px wide",
                left,
                right = u64::from(left) + u64::from(width),
                width = self.width
            )));
        }
        let (from, len) = (left as usize * 4, width as usize * 4);
        let data = self
            .data
            .chunks_exact(self.width as usize * 4)
            .flat_map(|row| &row[from..from + len])
            .copied()
            .collect();
        Raster::from_rgba8(width, self.height, data)
    }

    pub fn has_transparency(&self) -> bool {
        self.data.chunks_exact(4).any(|p| p[3] != 255)
    }

    /// Composite onto an opaque color. The result has no transparency.
    pub fn flattened(&self, matte: [u8; 3]) -> Raster {
        let mut data = self.data.clone();
        for p in data.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            if a != 255 {
                for (c, m) in p[..3].iter_mut().zip(matte) {
                    *c = ((u32::from(*c) * a + u32::from(m) * (255 - a) + 127) / 255) as u8;
                }
                p[3] = 255;
            }
        }
        Raster {
            width: self.width,
            height: self.height,
            data,
        }
    }

    pub(crate) fn rgb(&self) -> Vec<u8> {
        self.data
            .chunks_exact(4)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect()
    }

    /// Lanczos-3 resize, filtering in premultiplied alpha so transparent
    /// edges don't pick up dark fringes.
    pub fn resized(&self, width: u32, height: u32) -> Result<Raster, ExportError> {
        check_size(width, height)?;
        if (width, height) == (self.width, self.height) {
            return Ok(self.clone());
        }
        let (sw, sh) = (self.width as usize, self.height as usize);
        let (dw, dh) = (width as usize, height as usize);
        let across = contributions(sw, dw);
        let down = contributions(sh, dh);

        // Horizontal pass, keeping only the rows the vertical pass still needs.
        let mut rows: std::collections::VecDeque<(usize, Vec<f32>)> = Default::default();
        let mut source_row = vec![0f32; sw * 4];
        let mut next = 0usize;
        let mut out = vec![0u8; dw * dh * 4];
        for (y, (first, weights)) in down.iter().enumerate() {
            let last = first + weights.len();
            while rows.front().is_some_and(|(i, _)| i < first) {
                rows.pop_front();
            }
            next = next.max(*first);
            while next < last {
                let src = &self.data[next * sw * 4..(next + 1) * sw * 4];
                for (d, s) in source_row.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    let a = f32::from(s[3]) / 255.0;
                    d[0] = f32::from(s[0]) * a;
                    d[1] = f32::from(s[1]) * a;
                    d[2] = f32::from(s[2]) * a;
                    d[3] = f32::from(s[3]);
                }
                let mut row = vec![0f32; dw * 4];
                for (px, (start, w)) in row.chunks_exact_mut(4).zip(&across) {
                    for (i, k) in w.iter().enumerate() {
                        let s = &source_row[(start + i) * 4..(start + i) * 4 + 4];
                        for c in 0..4 {
                            px[c] += s[c] * k;
                        }
                    }
                }
                rows.push_back((next, row));
                next += 1;
            }
            let dst = &mut out[y * dw * 4..(y + 1) * dw * 4];
            for (x, d) in dst.chunks_exact_mut(4).enumerate() {
                let mut acc = [0f32; 4];
                for (i, row) in &rows {
                    if *i >= *first && *i < last {
                        let k = weights[i - first];
                        for c in 0..4 {
                            acc[c] += row[x * 4 + c] * k;
                        }
                    }
                }
                let a = acc[3].clamp(0.0, 255.0);
                if a >= 0.5 {
                    for c in 0..3 {
                        d[c] = (acc[c] * 255.0 / a).round().clamp(0.0, 255.0) as u8;
                    }
                    d[3] = a.round() as u8;
                }
            }
        }
        Ok(Raster {
            width,
            height,
            data: out,
        })
    }
}

/// For each destination index: first source index and normalized weights.
fn contributions(src: usize, dst: usize) -> Vec<(usize, Vec<f32>)> {
    let ratio = src as f64 / dst as f64;
    let stretch = ratio.max(1.0);
    let radius = 3.0 * stretch;
    let sinc = |x: f64| {
        if x.abs() < 1e-9 {
            1.0
        } else {
            let p = std::f64::consts::PI * x;
            p.sin() / p
        }
    };
    (0..dst)
        .map(|i| {
            let center = (i as f64 + 0.5) * ratio - 0.5;
            let first = ((center - radius).ceil().max(0.0)) as usize;
            let last = ((center + radius).floor() as usize).min(src - 1);
            let mut weights: Vec<f64> = (first..=last)
                .map(|s| {
                    let x = (s as f64 - center) / stretch;
                    if x.abs() < 3.0 {
                        sinc(x) * sinc(x / 3.0)
                    } else {
                        0.0
                    }
                })
                .collect();
            let sum: f64 = weights.iter().sum();
            weights.iter_mut().for_each(|w| *w /= sum);
            (first, weights.into_iter().map(|w| w as f32).collect())
        })
        .collect()
}
