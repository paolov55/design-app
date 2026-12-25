//! Crop, straighten, flip, resize and perspective. None of these touch the source image:
//! a [`Framing`] is stored per format, so one photo can be cropped differently for feed and story.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::geom::{Point, Rect};
use crate::image::{Image, finite, luma, to_u8};

/// How one format looks at a photo. Coordinates are source pixels at full resolution.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Framing {
    /// Visible part of the source; `None` is the whole image.
    pub crop: Option<Rect>,
    /// Straighten / rotate in degrees, clockwise, around the crop centre.
    pub angle: f32,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Framing {
    /// A framing that fills `out_w` x `out_h` without distortion, keeping `focus`
    /// (0..1 across and down the source) as close to the centre as the edges allow.
    pub fn cover(src_w: u32, src_h: u32, out_w: u32, out_h: u32, focus: Point) -> Self {
        let crop = cover_crop(src_w, src_h, out_w as f32 / out_h.max(1) as f32, focus);
        Self {
            crop: Some(crop),
            ..Self::default()
        }
    }

    /// The crop in source pixels. A crop with no area, or with numbers that are not finite,
    /// counts as no crop.
    pub fn crop_or_full(&self, src_w: u32, src_h: u32) -> Rect {
        const FAR: f32 = 1e7;
        let full = Rect::new(0.0, 0.0, src_w as f32, src_h as f32);
        match self.crop {
            Some(r)
                if [r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()) && r.w > 0.0 && r.h > 0.0 =>
            {
                Rect::new(
                    r.x.clamp(-FAR, FAR),
                    r.y.clamp(-FAR, FAR),
                    r.w.min(FAR),
                    r.h.min(FAR),
                )
            }
            _ => full,
        }
    }

    /// Maps a point of the output (0..1 across and down) to source pixels, so that tools used
    /// on a format (brush, clone, selection) can record positions in source coordinates.
    pub fn output_to_source(&self, u: f32, v: f32, src_w: u32, src_h: u32) -> Point {
        let crop = self.crop_or_full(src_w, src_h);
        let u = if self.flip_h { 1.0 - u } else { u };
        let v = if self.flip_v { 1.0 - v } else { v };
        let (dx, dy) = ((u - 0.5) * crop.w, (v - 0.5) * crop.h);
        let (s, c) = finite(self.angle % 360.0, -360.0, 360.0, 0.0)
            .to_radians()
            .sin_cos();
        let centre = crop.center();
        Point::new(centre.x + dx * c + dy * s, centre.y - dx * s + dy * c)
    }
}

/// Largest rectangle of the given width/height ratio inside the source, centred on `focus`
/// where the edges allow.
pub fn cover_crop(src_w: u32, src_h: u32, aspect: f32, focus: Point) -> Rect {
    let (sw, sh) = (src_w as f32, src_h as f32);
    let aspect = finite(aspect, 1e-4, 1e4, sw.max(1.0) / sh.max(1.0));
    let focus = Point::new(
        finite(focus.x, 0.0, 1.0, 0.5),
        finite(focus.y, 0.0, 1.0, 0.5),
    );
    let (w, h) = if sw / sh.max(1.0) > aspect {
        (sh * aspect, sh)
    } else {
        (sw, sw / aspect)
    };
    let x = (focus.x * sw - w / 2.0).clamp(0.0, (sw - w).max(0.0));
    let y = (focus.y * sh - h / 2.0).clamp(0.0, (sh - h).max(0.0));
    Rect::new(x, y, w, h)
}

/// Largest centred crop of the given ratio that shows no empty corners after rotating by `angle`.
pub fn straighten_crop(src_w: u32, src_h: u32, angle: f32, aspect: f32) -> Rect {
    let (sw, sh) = (src_w as f32, src_h as f32);
    let aspect = finite(aspect, 1e-4, 1e4, sw.max(1.0) / sh.max(1.0));
    let (s, c) = finite(angle % 360.0, -360.0, 360.0, 0.0)
        .to_radians()
        .sin_cos();
    let (s, c) = (s.abs(), c.abs());
    // A w x h crop rotated by `angle` spans (w c + h s) x (w s + h c) of the source.
    let h = (sw / (aspect * c + s)).min(sh / (aspect * s + c));
    let w = h * aspect;
    Rect::new((sw - w) / 2.0, (sh - h) / 2.0, w, h)
}

