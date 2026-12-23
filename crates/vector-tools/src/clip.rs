//! Clipping masks. A mask is just a [`Path`]; it either trims vector geometry
//! for good ([`fill`], [`open`]) or is rasterised to hide parts of anything,
//! including photos and text, without changing them ([`coverage`]).

use kurbo::{Affine, ParamCurve, PathEl, PathSeg, Point, Shape as _};

use crate::boolean::{self, BooleanOp};
use crate::{Anchor, FillRule, Path, Result, Subpath};

/// The part of a filled shape inside the mask.
pub fn fill(content: &Path, mask: &Path) -> Result<Path> {
    boolean::boolean(content, mask, BooleanOp::Intersect)
}

/// The parts of the outline (lines and curves) that run inside the mask, as
/// open paths.
pub fn open(content: &Path, mask: &Path) -> Path {
    const STEPS: usize = 64;
    let mut pieces: Vec<Subpath> = Vec::new();
    for s in &content.subpaths {
        let mut current: Vec<Anchor> = Vec::new();
        for seg in s.segments() {
            let inside = |t: f64| mask.contains(seg.eval(t));
            // Parameters where the segment enters or leaves the mask.
            let mut cuts = vec![0.0];
            for i in 0..STEPS {
                let (mut a, mut b) = (i as f64 / STEPS as f64, (i + 1) as f64 / STEPS as f64);
                let side = inside(a);
                if side != inside(b) {
                    for _ in 0..40 {
                        let m = (a + b) / 2.0;
                        if inside(m) == side { a = m } else { b = m }
                    }
                    cuts.push((a + b) / 2.0);
                }
            }
            cuts.push(1.0);
            for w in cuts.windows(2) {
                if w[1] - w[0] < 1e-9 || !inside((w[0] + w[1]) / 2.0) {
                    flush(&mut current, &mut pieces);
                    continue;
                }
                append(&mut current, &mut pieces, seg.subsegment(w[0]..w[1]));
            }
        }
        flush(&mut current, &mut pieces);
    }
    Path::new(pieces)
}

fn append(current: &mut Vec<Anchor>, pieces: &mut Vec<Subpath>, seg: PathSeg) {
    if current
        .last()
        .is_some_and(|a| a.pos.distance(seg.start()) > 1e-6)
    {
        flush(current, pieces);
    }
    if current.is_empty() {
        current.push(Anchor::corner(seg.start()));
    }
    let mut end = Anchor::corner(seg.end());
    if !matches!(seg, PathSeg::Line(_)) {
        let c = seg.to_cubic();
        if let Some(a) = current.last_mut() {
            a.handle_out = Some(c.p1);
        }
        end.handle_in = Some(c.p2);
    }
    current.push(end);
}

fn flush(current: &mut Vec<Anchor>, pieces: &mut Vec<Subpath>) {
    if current.len() >= 2 {
        let mut anchors = std::mem::take(current);
        anchors.iter_mut().for_each(|a| {
            a.tidy();
            a.detect_kind();
        });
        pieces.push(Subpath::new(anchors, false));
    }
    current.clear();
}

/// An anti-aliased 8-bit mask, `width * height` bytes, 255 = visible.
/// `to_pixels` maps document coordinates to mask pixels. Multiply the content's
/// alpha by it (or load it into `tiny_skia::Mask`).
pub fn coverage(mask: &Path, width: u32, height: u32, to_pixels: Affine) -> Vec<u8> {
    const SUB: u32 = 8;
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0u8; w * h];
    if w == 0 || h == 0 {
        return out;
    }
    // Edges of the flattened outline; open subpaths are closed.
    let mut edges: Vec<(Point, Point)> = Vec::new();
    let (mut start, mut at) = (Point::ZERO, Point::ZERO);
    let bez = to_pixels * mask.to_bez();
    kurbo::flatten(bez.path_elements(0.1), 0.1, |el| match el {
        PathEl::MoveTo(p) => {
            if at != start {
                edges.push((at, start));
            }
            (start, at) = (p, p);
        }
        PathEl::LineTo(p) => {
            edges.push((at, p));
            at = p;
        }
        PathEl::ClosePath => {
            if at != start {
                edges.push((at, start));
            }
            at = start;
        }
        _ => {}
    });
    if at != start {
        edges.push((at, start));
    }

    let mut row = vec![0.0f32; w];
    let mut hits: Vec<(f64, i32)> = Vec::new();
    for y in 0..h {
        row.iter_mut().for_each(|v| *v = 0.0);
        for k in 0..SUB {
            let sy = y as f64 + (f64::from(k) + 0.5) / f64::from(SUB);
            hits.clear();
            for &(a, b) in &edges {
                if (a.y <= sy) != (b.y <= sy) {
                    let x = a.x + (sy - a.y) / (b.y - a.y) * (b.x - a.x);
                    hits.push((x, if b.y > a.y { 1 } else { -1 }));
                }
            }
            hits.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            for i in 0..hits.len().saturating_sub(1) {
                winding += hits[i].1;
                let inside = match mask.fill_rule {
                    FillRule::NonZero => winding != 0,
                    FillRule::EvenOdd => winding % 2 != 0,
                };
                if !inside {
                    continue;
                }
                let x0 = hits[i].0.clamp(0.0, w as f64);
                let x1 = hits[i + 1].0.clamp(0.0, w as f64);
                let mut x = x0.floor() as usize;
                while x < w && (x as f64) < x1 {
                    let part = (x1.min(x as f64 + 1.0) - x0.max(x as f64)).max(0.0);
                    row[x] += part as f32 / SUB as f32;
                    x += 1;
                }
            }
        }
        for (o, v) in out[y * w..(y + 1) * w].iter_mut().zip(&row) {
            *o = (v * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}
