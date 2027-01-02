//! Selection tools. Every function returns a [`Mask`]; combine them with [`combine`] and use the
//! result as a layer mask or to limit a tool.

use serde::{Deserialize, Serialize};

use rayon::prelude::*;

use crate::blur;
use crate::color;
use crate::geom::{Point, Rect};
use crate::image::{Image, Mask, luma, to_u8};

/// How a new selection joins the current one (Photoshop's selection option buttons).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Combine {
    Replace,
    #[default]
    Add,
    Subtract,
    Intersect,
}

pub fn combine(base: &mut Mask, other: &Mask, how: Combine) {
    assert_eq!(
        (base.width, base.height),
        (other.width, other.height),
        "masks differ in size"
    );
    for (a, &b) in base.data.iter_mut().zip(&other.data) {
        *a = match how {
            Combine::Replace => b,
            Combine::Add => (*a).max(b),
            Combine::Subtract => ((*a as u32 * (255 - b as u32) + 127) / 255) as u8,
            Combine::Intersect => (*a).min(b),
        };
    }
}

pub fn invert(mask: &mut Mask) {
    mask.data.iter_mut().for_each(|v| *v = 255 - *v);
}

/// Anti-aliased rectangle (Rectangular Marquee).
pub fn rect(width: u32, height: u32, r: Rect) -> Mask {
    let mut m = Mask::new(width, height);
    if [r.x, r.y, r.w, r.h, r.x + r.w, r.y + r.h]
        .iter()
        .any(|v| v.is_nan())
    {
        return m;
    }
    m.for_each(|x, y, v| {
        let cx = ((x as f32 + 1.0).min(r.x + r.w) - (x as f32).max(r.x)).clamp(0.0, 1.0);
        let cy = ((y as f32 + 1.0).min(r.y + r.h) - (y as f32).max(r.y)).clamp(0.0, 1.0);
        *v = to_u8(cx * cy * 255.0);
    });
    m
}

/// Anti-aliased ellipse inscribed in `r` (Elliptical Marquee).
pub fn ellipse(width: u32, height: u32, r: Rect) -> Mask {
    let mut m = Mask::new(width, height);
    let c = r.center();
    let (rx, ry) = (r.w / 2.0, r.h / 2.0);
    if rx <= 0.0 || ry <= 0.0 {
        return m;
    }
    m.for_each(|x, y, v| {
        let (dx, dy) = (x as f32 + 0.5 - c.x, y as f32 + 0.5 - c.y);
        let k = ((dx / rx).powi(2) + (dy / ry).powi(2)).sqrt();
        // Signed distance to the edge, to first order, in pixels.
        let grad = ((dx / (rx * rx)).powi(2) + (dy / (ry * ry)).powi(2)).sqrt();
        let dist = if grad > 0.0 {
            (k - 1.0) * k / grad
        } else {
            -rx.min(ry)
        };
        *v = to_u8((0.5 - dist).clamp(0.0, 1.0) * 255.0);
    });
    m
}

/// Anti-aliased filled polygon, even-odd rule (Lasso and Polygonal Lasso).
pub fn polygon(width: u32, height: u32, points: &[Point]) -> Mask {
    const SUB: usize = 4;
    let mut m = Mask::new(width, height);
    if points.len() < 3 || width == 0 {
        return m;
    }
    let mut cover = vec![0.0f32; width as usize];
    let mut xs = Vec::new();
    for (y, row) in m.data.chunks_exact_mut(width as usize).enumerate() {
        cover.iter_mut().for_each(|c| *c = 0.0);
        for s in 0..SUB {
            let sy = y as f32 + (s as f32 + 0.5) / SUB as f32;
            xs.clear();
            for (i, a) in points.iter().enumerate() {
                let b = points[(i + 1) % points.len()];
                if (a.y <= sy) != (b.y <= sy) {
                    xs.push(a.x + (sy - a.y) / (b.y - a.y) * (b.x - a.x));
                }
            }
            xs.sort_by(f32::total_cmp);
            for pair in xs.chunks_exact(2) {
                let (x0, x1) = (pair[0].max(0.0), pair[1].min(width as f32));
                let mut x = x0.floor() as usize;
                while (x as f32) < x1 {
                    cover[x] +=
                        ((x as f32 + 1.0).min(x1) - (x as f32).max(x0)).max(0.0) / SUB as f32;
                    x += 1;
                }
            }
        }
        for (v, &c) in row.iter_mut().zip(&cover) {
            *v = to_u8(c * 255.0);
        }
    }
    m
}

