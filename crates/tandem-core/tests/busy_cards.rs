//! Busy cards, adapted to other formats the way the app does it, checked for
//! what a designer would otherwise have to fix by hand. To look at them, run
//! the `busy_cards` example.

mod cards;

use tandem_core::{Command, Rect, Scope, Target, TextEngine};

#[test]
fn busy_cards_adapt_without_problems() {
    let mut text = TextEngine::bundled_only();
    let mut found = Vec::new();
    for name in cards::NAMES {
        let (card, ids) = cards::adapted(name);
        for id in ids {
            let format = card.doc.format(id).expect("format").name.clone();
            for problem in cards::problems(&card.doc, &mut text, card.feed, id) {
                found.push(format!("{name} {format}: {problem}"));
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn a_hand_placed_layer_stays_where_it_is() {
    let (card, ids) = cards::adapted("event");
    let story = ids[0];
    // The first format added to a feed card is the story.
    assert_eq!(card.doc.format(story).expect("story").name, "Story");
    let speaker = card
        .doc
        .layers
        .iter()
        .find(|l| l.name == "Speaker")
        .expect("speaker")
        .id;
    let mut doc = card.doc;
    let moved = Rect::new(600.0, 1300.0, 300.0, 200.0);
    let target = Target {
        format: story,
        scope: Scope::Format,
    };
    let command = Command::SetRect {
        id: speaker,
        rect: moved,
    };
    command.apply(&mut doc, target).expect("moves");
    doc.add_format("Portrait", 1080, 1440);
    doc.add_layer(
        tandem_core::LayerKind::Rect,
        card.feed,
        Rect::new(900.0, 900.0, 80.0, 80.0),
        tandem_core::Props::default(),
    );
    assert_eq!(
        doc.layer(speaker).expect("speaker").placements[&story].rect,
        moved
    );
}
