//! Text set in the middle or at the bottom of its box.

use tandem_core::render::{layer_rect, lines_rect, render_format};
use tandem_core::{
    Document, FormatId, LayerId, LayerKind, Props, Rect, Scope, TextEngine, TextValign, Value, io,
};

/// A white word in a 600 × 400 box on a black format.
fn word(valign: TextValign) -> (Document, FormatId, LayerId) {
    let mut doc = Document::default();
    let feed = doc.add_format("Feed", 1080, 1080);
    let back = Props {
        fill: [0, 0, 0, 255],
        ..Props::default()
    };
    doc.add_layer(
        LayerKind::Rect,
        feed,
        Rect::new(0.0, 0.0, 1080.0, 1080.0),
        back,
    );
    let props = Props {
        text: "OFERTA".into(),
        font_size: 60.0,
        fill: [255, 255, 255, 255],
        valign,
        ..Props::default()
    };
    let at = Rect::new(240.0, 340.0, 600.0, 400.0);
    let id = doc.add_layer(LayerKind::Text, feed, at, props);
    (doc, feed, id)
}

fn boxes(doc: &Document, format: FormatId, id: LayerId) -> (Rect, Rect) {
    let mut text = TextEngine::bundled_only();
    let layer = doc.layer(id).unwrap();
    (
        layer_rect(&mut text, layer, format).unwrap(),
        lines_rect(&mut text, layer, format).unwrap(),
    )
}

/// The first and last rows of the picture with anything white in them.
fn white_rows(doc: &Document, format: FormatId) -> (u32, u32) {
    let mut text = TextEngine::bundled_only();
    let picture = render_format(doc, format, &mut text, 1.0).unwrap();
    let width = picture.width();
    let rows: Vec<u32> = (0..picture.height())
        .filter(|&y| (0..width).any(|x| picture.pixel(x, y).unwrap().red() > 128))
        .collect();
    (rows[0], *rows.last().unwrap())
}

#[test]
fn the_lines_sit_where_the_box_says() {
    let (top, feed, id) = word(TextValign::Top);
    // A box at the top is as tall as its lines, as it has always been.
    let (area, lines) = boxes(&top, feed, id);
    assert_eq!(area, lines);
    assert_eq!((area.y, area.h.round()), (340.0, 72.0));
    let first = white_rows(&top, feed);
    for (valign, down) in [(TextValign::Middle, 164), (TextValign::Bottom, 328)] {
        let (doc, feed, id) = word(valign);
        let (area, lines) = boxes(&doc, feed, id);
        assert_eq!(area, Rect::new(240.0, 340.0, 600.0, 400.0));
        assert_eq!(lines.y - area.y, down as f32);
        let rows = white_rows(&doc, feed);
        assert_eq!((rows.0, rows.1), (first.0 + down, first.1 + down));
    }
}

#[test]
fn lines_taller_than_their_box_grow_it_away_from_where_they_sit() {
    let (mut doc, feed, id) = word(TextValign::Middle);
    let tall = Value::Text(["um"; 10].join("\n"));
    doc.set_prop(id, feed, Scope::All, tall);
    let (area, lines) = boxes(&doc, feed, id);
    assert_eq!(area, lines);
    assert_eq!(area.center(), (540.0, 540.0));
}

#[test]
fn another_format_grows_the_box_with_the_letters() {
    let (mut doc, _, id) = word(TextValign::Middle);
    let story = doc.add_format("Story", 1080, 1920);
    let (area, lines) = boxes(&doc, story, id);
    let scale = doc.layer(id).unwrap().placements[&story].scale;
    assert!((area.h - 400.0 * scale).abs() < 1.0, "{area:?} {scale}");
    assert!((area.center().1 - lines.center().1).abs() < 1.0);
    // What is added later is placed around the box, not the lines alone.
    let feed = doc.formats[0].id;
    let props = doc.layer(id).unwrap().props(feed);
    let label = doc.add_layer(
        LayerKind::Text,
        feed,
        Rect::new(240.0, 800.0, 600.0, 200.0),
        props,
    );
    let (area, _) = boxes(&doc, story, label);
    let scale = doc.layer(label).unwrap().placements[&story].scale;
    assert!((area.h - 200.0 * scale).abs() < 1.0, "{area:?} {scale}");
}

#[test]
fn only_designs_that_use_it_ask_for_a_newer_app() {
    let (top, ..) = word(TextValign::Top);
    let saved = io::to_json(&top).unwrap();
    assert!(!saved.contains("\"version\":14"), "{saved}");
    // A file from before has no such setting at all.
    let older = saved
        .replace("\"valign\":\"Top\",", "")
        .replace(",\"valign\":\"Top\"", "");
    assert!(!older.contains("valign"));
    assert_eq!(
        io::from_json(&older).unwrap(),
        io::from_json(&saved).unwrap()
    );

    let (low, feed, id) = word(TextValign::Bottom);
    let saved = io::to_json(&low).unwrap();
    let back = io::from_json(&saved).unwrap();
    assert_eq!(
        back.layer(id).unwrap().props(feed).valign,
        TextValign::Bottom
    );
    assert!(saved.contains("\"version\":14"));
}