fn distance_to(p: [u8; 4], target: [u8; 4]) -> u8 {
    (0..4).map(|i| p[i].abs_diff(target[i])).max().unwrap_or(0)
}

/// Magic Wand: pixels whose colour is within `tolerance` (0..255, per channel) of the clicked
/// one. `contiguous` keeps only the connected area around the click.
pub fn magic_wand(image: &Image, x: u32, y: u32, tolerance: u8, contiguous: bool) -> Mask {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut m = Mask::new(image.width, image.height);
    if x >= image.width || y >= image.height {
        return m;
    }
    let target = image.pixel(x, y);
    let matches = |i: usize| {
        let p = &image.data[i * 4..i * 4 + 4];
        distance_to([p[0], p[1], p[2], p[3]], target) <= tolerance
    };
    if !contiguous {
        for (i, v) in m.data.iter_mut().enumerate() {
            if matches(i) {
                *v = 255;
            }
        }
        return m;
    }
    let mut stack = vec![y as usize * w + x as usize];
    m.data[stack[0]] = 255;
    while let Some(i) = stack.pop() {
        let (px, py) = (i % w, i / w);
        let mut visit = |j: usize| {
            if m.data[j] == 0 && matches(j) {
                m.data[j] = 255;
                stack.push(j);
            }
        };
        if px > 0 {
            visit(i - 1);
        }
        if px + 1 < w {
            visit(i + 1);
        }
        if py > 0 {
            visit(i - w);
        }
        if py + 1 < h {
            visit(i + w);
        }
    }
    m
}

/// Quick Selection: the colours under `seeds`, followed as far as they stay joined to
/// them. A colour is taken when it is within `tolerance` (0..255, per channel) of one of
/// the colours that make up most of the seeds, so a few stray pixels of another colour
/// under the brush do not let it in. A colour that fills much of the picture's rim and
/// little of the seeds is taken for the backdrop's and left out.
pub fn quick(image: &Image, seeds: &Mask, tolerance: u8) -> Mask {
    // Colours are sorted into cubes four levels wide.
    const SIDE: usize = 64;
    let bin = |p: &[u8]| {
        (p[0] as usize / 4) * SIDE * SIDE + (p[1] as usize / 4) * SIDE + p[2] as usize / 4
    };
    let (w, h) = (image.width as usize, image.height as usize);
    let mut m = Mask::new(image.width, image.height);
    let mut counts = vec![[0u64; 4]; SIDE * SIDE * SIDE];
    let mut stack = Vec::new();
    for (i, (p, &seed)) in image.data.chunks_exact(4).zip(&seeds.data).enumerate() {
        if seed >= 128 && p[3] > 0 {
            let [n, sum @ ..] = &mut counts[bin(p)];
            *n += 1;
            for (sum, &v) in sum.iter_mut().zip(p) {
                *sum += u64::from(v);
            }
            stack.push(i);
        }
    }
    let backdrop = backdrop(image, seeds);
    // The commonest colours, up to nearly all of what was painted.
    let mut colours: Vec<[u64; 4]> = counts.into_iter().filter(|c| c[0] > 0).collect();
    colours.sort_unstable_by(|a, b| b.cmp(a));
    let mut left = stack.len() as u64 * 19 / 20;
    let mut taken = vec![false; SIDE * SIDE * SIDE];
    for [n, sum @ ..] in colours {
        // Every cube within reach of this colour.
        let [r, g, b] = sum.map(|s| {
            let mean = (s / n) as u8;
            let [low, high] = [
                mean.saturating_sub(tolerance),
                mean.saturating_add(tolerance),
            ];
            usize::from(low / 4)..=usize::from(high / 4)
        });
        for r in r {
            for g in g.clone() {
                for b in b.clone() {
                    taken[r * SIDE * SIDE + g * SIDE + b] = true;
                }
            }
        }
        left = left.saturating_sub(n);
        if left == 0 {
            break;
        }
    }
    let matches = |i: usize| {
        let p = &image.data[i * 4..i * 4 + 4];
        p[3] > 0 && taken[bin(p)] && !backdrop[coarse(p)]
    };
    stack.retain(|&i| matches(i));
    for &i in &stack {
        m.data[i] = 255;
    }
    while let Some(i) = stack.pop() {
        let (px, py) = (i % w, i / w);
        let mut visit = |j: usize| {
            if m.data[j] == 0 && matches(j) {
                m.data[j] = 255;
                stack.push(j);
            }
        };
        if px > 0 {
            visit(i - 1);
        }
        if px + 1 < w {
            visit(i + 1);
        }
        if py > 0 {
            visit(i - w);
        }
        if py + 1 < h {
            visit(i + w);
        }
    }
    m
}

