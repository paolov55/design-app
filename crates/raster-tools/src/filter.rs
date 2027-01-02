//! Filters: the tools that look at neighbouring pixels (blur, sharpen, noise, stylize).

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::blend::hash_noise;
use crate::blur;
use crate::geom::Point;
use crate::image::{Image, Mask, finite, luma, to_u8};
use crate::transform;

fn one() -> f32 {
    1.0
}
fn five() -> f32 {
    5.0
}
fn ten() -> u32 {
    10
}
fn forty() -> f32 {
    40.0
}

fn sixty() -> f32 {
    60.0
}

fn fifty() -> f32 {
    50.0
}
fn hundred() -> f32 {
    100.0
}

/// Every filter. Distances are in full-resolution source pixels, so previews match exports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Filter {
    /// Free distort: the whole picture pinned to four `corners` (top-left,
    /// top-right, bottom-right, bottom-left), each a fraction of its width and height.
    Perspective {
        corners: [[f32; 2]; 4],
    },
    GaussianBlur {
        #[serde(default = "five")]
        radius: f32,
    },
    BoxBlur {
        #[serde(default = "five")]
        radius: f32,
    },
    MotionBlur {
        #[serde(default)]
        angle: f32,
        #[serde(default = "fifty")]
        distance: f32,
    },
    /// `amount` 0..100.
    Sharpen {
        #[serde(default = "fifty")]
        amount: f32,
    },
    /// `amount` in percent (0..500), `radius` in pixels, `threshold` 0..255.
    UnsharpMask {
        #[serde(default = "hundred")]
        amount: f32,
        #[serde(default = "one")]
        radius: f32,
        #[serde(default)]
        threshold: f32,
    },
    HighPass {
        #[serde(default = "five")]
        radius: f32,
    },
    /// `amount` 0..100.
    AddNoise {
        #[serde(default = "five")]
        amount: f32,
        #[serde(default)]
        monochrome: bool,
        #[serde(default)]
        seed: u32,
    },
    /// Smooths grain while keeping edges: `luminance` for brightness and `color` for the
    /// blotches of colour, each 0..100.
    ReduceNoise {
        #[serde(default = "forty")]
        luminance: f32,
        #[serde(default = "sixty")]
        color: f32,
    },
    /// Removes specks and dust while keeping edges. Radius up to 50.
    Median {
        #[serde(default = "one")]
        radius: f32,
    },
    Pixelate {
        #[serde(default = "ten")]
        size: u32,
    },
    /// Darkens (`amount` < 0) or lightens the corners. `midpoint` and `feather` 0..100.
    Vignette {
        #[serde(default)]
        amount: f32,
        #[serde(default = "fifty")]
        midpoint: f32,
        #[serde(default = "fifty")]
        feather: f32,
    },
    FindEdges,
    Emboss {
        #[serde(default)]
        angle: f32,
        #[serde(default = "one")]
        height: f32,
        #[serde(default = "hundred")]
        amount: f32,
    },
    /// Recovers detail: `shadows` lifts dark areas, `highlights` pulls down bright ones (0..100).
    ShadowsHighlights {
        #[serde(default)]
        shadows: f32,
        #[serde(default)]
        highlights: f32,
        #[serde(default = "fifty")]
        radius: f32,
    },
    /// Local midtone contrast, -100..100.
    Clarity {
        #[serde(default)]
        amount: f32,
    },
}

/// Combines each pixel of `image` with the same pixel of `other`, leaving alpha alone.
fn zip_color(
    image: &Image,
    other: &Image,
    f: impl Fn([f32; 3], [f32; 3]) -> [f32; 3] + Sync,
) -> Image {
    let mut out = image.clone();
    out.for_each_pixel(|x, y, p| {
        let o = other.pixel(x, y);
        let c = f(
            [p[0] as f32, p[1] as f32, p[2] as f32],
            [o[0] as f32, o[1] as f32, o[2] as f32],
        );
        for i in 0..3 {
            p[i] = to_u8(c[i]);
        }
    });
    out
}

fn unsharp(image: &Image, amount: f32, sigma: f32, threshold: f32) -> Image {
    let soft = blur::gaussian(image, sigma);
    zip_color(image, &soft, |c, s| {
        [0, 1, 2].map(|i| {
            let d = c[i] - s[i];
            if d.abs() >= threshold {
                c[i] + d * amount
            } else {
                c[i]
            }
        })
    })
}

