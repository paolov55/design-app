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