/// One of 4096 broad colours.
fn coarse(p: &[u8]) -> usize {
    (p[0] as usize / 16) * 256 + (p[1] as usize / 16) * 16 + p[2] as usize / 16
}

/// The broad colours that belong to what lies behind a subject: common round the edge of
/// the picture, much more so than under `seeds`.
fn backdrop(image: &Image, seeds: &Mask) -> Vec<bool> {
    let (w, h) = (image.width as usize, image.height as usize);
    let rim = (w.min(h) / 100).max(1);
    let (mut around, mut painted) = (vec![0u32; 4096], vec![0u32; 4096]);
    let (mut round, mut under) = (0u32, 0u32);
    for (i, (p, &seed)) in image.data.chunks_exact(4).zip(&seeds.data).enumerate() {
        let (x, y) = (i % w, i / w);
        if x < rim || y < rim || x + rim >= w || y + rim >= h {
            around[coarse(p)] += 1;
            round += 1;
        }
        if seed >= 128 && p[3] > 0 {
            painted[coarse(p)] += 1;
            under += 1;
        }
    }
    around
        .into_iter()
        .zip(painted)
        .map(|(a, p)| {
            let a = a as f32 / round.max(1) as f32;
            let p = p as f32 / under.max(1) as f32;
            // A colour that is much of what was painted was meant.
            a > 0.05 && p < 0.1 && a > 3.0 * p
        })
        .collect()
}

/// Fills gaps up to twice `gap` pixels wide in a hard-edged selection, then widens it
/// by `spread` pixels. Square corners, and quick enough for a whole photo.
pub fn close(mask: &mut Mask, gap: usize, spread: usize) {
    let (w, h) = (mask.width as usize, mask.height as usize);
    if w == 0 || h == 0 {
        return;
    }
    // Worked on with the rim repeated outwards, so the picture's edge does not
    // count as one side of a gap.
    let pad = 2 * gap + spread + 1;
    let (wide, high) = (w + 2 * pad, h + 2 * pad);
    let mut grown = vec![0; wide * high];
    for (y, row) in grown.chunks_exact_mut(wide).enumerate() {
        let from = &mask.data[y.saturating_sub(pad).min(h - 1) * w..][..w];
        row[..pad].fill(from[0]);
        row[pad..pad + w].copy_from_slice(from);
        row[pad + w..].fill(from[w - 1]);
    }
    reach(&mut grown, wide, high, 255, gap + spread);
    reach(&mut grown, wide, high, 0, gap);
    for (row, from) in mask
        .data
        .chunks_exact_mut(w)
        .zip(grown.chunks_exact(wide).skip(pad))
    {
        row.copy_from_slice(&from[pad..pad + w]);
    }
}

