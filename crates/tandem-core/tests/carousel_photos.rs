//! Photos behind the words of a carousel are dealt with slide by slide.

use tandem_core::props::Props;
use tandem_core::{Asset, Document, LayerKind, LayoutOption, Rect};
use tiny_skia::{Color, Pixmap};

#[test]
fn each_slide_s_photo_is_shaded_behind_its_own_words() {
    let mut doc = Document::default();
    let feed = doc.add_format("Feed", 2160, 1350);
    let mut layers = Vec::new();
    for slide in 0..2 {
        let x = 1080.0 * slide as f32;
        let mut pixels = Pixmap::new(108, 135).unwrap();
        pixels.fill(Color::from_rgba8(150, 180, 200, 255));
        let photo = Asset::decode("photo.png", pixels.encode_png().unwrap()).unwrap();
        let props = Props {
            asset: Some(doc.add_asset(photo)),
            ..Props::default()
        };
        let rect = Rect::new(x, 0.0, 1080.0, 1350.0);
        let photo = doc.add_layer(LayerKind::Image, feed, rect, props);
        let props = Props {
            text: "Calm studios".into(),
            font_size: 90.0,
            fill: [20, 20, 25, 255],
            ..Props::default()
        };
        let rect = Rect::new(x + 80.0, 1000.0, 900.0, 120.0);
        let words = doc.add_layer(LayerKind::Text, feed, rect, props);
        layers.push((photo, words));
    }
    let square = doc.add_format("Square", 2160, 1080);
    doc.arrange_format(square, LayoutOption::PictureBehind);

    for (photo, words) in layers {
        let words = doc.layer(words).unwrap().props(square);
        assert_eq!(words.fill, [255, 255, 255, 255]);
        let photo = doc.layer(photo).unwrap().props(square);
        assert_eq!(photo.effects.len(), 1);
    }
}
