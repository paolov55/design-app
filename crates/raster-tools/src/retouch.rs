//! Retouching tools: clone stamp, healing, spot healing, content-aware fill, smudge and red eye.
//!
//! Every tool is deterministic, so cached renders stay valid. Positions and distances are
//! full-resolution source pixels.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};

use crate::blur;
use crate::geom::{Point, Rect};
use crate::image::{Image, Mask, to_u8};
use crate::mask::MaskSpec;
use crate::paint::{self, Stroke};
use crate::select;

fn ten() -> f32 {
    10.0
}

fn half() -> f32 {
    0.5
}

/// What the Liquify brush does to the picture under it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiquifyMode {
    /// Forward Warp: pushes the picture the way the brush moves.
    #[default]
    Push,
    /// Swells what is under the brush.
    Bloat,
    /// Draws it in toward the middle of the brush.
    Pucker,
    /// Turns it clockwise around the middle of the brush.
    TwirlRight,
    /// The same, counterclockwise.
    TwirlLeft,
}

/// The PNG of a [`Retouch::Patch`], in base64. Renders tell steps apart by their debug
/// text, which should not spell out hundreds of kilobytes each time, so this says a
/// fingerprint taken once instead.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Arc<str>", into = "Arc<str>")]
pub struct PatchPng {
    sum: u64,
    text: Arc<str>,
}

impl From<Arc<str>> for PatchPng {
    fn from(text: Arc<str>) -> Self {
        let mut hash = std::hash::DefaultHasher::new();
        text.hash(&mut hash);
        PatchPng {
            sum: hash.finish(),
            text,
        }
    }
}

impl From<PatchPng> for Arc<str> {
    fn from(png: PatchPng) -> Self {
        png.text
    }
}

impl std::fmt::Debug for PatchPng {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PatchPng({}, {:016x})", self.text.len(), self.sum)
    }
}

/// In JSON: `{"type": "spot_healing", "stroke": {...}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Retouch {
    /// Paints a copy of another area. Each painted position samples at `position + offset`.
    CloneStamp { stroke: Stroke, offset: Point },
    /// Healing Brush: the texture at `position + offset`, matched to the colour and light around
    /// the stroke.
    Healing { stroke: Stroke, offset: Point },
    /// Spot Healing Brush: like healing, choosing the source patch automatically.
    SpotHealing { stroke: Stroke },
    /// Replaces the region with texture synthesised from its surroundings.
    ContentAwareFill { region: MaskSpec },
    /// Pixels drawn elsewhere laid over the region, such as what an object-removal model
    /// made. `png` holds them in base64 and `rect` says which part of the picture they are;
    /// see [`redraw_input`].
    Patch {
        region: MaskSpec,
        rect: Rect,
        png: PatchPng,
        /// Made by content-aware fill, for its name in the list of edits.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        from_fill: bool,
    },
    /// Drags colours along the stroke. `strength` 0..1.
    Smudge {
        stroke: Stroke,
        #[serde(default = "half")]
        strength: f32,
    },
    /// Lightens the midtones under the stroke, leaving black and white as they are.
    Dodge { stroke: Stroke },
    /// Darkens the midtones under the stroke, leaving black and white as they are.
    Burn { stroke: Stroke },
    /// Takes colour out under the stroke, or with `saturate` makes it stronger.
    Sponge {
        stroke: Stroke,
        #[serde(default)]
        saturate: bool,
    },
    /// The Blur tool: softens detail under the stroke.
    BlurBrush { stroke: Stroke },
    /// The Sharpen tool: brings out detail under the stroke.
    SharpenBrush { stroke: Stroke },
    /// Liquify: warps what is under the brush, as `mode` says.
    Liquify {
        stroke: Stroke,
        #[serde(default)]
        mode: LiquifyMode,
    },
    /// Turns the red of a flash-lit pupil into a dark neutral inside the circle.
    RedEye {
        center: Point,
        #[serde(default = "ten")]
        radius: f32,
    },
}

