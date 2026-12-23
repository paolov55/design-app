//! Contact sheets for looking at every format of a template at once.
//! Used by the `export` example.

use tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, Transform};

/// All formats of one template side by side, each scaled to the same height.
pub fn sheet(shots: &[Pixmap], height: u32) -> Pixmap {
    let gap = 24;
    let limit = 2000;
    let (mut x, mut y, mut at, mut widest) = (gap, gap, Vec::new(), 0);
    for s in shots {
        let w = s.width() * height / s.height();
        // Wrap into rows so that the sheet stays readable.
        if x > gap && x + w + gap > limit {
            x = gap;
            y += height + gap;
        }
        at.push((x, y));
        x += w + gap;
        widest = widest.max(x);
    }
    let mut out = Pixmap::new(widest, y + height + gap).unwrap();
    out.fill(Color::from_rgba8(128, 128, 132, 255));
    for (shot, &(x, y)) in shots.iter().zip(&at) {
        let k = height as f32 / shot.height() as f32;
        out.draw_pixmap(
            0,
            0,
            shot.as_ref(),
            &PixmapPaint {
                quality: FilterQuality::Bicubic,
                ..PixmapPaint::default()
            },
            Transform::from_scale(k, k).post_translate(x as f32, y as f32),
            None,
        );
    }
    out
}