/// Longest line sampled point by point; longer ones are smoothed first so no gaps show.
const MOTION_SAMPLES: usize = 96;

/// Averages along a line of `distance` pixels. The samples are turned into whole-pixel weights
/// once, so each pixel only does table work.
fn motion_blur(image: &Image, angle: f32, distance: f32) -> Image {
    if distance < 1.0 || image.is_empty() {
        return image.clone();
    }
    let n = (distance.ceil() as usize + 1).min(MOTION_SAMPLES);
    let spacing = distance / (n - 1) as f32;
    let smoothed;
    let src = if spacing > 1.5 {
        smoothed = motion_blur(image, angle, spacing);
        &smoothed
    } else {
        image
    };
    let (sin, cos) = angle.to_radians().sin_cos();
    let mut taps = std::collections::BTreeMap::<(i64, i64), f32>::new();
    for i in 0..n {
        let t = (i as f32 / (n - 1) as f32 - 0.5) * distance;
        // Screen y points down, so a positive angle tilts the streak anticlockwise.
        let (x, y) = (cos * t, -sin * t);
        let (x0, y0) = (x.floor(), y.floor());
        let (tx, ty) = (x - x0, y - y0);
        for (dx, dy, w) in [
            (0, 0, (1.0 - tx) * (1.0 - ty)),
            (1, 0, tx * (1.0 - ty)),
            (0, 1, (1.0 - tx) * ty),
            (1, 1, tx * ty),
        ] {
            if w > 1e-4 {
                *taps.entry((y0 as i64 + dy, x0 as i64 + dx)).or_insert(0.0) += w / n as f32;
            }
        }
    }
    let total: f32 = taps.values().sum();
    let taps: Vec<(i64, i64, f32)> = taps
        .into_iter()
        .map(|((dy, dx), w)| (dx, dy, w / total))
        .collect();
    add_shifted(src, &taps)
}

/// Each pixel as the weighted sum of the pixels at the offsets of `taps` from it,
/// stopping at the edges. It goes offset by offset along a whole row, which the
/// processor does several times faster than pixel by pixel.
fn add_shifted(src: &Image, taps: &[(i64, i64, f32)]) -> Image {
    #[inline]
    fn add(sum: &mut [f32; 4], c: &[u8], weight: f32) {
        let a = c[3] as f32 * weight;
        let c = [c[0] as f32, c[1] as f32, c[2] as f32, 1.0];
        for k in 0..4 {
            sum[k] += c[k] * a;
        }
    }
    let (w, h) = (src.width as i64, src.height as i64);
    let stride = w as usize * 4;
    let mut out = Image::new(src.width, src.height);
    out.data.par_chunks_mut(stride).enumerate().for_each_init(
        || vec![[0.0f32; 4]; w as usize],
        |sums, (y, row)| {
            sums.fill([0.0; 4]);
            for &(dx, dy, weight) in taps {
                let sy = (y as i64 + dy).clamp(0, h - 1) as usize;
                let line = &src.data[sy * stride..][..stride];
                // The columns whose sample is on the picture.
                let from = (-dx).clamp(0, w) as usize;
                let to = (w - dx).clamp(0, w) as usize;
                for sum in &mut sums[..from] {
                    add(sum, &line[..4], weight);
                }
                if from < to {
                    let first = (from as i64 + dx) as usize * 4;
                    let on_picture = line[first..].chunks_exact(4);
                    for (sum, c) in sums[from..to].iter_mut().zip(on_picture) {
                        add(sum, c, weight);
                    }
                }
                for sum in &mut sums[to..] {
                    add(sum, &line[stride - 4..], weight);
                }
            }
            for (acc, p) in sums.iter().zip(row.chunks_exact_mut(4)) {
                if acc[3] > 0.0 {
                    p.copy_from_slice(&[
                        to_u8(acc[0] / acc[3]),
                        to_u8(acc[1] / acc[3]),
                        to_u8(acc[2] / acc[3]),
                        to_u8(acc[3]),
                    ]);
                }
            }
        },
    );
    out
}

/// A histogram in two levels, so finding the median looks at 32 counts rather than 256.
#[derive(Clone, Copy)]
struct Counts {
    coarse: [u32; 16],
    fine: [u32; 256],
}

impl Counts {
    #[inline]
    fn change(&mut self, v: u8, by: u32) {
        self.coarse[(v >> 4) as usize] = self.coarse[(v >> 4) as usize].wrapping_add(by);
        self.fine[v as usize] = self.fine[v as usize].wrapping_add(by);
    }