/// Adds to `mask` what is at least `margin` pixels inside `found`, whose outline is
/// too rough to be used as it is.
pub(crate) fn add_inside(mask: &mut Mask, found: &Mask, margin: usize) {
    if (found.width, found.height) != (mask.width, mask.height) {
        return;
    }
    let mut inside: Vec<u8> = found
        .data
        .iter()
        .map(|&v| if v >= 128 { 255 } else { 0 })
        .collect();
    let (w, h) = (mask.width as usize, mask.height as usize);
    reach(&mut inside, w, h, 0, margin);
    for (v, &i) in mask.data.iter_mut().zip(&inside) {
        *v = (*v).max(i);
    }
}

/// Gives `value` to every pixel within `radius` of one that has it, measured as an
/// eight-sided shape: a square one alone leaves stair steps along an outline.
fn reach(data: &mut [u8], w: usize, h: usize, value: u8, radius: usize) {
    let across = (radius as f32 * 0.414).round() as usize;
    square(data, w, h, value, across);
    diamond(data, w, h, value, radius - across);
}

/// Gives `value` to every pixel within `radius` steps, across or down, of one that has it.
fn diamond(data: &mut [u8], w: usize, h: usize, value: u8, radius: usize) {
    if radius == 0 {
        return;
    }
    let mut steps: Vec<u16> = data
        .iter()
        .map(|&v| if v == value { 0 } else { u16::MAX })
        .collect();
    // Twice over: from the top left, then from the bottom right.
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let left = if x > 0 { steps[i - 1] } else { u16::MAX };
            let up = if y > 0 { steps[i - w] } else { u16::MAX };
            steps[i] = steps[i].min(left.min(up).saturating_add(1));
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let right = if x + 1 < w { steps[i + 1] } else { u16::MAX };
            let down = if y + 1 < h { steps[i + w] } else { u16::MAX };
            steps[i] = steps[i].min(right.min(down).saturating_add(1));
        }
    }
    for (v, &n) in data.iter_mut().zip(&steps) {
        if usize::from(n) <= radius {
            *v = value;
        }
    }
}

/// Gives `value` to every pixel within `radius` across and down of one that has it.
fn square(data: &mut [u8], w: usize, h: usize, value: u8, radius: usize) {
    let before = data.to_vec();
    for (row, from) in data.chunks_exact_mut(w).zip(before.chunks_exact(w)) {
        let mut since = usize::MAX;
        for x in 0..w {
            since = if from[x] == value {
                0
            } else {
                since.saturating_add(1)
            };
            if since <= radius {
                row[x] = value;
            }
        }
        since = usize::MAX;
        for x in (0..w).rev() {
            since = if from[x] == value {
                0
            } else {
                since.saturating_add(1)
            };
            if since <= radius {
                row[x] = value;
            }
        }
    }
    let across = data.to_vec();
    let mut since = vec![usize::MAX; w];
    let mut pass = |y: usize| {
        let from = &across[y * w..][..w];
        for ((out, &v), since) in data[y * w..][..w].iter_mut().zip(from).zip(&mut since) {
            *since = if v == value {
                0
            } else {
                since.saturating_add(1)
            };
            if *since <= radius {
                *out = value;
            }
        }
    };
    (0..h).for_each(&mut pass);
    since.fill(usize::MAX);
    let mut pass = |y: usize| {
        let from = &across[y * w..][..w];
        for ((out, &v), since) in data[y * w..][..w].iter_mut().zip(from).zip(&mut since) {
            *since = if v == value {
                0
            } else {
                since.saturating_add(1)
            };
            if *since <= radius {
                *out = value;
            }
        }
    };
    (0..h).rev().for_each(&mut pass);
}

/// The pixels round the edge of a picture, as positions in it.
fn rim(w: usize, h: usize) -> Vec<usize> {
    (0..w)
        .chain((0..w).map(|x| (h - 1) * w + x))
        .chain((1..h.saturating_sub(1)).flat_map(|y| [y * w, y * w + w - 1]))
        .collect()
}

/// The middle colour of the pixels at `places`.
fn middle_colour(image: &Image, places: &[usize]) -> [u8; 4] {
    std::array::from_fn(|channel| {
        let mut values: Vec<u8> = places
            .iter()
            .map(|&i| image.data[i * 4 + channel])
            .collect();
        let middle = values.len() / 2;
        *values.select_nth_unstable(middle).1
    })
}

