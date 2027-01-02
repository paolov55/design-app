//! How the designer's groups count when a design is laid out in other formats.

use tandem_core::chart::{self, Chart, ChartKind};
use tandem_core::{Command, Document, FormatId, LayerId, LayerKind, Props, Rect, Scope, Target};

const WIDE: [(&str, u32, u32); 3] = [
    ("Wide", 1920, 1080),
    ("LinkedIn cover", 1584, 396),
    ("Story", 1080, 1920),
];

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
) -> LayerId {
    let props = Props {
        text: text.into(),
        font_size,
        line_height: 1.05,
        ..Props::default()
    };
    let rect = Rect::new(x, y, w, font_size);
    doc.add_layer(LayerKind::Text, feed, rect, props)
}

#[test]
fn a_price_set_in_pieces_stays_together() {
    let (mut doc, feed) = feed();
    text(&mut doc, feed, "Weekend deal", [90.0, 110.0, 900.0], 100.0);
    let pieces = [
        ("R$", [200.0, 500.0, 110.0], 70.0),
        ("49", [320.0, 480.0, 380.0], 260.0),
        (",90", [680.0, 500.0, 160.0], 90.0),
        ("each box", [680.0, 640.0, 200.0], 40.0),
    ]
    .map(|(words, r, size)| text(&mut doc, feed, words, r, size));
    doc.group_layers(&pieces).expect("groups");
    for (name, w, h) in WIDE {
        let format = doc.add_format(name, w, h);
        let at = |id: LayerId, f| doc.layer(id).expect("layer").placements[&f].clone();
        let first = (at(pieces[0], feed), at(pieces[0], format));
        let k = first.1.scale / first.0.scale;
        for &piece in &pieces[1..] {
            let (was, now) = (at(piece, feed).rect, at(piece, format).rect);
            let dx = now.x - first.1.rect.x - k * (was.x - first.0.rect.x);
            let dy = now.y - first.1.rect.y - k * (was.y - first.0.rect.y);
            assert!(dx.abs() < 2.0 && dy.abs() < 2.0, "{name}: {dx} {dy}");
        }
    }
}

/// Where a headline and the words under it go, grouped or not.
fn stacked(group: bool) -> Vec<Rect> {
    let (mut doc, feed) = feed();
    let words = [
        ("Now open on Sundays", [90.0, 200.0, 900.0], 100.0),
        (
            "From eight in the morning until two",
            [90.0, 360.0, 900.0],
            44.0,
        ),
    ]
    .map(|(words, r, size)| text(&mut doc, feed, words, r, size));
    if group {
        doc.group_layers(&words).expect("groups");
    }
    let mut placed = Vec::new();
    for (name, w, h) in WIDE {
        let format = doc.add_format(name, w, h);
        placed.extend(words.map(|id| doc.layer(id).expect("layer").placements[&format].rect));
    }
    placed
}

#[test]
fn stacked_texts_rewrap_even_when_grouped() {
    assert_eq!(stacked(true), stacked(false));
}

/// Adds a chart to a card with a headline, before or after the other formats.
/// Checks that in each it is still the drawing it is at home, and returns where
/// its parts went.
fn chart_in_every_format(formats_first: bool) -> Vec<Rect> {
    let (mut doc, feed) = feed();
    text(&mut doc, feed, "Sales are up", [90.0, 110.0, 900.0], 90.0);
    let add = |doc: &mut Document| {
        let data = chart::parse("Spring 12\nSummer 18\nAutumn 21").expect("numbers");
        let chart = Chart {
            kind: ChartKind::Donut,
            data,
            show_values: true,
            colors: Vec::new(),
            text_color: None,
        };
        let rect = Rect::new(90.0, 470.0, 900.0, 640.0);
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        Command::AddChart { chart, rect }
            .apply(doc, target)
            .expect("adds")
    };
    let mut formats = Vec::new();
    let mut made = Vec::new();
    if !formats_first {
        made = add(&mut doc);
    }
    for (name, w, h) in WIDE {
        formats.push(doc.add_format(name, w, h));
    }
    if formats_first {
        made = add(&mut doc);
    }
    let mut placed = Vec::new();
    for format in formats {
        let at = |id: LayerId, f| doc.layer(id).expect("layer").placements[&f].clone();
        let first = (at(made[0], feed), at(made[0], format));
        let k = first.1.scale / first.0.scale;
        for &part in &made[1..] {
            let (was, now) = (at(part, feed).rect, at(part, format).rect);
            let dx = now.x - first.1.rect.x - k * (was.x - first.0.rect.x);
            let dy = now.y - first.1.rect.y - k * (was.y - first.0.rect.y);
            assert!(dx.abs() < 2.0 && dy.abs() < 2.0, "{dx} {dy}");
        }
        placed.extend(made.iter().map(|&id| at(id, format).rect));
    }
    placed
}

#[test]
fn a_chart_stays_whole_in_formats_added_after_it() {
    chart_in_every_format(false);
}

#[test]
fn a_chart_added_later_gets_the_same_room_in_every_format() {
    assert_eq!(chart_in_every_format(true), chart_in_every_format(false));
}

#[test]
fn a_drawing_in_parts_stays_one_object_at_any_size() {
    // As a chart imported from PowerPoint: bars and their labels, no numbers
    // behind them, more than half the height of the design.
    let (mut doc, feed) = feed();
    text(&mut doc, feed, "Our sales", [80.0, 90.0, 900.0], 80.0);
    let mut parts = Vec::new();
    for (n, tall) in [200.0, 340.0, 460.0, 620.0].into_iter().enumerate() {
        let x = 130.0 + 220.0 * n as f32;
        let bar = Rect::new(x, 1100.0 - tall, 140.0, tall);
        parts.push(doc.add_layer(LayerKind::Rect, feed, bar, Props::default()));
        parts.push(text(&mut doc, feed, "Jan", [x, 1120.0, 140.0], 32.0));
    }
    let group = doc.group_layers(&parts).expect("groups");
    let drawing = doc.groups.iter_mut().find(|g| g.id == group);
    drawing.expect("group").solid = true;

    for (name, w, h) in WIDE {
        let format = doc.add_format(name, w, h);
        let at = |id: LayerId, f| doc.layer(id).expect("layer").placements[&f].clone();
        let first = (at(parts[0], feed), at(parts[0], format));
        let k = first.1.rect.w / first.0.rect.w;
        for &part in &parts[1..] {
            let (was, now) = (at(part, feed).rect, at(part, format).rect);
            let dx = now.x - first.1.rect.x - k * (was.x - first.0.rect.x);
            let dy = now.y - first.1.rect.y - k * (was.y - first.0.rect.y);
            assert!(dx.abs() < 2.0 && dy.abs() < 2.0, "{name}: {dx} {dy}");
        }
    }
}
