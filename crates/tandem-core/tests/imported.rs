//! Designs as other software hands them over: words flattened to pixels or
//! turned into outlines, in tight boxes and with no groups.

use tandem_core::vector_tools::{Anchor, Path, Point, Subpath};
use tandem_core::{Asset, Document, FormatId, LayerId, LayerKind, Props, Rect};
use tiny_skia::{Color, Paint, Pixmap, Transform};

const WIDE: [(&str, u32, u32); 3] = [
    ("Wide", 1920, 1080),
    ("Link preview", 1200, 628),
    ("Square", 1080, 1080),
];

fn feed() -> (Document, FormatId) {
    let mut doc = Document::default();
    let feed = doc.add_format("Feed", 1080, 1350);
    (doc, feed)
}

fn placed(doc: &Document, layer: LayerId, format: FormatId) -> Rect {
    doc.layer(layer).expect("layer").placements[&format].rect
}

/// Upright bars with gaps between them, as letters are.
fn lettering_picture(doc: &mut Document, w: u32, h: u32) -> u64 {
    let mut pixmap = Pixmap::new(w, h).expect("size");
    let mut paint = Paint::default();
    paint.set_color(Color::WHITE);
    for x in (0..w).step_by(40) {
        let bar = tiny_skia::Rect::from_xywh(x as f32, 0.0, 16.0, h as f32).expect("bar");
        pixmap.fill_rect(bar, &paint, Transform::identity(), None);
    }
    let data = pixmap.encode_png().expect("encodes");
    doc.add_asset(Asset::decode("words.png", data).expect("decodes"))
}

#[test]
fn a_flattened_headline_is_never_cropped() {
    let (mut doc, feed) = feed();
    let asset = lettering_picture(&mut doc, 800, 200);
    let headline = doc.add_layer(
        LayerKind::Image,
        feed,
        Rect::new(80.0, 180.0, 800.0, 200.0),
        Props {
            asset: Some(asset),
            ..Props::default()
        },
    );
    for (name, w, h) in WIDE.into_iter().chain([("Story", 1080, 1920)]) {
        let format = doc.add_format(name, w, h);
        let r = placed(&doc, headline, format);
        assert!((r.w / r.h - 4.0).abs() < 0.05, "{name}: {r:?}");
    }
}

/// A word turned into outlines: several shapes in one path.
fn outlined() -> Props {
    let letter = |x: f64| {
        let corners = [(x, 0.0), (x + 0.2, 0.0), (x + 0.2, 1.0), (x, 1.0)];
        let anchors = corners.map(|(x, y)| Anchor::corner(Point::new(x, y)));
        Subpath::new(anchors.to_vec(), true)
    };
    Props {
        outline: Some(Path::new([0.0, 0.25, 0.5, 0.75].map(letter).to_vec())),
        ..Props::default()
    }
}

#[test]
fn an_outlined_price_list_keeps_its_rows() {
    let (mut doc, feed) = feed();
    let mut add = |kind, r: Rect, props| doc.add_layer(kind, feed, r, props);
    add(
        LayerKind::Path,
        Rect::new(230.0, 100.0, 620.0, 70.0),
        outlined(),
    );
    let rows: Vec<_> = (0..6)
        .map(|i| {
            let y = 330.0 + i as f32 * 110.0;
            let dish = add(
                LayerKind::Path,
                Rect::new(100.0, y, 390.0, 38.0),
                outlined(),
            );
            let price = add(LayerKind::Path, Rect::new(885.0, y, 92.0, 33.0), outlined());
            add(
                LayerKind::Rect,
                Rect::new(100.0, y + 70.0, 880.0, 2.0),
                Props::default(),
            );
            (dish, price)
        })
        .collect();
    for (name, w, h) in WIDE {
        let format = doc.add_format(name, w, h);
        for &(dish, price) in &rows {
            let (a, b) = (placed(&doc, dish, format), placed(&doc, price, format));
            assert!(
                (a.y - b.y).abs() < 0.5 * a.h && a.right() < b.x,
                "{name}: {a:?} {b:?}"
            );
        }
    }
}