    /// Smallest value with more than `half` of the counts at or below it.
    #[inline]
    fn median(&self, half: u32) -> u8 {
        let mut seen = 0;
        let mut bucket = 0;
        while bucket < 15 && seen + self.coarse[bucket] <= half {
            seen += self.coarse[bucket];
            bucket += 1;
        }
        let mut v = bucket * 16;
        while v < 255 && seen + self.fine[v] <= half {
            seen += self.fine[v];
            v += 1;
        }
        v as u8
    }
}

/// Huang's sliding-histogram median, one row at a time.
fn median(image: &Image, radius: usize) -> Image {
    if radius == 0 || image.is_empty() {
        return image.clone();
    }
    let (w, h) = (image.width as i64, image.height as i64);
    let r = radius as i64;
    let half = ((2 * radius + 1) * (2 * radius + 1) / 2) as u32;
    let mut out = image.clone();
    out.data
        .par_chunks_mut(w as usize * 4)
        .enumerate()
        .for_each(|(y, row)| {
            // Byte offsets of the rows under the window.
            let rows: Vec<usize> = (-r..=r)
                .map(|dy| (y as i64 + dy).clamp(0, h - 1) as usize * w as usize * 4)
                .collect();
            let mut hist = [Counts {
                coarse: [0; 16],
                fine: [0; 256],
            }; 3];
            let column = |hist: &mut [Counts; 3], x: i64, by: u32| {
                let x = x.clamp(0, w - 1) as usize * 4;
                for &start in &rows {
                    let p = &image.data[start + x..start + x + 3];
                    for c in 0..3 {
                        hist[c].change(p[c], by);
                    }
                }
            };
            for x in -r..=r {
                column(&mut hist, x, 1);
            }
            for x in 0..w {
                for c in 0..3 {
                    row[x as usize * 4 + c] = hist[c].median(half);
                }
                // Adding `u32::MAX` with wrap-around subtracts one.
                column(&mut hist, x - r, u32::MAX);
                column(&mut hist, x + r + 1, 1);
            }
        });
    out
}

fn pixelate(image: &Image, size: u32) -> Image {
    if size <= 1 || image.is_empty() {
        return image.clone();
    }
    let cols = image.width.div_ceil(size);
    let rows = image.height.div_ceil(size);
    let mut cells = Image::new(cols, rows);
    cells.for_each_pixel(|cx, cy, p| {
        let mut acc = [0u64; 4];
        let mut n = 0;
        for y in cy * size..((cy + 1) * size).min(image.height) {
            for x in cx * size..((cx + 1) * size).min(image.width) {
                let s = image.pixel(x, y);
                for c in 0..3 {
                    acc[c] += s[c] as u64 * s[3] as u64;
                }
                acc[3] += s[3] as u64;
                n += 1;
            }
        }
        if acc[3] > 0 {
            for c in 0..3 {
                p[c] = (acc[c] / acc[3]) as u8;
            }
            p[3] = (acc[3] / n) as u8;
        }
    });
    let mut out = Image::new(image.width, image.height);
    out.for_each_pixel(|x, y, p| p.copy_from_slice(&cells.pixel(x / size, y / size)));
    out
}

impl Filter {
    /// The corners of a picture nobody has distorted, flattened.
    const WHOLE: [f32; 8] = [0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0];

