//! Renders every icon at UI sizes on dark and light panels into `preview/`:
//! `cargo run --features raster --example contact_sheet`.

use resvg::tiny_skia::{Color, ColorU8, IntSize, Paint, Pixmap, PixmapPaint, Rect, Transform};
use std::path::Path;
use tandem_icons::Icon;

fn hex(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

fn draw(sheet: &mut Pixmap, icon: Icon, size: u32, x: i32, y: i32, tint: u32) {
    let t = hex(tint);
    let data: Vec<u8> = icon
        .rgba(size)
        .chunks(4)
        .flat_map(|p| {
            let c = ColorU8::from_rgba(t[0], t[1], t[2], p[3]).premultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    let pix = Pixmap::from_vec(data, IntSize::from_wh(size, size).unwrap()).unwrap();
    sheet.draw_pixmap(
        x,
        y,
        pix.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}

fn fill(sheet: &mut Pixmap, x: u32, y: u32, w: u32, h: u32, colour: u32) {
    let c = hex(colour);
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(c[0], c[1], c[2], 255));
    let rect = Rect::from_xywh(x as f32, y as f32, w as f32, h as f32).unwrap();
    sheet.fill_rect(rect, &paint, Transform::identity(), None);
}

fn main() {
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("preview");
    std::fs::create_dir_all(&out).unwrap();
    // (file, device pixel ratio)
    for (file, k) in [("sheet-1x.png", 1u32), ("sheet-2x.png", 2)] {
        let cols = 10;
        let rows = Icon::ALL.len().div_ceil(cols) as u32;
        let (cw, ch) = (92 * k, 30 * k);
        let half = cw * cols as u32;
        let mut sheet = Pixmap::new(half * 2, rows * ch + 40 * k).unwrap();
        fill(&mut sheet, 0, 0, half, rows * ch + 40 * k, 0x2B2D31);
        fill(&mut sheet, half, 0, half, rows * ch + 40 * k, 0xFFFFFF);
        for (side, secondary) in [(0, 0x9A9DA5), (1, 0x5F626A)] {
            for (i, icon) in Icon::ALL.iter().enumerate() {
                let x = side * half + (i % cols) as u32 * cw + 8 * k;
                let y = (i / cols) as u32 * ch + 5 * k;
                draw(
                    &mut sheet,
                    *icon,
                    15 * k,
                    x as i32,
                    (y + 2 * k) as i32,
                    secondary,
                );
                draw(
                    &mut sheet,
                    *icon,
                    17 * k,
                    (x + 23 * k) as i32,
                    (y + k) as i32,
                    secondary,
                );
                draw(
                    &mut sheet,
                    *icon,
                    20 * k,
                    (x + 48 * k) as i32,
                    y as i32,
                    secondary,
                );
            }
            // Active states: tool on the blue accent, scope segments on both accents.
            let y = rows * ch + 4 * k;
            let states = [
                (Icon::Move, 0x4C8DFF, 0xFFFFFF),
                (Icon::Rectangle, 0x4C8DFF, 0xFFFFFF),
                (Icon::Text, 0x4C8DFF, 0xFFFFFF),
                (Icon::ScopeAll, 0x4C8DFF, 0x111111),
                (Icon::ScopeOne, 0xFF9F43, 0x111111),
            ];
            for (i, (icon, bg, fg)) in states.into_iter().enumerate() {
                let x = side * half + 8 * k + i as u32 * 40 * k;
                fill(&mut sheet, x, y, 32 * k, 32 * k, bg);
                draw(
                    &mut sheet,
                    icon,
                    20 * k,
                    (x + 6 * k) as i32,
                    (y + 6 * k) as i32,
                    fg,
                );
            }
        }
        sheet.save_png(out.join(file)).unwrap();
    }
    let order: Vec<&str> = Icon::ALL.iter().map(|i| i.name()).collect();
    println!("{}", order.join(" "));
}
