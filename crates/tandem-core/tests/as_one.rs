//! Layers that are read together stay together in every format, as when each
//! word of an imported file arrives as a layer of its own.

use tandem_core::props::Props;
use tandem_core::{Command, Document, FormatId, LayerId, LayerKind, Rect, Scope, Target};

const SIZES: [(&str, u32, u32); 6] = [
    ("Story", 1080, 1920),
    ("Feed", 1080, 1350),
    ("LinkedIn post", 1200, 627),
    ("Wide", 3000, 600),
    ("Tall", 600, 2400),
    ("Widescreen", 1920, 1080),
];

struct Card {
    doc: Document,
    home: FormatId,
    headline: [LayerId; 2],
    prices: [LayerId; 2],
    bullets: Vec<[LayerId; 2]>,
}

fn words(doc: &mut Document, home: FormatId, text: &str, size: f32, rect: Rect) -> LayerId {
    let props = Props {
        text: text.into(),
        font_size: size,
        ..Props::default()
    };
    doc.add_layer(LayerKind::Text, home, rect, props)
}

/// A product card of separate layers, made square.
fn card() -> Card {
    let mut doc = Document::default();
    let home = doc.add_format("Square", 1080, 1080);
    let headline = [
        words(
            &mut doc,
            home,
            "Breakfast",
            100.0,
            Rect::new(72.0, 150.0, 560.0, 120.0),
        ),
        words(
            &mut doc,
            home,
            "bowl set",
            100.0,
            Rect::new(72.0, 260.0, 520.0, 120.0),
        ),
    ];
    let prices = [
        words(
            &mut doc,
            home,
            "€48",
            72.0,
            Rect::new(72.0, 440.0, 170.0, 86.0),
        ),
        words(
            &mut doc,
            home,
            "€64",
            40.0,
            Rect::new(234.0, 470.0, 95.0, 48.0),
        ),
    ];
    let bullets = ["Hand thrown stoneware", "Dishwasher safe", "Set of four"]
        .iter()
        .enumerate()
        .map(|(n, line)| {
            let y = 600.0 + 56.0 * n as f32;
            let dot = Rect::new(72.0, y + 12.0, 16.0, 16.0);
            [
                doc.add_layer(LayerKind::Ellipse, home, dot, Props::default()),
                words(&mut doc, home, line, 32.0, Rect::new(106.0, y, 440.0, 40.0)),
            ]
        })
        .collect();
    Card {
        doc,
        home,
        headline,
        prices,
        bullets,
    }
}

fn rect(doc: &Document, id: LayerId, format: FormatId) -> Rect {
    doc.layer(id).unwrap().placements[&format].rect
}

impl Card {
    fn broken(&self, format: FormatId) -> Vec<String> {
        let mut out = Vec::new();
        let at = |id| rect(&self.doc, id, format);
        let [first, next] = self.headline.map(at);
        if (first.x - next.x).abs() > 2.0 || (next.y - first.bottom()).abs() > 0.2 * first.h {
            out.push(format!("headline: {first:?} {next:?}"));
        }
        let [now, was] = self.prices.map(at);
        let gap = was.x - now.right();
        if gap.abs() > 0.2 * now.h || was.y > now.bottom() || was.bottom() < now.y {
            out.push(format!("prices: {now:?} {was:?}"));
        }
        for pair in &self.bullets {
            let [dot, line] = pair.map(at);
            let middle = dot.y + dot.h / 2.0;
            let level = middle > line.y && middle < line.bottom();
            if !level || !(0.0..=2.0 * dot.w).contains(&(line.x - dot.right())) {
                out.push(format!("bullet: {dot:?} {line:?}"));
            }
        }
        out
    }
}

#[test]
fn lines_prices_and_bullets_stay_together_in_new_formats() {
    let mut card = card();
    for (name, w, h) in SIZES {
        let id = card.doc.add_format(name, w, h);
        assert_eq!(card.broken(id), Vec::<String>::new(), "{name}");
    }
}

#[test]
fn prices_stay_on_one_line_when_a_format_arranged_by_hand_is_resized() {
    let mut card = card();
    let story = card.doc.add_format("Story", 1080, 1920);
    assert_ne!(story, card.home);
    // Set by hand a third of the way down, their middles on either side of it.
    for (id, by_hand) in card.prices.into_iter().zip([
        Rect::new(72.0, 596.0, 170.0, 86.0),
        Rect::new(234.0, 626.0, 95.0, 48.0),
    ]) {
        let there = Target {
            format: story,
            scope: Scope::Format,
        };
        Command::SetRect { id, rect: by_hand }
            .apply(&mut card.doc, there)
            .unwrap();
    }
    for (w, h) in [(1080, 2340), (1080, 1350), (600, 2400)] {
        card.doc.resize_format(story, w, h);
        let [now, was] = card.prices.map(|id| rect(&card.doc, id, story));
        assert!(
            was.y < now.bottom() && was.bottom() > now.y,
            "{w}x{h}: {now:?} {was:?}"
        );
    }
}