    /// A copy with every number in its working range; NaN and infinity become the default.
    fn sanitized(&self) -> Filter {
        let mut f = self.clone();
        let radius = |v: &mut f32, default: f32| *v = finite(*v, 0.0, 1000.0, default);
        match &mut f {
            Filter::GaussianBlur { radius: r }
            | Filter::BoxBlur { radius: r }
            | Filter::HighPass { radius: r } => radius(r, 5.0),
            Filter::MotionBlur { angle, distance } => {
                *angle = finite(*angle % 360.0, -360.0, 360.0, 0.0);
                *distance = finite(*distance, 0.0, 2000.0, 50.0);
            }
            Filter::Sharpen { amount } => *amount = finite(*amount, 0.0, 100.0, 50.0),
            Filter::UnsharpMask {
                amount,
                radius: r,
                threshold,
            } => {
                *amount = finite(*amount, 0.0, 500.0, 100.0);
                radius(r, 1.0);
                *threshold = finite(*threshold, 0.0, 255.0, 0.0);
            }
            Filter::AddNoise { amount, .. } => *amount = finite(*amount, 0.0, 100.0, 5.0),
            Filter::Median { radius: r } => radius(r, 1.0),
            Filter::ReduceNoise { luminance, color } => {
                *luminance = finite(*luminance, 0.0, 100.0, 40.0);
                *color = finite(*color, 0.0, 100.0, 60.0);
            }
            Filter::Vignette {
                amount,
                midpoint,
                feather,
            } => {
                *amount = finite(*amount, -100.0, 100.0, 0.0);
                *midpoint = finite(*midpoint, 0.0, 100.0, 50.0);
                *feather = finite(*feather, 0.0, 100.0, 50.0);
            }
            Filter::Emboss {
                angle,
                height,
                amount,
            } => {
                *angle = finite(*angle % 360.0, -360.0, 360.0, 0.0);
                *height = finite(*height, 0.0, 100.0, 1.0);
                *amount = finite(*amount, -1000.0, 1000.0, 100.0);
            }
            Filter::ShadowsHighlights {
                shadows,
                highlights,
                radius: r,
            } => {
                *shadows = finite(*shadows, 0.0, 100.0, 0.0);
                *highlights = finite(*highlights, 0.0, 100.0, 0.0);
                radius(r, 50.0);
            }
            Filter::Clarity { amount } => *amount = finite(*amount, -100.0, 100.0, 0.0),
            Filter::Pixelate { .. } | Filter::FindEdges => {}
            Filter::Perspective { corners } => {
                for (v, whole) in corners.as_flattened_mut().iter_mut().zip(Self::WHOLE) {
                    *v = finite(*v, 0.0, 1.0, whole);
                }
            }
        }
        f
    }

    /// The filter's effect on where a mask lies: its values are moved as the
    /// pixels of a picture would be.
    pub(crate) fn apply_mask(&self, mask: &Mask, scale: f32) -> Mask {
        let white = Image {
            width: mask.width,
            height: mask.height,
            data: mask.data.iter().flat_map(|&a| [255, 255, 255, a]).collect(),
        };
        let out = self.apply(&white, scale);
        Mask {
            width: mask.width,
            height: mask.height,
            data: out.data.chunks_exact(4).map(|p| p[3]).collect(),
        }
    }

