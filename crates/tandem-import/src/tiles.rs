//! Turns a pattern of the source file into a picture the app repeats.

use design_import as di;
use tandem_core::PatternFill;
use tandem_core::vector_tools::kurbo::{Affine, Point};
use tiny_skia as sk;

use crate::paint::Painter;

/// Small tiles are drawn larger, up to this many times, so that rounding them to
/// whole pixels does not shift the pattern as it repeats.
const FINEST: f64 = 8.0;
/// The side a tile is drawn up to when it is small.
const SHARP: f64 = 256.0;
/// The largest side of a tile's picture.
const MAX_SIDE: f64 = 1024.0;

/// The fill and the PNG of its tile. `to_box` maps the pattern's tile to the
/// layer's box, from its top left corner. A skewed pattern keeps its spacing
/// and direction but not the skew.
pub(crate) fn fill(
    painter: &mut Painter<'_>,
    paint: &di::Paint,
    to_box: Affine,
) -> Option<(PatternFill, Vec<u8>)> {
    let di::Paint::Pattern { width, height, .. } = paint else {
        return None;
    };
    let [a, b, c, d, e, f] = to_box.as_coeffs();
    let across = a.hypot(b);
    let down = (a * d - b * c) / across;
    let (w, h) = (width * across, height * down.abs());
    if !(w >= 0.5 && h >= 0.5 && w.is_finite() && h.is_finite()) {
        return None;
    }
    let fine = (SHARP / w.min(h))
        .clamp(1.0, FINEST)
        .min(MAX_SIDE / w.max(h));
    let side = |length: f64| (length * fine).round().max(1.0) as u32;
    let mut tile = painter.tile(paint, side(w), side(h))?;
    if down < 0.0 {
        tile = flipped(&tile)?;
    }
    let scale = w / f64::from(tile.width());
    let mut angle = b.atan2(a);
    if angle.abs() < 1e-4 {
        angle = 0.0;
    }
    // The app lays tiles from the box's corner; the pattern starts elsewhere,
    // so the picture is rolled to make up the difference.
    let start = Affine::rotate(-angle) * Point::new(e, f);
    let tile = rolled(&tile, start.x / scale, start.y / scale)?;
    let mut fill = PatternFill::new(0);
    fill.scale = scale as f32;
    fill.angle = angle.to_degrees() as f32;
    Some((fill, tile.encode_png().ok()?))
}

fn flipped(tile: &sk::Pixmap) -> Option<sk::Pixmap> {
    let mut out = sk::Pixmap::new(tile.width(), tile.height())?;
    let rows = tile.data().chunks_exact(tile.width() as usize * 4);
    for (to, from) in out
        .data_mut()
        .chunks_exact_mut(tile.width() as usize * 4)
        .zip(rows.rev())
    {
        to.copy_from_slice(from);
    }
    Some(out)
}

/// The tile moved right and down by `x` and `y` pixels, wrapping around.
fn rolled(tile: &sk::Pixmap, x: f64, y: f64) -> Option<sk::Pixmap> {
    let (w, h) = (tile.width() as usize, tile.height() as usize);
    let shift = |by: f64, size: usize| (by.round().rem_euclid(size as f64)) as usize % size;
    let (dx, dy) = (shift(x, w), shift(y, h));
    let mut out = sk::Pixmap::new(tile.width(), tile.height())?;
    let from = tile.pixels();
    for (i, pixel) in out.pixels_mut().iter_mut().enumerate() {
        let (col, row) = (i % w, i / w);
        *pixel = from[(row + h - dy) % h * w + (col + w - dx) % w];
    }
    Some(out)
}