/// Guesses where the subject is (0..1 across and down), as a starting focus for
/// [`Framing::cover`]: from the model (the `ai-cutout` feature), and where it sees
/// nothing, from local contrast and colour. Falls back to the centre on flat images.
pub fn suggest_focus(image: &Image) -> Point {
    #[cfg(feature = "ai-cutout")]
    if let Some(at) = crate::subject::focus(image) {
        return at;
    }
    if image.width < 3 || image.height < 3 {
        return Point::new(0.5, 0.5);
    }
    let scale = (128.0 / image.width.max(image.height) as f32).min(1.0);
    let small = resize(
        image,
        ((image.width as f32 * scale) as u32).max(3),
        ((image.height as f32 * scale) as u32).max(3),
    );
    let lum = |x: u32, y: u32| {
        let p = small.pixel(x, y);
        luma(p[0], p[1], p[2])
    };
    let mut weights = Vec::new();
    for y in 1..small.height - 1 {
        for x in 1..small.width - 1 {
            let p = small.pixel(x, y);
            let gx = lum(x + 1, y) - lum(x - 1, y);
            let gy = lum(x, y + 1) - lum(x, y - 1);
            let sat = (p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2])) as f32;
            let w = ((gx * gx + gy * gy).sqrt() + sat * 0.25) * (p[3] as f32 / 255.0);
            weights.push((x, y, w));
        }
    }
    let mean = weights.iter().map(|w| w.2).sum::<f32>() / weights.len().max(1) as f32;
    let (mut sx, mut sy, mut sum) = (0.0, 0.0, 0.0);
    for (x, y, w) in weights {
        // Only clearly busier-than-average areas pull the focus.
        let w = (w - mean * 1.5).max(0.0);
        sx += (x as f32 + 0.5) * w;
        sy += (y as f32 + 0.5) * w;
        sum += w;
    }
    if sum < 1.0 {
        Point::new(0.5, 0.5)
    } else {
        Point::new(
            sx / sum / small.width as f32,
            sy / sum / small.height as f32,
        )
    }
}

/// Renders the framed part of `source` into an `out_w` x `out_h` image. Areas outside the source
/// are transparent. `source_scale` says how much `source` was already reduced from full
/// resolution (1.0 for the original), so the same [`Framing`] works on previews.
pub fn render_framing(
    source: &Image,
    framing: &Framing,
    source_scale: f32,
    out_w: u32,
    out_h: u32,
) -> Image {
    let mut out = Image::new(out_w, out_h);
    if source.is_empty() || out.is_empty() {
        return out;
    }
    let source_scale = if source_scale.is_finite() && source_scale > 0.0 {
        source_scale
    } else {
        1.0
    };
    let full = |v: u32| (v as f32 / source_scale).round().max(1.0) as u32;
    let (full_w, full_h) = (full(source.width), full(source.height));
    let mut framing = *framing;
    let mut crop = framing.crop_or_full(full_w, full_h).scaled(source_scale);

    // A reduced copy can be a fraction of a pixel short of the scaled size; a crop that
    // reaches the full-size edge must still reach the edge here.
    if source_scale < 1.0 {
        let fit = |start: f32, len: f32, size: u32| {
            let over = start + len - size as f32;
            if over > 0.0 && over < 1.0 {
                len - over
            } else {
                len
            }
        };
        crop.w = fit(crop.x, crop.w, source.width);
        crop.h = fit(crop.y, crop.h, source.height);
    }

    // Halve the source first when shrinking a lot, so bilinear sampling does not alias.
    let mut reduced: Option<Image> = None;
    loop {
        let src = reduced.as_ref().unwrap_or(source);
        if crop.w / (out_w as f32) < 2.0
            || crop.h / (out_h as f32) < 2.0
            || src.width < 2
            || src.height < 2
        {
            break;
        }
        let next = halve(src);
        let (fx, fy) = (
            next.width as f32 / src.width as f32,
            next.height as f32 / src.height as f32,
        );
        crop = Rect::new(crop.x * fx, crop.y * fy, crop.w * fx, crop.h * fy);
        reduced = Some(next);
    }
    let src = reduced.as_ref().unwrap_or(source);
    framing.crop = Some(crop);

    let (sw, sh) = (src.width as f32, src.height as f32);
    let (kx, ky) = (
        out_w as f32 / crop.w.max(1e-3),
        out_h as f32 / crop.h.max(1e-3),
    );
    out.for_each_pixel(|x, y, p| {
        let u = (x as f32 + 0.5) / out_w as f32;
        let v = (y as f32 + 0.5) / out_h as f32;
        let s = framing.output_to_source(u, v, src.width, src.height);
        // Half-pixel coverage at the source border keeps rotated edges smooth.
        // Distance to the border is measured in output pixels, whatever the zoom.
        let cover = (s.x.min(sw - s.x) * kx + 0.5).clamp(0.0, 1.0)
            * (s.y.min(sh - s.y) * ky + 0.5).clamp(0.0, 1.0);
        if cover > 0.0 {
            let c = src.sample(s.x, s.y);
            p.copy_from_slice(&[c[0], c[1], c[2], to_u8(c[3] as f32 * cover)]);
        }
    });
    out
}