    /// Applies the filter to `image`, which is the source scaled by `scale`.
    pub fn apply(&self, image: &Image, scale: f32) -> Image {
        let scale = finite(scale, 1e-3, 64.0, 1.0);
        match self.sanitized() {
            Filter::Perspective { corners } => {
                let (w, h) = (image.width, image.height);
                let at = corners.map(|[x, y]| Point::new(x * w as f32, y * h as f32));
                // Corners in a line show nothing to draw: the picture stays.
                transform::warp_perspective(image, at, w, h).unwrap_or_else(|| image.clone())
            }
            Filter::GaussianBlur { radius } => blur::gaussian(image, radius * scale),
            Filter::BoxBlur { radius } => {
                blur::boxed(image, (radius * scale).round().max(0.0) as u32)
            }
            Filter::MotionBlur { angle, distance } => motion_blur(image, angle, distance * scale),
            Filter::Sharpen { amount } => unsharp(image, amount / 50.0, scale, 0.0),
            Filter::UnsharpMask {
                amount,
                radius,
                threshold,
            } => unsharp(image, amount / 100.0, radius * scale, threshold),
            Filter::HighPass { radius } => {
                let soft = blur::gaussian(image, radius * scale);
                zip_color(image, &soft, |c, s| [0, 1, 2].map(|i| 128.0 + c[i] - s[i]))
            }
            Filter::AddNoise {
                amount,
                monochrome,
                seed,
            } => {
                // A reduced export averages grain away; a preview must look as faint.
                let a = amount * 2.55 * scale.min(1.0);
                let mut out = image.clone();
                out.for_each_pixel(|x, y, p| {
                    for c in 0..3 {
                        let channel = if monochrome { 0 } else { c as u32 };
                        let n = hash_noise(x, y, seed.wrapping_mul(3).wrapping_add(channel)) - 0.5;
                        p[c] = to_u8(p[c] as f32 + n * a);
                    }
                });
                out
            }
            Filter::ReduceNoise { luminance, color } => {
                crate::noise::reduce(image, luminance, color, scale)
            }
            Filter::Median { radius } => {
                median(image, (radius * scale).round().clamp(0.0, 50.0) as usize)
            }
            Filter::Pixelate { size } => {
                pixelate(image, (size as f32 * scale).round().max(1.0) as u32)
            }
            Filter::Vignette {
                amount,
                midpoint,
                feather,
            } => {
                let amount = amount / 100.0;
                let mid = midpoint / 100.0;
                let soft = 0.05 + feather / 100.0;
                let (hw, hh) = (image.width as f32 / 2.0, image.height as f32 / 2.0);
                let mut out = image.clone();
                out.for_each_pixel(|x, y, p| {
                    let dx = (x as f32 + 0.5 - hw) / hw;
                    let dy = (y as f32 + 0.5 - hh) / hh;
                    // 0 in the middle, 1 in the corners.
                    let d = (dx * dx + dy * dy).sqrt() / std::f32::consts::SQRT_2;
                    let t = ((d - mid + soft / 2.0) / soft).clamp(0.0, 1.0);
                    let k = t * t * (3.0 - 2.0 * t) * amount.abs();
                    let target = if amount < 0.0 { 0.0 } else { 255.0 };
                    for c in 0..3 {
                        p[c] = to_u8(p[c] as f32 + (target - p[c] as f32) * k);
                    }
                });
                out
            }
            Filter::FindEdges => {
                let mut out = image.clone();
                out.for_each_pixel(|x, y, p| {
                    let at = |dx: i64, dy: i64, c: usize| {
                        image.pixel_clamped(x as i64 + dx, y as i64 + dy)[c] as f32
                    };
                    for c in 0..3 {
                        let gx = at(1, -1, c) + 2.0 * at(1, 0, c) + at(1, 1, c)
                            - at(-1, -1, c)
                            - 2.0 * at(-1, 0, c)
                            - at(-1, 1, c);
                        let gy = at(-1, 1, c) + 2.0 * at(0, 1, c) + at(1, 1, c)
                            - at(-1, -1, c)
                            - 2.0 * at(0, -1, c)
                            - at(1, -1, c);
                        p[c] = to_u8(255.0 - gx.hypot(gy));
                    }
                });
                out
            }
            Filter::Emboss {
                angle,
                height,
                amount,
            } => {
                let (sin, cos) = angle.to_radians().sin_cos();
                let d = (height * scale).max(0.5);
                let k = amount / 100.0;
                let mut out = image.clone();
                out.for_each_pixel(|x, y, p| {
                    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let a = image.sample(cx + cos * d, cy - sin * d);
                    let b = image.sample(cx - cos * d, cy + sin * d);
                    let v = to_u8(128.0 + (luma(a[0], a[1], a[2]) - luma(b[0], b[1], b[2])) * k);
                    p[..3].copy_from_slice(&[v; 3]);
                });
                out
            }
            Filter::ShadowsHighlights {
                shadows,
                highlights,
                radius,
            } => {
                let soft = blur::surroundings(image, radius * scale);
                let s = shadows / 100.0;
                let h = highlights / 100.0;
                // The neighbourhood decides how much to lift, so local contrast survives.
                // One curve for each neighbourhood brightness, worked out once.
                let curves: Vec<[u8; 256]> = (0..256)
                    .map(|near| {
                        let l = near as f32 / 255.0;
                        let lift = 1.0 - 0.7 * s * (1.0 - l).powi(2);
                        let pull = 1.0 - 0.7 * h * l.powi(2);
                        std::array::from_fn(|v| {
                            let v = (v as f32 / 255.0).powf(lift);
                            to_u8((1.0 - (1.0 - v).powf(pull)) * 255.0)
                        })
                    })
                    .collect();
                let mut out = image.clone();
                out.for_each_pixel(|x, y, p| {
                    let n = soft.pixel(x, y);
                    let curve = &curves[to_u8(luma(n[0], n[1], n[2])) as usize];
                    for c in &mut p[..3] {
                        *c = curve[*c as usize];
                    }
                });
                out
            }
            Filter::Clarity { amount } => {
                let k = amount / 100.0;
                if k == 0.0 {
                    return image.clone();
                }
                let soft = blur::surroundings(image, 30.0 * scale);
                zip_color(image, &soft, |c, s| {
                    let l = (0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]) / 255.0;
                    let mid = (4.0 * l * (1.0 - l)).clamp(0.0, 1.0);
                    [0, 1, 2].map(|i| c[i] + (c[i] - s[i]) * k * mid)
                })
            }
        }
    }
}
