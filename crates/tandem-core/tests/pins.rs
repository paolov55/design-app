//! A pin on a photo stays on the same part of the picture in other formats,
//! also when the photo was positioned by hand.

use tandem_core::{Asset, Document, LayerKind, Props, Rect};
use tiny_skia::{Color, Pixmap};

#[test]
fn a_pin_follows_a_photo_positioned_by_hand() {
    let mut pixmap = Pixmap::new(2000, 800).expect("size");
    pixmap.fill(Color::from_rgba8(90, 120, 90, 255));
    let mut doc = Document::default();
    let feed = doc.add_format("Feed", 1080, 1350);
    let data = pixmap.encode_png().expect("encodes");
    let asset = doc.add_asset(Asset::decode("map.png", data).expect("decodes"));
    let photo = Props {
        asset: Some(asset),
        // Looking at the right-hand end of a picture much wider than its frame.
        focus: [1.0, 0.5],
        ..Props::default()
    };
    let map = Rect::new(0.0, 0.0, 1080.0, 800.0);
    doc.add_layer(LayerKind::Image, feed, map, photo);
    let dot = Rect::new(700.0, 300.0, 60.0, 60.0);
    let pin = doc.add_layer(LayerKind::Ellipse, feed, dot, Props::default());
    doc.add_layer(
        LayerKind::Text,
        feed,
        Rect::new(80.0, 900.0, 900.0, 80.0),
        Props {
            text: "We have moved".into(),
            font_size: 80.0,
            ..Props::default()
        },
    );
    let story = doc.add_format("Story", 1080, 1920);

    // The picture's own x under the middle of the pin, frame by frame.
    let at = |doc: &Document, format| {
        let layer = |i: usize| doc.layers[i].placements[&format].rect;
        let (frame, dot) = (layer(0), &doc.layer(pin).expect("pin").placements[&format]);
        let cover = (frame.w / 2000.0).max(frame.h / 800.0);
        let shown = frame.w / cover;
        let left = 2000.0 - shown;
        left + (dot.rect.x + dot.rect.w / 2.0 - frame.x) / frame.w * shown
    };
    let (was, now) = (at(&doc, feed), at(&doc, story));
    assert!(
        (was - now).abs() < 40.0,
        "pin moved from {was:.0} to {now:.0}"
    );
}