/// Whether most of the picture's edge is one colour or see-through, as round a
/// product shot: what [`not_background`] can take away cleanly.
pub fn plain_rim(image: &Image, tolerance: u8) -> bool {
    let (w, h) = (image.width as usize, image.height as usize);
    if w == 0 || h == 0 {
        return true;
    }
    let places = rim(w, h);
    let target = middle_colour(image, &places);
    let alike = places.iter().filter(|&&i| {
        let p = &image.data[i * 4..i * 4 + 4];
        p[3] == 0 || distance_to([p[0], p[1], p[2], p[3]], target) <= tolerance
    });
    alike.count() * 5 >= places.len() * 3
}

/// Everything but a plain background: what is not joined to the edge of the picture by
/// colours within `tolerance` of the edge's own. The edge's colour is the middle one of
/// all the pixels round it, so a subject that runs off one side is kept.
pub fn not_background(image: &Image, tolerance: u8) -> Mask {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut m = Mask::filled(image.width, image.height, 255);
    if w == 0 || h == 0 {
        return m;
    }
    let pixel = |i: usize| {
        let p = &image.data[i * 4..i * 4 + 4];
        [p[0], p[1], p[2], p[3]]
    };
    let border = rim(w, h);
    let target = middle_colour(image, &border);
    // Holes that are already see-through count as background too.
    let matches = |i: usize| pixel(i)[3] == 0 || distance_to(pixel(i), target) <= tolerance;
    let mut stack = Vec::new();
    let visit = |m: &mut Mask, stack: &mut Vec<usize>, j: usize| {
        if m.data[j] != 0 && matches(j) {
            m.data[j] = 0;
            stack.push(j);
        }
    };
    for &i in &border {
        visit(&mut m, &mut stack, i);
    }
    while let Some(i) = stack.pop() {
        let (x, y) = (i % w, i / w);
        if x > 0 {
            visit(&mut m, &mut stack, i - 1);
        }
        if x + 1 < w {
            visit(&mut m, &mut stack, i + 1);
        }
        if y > 0 {
            visit(&mut m, &mut stack, i - w);
        }
        if y + 1 < h {
            visit(&mut m, &mut stack, i + w);
        }
    }
    m
}

/// Select > Color Range: soft selection of everything near `target`. `fuzziness` 1..200.
pub fn color_range(image: &Image, target: [u8; 3], fuzziness: f32) -> Mask {
    let t = color::from_u8(target);
    let range = fuzziness.clamp(1.0, 200.0) / 255.0 * 1.732;
    let mut m = Mask::new(image.width, image.height);
    m.for_each(|x, y, v| {
        let p = image.pixel(x, y);
        let c = color::from_u8([p[0], p[1], p[2]]);
        // A change of hue counts for more than one of light, so a colour is followed
        // through its shadows and highlights without taking in other colours.
        let apart = [c[0] - t[0], c[1] - t[1], c[2] - t[2]];
        let light = 0.2126 * apart[0] + 0.7152 * apart[1] + 0.0722 * apart[2];
        let hue: f32 = apart.iter().map(|a| (a - light).powi(2)).sum();
        let d = (3.0 * (light * light + hue)).sqrt();
        *v = to_u8((1.0 - d / range).clamp(0.0, 1.0) * 2.0 * p[3] as f32);
    });
    m
}

/// Luminosity mask: pixels with brightness in `low..=high` (0..255), fading over `softness`.
pub fn luminosity(image: &Image, low: f32, high: f32, softness: f32) -> Mask {
    let soft = softness.max(0.001);
    let mut m = Mask::new(image.width, image.height);
    m.for_each(|x, y, v| {
        let p = image.pixel(x, y);
        let l = luma(p[0], p[1], p[2]);
        let k = (1.0 + (l - low) / soft)
            .min(1.0 + (high - l) / soft)
            .clamp(0.0, 1.0);
        *v = to_u8(k * p[3] as f32);
    });
    m
}