/// A flat picture cut to a shape, as a flattened file keeps a drawn one.
fn cut_out(doc: &mut Document, w: u32, h: u32, color: Color) -> u64 {
    let mut pixmap = Pixmap::new(w, h).expect("size");
    let mut paint = Paint::default();
    paint.set_color(color);
    let oval = tiny_skia::Rect::from_xywh(0.0, 0.0, w as f32, h as f32)
        .and_then(tiny_skia::PathBuilder::from_oval)
        .expect("oval");
    pixmap.fill_path(
        &oval,
        &paint,
        tiny_skia::FillRule::Winding,
        Transform::identity(),
        None,
    );
    let data = pixmap.encode_png().expect("encodes");
    doc.add_asset(Asset::decode("part.png", data).expect("decodes"))
}

fn picture(doc: &mut Document, feed: FormatId, r: Rect, color: Color) -> LayerId {
    let asset = cut_out(doc, r.w as u32, r.h as u32, color);
    let props = Props {
        asset: Some(asset),
        ..Props::default()
    };
    doc.add_layer(LayerKind::Image, feed, r, props)
}

#[test]
fn a_drawing_in_pieces_stays_whole() {
    let (mut doc, feed) = feed();
    let body = Rect::new(390.0, 600.0, 300.0, 260.0);
    let handle = Rect::new(660.0, 660.0, 130.0, 130.0);
    let steam = Rect::new(500.0, 470.0, 40.0, 120.0);
    let parts = [body, handle, steam].map(|r| picture(&mut doc, feed, r, Color::WHITE));
    for (name, w, h) in WIDE.into_iter().chain([("Story", 1080, 1920)]) {
        let format = doc.add_format(name, w, h);
        let [b, a, s] = parts.map(|p| placed(&doc, p, format));
        let scale = b.w / body.w;
        for (now, was) in [(a, handle), (s, steam)] {
            assert!(
                (now.x - b.x - (was.x - body.x) * scale).abs() < 2.0
                    && (now.y - b.y - (was.y - body.y) * scale).abs() < 2.0,
                "{name}: {now:?} next to {b:?}"
            );
        }
    }
}

#[test]
fn a_circle_running_off_the_canvas_does_not_push_the_words_aside() {
    let (mut doc, feed) = feed();
    let ground = Color::from_rgba8(40, 90, 80, 255);
    // Only what is inside the canvas is kept: the circle's right side is flat.
    picture(
        &mut doc,
        feed,
        Rect::new(610.0, 250.0, 470.0, 660.0),
        ground,
    );
    let white = Color::WHITE;
    for r in [
        Rect::new(468.0, 500.0, 24.0, 125.0),
        Rect::new(550.0, 500.0, 24.0, 125.0),
        Rect::new(633.0, 703.0, 184.0, 184.0),
        Rect::new(340.0, 680.0, 360.0, 270.0),
    ] {
        picture(&mut doc, feed, r, white);
    }
    let title = doc.add_layer(
        LayerKind::Text,
        feed,
        Rect::new(277.0, 110.0, 525.0, 294.0),
        Props {
            text: "Winter\nBlend".into(),
            font_size: 122.0,
            align: tandem_core::TextAlign::Center,
            ..Props::default()
        },
    );
    let button = Rect::new(315.0, 1120.0, 450.0, 118.0);
    doc.add_layer(LayerKind::Rect, feed, button, Props::default());
    for (name, w, h) in [("Story", 1080, 1920), ("Square", 1080, 1080)] {
        let format = doc.add_format(name, w, h);
        let r = placed(&doc, title, format);
        assert!((r.x + r.w / 2.0 - 540.0).abs() < 40.0, "{name}: {r:?}");
    }
}
