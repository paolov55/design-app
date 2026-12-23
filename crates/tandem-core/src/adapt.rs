//! Places an element of one format into another one.
//!
//! This is the single entry point for automatic layout, so a smarter engine can
//! replace it without touching the document model.

use crate::geom::Rect;

/// Size of one design unit: a 1080 px short side is the reference.
pub fn unit(size: (f32, f32)) -> f32 {
    (size.0.min(size.1) / 1080.0).max(0.01)
}

/// Returns the rectangle in `to`, and the factor that lengths scale by.
pub fn adapt(rect: Rect, from: (f32, f32), to: (f32, f32)) -> (Rect, f32) {
    let s = unit(to) / unit(from);
    let (x, w) = axis(rect.x, rect.w, from.0, to.0, s);
    let (y, h) = axis(rect.y, rect.h, from.1, to.1, s);
    (Rect::new(x, y, w, h), s)
}

fn axis(pos: f32, len: f32, from: f32, to: f32, s: f32) -> (f32, f32) {
    let start = pos;
    let end = from - (pos + len);
    // Full bleed elements keep their margins and stretch.
    if len >= from * 0.95 {
        let new_start = start * s;
        return (new_start, (to - new_start - end * s).max(1.0));
    }
    let new_len = len * s;
    let center = pos + len / 2.0;
    let new_pos = if center < from / 3.0 {
        start * s
    } else if center > from * 2.0 / 3.0 {
        to - end * s - new_len
    } else {
        // Offsets from the middle scale with the elements, so things composed
        // of several shapes stay together.
        to / 2.0 + (center - from / 2.0) * s - new_len / 2.0
    };
    (new_pos, new_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: (f32, f32) = (1080.0, 1350.0);
    const STORY: (f32, f32) = (1080.0, 1920.0);

    #[test]
    fn same_size_is_identity() {
        let r = Rect::new(80.0, 90.0, 300.0, 200.0);
        assert_eq!(adapt(r, FEED, FEED), (r, 1.0));
    }

    #[test]
    fn edges_keep_their_margin() {
        let (logo, _) = adapt(Rect::new(60.0, 60.0, 200.0, 100.0), FEED, STORY);
        assert_eq!((logo.x, logo.y), (60.0, 60.0));
        let (cta, _) = adapt(Rect::new(340.0, 1180.0, 400.0, 110.0), FEED, STORY);
        assert_eq!(cta.bottom(), 1920.0 - (1350.0 - 1290.0));
    }

    #[test]
    fn background_fills_every_format() {
        let (bg, _) = adapt(Rect::new(0.0, 0.0, 1080.0, 1350.0), FEED, (1200.0, 628.0));
        assert_eq!(bg, Rect::new(0.0, 0.0, 1200.0, 628.0));
    }
}
