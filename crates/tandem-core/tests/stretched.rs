//! A picture or shape stretched over a whole format covers the others too.

use tandem_core::props::Props;
use tandem_core::{Asset, Command, Document, LayerKind, Rect, Scope, Target};
use tiny_skia::{Color, Pixmap};

fn post() -> (Document, Vec<u64>) {
    let mut doc = Document::default();
    let formats = vec![
        doc.add_format("Feed", 1080, 1350),
        doc.add_format("Story", 1080, 1920),
        doc.add_format("Square", 1080, 1080),
        doc.add_format("LinkedIn post", 1200, 627),
    ];
    (doc, formats)
}

fn photo(doc: &mut Document) -> Props {
    let mut pixels = Pixmap::new(108, 135).unwrap();
    pixels.fill(Color::from_rgba8(150, 180, 200, 255));
    let photo = Asset::decode("photo.png", pixels.encode_png().unwrap()).unwrap();
    Props {
        asset: Some(doc.add_asset(photo)),
        ..Props::default()
    }
}

fn resize(doc: &mut Document, id: u64, format: u64, scope: Scope, rect: Rect) {
    Command::SetRect { id, rect }
        .apply(doc, Target { format, scope })
        .unwrap();
}

fn short_of(doc: &Document, id: u64) -> Vec<String> {
    let placed = &doc.layer(id).unwrap().placements;
    (doc.formats.iter())
        .filter(|f| {
            let r = placed[&f.id].rect;
            let (w, h) = f.size();
            r.x > 0.5 || r.y > 0.5 || r.right() < w - 0.5 || r.bottom() < h - 0.5
        })
        .map(|f| f.name.clone())
        .collect()
}

#[test]
fn a_layer_stretched_over_one_format_covers_the_others() {
    for kind in [LayerKind::Image, LayerKind::Rect] {
        let (mut doc, formats) = post();
        let props = match kind {
            LayerKind::Image => photo(&mut doc),
            _ => Props::default(),
        };
        // As a pasted photo lands: at 80% of the format.
        let rect = Rect::new(108.0, 135.0, 864.0, 1080.0);
        let id = doc.add_layer(kind, formats[0], rect, props);
        assert_eq!(short_of(&doc, id).len(), 4);
        let words = Props {
            text: "Promoção de verão".into(),
            font_size: 64.0,
            ..Props::default()
        };
        let headline = Rect::new(600.0, 260.0, 480.0, 80.0);
        doc.add_layer(LayerKind::Text, formats[0], headline, words);

        let over = Rect::new(-2.0, -3.0, 1085.0, 1356.0);
        resize(&mut doc, id, formats[0], Scope::All, over);
        assert_eq!(short_of(&doc, id), Vec::<String>::new(), "{kind:?}");
    }
}

#[test]
fn a_smaller_resize_and_formats_arranged_by_hand_are_left_as_they_were() {
    let (mut doc, formats) = post();
    let props = photo(&mut doc);
    let rect = Rect::new(108.0, 135.0, 864.0, 1080.0);
    let id = doc.add_layer(LayerKind::Image, formats[0], rect, props);
    let story = formats[1];
    let own = Rect::new(40.0, 50.0, 400.0, 500.0);
    resize(&mut doc, id, story, Scope::Format, own);

    // Still short of the Feed: the others only take the change of size.
    let linkedin = formats[3];
    let was = doc.layer(id).unwrap().placements[&linkedin].rect;
    let wider = Rect::new(54.0, 135.0, 972.0, 1080.0);
    resize(&mut doc, id, formats[0], Scope::All, wider);
    let is = doc.layer(id).unwrap().placements[&linkedin].rect;
    assert!((is.w - was.w * 972.0 / 864.0).abs() < 0.5, "{was:?} {is:?}");
    assert!((is.h - was.h).abs() < 0.5, "{was:?} {is:?}");

    resize(
        &mut doc,
        id,
        formats[0],
        Scope::All,
        Rect::new(0.0, 0.0, 1080.0, 1350.0),
    );
    assert_eq!(doc.layer(id).unwrap().placements[&story].rect, own);
    assert_eq!(short_of(&doc, id), ["Story"]);
}

#[test]
fn a_photo_stretched_over_a_slide_covers_that_slide_elsewhere() {
    let mut doc = Document::default();
    let feed = doc.add_format("Feed", 2160, 1350);
    let tall = doc.add_format("Tall", 2160, 1920);
    let props = photo(&mut doc);
    let rect = Rect::new(1188.0, 135.0, 864.0, 1080.0);
    let id = doc.add_layer(LayerKind::Image, feed, rect, props);

    let slide = Rect::new(1080.0, 0.0, 1080.0, 1350.0);
    resize(&mut doc, id, feed, Scope::All, slide);
    let r = doc.layer(id).unwrap().placements[&tall].rect;
    assert!(r.x <= 1080.5 && r.right() >= 2159.5, "{r:?}");
    assert!(r.y <= 0.5 && r.bottom() >= 1919.5, "{r:?}");
}
