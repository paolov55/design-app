//! Lays busy cards out in several formats, writes a picture of each and lists
//! what a designer would still have to fix.
//!
//! `cargo run --release -p tandem-core --example busy_cards -- FOLDER`

#[path = "../tests/cards/mod.rs"]
mod cards;

use std::path::PathBuf;

use tandem_core::{TextEngine, render::render_format};
use tiny_skia::{Color, Pixmap, PixmapPaint, Transform};

fn main() {
    let out = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "busy-cards".into()),
    );
    std::fs::create_dir_all(&out).expect("output folder");
    let mut text = TextEngine::bundled_only();
    let mut total = 0;
    for name in cards::NAMES {
        let (card, ids) = cards::adapted(name);
        let shots: Vec<_> = std::iter::once(card.feed)
            .chain(ids.iter().copied())
            .map(|id| {
                let f = card.doc.format(id).expect("format");
                let factor = 640.0 / f.height as f32;
                render_format(&card.doc, id, &mut text, factor).expect("render")
            })
            .collect();
        let width = shots.iter().map(|s| s.width() + 20).sum::<u32>() + 20;
        let mut sheet = Pixmap::new(width, 680).expect("sheet");
        sheet.fill(Color::from_rgba8(128, 128, 132, 255));
        let mut x = 20;
        for shot in &shots {
            sheet.draw_pixmap(
                x as i32,
                20,
                shot.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
            x += shot.width() + 20;
        }
        sheet
            .save_png(out.join(format!("{name}.png")))
            .expect("write picture");
        for id in ids {
            let format = card.doc.format(id).expect("format").name.clone();
            for problem in cards::problems(&card.doc, &mut text, card.feed, id) {
                println!("{name} {format}: {problem}");
                total += 1;
            }
        }
    }
    println!("{total} problems");
}