/// Box-averages 2x2 blocks, weighting colour by alpha.
pub(crate) fn halve(image: &Image) -> Image {
    let w = (image.width / 2).max(1);
    let h = (image.height / 2).max(1);
    let mut out = Image::new(w, h);
    out.for_each_pixel(|x, y, p| {
        let mut acc = [0u32; 4];
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let s = image.pixel_clamped((x * 2 + dx) as i64, (y * 2 + dy) as i64);
            let a = s[3] as u32;
            for c in 0..3 {
                acc[c] += s[c] as u32 * a;
            }
            acc[3] += a;
        }
        if acc[3] > 0 {
            for c in 0..3 {
                p[c] = ((acc[c] + acc[3] / 2) / acc[3]) as u8;
            }
            p[3] = ((acc[3] + 2) / 4) as u8;
        }
    });
    out
}

/// Resampling weights for one axis: for every output index, the first input index and weights.
fn axis_weights(src: u32, dst: u32) -> Vec<(usize, Vec<f32>)> {
    let ratio = src as f32 / dst as f32;
    let radius = ratio.max(1.0);
    (0..dst)
        .map(|i| {
            let centre = (i as f32 + 0.5) * ratio - 0.5;
            let first = ((centre - radius).ceil() as i64).max(0);
            let last = ((centre + radius).floor() as i64).min(src as i64 - 1);
            let mut w: Vec<f32> = (first..=last)
                .map(|j| (1.0 - (j as f32 - centre).abs() / radius).max(0.0))
                .collect();
            let sum: f32 = w.iter().sum();
            if sum > 0.0 {
                w.iter_mut().for_each(|v| *v /= sum);
            }
            (first as usize, w)
        })
        .collect()
}