impl Retouch {
    /// Applies the tool to `input`; `source` is the untouched picture at the same size, and
    /// `scale` its size relative to full resolution.
    pub fn apply(&self, input: &Image, source: &Image, scale: f32) -> Image {
        let mut out = input.clone();
        if input.is_empty() {
            return out;
        }
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        match self {
            Retouch::CloneStamp { stroke, offset } => {
                clone_stamp(input, &mut out, stroke, *offset, scale)
            }
            Retouch::Healing { stroke, offset } => healing(input, &mut out, stroke, *offset, scale),
            Retouch::SpotHealing { stroke } => spot_healing(input, &mut out, stroke, scale),
            Retouch::ContentAwareFill { region } => {
                content_aware_fill(input, &mut out, source, region, scale)
            }
            Retouch::Patch {
                region, rect, png, ..
            } => lay_patch(input, &mut out, source, region, *rect, &png.text, scale),
            Retouch::Smudge { stroke, strength } => {
                smudge(input, &mut out, stroke, *strength, scale)
            }
            Retouch::Dodge { stroke } => tone(&mut out, stroke, scale, |c, k| {
                c.map(|v| v + v * (1.0 - v) * k)
            }),
            Retouch::Burn { stroke } => tone(&mut out, stroke, scale, |c, k| {
                c.map(|v| v - v * (1.0 - v) * k)
            }),
            Retouch::Sponge { stroke, saturate } => {
                let turn = if *saturate { 1.0 } else { -1.0 };
                tone(&mut out, stroke, scale, |c, k| {
                    let grey = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                    c.map(|v| grey + (v - grey) * (1.0 + turn * k))
                })
            }
            Retouch::BlurBrush { stroke } => detail(input, &mut out, stroke, scale, false),
            Retouch::SharpenBrush { stroke } => detail(input, &mut out, stroke, scale, true),
            Retouch::Liquify { stroke, mode } => liquify(input, &mut out, stroke, *mode, scale),
            Retouch::RedEye { center, radius } => red_eye(input, &mut out, *center, *radius, scale),
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------------------------

/// A rectangle of pixels inside the image.
#[derive(Debug, Clone, Copy)]
struct Area {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Area {
    /// The part of `x0..x1` x `y0..y1` that lies on the image.
    fn clipped(x0: f32, y0: f32, x1: f32, y1: f32, image: &Image) -> Option<Area> {
        let cx = |v: f32| v.clamp(0.0, image.width as f32);
        let cy = |v: f32| v.clamp(0.0, image.height as f32);
        let (x0, y0) = (cx(x0.floor()) as u32, cy(y0.floor()) as u32);
        let (x1, y1) = (cx(x1.ceil()) as u32, cy(y1.ceil()) as u32);
        (x1 > x0 && y1 > y0).then(|| Area {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }

    fn len(&self) -> usize {
        self.w as usize * self.h as usize
    }

    /// Image coordinates of the `i`-th pixel of the area.
    fn at(&self, i: usize) -> (u32, u32) {
        (
            self.x + (i % self.w as usize) as u32,
            self.y + (i / self.w as usize) as u32,
        )
    }
}

/// Removes non-finite and absurd values so no input can hang or crash a tool.
fn sanitize(stroke: &Stroke, image: &Image, scale: f32) -> Stroke {
    let finite = |v: f32, or: f32| if v.is_finite() { v } else { or };
    let mut s = stroke.clone();
    let b = &mut s.brush;
    b.size = finite(b.size, 40.0).clamp(0.0, 20_000.0);
    b.hardness = finite(b.hardness, 0.8).clamp(0.0, 1.0);
    b.opacity = finite(b.opacity, 1.0).clamp(0.0, 1.0);
    b.flow = finite(b.flow, 1.0).clamp(0.0, 1.0);
    b.spacing = finite(b.spacing, 0.1);
    let (fw, fh) = (
        image.width as f32 / scale + b.size,
        image.height as f32 / scale + b.size,
    );
    s.points.retain(|p| p.x.is_finite() && p.y.is_finite());
    for p in &mut s.points {
        p.x = p.x.clamp(-fw, 2.0 * fw);
        p.y = p.y.clamp(-fh, 2.0 * fh);
        p.pressure = finite(p.pressure, 1.0);
    }
    s
}

/// The box around a stroke (grown by `pad` pixels) and the stroke's coverage inside it.
/// `None` if the stroke touches nothing.
fn stroke_area(stroke: &Stroke, image: &Image, scale: f32, pad: f32) -> Option<(Area, Mask)> {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for d in stroke.dabs(scale) {
        let r = d.radius + 1.0;
        x0 = x0.min(d.center.x - r);
        y0 = y0.min(d.center.y - r);
        x1 = x1.max(d.center.x + r);
        y1 = y1.max(d.center.y + r);
    }
    if x1 < x0 {
        return None;
    }
    let area = Area::clipped(x0 - pad, y0 - pad, x1 + pad, y1 + pad, image)?;
    let mut local = stroke.clone();
    for p in &mut local.points {
        p.x -= area.x as f32 / scale;
        p.y -= area.y as f32 / scale;
    }
    let coverage = local.coverage(area.w, area.h, scale);
    coverage
        .data
        .iter()
        .any(|&v| v > 0)
        .then_some((area, coverage))
}

type Rgba = [f32; 4];

/// Straight 8-bit pixel to premultiplied floats on a 0..255 scale.
#[inline]
fn premultiply(p: [u8; 4]) -> Rgba {
    let a = p[3] as f32 / 255.0;
    [
        p[0] as f32 * a,
        p[1] as f32 * a,
        p[2] as f32 * a,
        p[3] as f32,
    ]
}

#[inline]
fn unpremultiply(c: Rgba) -> [u8; 4] {
    if c[3] < 0.5 {
        return [0; 4];
    }
    let k = 255.0 / c[3];
    [
        to_u8(c[0] * k),
        to_u8(c[1] * k),
        to_u8(c[2] * k),
        to_u8(c[3]),
    ]
}

#[inline]
fn lerp(a: Rgba, b: Rgba, t: f32) -> Rgba {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Writes `value` over the pixel, weighted by `t`.
fn mix_into(out: &mut Image, x: u32, y: u32, value: Rgba, t: f32) {
    if t > 0.0 {
        let mixed = lerp(premultiply(out.pixel(x, y)), value, t.min(1.0));
        out.set_pixel(x, y, unpremultiply(mixed));
    }
}

// ---------------------------------------------------------------------------------------------
// Laplace solver
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Cell {
    /// To be solved for.
    Free,
    /// A boundary value.
    Fixed,
    /// Not part of the problem.
    Outside,
}

/// Fills the free cells with the smooth surface that meets the fixed ones: solves coarse to fine,
/// relaxing each level from the one above, so large regions converge quickly.
fn solve_laplace<const C: usize>(w: usize, h: usize, cells: &[Cell], values: &mut [[f32; C]]) {
    if !cells.contains(&Cell::Free) {
        return;
    }
    let fixed = cells.iter().filter(|&&c| c == Cell::Fixed).count();
    if fixed == 0 {
        for (v, &c) in values.iter_mut().zip(cells) {
            if c == Cell::Free {
                *v = [0.0; C];
            }
        }
        return;
    }
    if w > 4 || h > 4 {
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let mut coarse_cells = vec![Cell::Outside; cw * ch];
        let mut coarse = vec![[0.0; C]; cw * ch];
        for cy in 0..ch {
            for cx in 0..cw {
                let mut sum = [0.0; C];
                let mut n = 0.0;
                let mut free = false;
                for y in cy * 2..(cy * 2 + 2).min(h) {
                    for x in cx * 2..(cx * 2 + 2).min(w) {
                        match cells[y * w + x] {
                            Cell::Fixed => {
                                for k in 0..C {
                                    sum[k] += values[y * w + x][k];
                                }
                                n += 1.0;
                            }
                            Cell::Free => free = true,
                            Cell::Outside => {}
                        }
                    }
                }
                let i = cy * cw + cx;
                if n > 0.0 {
                    coarse_cells[i] = Cell::Fixed;
                    coarse[i] = sum.map(|v| v / n);
                } else if free {
                    coarse_cells[i] = Cell::Free;
                }
            }
        }
        solve_laplace(cw, ch, &coarse_cells, &mut coarse);
        for y in 0..h {
            for x in 0..w {
                if cells[y * w + x] != Cell::Free {
                    continue;
                }
                // Bilinear from the coarse grid, skipping cells that carry no value.
                let (fx, fy) = ((x as f32 - 0.5) / 2.0, (y as f32 - 0.5) / 2.0);
                let (x0, y0) = (fx.floor(), fy.floor());
                let (tx, ty) = (fx - x0, fy - y0);
                let mut sum = [0.0; C];
                let mut total = 0.0;
                let taps = [
                    (0, 0, (1.0 - tx) * (1.0 - ty)),
                    (1, 0, tx * (1.0 - ty)),
                    (0, 1, (1.0 - tx) * ty),
                    (1, 1, tx * ty),
                ];
                for (dx, dy, weight) in taps {
                    let cx = (x0 as i64 + dx).clamp(0, cw as i64 - 1) as usize;
                    let cy = (y0 as i64 + dy).clamp(0, ch as i64 - 1) as usize;
                    let i = cy * cw + cx;
                    if coarse_cells[i] != Cell::Outside {
                        for k in 0..C {
                            sum[k] += coarse[i][k] * weight;
                        }
                        total += weight;
                    }
                }
                values[y * w + x] = if total > 0.0 {
                    sum.map(|v| v / total)
                } else {
                    coarse[(y / 2) * cw + x / 2]
                };
            }
        }
    } else {
        let mut mean = [0.0; C];
        for (v, _) in values.iter().zip(cells).filter(|(_, c)| **c == Cell::Fixed) {
            for k in 0..C {
                mean[k] += v[k] / fixed as f32;
            }
        }
        for (v, &c) in values.iter_mut().zip(cells) {
            if c == Cell::Free {
                *v = mean;
            }
        }
    }
    const OMEGA: f32 = 1.6;
    for _ in 0..24 {
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if cells[i] != Cell::Free {
                    continue;
                }
                let mut sum = [0.0; C];
                let mut n = 0.0;
                let mut add = |j: usize| {
                    if cells[j] != Cell::Outside {
                        for k in 0..C {
                            sum[k] += values[j][k];
                        }
                        n += 1.0;
                    }
                };
                if x > 0 {
                    add(i - 1);
                }
                if x + 1 < w {
                    add(i + 1);
                }
                if y > 0 {
                    add(i - w);
                }
                if y + 1 < h {
                    add(i + w);
                }
                if n > 0.0 {
                    for k in 0..C {
                        values[i][k] += OMEGA * (sum[k] / n - values[i][k]);
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Clone and heal
// ---------------------------------------------------------------------------------------------

/// The source pixel for `(x, y)` shifted by `off`, or `None` if it falls outside the image.
fn sample_at(image: &Image, x: u32, y: u32, off: Point) -> Option<[u8; 4]> {
    let (sx, sy) = (x as f32 + 0.5 + off.x, y as f32 + 0.5 + off.y);
    (sx >= 0.0 && sy >= 0.0 && sx < image.width as f32 && sy < image.height as f32)
        .then(|| image.sample(sx, sy))
}

fn scaled_offset(offset: Point, scale: f32) -> Option<Point> {
    // Far beyond any image, but still safe to do pixel arithmetic with.
    let limit = (1 << 24) as f32;
    let scaled = |v: f32| (v * scale).clamp(-limit, limit);
    (offset.x.is_finite() && offset.y.is_finite())
        .then(|| Point::new(scaled(offset.x), scaled(offset.y)))
}

fn clone_stamp(input: &Image, out: &mut Image, stroke: &Stroke, offset: Point, scale: f32) {
    let Some(off) = scaled_offset(offset, scale) else {
        return;
    };
    let stroke = sanitize(stroke, input, scale);
    let Some((area, cover)) = stroke_area(&stroke, input, scale, 0.0) else {
        return;
    };
    for (i, &v) in cover.data.iter().enumerate() {
        let (x, y) = area.at(i);
        if v > 0
            && let Some(s) = sample_at(input, x, y, off)
        {
            mix_into(out, x, y, premultiply(s), v as f32 / 255.0);
        }
    }
}

/// Blends the texture at `off` into the covered pixels, correcting it with a membrane that equals
/// the difference between destination and source all around the edge.
fn heal_area(input: &Image, out: &mut Image, area: Area, cover: &Mask, off: Point) {
    let (w, h) = (area.w as usize, area.h as usize);
    let mut cells = vec![Cell::Outside; area.len()];
    let mut diff = vec![[0.0f32; 3]; area.len()];
    let source = |x: u32, y: u32| input.sample(x as f32 + 0.5 + off.x, y as f32 + 0.5 + off.y);
    for i in 0..area.len() {
        if cover.data[i] > 0 {
            cells[i] = Cell::Free;
            continue;
        }
        let (lx, ly) = (i % w, i / w);
        let edge = (lx > 0 && cover.data[i - 1] > 0)
            || (lx + 1 < w && cover.data[i + 1] > 0)
            || (ly > 0 && cover.data[i - w] > 0)
            || (ly + 1 < h && cover.data[i + w] > 0);
        if !edge {
            continue;
        }
        let (x, y) = area.at(i);
        let (d, s) = (input.pixel(x, y), source(x, y));
        if d[3] > 0 && s[3] > 0 {
            cells[i] = Cell::Fixed;
            diff[i] = std::array::from_fn(|c| d[c] as f32 - s[c] as f32);
        }
    }
    solve_laplace(w, h, &cells, &mut diff);
    for i in 0..area.len() {
        if cover.data[i] == 0 {
            continue;
        }
        let (x, y) = area.at(i);
        let (mut p, s) = (input.pixel(x, y), source(x, y));
        if s[3] == 0 {
            continue;
        }
        let t = cover.data[i] as f32 / 255.0;
        for c in 0..3 {
            let healed = (s[c] as f32 + diff[i][c]).clamp(0.0, 255.0);
            p[c] = to_u8(p[c] as f32 + (healed - p[c] as f32) * t);
        }
        out.set_pixel(x, y, p);
    }
}

fn healing(input: &Image, out: &mut Image, stroke: &Stroke, offset: Point, scale: f32) {
    let Some(off) = scaled_offset(offset, scale) else {
        return;
    };
    let stroke = sanitize(stroke, input, scale);
    // Padding so the area holds the boundary ring.
    let Some((area, cover)) = stroke_area(&stroke, input, scale, 2.0) else {
        return;
    };
    heal_area(input, out, area, &cover, off);
}

/// Picks the offset whose surroundings look most like those of the covered area, among patches
/// that do not overlap it. `None` if there is no room for one.
fn best_patch(
    input: &Image,
    area: Area,
    cover: &Mask,
    ring_width: f32,
    brush_px: f32,
) -> Option<Point> {
    let data = cover
        .data
        .iter()
        .map(|&v| if v > 0 { 255 } else { 0 })
        .collect();
    let inside = Mask {
        width: area.w,
        height: area.h,
        data,
    };
    let dist = select::distance_transform(&inside);
    let mut interior = Vec::new();
    let mut ring = Vec::new();
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (i, &d) in dist.iter().enumerate() {
        let (x, y) = area.at(i);
        if inside.data[i] > 0 {
            interior.push((x, y));
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        } else if d <= ring_width && input.pixel(x, y)[3] > 0 {
            ring.push((x, y));
        }
    }
    if interior.is_empty() || ring.is_empty() {
        return None;
    }
    let thin = |v: &[(u32, u32)], n: usize| -> Vec<(u32, u32)> {
        v.iter().step_by(v.len() / n + 1).copied().collect()
    };
    let ring = thin(&ring, 700);
    let samples = thin(&interior, 300);
    let covered = |x: i64, y: i64| {
        let (lx, ly) = (x - area.x as i64, y - area.y as i64);
        lx >= 0
            && ly >= 0
            && lx < area.w as i64
            && ly < area.h as i64
            && inside.data[(ly * area.w as i64 + lx) as usize] > 0
    };

    // Lower is better; `None` if the patch leaves the image or has too little to compare.
    let score = |ox: i64, oy: i64| -> Option<f32> {
        let fits = x0 as i64 + ox >= 0
            && y0 as i64 + oy >= 0
            && x1 as i64 + ox <= input.width as i64
            && y1 as i64 + oy <= input.height as i64;
        if !fits
            || samples
                .iter()
                .any(|&(x, y)| covered(x as i64 + ox, y as i64 + oy))
        {
            return None;
        }
        // How well the surroundings match, forgiving a constant shift that healing removes.
        let (mut sum, mut sq, mut src_sum, mut src_sq) = ([0.0f32; 3], 0.0, [0.0f32; 3], 0.0);
        let mut n = 0.0;
        for &(x, y) in &ring {
            let (sx, sy) = (x as i64 + ox, y as i64 + oy);
            if sx < 0
                || sy < 0
                || sx >= input.width as i64
                || sy >= input.height as i64
                || covered(sx, sy)
            {
                continue;
            }
            let (d, s) = (input.pixel(x, y), input.pixel(sx as u32, sy as u32));
            for c in 0..3 {
                let e = d[c] as f32 - s[c] as f32;
                sum[c] += e;
                sq += e * e;
                src_sum[c] += s[c] as f32;
                src_sq += (s[c] as f32).powi(2);
            }
            n += 1.0;
        }
        if n < ring.len() as f32 * 0.4 {
            return None;
        }
        let shift: f32 = sum.iter().map(|v| (v / n).powi(2)).sum();
        let mismatch = sq / n - shift;
        // Penalise patches that hold something their own surroundings do not.
        let mean = src_sum.map(|v| v / n);
        let around = src_sq / n - mean.iter().map(|v| v * v).sum::<f32>();
        let within = samples
            .iter()
            .map(|&(x, y)| {
                let s = input.pixel((x as i64 + ox) as u32, (y as i64 + oy) as u32);
                (0..3).map(|c| (s[c] as f32 - mean[c]).powi(2)).sum::<f32>()
            })
            .sum::<f32>()
            / samples.len() as f32;
        let distance = (ox as f32).hypot(oy as f32);
        Some(mismatch + 0.25 * shift + 0.5 * (within - around).max(0.0) + distance * 0.01)
    };
    // The sampled overlap test can miss a corner, so winners are checked pixel by pixel.
    let clear = |ox: i64, oy: i64| {
        !interior
            .iter()
            .any(|&(x, y)| covered(x as i64 + ox, y as i64 + oy))
    };

    // A coarse grid of offsets, then every offset around the most promising ones.
    let long = (x1 - x0).max(y1 - y0) as f32 + ring_width;
    let reach = (long * 2.5)
        .max((brush_px + ring_width) * 3.0)
        .min(input.width.max(input.height) as f32);
    let step = ((reach / 20.0).ceil() as i64).max(1);
    let mut found: Vec<(f32, i64, i64)> = Vec::new();
    for gy in -20..=20 {
        for gx in -20..=20 {
            let (ox, oy) = (gx * step, gy * step);
            if let Some(v) = score(ox, oy) {
                found.push((v, ox, oy));
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best: Option<(f32, i64, i64)> = None;
    let around = (step - 1).clamp(0, 12);
    for &(value, gx, gy) in found.iter().take(12) {
        let fine =
            (-around..=around).flat_map(|dy| (-around..=around).map(move |dx| (gx + dx, gy + dy)));
        for (ox, oy) in fine {
            let v = if (ox, oy) == (gx, gy) {
                Some(value)
            } else {
                score(ox, oy)
            };
            if let Some(v) = v
                && best.is_none_or(|b| v < b.0)
                && clear(ox, oy)
            {
                best = Some((v, ox, oy));
            }
        }
    }
    best.map(|(_, ox, oy)| Point::new(ox as f32, oy as f32))
}

fn spot_healing(input: &Image, out: &mut Image, stroke: &Stroke, scale: f32) {
    let stroke = sanitize(stroke, input, scale);
    let brush_px = (stroke.brush.size * scale).max(1.0);
    let ring = (brush_px / 6.0).clamp(2.0, 12.0);
    let Some((area, cover)) = stroke_area(&stroke, input, scale, ring + 2.0) else {
        return;
    };
    match best_patch(input, area, &cover, ring, brush_px) {
        Some(off) => heal_area(input, out, area, &cover, off),
        // Nowhere to copy from as a whole: build the fill piece by piece.
        None => {
            let mut hole = Mask::new(input.width, input.height);
            for (i, &v) in cover.data.iter().enumerate() {
                let (x, y) = area.at(i);
                hole.set(x, y, v);
            }
            fill_hole(input, out, &hole);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Content-aware fill (multiscale PatchMatch)
// ---------------------------------------------------------------------------------------------

/// Patch radius; patches are 7x7.
const R: usize = 3;
const NONE: u32 = u32::MAX;

struct Level {
    w: usize,
    h: usize,
    color: Vec<Rgba>,
    hole: Vec<bool>,
}

impl Level {
    /// Halves the level; a pixel is a hole if any of its four is.
    fn halved(&self) -> Level {
        let (w, h) = (self.w.div_ceil(2), self.h.div_ceil(2));
        let mut color = vec![[0.0; 4]; w * h];
        let mut hole = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                let (mut known, mut all, mut n_known, mut n) = ([0.0; 4], [0.0; 4], 0.0, 0.0);
                for sy in y * 2..(y * 2 + 2).min(self.h) {
                    for sx in x * 2..(x * 2 + 2).min(self.w) {
                        let i = sy * self.w + sx;
                        for c in 0..4 {
                            all[c] += self.color[i][c];
                        }
                        n += 1.0;
                        if self.hole[i] {
                            hole[y * w + x] = true;
                        } else {
                            for c in 0..4 {
                                known[c] += self.color[i][c];
                            }
                            n_known += 1.0;
                        }
                    }
                }
                color[y * w + x] = if n_known > 0.0 {
                    known.map(|v| v / n_known)
                } else {
                    all.map(|v| v / n)
                };
            }
        }
        Level { w, h, color, hole }
    }

    /// Longest side of the box around the hole.
    fn hole_extent(&self) -> usize {
        let (mut x0, mut y0, mut x1, mut y1) = (self.w, self.h, 0, 0);
        for (i, _) in self.hole.iter().enumerate().filter(|(_, h)| **h) {
            let (x, y) = (i % self.w, i / self.w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
        x1.saturating_sub(x0).max(y1.saturating_sub(y0))
    }

    /// Smooth fill of the hole from its edges.
    fn diffuse(&mut self) {
        let cells: Vec<Cell> = self
            .hole
            .iter()
            .map(|&h| if h { Cell::Free } else { Cell::Fixed })
            .collect();
        solve_laplace(self.w, self.h, &cells, &mut self.color);
    }

    /// Counts hole pixels in the patch-sized window round each pixel, giving `(valid source
    /// centres, pixels whose patch touches the hole)`.
    fn patch_sets(&self) -> (Vec<bool>, Vec<u32>) {
        let (w, h) = (self.w, self.h);
        let mut sum = vec![0u32; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0;
            for x in 0..w {
                row += self.hole[y * w + x] as u32;
                sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + row;
            }
        }
        let count = |x0: usize, y0: usize, x1: usize, y1: usize| {
            (sum[y1 * (w + 1) + x1] + sum[y0 * (w + 1) + x0])
                - (sum[y0 * (w + 1) + x1] + sum[y1 * (w + 1) + x0])
        };
        let mut valid = vec![false; w * h];
        let mut targets = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let touched = count(
                    x.saturating_sub(R),
                    y.saturating_sub(R),
                    (x + R + 1).min(w),
                    (y + R + 1).min(h),
                ) > 0;
                if touched {
                    targets.push((y * w + x) as u32);
                } else if x >= R && y >= R && x + R < w && y + R < h {
                    valid[y * w + x] = true;
                }
            }
        }
        (valid, targets)
    }

    /// Squared difference between the patch round `p` and the source patch round `q`, giving up
    /// once it reaches `limit`.
    fn distance(&self, p: usize, q: usize, limit: f32) -> f32 {
        let (px, py) = ((p % self.w) as isize, (p / self.w) as isize);
        let (qx, qy) = (q % self.w, q / self.w);
        let mut total = 0.0;
        for dy in 0..=2 * R {
            let ty = (py + dy as isize - R as isize).clamp(0, self.h as isize - 1) as usize;
            let sy = qy + dy - R;
            for dx in 0..=2 * R {
                let tx = (px + dx as isize - R as isize).clamp(0, self.w as isize - 1) as usize;
                let a = &self.color[ty * self.w + tx];
                let b = &self.color[sy * self.w + qx + dx - R];
                for c in 0..4 {
                    let d = a[c] - b[c];
                    total += d * d;
                }
            }
            if total >= limit {
                break;
            }
        }
        total
    }

    /// Rebuilds hole pixels as the weighted average of what every overlapping patch proposes.
    fn vote(&mut self, targets: &[u32], field: &[u32], dist: Option<&[f32]>) {
        // Good matches count far more than poor ones, which keeps the texture sharp.
        let sigma = dist.map_or(1.0, |d| {
            let mut v: Vec<f32> = targets.iter().map(|&t| d[t as usize]).collect();
            if v.is_empty() {
                return 1.0;
            }
            let quarter = v.len() / 4;
            v.select_nth_unstable_by(quarter, f32::total_cmp)
                .1
                .max(500.0)
        });
        let mut acc = vec![[0.0f32; 5]; self.w * self.h];
        for &t in targets {
            let p = t as usize;
            let q = field[p] as usize;
            let weight = dist.map_or(1.0, |d| (-d[p] / (0.5 * sigma)).exp().max(1e-12));
            let (px, py) = ((p % self.w) as isize, (p / self.w) as isize);
            let (qx, qy) = ((q % self.w) as isize, (q / self.w) as isize);
            for dy in -(R as isize)..=R as isize {
                let ty = py + dy;
                if ty < 0 || ty >= self.h as isize {
                    continue;
                }
                for dx in -(R as isize)..=R as isize {
                    let tx = px + dx;
                    if tx < 0 || tx >= self.w as isize {
                        continue;
                    }
                    let i = ty as usize * self.w + tx as usize;
                    if !self.hole[i] {
                        continue;
                    }
                    let s = self.color[(qy + dy) as usize * self.w + (qx + dx) as usize];
                    for c in 0..4 {
                        acc[i][c] += s[c] * weight;
                    }
                    acc[i][4] += weight;
                }
            }
        }
        for (i, a) in acc.iter().enumerate() {
            if a[4] > 0.0 {
                self.color[i] = [a[0] / a[4], a[1] / a[4], a[2] / a[4], a[3] / a[4]];
            }
        }
    }
}

/// Small deterministic generator (xorshift64*).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as usize) % n.max(1)
    }
}

/// One PatchMatch sweep: try the neighbours' matches, then random ones ever closer to the best.
fn sweep(
    level: &Level,
    targets: &[u32],
    valid: &[bool],
    field: &mut [u32],
    dist: &mut [f32],
    rng: &mut Rng,
    backward: bool,
) {
    let (w, h) = (level.w as isize, level.h as isize);
    for k in 0..targets.len() {
        let p = targets[if backward { targets.len() - 1 - k } else { k }] as usize;
        let (px, py) = ((p % level.w) as isize, (p / level.w) as isize);
        let mut best = field[p] as usize;
        let mut best_d = dist[p];
        let consider = |qx: isize, qy: isize, best: &mut usize, best_d: &mut f32| {
            if qx < 0 || qy < 0 || qx >= w || qy >= h {
                return;
            }
            let q = (qy * w + qx) as usize;
            if q != *best && valid[q] {
                let d = level.distance(p, q, *best_d);
                if d < *best_d {
                    *best = q;
                    *best_d = d;
                }
            }
        };
        let step = if backward { 1 } else { -1 };
        for (nx, ny) in [(px + step, py), (px, py + step)] {
            if nx >= 0 && ny >= 0 && nx < w && ny < h {
                let n = field[(ny * w + nx) as usize];
                if n != NONE {
                    let n = n as isize;
                    consider(n % w - (nx - px), n / w - (ny - py), &mut best, &mut best_d);
                }
            }
        }
        let mut radius = w.max(h);
        while radius >= 1 {
            let (bx, by) = ((best as isize) % w, (best as isize) / w);
            let span = 2 * radius as usize + 1;
            let qx = bx + rng.below(span) as isize - radius;
            let qy = by + rng.below(span) as isize - radius;
            consider(
                qx.clamp(0, w - 1),
                qy.clamp(0, h - 1),
                &mut best,
                &mut best_d,
            );
            radius /= 2;
        }
        field[p] = best as u32;
        dist[p] = best_d;
    }
}

/// Synthesises the hole of `finest`, coarse to fine, and returns its colours.
fn synthesize(finest: Level) -> Vec<Rgba> {
    let mut levels = vec![finest];
    loop {
        let last = &levels[levels.len() - 1];
        if last.hole_extent() <= 2 * R || last.w.min(last.h) < 8 * R {
            break;
        }
        let next = last.halved();
        if !next.patch_sets().0.contains(&true) {
            break;
        }
        levels.push(next);
    }

    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    // The coarser level's match field and width.
    let mut previous: Option<(Vec<u32>, usize)> = None;
    loop {
        let mut level = levels.pop().expect("the loop returns at the finest level");
        let (valid, targets) = level.patch_sets();
        let sources: Vec<u32> = (0..valid.len() as u32)
            .filter(|&i| valid[i as usize])
            .collect();
        if sources.is_empty() {
            // Nothing to copy from: a smooth fill is all that can be done. Coarser levels were
            // only built when they had sources, so this is the finest or the only level.
            level.diffuse();
            if levels.is_empty() {
                return level.color;
            }
            continue;
        }
        let mut field = vec![NONE; level.w * level.h];
        for &t in &targets {
            let p = t as usize;
            let (x, y) = (p % level.w, p / level.w);
            let inherited = previous.as_ref().and_then(|(coarse, cw)| {
                let q = coarse[(y / 2) * cw + x / 2];
                (q != NONE).then(|| {
                    let qx = ((q as usize % cw) * 2 + x % 2).min(level.w - 1);
                    let qy = ((q as usize / cw) * 2 + y % 2).min(level.h - 1);
                    qy * level.w + qx
                })
            });
            field[p] = match inherited {
                Some(q) if valid[q] => q as u32,
                _ => sources[rng.below(sources.len())],
            };
        }
        if previous.is_none() {
            level.diffuse();
        } else {
            level.vote(&targets, &field, None);
        }
        // Coarse levels are cheap and decide the structure; large fine levels only refine.
        let rounds = match targets.len() {
            0..=5_000 => 10,
            5_001..=40_000 => 5,
            40_001..=150_000 => 2,
            150_001..=600_000 => 1,
            _ => 0,
        };
        let mut dist = vec![f32::MAX; level.w * level.h];
        for _ in 0..rounds {
            // The colours changed, so the distances have to be measured again.
            for &t in &targets {
                dist[t as usize] = level.distance(t as usize, field[t as usize] as usize, f32::MAX);
            }
            sweep(
                &level, &targets, &valid, &mut field, &mut dist, &mut rng, false,
            );
            sweep(
                &level, &targets, &valid, &mut field, &mut dist, &mut rng, true,
            );
            level.vote(&targets, &field, Some(&dist));
        }
        if levels.is_empty() {
            return level.color;
        }
        previous = Some((field, level.w));
    }
}

/// Fills the non-zero part of `hole` (the size of the image), blending by its value.
fn fill_hole(input: &Image, out: &mut Image, hole: &Mask) {
    let Some((hx, hy, hw, hh)) = hole.bounds() else {
        return;
    };
    // A little beyond what was picked is rebuilt too and faded into, so no seam shows.
    let band = (hw.min(hh) as f32 / 12.0).clamp(2.0, 24.0);
    // Look for texture up to about one hole-size away.
    let margin = hw.max(hh).clamp(64, 512) as f32;
    let (x0, y0) = (hx as f32 - margin, hy as f32 - margin);
    let (x1, y1) = ((hx + hw) as f32 + margin, (hy + hh) as f32 + margin);
    let Some(area) = Area::clipped(x0, y0, x1, y1, input) else {
        return;
    };
    let mut picked = Mask::new(area.w, area.h);
    for (i, v) in picked.data.iter_mut().enumerate() {
        let (x, y) = area.at(i);
        *v = hole.get(x, y);
    }
    let wide = select::grow(&picked, band);
    let mut fade = blur::gaussian_mask(&select::grow(&picked, band / 2.0), band / 4.0);
    select::combine(&mut fade, &picked, select::Combine::Add);
    let pixels = (0..area.len()).map(|i| area.at(i));
    let level = Level {
        w: area.w as usize,
        h: area.h as usize,
        color: pixels
            .clone()
            .map(|(x, y)| premultiply(input.pixel(x, y)))
            .collect(),
        hole: wide.data.iter().map(|&v| v > 0).collect(),
    };
    if level.hole.iter().all(|&h| h) {
        return;
    }
    let filled = synthesize(level);
    for (i, &value) in filled.iter().enumerate() {
        let (x, y) = area.at(i);
        mix_into(out, x, y, value, f32::from(fade.data[i]) / 255.0);
    }
}

fn content_aware_fill(
    input: &Image,
    out: &mut Image,
    source: &Image,
    region: &MaskSpec,
    scale: f32,
) {
    fill_hole(
        input,
        out,
        &render_region(input, source, &tame(region), scale),
    );
}

/// `region` with numbers no file or prompt can make hang or crash a tool.
fn tame(region: &MaskSpec) -> MaskSpec {
    let limit = |v: f32, lo: f32| {
        if v.is_finite() {
            v.clamp(lo, 2000.0)
        } else {
            0.0
        }
    };
    let mut region = region.clone();
    region.grow = limit(region.grow, -2000.0);
    region.feather = limit(region.feather, 0.0);
    if !region.density.is_finite() {
        region.density = 1.0;
    }
    region
}

/// The region at the size of `input`, found on the untouched picture where there is one.
fn render_region(input: &Image, source: &Image, region: &MaskSpec, scale: f32) -> Mask {
    let reference = if (source.width, source.height) == (input.width, input.height) {
        source
    } else {
        input
    };
    region.render(reference, scale)
}

// ---------------------------------------------------------------------------------------------
// Pixels drawn elsewhere
// ---------------------------------------------------------------------------------------------

/// What a model that redraws part of a picture is given.
#[derive(Debug, Clone)]
pub struct Redraw {
    /// The part of the picture it is shown, in full-resolution pixels.
    pub rect: Rect,
    /// That part, fitted to `side` pixels a side, row by row.
    pub rgb: Vec<[u8; 3]>,
    /// Which of those pixels are to be drawn anew.
    pub hole: Vec<bool>,
    /// The region the answer is laid over: what was picked, and a little beyond.
    pub region: MaskSpec,
    side: u32,
}

/// Cuts out what is picked, with as much of its surroundings again on every side, for a
/// model that reads `side` x `side` pictures. `picture` is the photo as edited so far and
/// `source` as it was stored, both at full resolution. `None` if nothing, or everything,
/// is picked.
pub fn redraw_input(
    picture: &Image,
    source: &Image,
    region: &MaskSpec,
    side: u32,
) -> Option<Redraw> {
    if picture.is_empty() || side == 0 {
        return None;
    }
    let mut region = tame(region);
    let (_, _, w, h) = render_region(picture, source, &region, 1.0).bounds()?;
    // Edges of a selection are soft, and whatever of the object is left shows.
    region.grow += (w.max(h) as f32 / 150.0).max(3.0);
    let mask = render_region(picture, source, &region, 1.0);
    let (x, y, w, h) = mask.bounds()?;
    let want = (w.max(h) * 2).max(128);
    let (cw, ch) = (want.min(picture.width), want.min(picture.height));
    let left = (x + w / 2).saturating_sub(cw / 2).min(picture.width - cw);
    let top = (y + h / 2).saturating_sub(ch / 2).min(picture.height - ch);
    let (sx, sy) = (cw as f32 / side as f32, ch as f32 / side as f32);
    // Shrinking takes the average of the pixels each one stands for.
    let (nx, ny) = (
        (sx.ceil() as u32).clamp(1, 4),
        (sy.ceil() as u32).clamp(1, 4),
    );
    let mut rgb = Vec::with_capacity((side * side) as usize);
    let mut hole = Vec::with_capacity((side * side) as usize);
    for j in 0..side {
        for i in 0..side {
            let mut sum = [0u32; 3];
            let mut picked = false;
            for v in 0..ny {
                for u in 0..nx {
                    let px = left as f32 + (i as f32 + (u as f32 + 0.5) / nx as f32) * sx;
                    let py = top as f32 + (j as f32 + (v as f32 + 0.5) / ny as f32) * sy;
                    let p = picture.sample(px, py);
                    for c in 0..3 {
                        sum[c] += u32::from(p[c]);
                    }
                    let (mx, my) = (
                        (px as u32).min(picture.width - 1),
                        (py as u32).min(picture.height - 1),
                    );
                    picked |= mask.get(mx, my) > 0;
                }
            }
            rgb.push(sum.map(|s| (s / (nx * ny)) as u8));
            hole.push(picked);
        }
    }
    if hole.iter().all(|&h| h) {
        return None;
    }
    Some(Redraw {
        rect: Rect::new(left as f32, top as f32, cw as f32, ch as f32),
        rgb,
        hole,
        region,
        side,
    })
}

impl Redraw {
    /// The step that lays the model's answer, `side` x `side` like what it was given, back
    /// where it came from.
    pub fn step(&self, rgb: &[[u8; 3]]) -> Option<Retouch> {
        if rgb.len() != self.rgb.len() {
            return None;
        }
        // Around the hole the picture itself is kept, whatever the model made of it,
        // so that later colour changes can be told from it.
        let pixels = rgb.iter().zip(&self.rgb).zip(&self.hole);
        let pixels = pixels.flat_map(|((drawn, was), &hole)| if hole { *drawn } else { *was });
        let png = patch_png(self.side, self.side, pixels.collect())?;
        Some(Retouch::Patch {
            region: self.region.clone(),
            rect: self.rect,
            png,
            from_fill: false,
        })
    }
}

/// The longest side of the pixels kept for a content-aware fill.
const FILL_SIDE: u32 = 1536;

/// Runs content-aware fill once, on `picture` (the photo as edited so far) at full
/// resolution, and keeps what it drew as a patch. Worked out again at each size it
/// is shown, it would pick other patches to copy, and the exported file would not
/// be what was on screen. `None` if nothing is picked.
pub fn bake_fill(picture: &Image, source: &Image, region: &MaskSpec) -> Option<Retouch> {
    let region = tame(region);
    let mask = render_region(picture, source, &region, 1.0);
    let (x, y, w, h) = mask.bounds()?;
    let fill = Retouch::ContentAwareFill {
        region: region.clone(),
    };
    let filled = fill.apply(picture, source, 1.0);
    // Some of what is around, to tell later how the colours there have changed.
    let margin = (w.max(h) / 8).max(8);
    let (left, top) = (x.saturating_sub(margin), y.saturating_sub(margin));
    let right = (x + w + margin).min(picture.width);
    let bottom = (y + h + margin).min(picture.height);
    let (cw, ch) = (right - left, bottom - top);
    let long = cw.max(ch);
    let fit = |v: u32| {
        let fitted = u64::from(v) * u64::from(FILL_SIDE.min(long)) / u64::from(long);
        (fitted as u32).max(1)
    };
    let (kw, kh) = (fit(cw), fit(ch));
    let mut rgb = Vec::with_capacity((kw * kh * 3) as usize);
    for j in 0..kh {
        let (y0, y1) = (j * ch / kh, ((j + 1) * ch / kh).max(j * ch / kh + 1));
        for i in 0..kw {
            let (x0, x1) = (i * cw / kw, ((i + 1) * cw / kw).max(i * cw / kw + 1));
            let mut sum = [0u32; 3];
            for py in y0..y1 {
                for px in x0..x1 {
                    let p = filled.pixel(left + px, top + py);
                    for c in 0..3 {
                        sum[c] += u32::from(p[c]);
                    }
                }
            }
            let n = (x1 - x0) * (y1 - y0);
            rgb.extend(sum.map(|s| ((s + n / 2) / n) as u8));
        }
    }
    Some(Retouch::Patch {
        region,
        rect: Rect::new(left as f32, top as f32, cw as f32, ch as f32),
        png: patch_png(kw, kh, rgb)?,
        from_fill: true,
    })
}

fn patch_png(width: u32, height: u32, rgb: Vec<u8>) -> Option<PatchPng> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&rgb).ok()?;
    writer.finish().ok()?;
    Some(Arc::<str>::from(BASE64.encode(bytes)).into())
}

/// What a patch had and what the picture has now, outside the region it replaces,
/// as the mean colours of small blocks, so that grain and resampling do not count.
fn around(
    input: &Image,
    area: Area,
    mask: &Mask,
    patch: impl Fn(u32, u32) -> [f32; 3],
) -> Vec<([f32; 3], [f32; 3])> {
    let block = (area.w.max(area.h) / 24).max(4);
    let mut pairs = Vec::new();
    for top in (area.y..area.y + area.h).step_by(block as usize) {
        for left in (area.x..area.x + area.w).step_by(block as usize) {
            let (mut was, mut is, mut n) = ([0.0f32; 3], [0.0f32; 3], 0u32);
            for y in top..(top + block).min(area.y + area.h) {
                for x in left..(left + block).min(area.x + area.w) {
                    let p = input.pixel(x, y);
                    if mask.get(x, y) != 0 || p[3] != 255 {
                        continue;
                    }
                    let had = patch(x, y);
                    for c in 0..3 {
                        was[c] += had[c];
                        is[c] += f32::from(p[c]);
                    }
                    n += 1;
                }
            }
            if n * 2 >= block * block {
                pairs.push((was.map(|v| v / n as f32), is.map(|v| v / n as f32)));
            }
        }
    }
    pairs
}

/// How the colours around a patch have changed since it was made, as one line per
/// channel: a weight for each of red, green and blue, and an amount added.
///
/// `pairs` holds what the patch has at a point outside what it replaces, and what
/// the picture has there now.
fn colour_change(pairs: &[([f32; 3], [f32; 3])]) -> Option<[[f32; 4]; 3]> {
    let n = pairs.len() as f32;
    if pairs.len() < 16 {
        return None;
    }
    let apart: f32 = pairs
        .iter()
        .map(|(was, is)| (0..3).map(|c| (was[c] - is[c]).abs()).sum::<f32>())
        .sum();
    // Near enough the same: lay the patch as it is.
    if apart / (n * 3.0) < 3.0 {
        return None;
    }
    let mut mean = [[0.0f32; 3]; 2];
    for (was, is) in pairs {
        for c in 0..3 {
            mean[0][c] += was[c] / n;
            mean[1][c] += is[c] / n;
        }
    }
    // Least squares for the weights about the means, leaning towards "unchanged"
    // where the surroundings are too even to tell.
    let lean = n * 25.0;
    let mut a = [[0.0f32; 3]; 3];
    let mut b = [[0.0f32; 3]; 3];
    for (was, is) in pairs {
        let d = [0, 1, 2].map(|c| was[c] - mean[0][c]);
        for i in 0..3 {
            for j in 0..3 {
                a[i][j] += d[i] * d[j];
            }
            for c in 0..3 {
                b[c][i] += d[i] * (is[c] - mean[1][c]);
            }
        }
    }
    for i in 0..3 {
        a[i][i] += lean;
        b[i][i] += lean;
    }
    let det = |m: &[[f32; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let whole = det(&a);
    let mut out = [[0.0f32; 4]; 3];
    for c in 0..3 {
        for i in 0..3 {
            let mut with = a;
            for row in 0..3 {
                with[row][i] = b[c][row];
            }
            out[c][i] = det(&with) / whole;
        }
        out[c][3] = mean[1][c] - (0..3).map(|i| out[c][i] * mean[0][i]).sum::<f32>();
    }
    // Only a change of colour is followed: one that does not account for most of
    // the difference is something else, and guessing at it would do harm.
    let left: f32 = pairs
        .iter()
        .map(|(was, is)| {
            let off = |c: usize| {
                let m = out[c];
                (m[0] * was[0] + m[1] * was[1] + m[2] * was[2] + m[3] - is[c]).abs()
            };
            (0..3).map(off).sum::<f32>()
        })
        .sum();
    (left < apart * 0.5).then_some(out)
}

/// The picture inside a patch. `None` if the text is not one, or is larger than any patch.
fn read_patch(png: &str) -> Option<Image> {
    let bytes = BASE64.decode(png).ok()?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w > 2048 || h > 2048 {
        return None;
    }
    let mut data = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut data).ok()?;
    if frame.color_type != png::ColorType::Rgb {
        return None;
    }
    let data = data[..frame.buffer_size()]
        .chunks_exact(3)
        .flat_map(|p| [p[0], p[1], p[2], 255])
        .collect();
    Image::from_rgba8(w, h, data)
}

fn lay_patch(
    input: &Image,
    out: &mut Image,
    source: &Image,
    region: &MaskSpec,
    rect: Rect,
    png: &str,
    scale: f32,
) {
    let Some(patch) = read_patch(png) else {
        return;
    };
    let at = rect.scaled(scale);
    let Some(area) = Area::clipped(at.x, at.y, at.x + at.w, at.y + at.h, input) else {
        return;
    };
    let mask = render_region(input, source, &tame(region), scale);
    let (kx, ky) = (patch.width as f32 / at.w, patch.height as f32 / at.h);
    let sample =
        |x: u32, y: u32| patch.sample((x as f32 + 0.5 - at.x) * kx, (y as f32 + 0.5 - at.y) * ky);
    // Adjustments made before this edit may have changed since the patch was drawn:
    // it follows what they did to its surroundings.
    let rgb = |p: [u8; 4]| [0, 1, 2].map(|c| f32::from(p[c]));
    let pairs = around(input, area, &mask, |x, y| rgb(sample(x, y)));
    let change = colour_change(&pairs);
    for i in 0..area.len() {
        let (x, y) = area.at(i);
        let t = f32::from(mask.get(x, y)) / 255.0;
        if t <= 0.0 {
            continue;
        }
        let mut new = sample(x, y);
        if let Some(change) = &change {
            let was = rgb(new);
            for c in 0..3 {
                let m = change[c];
                new[c] = to_u8(m[0] * was[0] + m[1] * was[1] + m[2] * was[2] + m[3]);
            }
        }
        // What was see-through stays so.
        let alpha = input.pixel(x, y)[3];
        mix_into(out, x, y, premultiply([new[0], new[1], new[2], alpha]), t);
    }
}

// ---------------------------------------------------------------------------------------------
// Smudge and red eye
// ---------------------------------------------------------------------------------------------

fn smudge(input: &Image, out: &mut Image, stroke: &Stroke, strength: f32, scale: f32) {
    if !strength.is_finite() || strength <= 0.0 {
        return;
    }
    let mut stroke = sanitize(stroke, input, scale);
    // Smearing needs closely spaced dabs.
    stroke.brush.spacing = stroke.brush.spacing.min(0.05);
    let dabs = stroke.dabs(scale);
    let Some((area, _)) = stroke_area(&stroke, input, scale, 1.0) else {
        return;
    };
    let (w, h) = (area.w as usize, area.h as usize);
    let mut canvas: Vec<Rgba> = (0..area.len())
        .map(|i| area.at(i))
        .map(|(x, y)| premultiply(input.pixel(x, y)))
        .collect();
    let mut touched = vec![false; area.len()];
    let hardness = stroke.brush.hardness;
    let strength = strength.min(1.0) * stroke.brush.opacity;
    let mut picked = Vec::new();
    for pair in dabs.windows(2) {
        let (from, d) = (pair[0], pair[1]);
        let (mx, my) = (d.center.x - from.center.x, d.center.y - from.center.y);
        let r = d.radius;
        let lx = d.center.x - area.x as f32;
        let ly = d.center.y - area.y as f32;
        let x0 = (lx - r - 1.0).clamp(0.0, w as f32) as usize;
        let y0 = (ly - r - 1.0).clamp(0.0, h as f32) as usize;
        let x1 = (lx + r + 2.0).clamp(0.0, w as f32) as usize;
        let y1 = (ly + r + 2.0).clamp(0.0, h as f32) as usize;
        let soft = (r * (1.0 - hardness)).max(1.0);
        // Read everything before writing, so a dab never reads its own output.
        picked.clear();
        for y in y0..y1 {
            for x in x0..x1 {
                let dist = (x as f32 + 0.5 - lx).hypot(y as f32 + 0.5 - ly);
                let t = ((r + 0.5 - dist) / soft).clamp(0.0, 1.0);
                if t <= 0.0 {
                    continue;
                }
                let sx = (x as f32 - mx).clamp(0.0, (w - 1) as f32);
                let sy = (y as f32 - my).clamp(0.0, (h - 1) as f32);
                let (ix, iy) = (sx as usize, sy as usize);
                let (jx, jy) = ((ix + 1).min(w - 1), (iy + 1).min(h - 1));
                let (tx, ty) = (sx - ix as f32, sy - iy as f32);
                let top = lerp(canvas[iy * w + ix], canvas[iy * w + jx], tx);
                let bottom = lerp(canvas[jy * w + ix], canvas[jy * w + jx], tx);
                let k = t * t * (3.0 - 2.0 * t) * strength * d.alpha;
                picked.push((y * w + x, lerp(top, bottom, ty), k));
            }
        }
        for &(i, value, k) in &picked {
            canvas[i] = lerp(canvas[i], value, k);
            touched[i] = true;
        }
    }
    for (i, _) in touched.iter().enumerate().filter(|(_, t)| **t) {
        let (x, y) = area.at(i);
        out.set_pixel(x, y, unpremultiply(canvas[i]));
    }
}

/// Changes the colours under a stroke. `change` gets a colour in 0..1 and how much of the
/// stroke covers it.
fn tone(
    out: &mut Image,
    stroke: &Stroke,
    scale: f32,
    change: impl Fn([f32; 3], f32) -> [f32; 3] + Sync,
) {
    let cover = stroke.coverage(out.width, out.height, scale);
    out.for_each_pixel(|x, y, p| {
        let k = cover.get(x, y);
        if k == 0 || p[3] == 0 {
            return;
        }
        let colour = [p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0);
        let changed = change(colour, f32::from(k) / 255.0);
        for (to, v) in p.iter_mut().zip(changed) {
            *to = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    });
}

/// Blurs under the stroke, or with `sharpen` pushes each pixel away from the blur.
fn detail(input: &Image, out: &mut Image, stroke: &Stroke, scale: f32, sharpen: bool) {
    let size = stroke.brush.size.max(1.0);
    // A wider brush reaches coarser detail, so that it still shows on a large photo.
    // Sharpening stays finer than blurring.
    let (share, most) = if sharpen { (0.03, 8.0) } else { (0.05, 12.0) };
    let sigma = (size * share).clamp(1.5, most) * scale;
    // Only what the stroke touches, with room for the blur to see past it.
    let reach = size / 2.0 * scale + sigma * 3.0 + 2.0;
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in &stroke.points {
        let (x, y) = (p.x * scale, p.y * scale);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    let Some(area) = Area::clipped(x0 - reach, y0 - reach, x1 + reach, y1 + reach, input) else {
        return;
    };
    let mut around = Image::new(area.w, area.h);
    around.for_each_pixel(|x, y, p| p.copy_from_slice(&input.pixel(area.x + x, area.y + y)));
    let blurred = blur::gaussian(&around, sigma);
    let cover = stroke.coverage(out.width, out.height, scale);
    for i in 0..area.len() {
        let (x, y) = area.at(i);
        let k = f32::from(cover.get(x, y)) / 255.0;
        let mut p = input.pixel(x, y);
        if k == 0.0 || p[3] == 0 {
            continue;
        }
        let soft = blurred.pixel(x - area.x, y - area.y);
        for (v, soft) in p.iter_mut().zip(soft).take(3) {
            let (from, soft) = (f32::from(*v), f32::from(soft));
            let to = if sharpen {
                from + (from - soft) * 1.5 * k
            } else {
                from + (soft - from) * k
            };
            *v = to.round().clamp(0.0, 255.0) as u8;
        }
        out.set_pixel(x, y, p);
    }
}

/// Cells of the warp grid across the brush's radius, and the most cells in all.
const WARP_DETAIL: f32 = 24.0;
const WARP_CELLS: f32 = 4_000_000.0;

fn liquify(input: &Image, out: &mut Image, stroke: &Stroke, mode: LiquifyMode, scale: f32) {
    let mut stroke = sanitize(stroke, input, scale);
    // Small steps, so the picture follows the brush without tearing.
    stroke.brush.spacing = stroke.brush.spacing.min(0.1);
    let Some((area, _)) = stroke_area(&stroke, input, scale, 1.0) else {
        return;
    };
    // The warp is worked out on a grid laid over the full-size picture, not on the
    // pixels at hand, so the canvas preview and the export bend it the same way.
    let reach = stroke.brush.size.min(paint::MAX_SIZE) / 2.0 + 1.0;
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in &stroke.points {
        (x0, y0) = (x0.min(p.x - reach), y0.min(p.y - reach));
        (x1, y1) = (x1.max(p.x + reach), y1.max(p.y + reach));
    }
    let (ox, oy) = (x0.floor(), y0.floor());
    let cell = (reach / WARP_DETAIL)
        .max(((x1 - ox) * (y1 - oy) / WARP_CELLS).sqrt())
        .max(1.0);
    let (w, h) = (
        ((x1 - ox) / cell).ceil() as usize + 1,
        ((y1 - oy) / cell).ceil() as usize + 1,
    );
    let mut on_grid = stroke.clone();
    for p in &mut on_grid.points {
        (p.x, p.y) = (p.x - ox, p.y - oy);
    }
    let dabs = on_grid.dabs(1.0 / cell);
    // Where each cell now takes its colour from, relative to itself, in cells.
    let mut from = vec![[0.0f32; 2]; w * h];
    let mut next = Vec::new();
    let falloff = 1.0 + 2.0 * (1.0 - stroke.brush.hardness);
    // Pushing needs a movement, so it starts at the second dab. The others
    // work where the brush is, a single click included.
    let first = usize::from(mode == LiquifyMode::Push);
    for (n, d) in dabs.iter().enumerate().skip(first) {
        let before = dabs[n.saturating_sub(1)].center;
        let (mx, my) = (d.center.x - before.x, d.center.y - before.y);
        let r = d.radius;
        let (lx, ly) = (d.center.x, d.center.y);
        let x0 = (lx - r - 1.0).clamp(0.0, w as f32) as usize;
        let y0 = (ly - r - 1.0).clamp(0.0, h as f32) as usize;
        let x1 = (lx + r + 2.0).clamp(0.0, w as f32) as usize;
        let y1 = (ly + r + 2.0).clamp(0.0, h as f32) as usize;
        // Read everything before writing, so a dab never reads its own output.
        next.clear();
        for y in y0..y1 {
            for x in x0..x1 {
                let dist = (x as f32 + 0.5 - lx).hypot(y as f32 + 0.5 - ly);
                if dist >= r {
                    continue;
                }
                let k = (1.0 - (dist / r).powi(2)).powf(falloff) * stroke.brush.opacity;
                // Where this dab takes the pixel's colour from, relative to it.
                let (vx, vy) = (x as f32 + 0.5 - lx, y as f32 + 0.5 - ly);
                let (dx, dy) = match mode {
                    LiquifyMode::Push => (-mx * k, -my * k),
                    LiquifyMode::Bloat => (-vx * k * 0.1, -vy * k * 0.1),
                    LiquifyMode::Pucker => (vx * k * 0.1, vy * k * 0.1),
                    LiquifyMode::TwirlRight | LiquifyMode::TwirlLeft => {
                        // Reading from behind turns the picture forward.
                        let way = if mode == LiquifyMode::TwirlRight {
                            -0.12
                        } else {
                            0.12
                        };
                        let (sin, cos) = (way * k).sin_cos();
                        (vx * cos - vy * sin - vx, vx * sin + vy * cos - vy)
                    }
                };
                let (sx, sy) = (
                    (x as f32 + dx).clamp(0.0, (w - 1) as f32),
                    (y as f32 + dy).clamp(0.0, (h - 1) as f32),
                );
                // What the warp so far shows there.
                let (ix, iy) = (sx as usize, sy as usize);
                let (jx, jy) = ((ix + 1).min(w - 1), (iy + 1).min(h - 1));
                let (tx, ty) = (sx - ix as f32, sy - iy as f32);
                let mix = |c: usize| {
                    let top = from[iy * w + ix][c] * (1.0 - tx) + from[iy * w + jx][c] * tx;
                    let bottom = from[jy * w + ix][c] * (1.0 - tx) + from[jy * w + jx][c] * tx;
                    top * (1.0 - ty) + bottom * ty
                };
                next.push((y * w + x, [mix(0) + dx, mix(1) + dy]));
            }
        }
        for &(i, value) in &next {
            from[i] = value;
        }
    }
    // The grid read between its cells, at a point of the full picture.
    let warp = |x: f32, y: f32| {
        let cx = ((x - ox) / cell - 0.5).clamp(0.0, (w - 1) as f32);
        let cy = ((y - oy) / cell - 0.5).clamp(0.0, (h - 1) as f32);
        let (ix, iy) = (cx as usize, cy as usize);
        let (jx, jy) = ((ix + 1).min(w - 1), (iy + 1).min(h - 1));
        let (tx, ty) = (cx - ix as f32, cy - iy as f32);
        [0, 1].map(|c| {
            let top = from[iy * w + ix][c] * (1.0 - tx) + from[iy * w + jx][c] * tx;
            let bottom = from[jy * w + ix][c] * (1.0 - tx) + from[jy * w + jx][c] * tx;
            (top * (1.0 - ty) + bottom * ty) * cell * scale
        })
    };
    for i in 0..area.len() {
        let (x, y) = area.at(i);
        let [dx, dy] = warp((x as f32 + 0.5) / scale, (y as f32 + 0.5) / scale);
        if dx != 0.0 || dy != 0.0 {
            let pixel = input.sample(x as f32 + 0.5 + dx, y as f32 + 0.5 + dy);
            out.set_pixel(x, y, pixel);
        }
    }
}

fn red_eye(input: &Image, out: &mut Image, center: Point, radius: f32, scale: f32) {
    let (cx, cy, r) = (center.x * scale, center.y * scale, radius * scale);
    if !(cx.is_finite() && cy.is_finite() && r.is_finite()) || r <= 0.0 {
        return;
    }
    let Some(area) = Area::clipped(
        cx - r - 1.0,
        cy - r - 1.0,
        cx + r + 1.0,
        cy + r + 1.0,
        input,
    ) else {
        return;
    };
    let soft = (r * 0.25).max(1.0);
    for i in 0..area.len() {
        let (x, y) = area.at(i);
        let edge =
            ((r - (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy)) / soft + 0.5).clamp(0.0, 1.0);
        let mut p = input.pixel(x, y);
        let [red, green, blue] = [p[0] as f32, p[1] as f32, p[2] as f32];
        let others = (green + blue) / 2.0;
        // Only clearly red pixels change, so catchlights, skin and iris stay.
        let redness = red / others.max(1.0);
        let k =
            ((redness - 1.5) / 0.6).clamp(0.0, 1.0) * ((red - 40.0) / 30.0).clamp(0.0, 1.0) * edge;
        if k <= 0.0 {
            continue;
        }
        let dark = others * 0.85;
        for c in 0..3 {
            p[c] = to_u8(p[c] as f32 + (dark - p[c] as f32) * k);
        }
        out.set_pixel(x, y, p);
    }
}
