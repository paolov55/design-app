//! Text in other scripts: written without spaces, or from right to left.

use tandem_core::{Document, FormatId, LayerId, LayerKind, Props, Rect, TextAlign};

const WIDE: [(&str, u32, u32); 2] = [("Wide", 1920, 1080), ("Link preview", 1200, 628)];

fn feed() -> (Document, FormatId) {
    let mut doc = Document::default();
    let feed = doc.add_format("Feed", 1080, 1350);
    (doc, feed)
}

fn text(
    doc: &mut Document,
    feed: FormatId,
    text: &str,
    [x, y, w]: [f32; 3],
    font_size: f32,
    align: TextAlign,
) -> LayerId {
    let props = Props {
        text: text.into(),
        font_size,
        align,
        ..Props::default()
    };
    let rect = Rect::new(x, y, w, font_size);
    doc.add_layer(LayerKind::Text, feed, rect, props)
}

fn placed(doc: &Document, layer: LayerId, format: FormatId) -> Rect {
    doc.layer(layer).expect("layer").placements[&format].rect
}

fn type_size(doc: &Document, layer: LayerId, format: FormatId) -> f32 {
    let layer = doc.layer(layer).expect("layer");
    layer.props(format).font_size * layer.placements[&format].scale
}

#[test]
fn a_sentence_without_spaces_stays_readable() {
    let (mut doc, feed) = feed();
    let sentence = "团队把一份凌乱的需求变成了让我们骄傲的发布。每一种尺寸看起来都像是专门设计的。";
    let quote = text(
        &mut doc,
        feed,
        sentence,
        [100.0, 400.0, 880.0],
        60.0,
        TextAlign::Left,
    );
    for (name, w, h) in WIDE {
        let format = doc.add_format(name, w, h);
        let size = type_size(&doc, quote, format);
        // Against the shorter side, as large as in the feed or nearly.
        let was = 60.0 * w.min(h) as f32 / 1080.0;
        assert!(size >= 0.8 * was, "{name}: {size} of {was}");
    }
}

#[test]
fn a_right_to_left_headline_takes_the_right_column() {
    let (mut doc, feed) = feed();
    let title = text(
        &mut doc,
        feed,
        "قائمة الأسعار",
        [90.0, 120.0, 900.0],
        110.0,
        TextAlign::Center,
    );
    let items = ["قص الشعر", "تهذيب اللحية", "قص للأطفال", "صبغة"];
    let rows: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let y = 420.0 + 180.0 * i as f32;
            text(
                &mut doc,
                feed,
                name,
                [330.0, y, 660.0],
                48.0,
                TextAlign::Right,
            )
        })
        .collect();
    let format = doc.add_format("Wide", 1920, 1080);
    let title = placed(&doc, title, format);
    for row in rows {
        let row = placed(&doc, row, format);
        assert!(row.right() < title.x, "{row:?} {title:?}");
    }
}
