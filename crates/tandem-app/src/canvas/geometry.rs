//! Pure geometry of drawing, resizing and snapping.

use eframe::egui::Vec2;
use tandem_core::Rect as DocRect;

/// The box drawn by dragging from `a` to `b`.
pub(super) fn drawn(a: (f32, f32), b: (f32, f32), square: bool, from_center: bool) -> DocRect {
    let (mut dx, mut dy) = (b.0 - a.0, b.1 - a.1);
    if square {
        let side = dx.abs().max(dy.abs());
        dx = side.copysign(dx);
        dy = side.copysign(dy);
    }
    if from_center {
        DocRect::from_corners((a.0 - dx, a.1 - dy), (a.0 + dx, a.1 + dy))
    } else {
        DocRect::from_corners(a, (a.0 + dx, a.1 + dy))
    }
}

/// `r` after dragging `handle` by `delta`.
pub(super) fn resized(
    r: DocRect,
    handle: (i8, i8),
    delta: Vec2,
    keep_ratio: bool,
    from_center: bool,
) -> DocRect {
    let (hx, hy) = (handle.0 as f32, handle.1 as f32);
    let both = if from_center { 2.0 } else { 1.0 };
    let mut w = (r.w + delta.x * hx * both).max(1.0);
    let mut h = (r.h + delta.y * hy * both).max(1.0);
    if keep_ratio && r.w > 0.0 && r.h > 0.0 {
        let k = if handle.0 == 0 {
            h / r.h
        } else if handle.1 == 0 {
            w / r.w
        } else {
            (w / r.w).max(h / r.h)
        };
        w = r.w * k;
        h = r.h * k;
    }
    // The side opposite to the handle stays where it is.
    let place = |start: f32, old: f32, new: f32, dir: f32| {
        if from_center || dir == 0.0 {
            start + (old - new) / 2.0
        } else if dir < 0.0 {
            start + old - new
        } else {
            start
        }
    };
    DocRect::new(place(r.x, r.w, w, hx), place(r.y, r.h, h, hy), w, h)
}

/// The smallest adjustment that puts one of `own` on one of `lines`.
pub(super) fn best_snap(own: &[f32], lines: &[f32], reach: f32) -> Option<(f32, f32)> {
    own.iter()
        .flat_map(|o| lines.iter().map(move |l| (l - o, *l)))
        .filter(|(d, _)| d.abs() <= reach)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

/// The box of text placed with a single click: it stops at the right edge of
/// the format, and moves left when too little room is left there.
pub(super) fn point_text(click: (f32, f32), format_width: f32, unit: f32) -> DocRect {
    let narrowest = 360.0 * unit;
    let x = click.0.min(format_width - narrowest).max(click.0.min(0.0));
    let width = (format_width - x).clamp(narrowest, 600.0 * unit);
    DocRect::new(x, click.1 - 40.0 * unit, width, 80.0 * unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(test)]
    use eframe::egui::vec2;

    #[test]
    fn dragging_a_corner_keeps_the_opposite_one() {
        let r = DocRect::new(10.0, 10.0, 100.0, 50.0);
        let out = resized(r, (-1, -1), vec2(-10.0, -5.0), false, false);
        assert_eq!(out, DocRect::new(0.0, 5.0, 110.0, 55.0));
        let locked = resized(r, (1, 1), vec2(100.0, 0.0), true, false);
        assert_eq!(locked, DocRect::new(10.0, 10.0, 200.0, 100.0));
    }

    #[test]
    fn clicked_text_stays_inside_the_format() {
        assert_eq!(point_text((100.0, 200.0), 1080.0, 1.0).w, 600.0);
        let near = point_text((600.0, 200.0), 1080.0, 1.0);
        assert_eq!((near.x, near.w), (600.0, 480.0));
        let edge = point_text((1000.0, 200.0), 1080.0, 1.0);
        assert_eq!((edge.x, edge.w), (720.0, 360.0));
    }

    #[test]
    fn snapping_picks_the_closest_line() {
        let hit = best_snap(&[98.0, 150.0], &[0.0, 100.0, 153.0], 6.0);
        assert_eq!(hit, Some((2.0, 100.0)));
        assert_eq!(best_snap(&[50.0], &[0.0, 100.0], 6.0), None);
    }
}