/// Resizes with a triangle filter, which is smooth when enlarging and alias-free when shrinking.
pub fn resize(image: &Image, width: u32, height: u32) -> Image {
    if (width, height) == (image.width, image.height) {
        return image.clone();
    }
    let mut out = Image::new(width, height);
    if image.is_empty() || out.is_empty() {
        return out;
    }
    let wx = axis_weights(image.width, width);
    let wy = axis_weights(image.height, height);
    let stride = image.width as usize * 4;
    out.data
        .par_chunks_mut(width as usize * 4)
        .enumerate()
        .for_each_init(
            || vec![[0.0f32; 4]; image.width as usize],
            |column, (y, row)| {
                // Vertical pass into one premultiplied scratch row, then across it.
                column.fill([0.0; 4]);
                let (first, weights) = &wy[y];
                for (k, w) in weights.iter().enumerate() {
                    let src = &image.data[(first + k) * stride..(first + k + 1) * stride];
                    for (dst, p) in column.iter_mut().zip(src.chunks_exact(4)) {
                        let wa = w * p[3] as f32;
                        dst[0] += p[0] as f32 * wa;
                        dst[1] += p[1] as f32 * wa;
                        dst[2] += p[2] as f32 * wa;
                        dst[3] += wa;
                    }
                }
                for (p, (first, weights)) in row.chunks_exact_mut(4).zip(&wx) {
                    let mut acc = [0.0f32; 4];
                    for (s, w) in column[*first..].iter().zip(weights) {
                        for c in 0..4 {
                            acc[c] += s[c] * w;
                        }
                    }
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

pub fn flip_horizontal(image: &Image) -> Image {
    let mut out = Image::new(image.width, image.height);
    out.for_each_pixel(|x, y, p| p.copy_from_slice(&image.pixel(image.width - 1 - x, y)));
    out
}

pub fn flip_vertical(image: &Image) -> Image {
    let mut out = Image::new(image.width, image.height);
    out.for_each_pixel(|x, y, p| p.copy_from_slice(&image.pixel(x, image.height - 1 - y)));
    out
}

/// Rotates clockwise by a multiple of 90 degrees, losslessly.
pub fn rotate_quarter(image: &Image, turns: u32) -> Image {
    let turns = turns % 4;
    let (w, h) = if turns % 2 == 1 {
        (image.height, image.width)
    } else {
        (image.width, image.height)
    };
    let mut out = Image::new(w, h);
    out.for_each_pixel(|x, y, p| {
        let (sx, sy) = match turns {
            1 => (y, image.height - 1 - x),
            2 => (image.width - 1 - x, image.height - 1 - y),
            3 => (image.width - 1 - y, x),
            _ => (x, y),
        };
        p.copy_from_slice(&image.pixel(sx, sy));
    });
    out
}

/// Free transform / distort / perspective: maps the source corners to `corners`
/// (top-left, top-right, bottom-right, bottom-left) inside an `out_w` x `out_h` image.
/// `None` if the corners are degenerate.
pub fn warp_perspective(
    image: &Image,
    corners: [Point; 4],
    out_w: u32,
    out_h: u32,
) -> Option<Image> {
    // Homography from the unit square to the quad, then inverted.
    if corners.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return None;
    }
    let [p0, p1, p2, p3] = corners.map(|p| (p.x as f64, p.y as f64));
    let (dx1, dy1) = (p1.0 - p2.0, p1.1 - p2.1);
    let (dx2, dy2) = (p3.0 - p2.0, p3.1 - p2.1);
    let (sx, sy) = (p0.0 - p1.0 + p2.0 - p3.0, p0.1 - p1.1 + p2.1 - p3.1);
    let den = dx1 * dy2 - dx2 * dy1;
    if den.abs() < 1e-9 {
        return None;
    }
    let g = (sx * dy2 - dx2 * sy) / den;
    let h = (dx1 * sy - sx * dy1) / den;
    let m = [
        [p1.0 - p0.0 + g * p1.0, p3.0 - p0.0 + h * p3.0, p0.0],
        [p1.1 - p0.1 + g * p1.1, p3.1 - p0.1 + h * p3.1, p0.1],
        [g, h, 1.0],
    ];
    // Adjugate is enough for a projective inverse.
    let adj = [
        [
            m[1][1] * m[2][2] - m[1][2] * m[2][1],
            m[0][2] * m[2][1] - m[0][1] * m[2][2],
            m[0][1] * m[1][2] - m[0][2] * m[1][1],
        ],
        [
            m[1][2] * m[2][0] - m[1][0] * m[2][2],
            m[0][0] * m[2][2] - m[0][2] * m[2][0],
            m[0][2] * m[1][0] - m[0][0] * m[1][2],
        ],
        [
            m[1][0] * m[2][1] - m[1][1] * m[2][0],
            m[0][1] * m[2][0] - m[0][0] * m[2][1],
            m[0][0] * m[1][1] - m[0][1] * m[1][0],
        ],
    ];
    let det = m[0][0] * adj[0][0] + m[0][1] * adj[1][0] + m[0][2] * adj[2][0];
    if det.abs() < 1e-9 {
        return None;
    }
    let mut out = Image::new(out_w, out_h);
    let (iw, ih) = (image.width as f64, image.height as f64);
    out.for_each_pixel(|x, y, p| {
        // 3x3 supersampling keeps distorted edges and reductions smooth.
        let mut acc = [0.0f32; 4];
        for j in 0..3 {
            for i in 0..3 {
                let px = x as f64 + (i as f64 + 0.5) / 3.0;
                let py = y as f64 + (j as f64 + 0.5) / 3.0;
                let w = (adj[2][0] * px + adj[2][1] * py + adj[2][2]) / det;
                if w <= 1e-12 {
                    continue;
                }
                let u = (adj[0][0] * px + adj[0][1] * py + adj[0][2]) / det / w;
                let v = (adj[1][0] * px + adj[1][1] * py + adj[1][2]) / det / w;
                if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                    continue;
                }
                let c = image.sample((u * iw) as f32, (v * ih) as f32);
                let a = c[3] as f32;
                for k in 0..3 {
                    acc[k] += c[k] as f32 * a;
                }
                acc[3] += a;
            }
        }
        if acc[3] > 0.0 {
            p.copy_from_slice(&[
                to_u8(acc[0] / acc[3]),
                to_u8(acc[1] / acc[3]),
                to_u8(acc[2] / acc[3]),
                to_u8(acc[3] / 9.0),
            ]);
        }
    });
    Some(out)
}