/// Gradient from fully selected at `from` to unselected at `to`.
pub fn linear_gradient(width: u32, height: u32, from: Point, to: Point) -> Mask {
    let mut m = Mask::new(width, height);
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let len2 = (dx * dx + dy * dy).max(1e-6);
    m.for_each(|x, y, v| {
        let t = ((x as f32 + 0.5 - from.x) * dx + (y as f32 + 0.5 - from.y) * dy) / len2;
        *v = to_u8((1.0 - t.clamp(0.0, 1.0)) * 255.0);
    });
    m
}

/// Fully selected up to `hardness` (0..1) of `radius`, fading to nothing at `radius`.
pub fn radial_gradient(width: u32, height: u32, center: Point, radius: f32, hardness: f32) -> Mask {
    let mut m = Mask::new(width, height);
    let radius = radius.max(1e-3);
    let hard = hardness.clamp(0.0, 0.999);
    m.for_each(|x, y, v| {
        let d = (x as f32 + 0.5 - center.x).hypot(y as f32 + 0.5 - center.y) / radius;
        let t = ((d - hard) / (1.0 - hard)).clamp(0.0, 1.0);
        *v = to_u8((1.0 - t * t * (3.0 - 2.0 * t)) * 255.0);
    });
    m
}

/// One pass of the Felzenszwalb-Huttenlocher squared distance transform.
fn edt_1d(f: &[f32], d: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let n = f.len();
    let mut k = 0;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    let meet = |a: usize, b: usize| {
        ((f[a] + (a * a) as f32) - (f[b] + (b * b) as f32)) / (2.0 * a as f32 - 2.0 * b as f32)
    };
    for q in 1..n {
        let mut s = meet(q, v[k]);
        while s <= z[k] {
            k -= 1;
            s = meet(q, v[k]);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f32::INFINITY;
    }
    k = 0;
    for (q, out) in d.iter_mut().enumerate() {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let p = v[k];
        *out = (q as f32 - p as f32).powi(2) + f[p];
    }
}

/// Euclidean distance in pixels from each pixel to the nearest one with `mask >= 128`
/// (0 inside). Pixels of an empty mask are all very far.
pub fn distance_transform(mask: &Mask) -> Vec<f32> {
    let (w, h) = (mask.width as usize, mask.height as usize);
    const FAR: f32 = 1e10;
    let mut grid: Vec<f32> = mask
        .data
        .iter()
        .map(|&v| if v >= 128 { 0.0 } else { FAR })
        .collect();
    let n = w.max(h);
    if w == 0 || h == 0 {
        return grid;
    }
    let (mut f, mut d, mut v, mut z) = (vec![0.0; n], vec![0.0; n], vec![0; n], vec![0.0; n + 1]);
    for x in 0..w {
        for y in 0..h {
            f[y] = grid[y * w + x];
        }
        edt_1d(&f[..h], &mut d[..h], &mut v, &mut z);
        for y in 0..h {
            grid[y * w + x] = d[y];
        }
    }
    for row in grid.chunks_exact_mut(w) {
        f[..w].copy_from_slice(row);
        edt_1d(&f[..w], &mut d[..w], &mut v, &mut z);
        row.copy_from_slice(&d[..w]);
    }
    grid.iter_mut().for_each(|v| *v = v.sqrt());
    grid
}

/// Select > Modify > Expand (`pixels` > 0) or Contract (`pixels` < 0), with round corners.
pub fn grow(mask: &Mask, pixels: f32) -> Mask {
    if pixels == 0.0 {
        return mask.clone();
    }
    let mut work = mask.clone();
    if pixels < 0.0 {
        invert(&mut work);
    }
    let amount = pixels.abs();
    let dist = distance_transform(&work);
    for (v, d) in work.data.iter_mut().zip(dist) {
        let edge = to_u8((amount + 1.0 - d).clamp(0.0, 1.0) * 255.0);
        *v = (*v).max(edge);
    }
    if pixels < 0.0 {
        invert(&mut work);
    }
    work
}

/// The mean of the square of side `2 * r + 1` round each value of a `width` wide
/// picture, the rim repeated outwards.
pub(crate) fn mean(values: &[f32], width: usize, r: usize) -> Vec<f32> {
    let height = values.len() / width.max(1);
    let size = (2 * r + 1) as f64;
    let line = |from: &[f32], to: &mut [f32], n: usize, step: usize| {
        let at = |i: isize| f64::from(from[i.clamp(0, n as isize - 1) as usize * step]);
        let r = r as isize;
        let mut sum: f64 = (-r..=r).map(at).sum();
        for i in 0..n as isize {
            to[i as usize * step] = (sum / size) as f32;
            sum += at(i + r + 1) - at(i - r);
        }
    };
    let mut across = vec![0.0; values.len()];
    for y in 0..height {
        line(&values[y * width..], &mut across[y * width..], width, 1);
    }
    let mut out = vec![0.0; values.len()];
    for x in 0..width {
        line(&across[x..], &mut out[x..], height, width);
    }
    out
}

/// Refine Edge: moves a selection's edge onto the picture's own edges within about
/// `radius` pixels, and leaves hair and fur soft. A guided filter with the
/// picture's colours as the guide, worked out on a smaller copy.
pub fn refine(mask: &Mask, image: &Image, radius: f32) -> Mask {
    let (w, h) = (mask.width as usize, mask.height as usize);
    if radius.is_nan()
        || radius < 1.0
        || (image.width, image.height) != (mask.width, mask.height)
        || w * h == 0
    {
        return mask.clone();
    }
    let step = ((radius / 4.0) as usize).max(1);
    let (sw, sh) = (w.div_ceil(step), h.div_ceil(step));
    let r = (radius as usize / step).max(1);
    // Red, green, blue and the mask, each the mean of its block.
    let small: Vec<Vec<f32>> = (0..4)
        .into_par_iter()
        .map(|c| {
            let mut plane = Vec::with_capacity(sw * sh);
            for by in 0..sh {
                for bx in 0..sw {
                    let (xs, ys) = (bx * step..(bx * step + step).min(w), by * step);
                    let (mut sum, mut n) = (0u32, 0u32);
                    for y in ys..(ys + step).min(h) {
                        for x in xs.clone() {
                            sum += u32::from(if c == 3 {
                                mask.data[y * w + x]
                            } else {
                                image.pixel(x as u32, y as u32)[c]
                            });
                            n += 1;
                        }
                    }
                    plane.push(sum as f32 / (n * 255) as f32);
                }
            }
            plane
        })
        .collect();
    // The means, then those of the colours times the mask and times each other.
    const PAIRS: [(usize, usize); 9] = [
        (0, 3),
        (1, 3),
        (2, 3),
        (0, 0),
        (0, 1),
        (0, 2),
        (1, 1),
        (1, 2),
        (2, 2),
    ];
    let means: Vec<Vec<f32>> = small.par_iter().map(|p| mean(p, sw, r)).collect();
    let pairs: Vec<Vec<f32>> = PAIRS
        .par_iter()
        .map(|&(a, b)| {
            let product: Vec<f32> = small[a].iter().zip(&small[b]).map(|(x, y)| x * y).collect();
            mean(&product, sw, r)
        })
        .collect();
    // In each neighbourhood the mask is fitted as `a · colour + b`.
    let mut fit = vec![vec![0.0f32; sw * sh]; 4];
    for i in 0..sw * sh {
        let m = [0, 1, 2, 3].map(|c| f64::from(means[c][i]));
        let pair = |k: usize| f64::from(pairs[k][i]) - m[PAIRS[k].0] * m[PAIRS[k].1];
        let c = [pair(0), pair(1), pair(2)];
        // How little the colours must vary for an edge to be passed over.
        let eps = 1e-4;
        let (xx, xy, xz) = (pair(3) + eps, pair(4), pair(5));
        let (yy, yz, zz) = (pair(6) + eps, pair(7), pair(8) + eps);
        let inverse = [
            [yy * zz - yz * yz, xz * yz - xy * zz, xy * yz - xz * yy],
            [xz * yz - xy * zz, xx * zz - xz * xz, xy * xz - xx * yz],
            [xy * yz - xz * yy, xy * xz - xx * yz, xx * yy - xy * xy],
        ];
        let det = xx * inverse[0][0] + xy * inverse[0][1] + xz * inverse[0][2];
        let mut b = m[3];
        for (k, row) in inverse.iter().enumerate() {
            let a = (row[0] * c[0] + row[1] * c[1] + row[2] * c[2]) / det;
            fit[k][i] = a as f32;
            b -= a * m[k];
        }
        fit[3][i] = b as f32;
    }
    let fit: Vec<Vec<f32>> = fit.par_iter().map(|p| mean(p, sw, r)).collect();
    let mut out = mask.clone();
    out.for_each(|x, y, v| {
        let at =
            |v: u32, n: usize| ((v as f32 + 0.5) / step as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        let (fx, fy) = (at(x, sw), at(y, sh));
        let (ix, iy) = (fx as usize, fy as usize);
        let (jx, jy) = ((ix + 1).min(sw - 1), (iy + 1).min(sh - 1));
        let (tx, ty) = (fx - ix as f32, fy - iy as f32);
        let sample = |p: &[f32]| {
            let top = p[iy * sw + ix] * (1.0 - tx) + p[iy * sw + jx] * tx;
            let bottom = p[jy * sw + ix] * (1.0 - tx) + p[jy * sw + jx] * tx;
            top * (1.0 - ty) + bottom * ty
        };
        let colour = image.pixel(x, y);
        let q: f32 = (0..3)
            .map(|c| sample(&fit[c]) * f32::from(colour[c]) / 255.0)
            .sum::<f32>()
            + sample(&fit[3]);
        // A little firmer than the fit, which fades wide.
        *v = to_u8(((q - 0.5) * 1.4 + 0.5).clamp(0.0, 1.0) * 255.0);
    });
    out
}

/// Select > Modify > Feather.
pub fn feather(mask: &Mask, radius: f32) -> Mask {
    blur::gaussian_mask(mask, radius)
}

/// Select > Modify > Border: a band `width` pixels wide centred on the selection edge.
pub fn border(mask: &Mask, width: f32) -> Mask {
    let mut outer = grow(mask, width / 2.0);
    combine(&mut outer, &grow(mask, -width / 2.0), Combine::Subtract);
    outer
}

/// Unit edges of the selection outline, `(x0, y0, x1, y1)`, for drawing marching ants.
pub fn outline(mask: &Mask) -> Vec<[u32; 4]> {
    let inside = |x: i64, y: i64| {
        x >= 0
            && y >= 0
            && x < mask.width as i64
            && y < mask.height as i64
            && mask.get(x as u32, y as u32) >= 128
    };
    let mut edges = Vec::new();
    for y in 0..=mask.height as i64 {
        for x in 0..=mask.width as i64 {
            let here = inside(x, y);
            let (ux, uy) = (x as u32, y as u32);
            if x < mask.width as i64 && here != inside(x, y - 1) {
                edges.push([ux, uy, ux + 1, uy]);
            }
            if y < mask.height as i64 && here != inside(x - 1, y) {
                edges.push([ux, uy, ux, uy + 1]);
            }
        }
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_found_fills_the_mask_only_well_inside_its_outline() {
        let mut found = Mask::new(40, 40);
        found.for_each(|x, y, v| {
            *v = if (10..30).contains(&x) && (10..30).contains(&y) {
                255
            } else {
                0
            }
        });
        let mut mask = Mask::new(40, 40);
        add_inside(&mut mask, &found, 4);
        let at = |x: usize, y: usize| mask.data[y * 40 + x];
        assert_eq!((at(20, 20), at(14, 20)), (255, 255));
        assert_eq!((at(13, 20), at(10, 10), at(5, 20)), (0, 0, 0));
    }

    #[test]
    fn a_grown_dot_has_no_square_corners() {
        let mut data = vec![0u8; 41 * 41];
        data[20 * 41 + 20] = 255;
        reach(&mut data, 41, 41, 255, 10);
        let at = |x: usize, y: usize| data[y * 41 + x];
        assert_eq!((at(30, 20), at(20, 10), at(27, 27)), (255, 255, 255));
        assert_eq!((at(31, 20), at(30, 30)), (0, 0));
    }
}
