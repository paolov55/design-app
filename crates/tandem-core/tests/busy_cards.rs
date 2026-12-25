//! Busy cards, adapted to other formats the way the app does it, checked for
//! what a designer would otherwise have to fix by hand. To look at them, run
//! the `busy_cards` example.

mod cards;

use tandem_core::{Command, LayerKind, Rect, Scope, Target, TextEngine};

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

/// The other layouts offered for a format break nothing the automatic one
/// keeps.
#[test]
fn every_offered_layout_is_as_sound_as_the_automatic_one() {
    let mut text = TextEngine::bundled_only();
    let mut found = Vec::new();
    for name in cards::NAMES {
        let (card, ids) = cards::adapted(name);
        for id in ids {
            let format = card.doc.format(id).expect("format").name.clone();
            let known = cards::problems(&card.doc, &mut text, card.feed, id);
            for option in card.doc.layout_options(id).into_iter().skip(1) {
                let mut doc = card.doc.clone();
                doc.arrange_format(id, option);
                for problem in cards::problems(&doc, &mut text, card.feed, id) {
                    if !known.contains(&problem) {
                        found.push(format!("{name} {format} {option:?}: {problem}"));
                    }
                }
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

/// Every platform shows a different part of a channel banner, and only the
/// middle of it on all of them.
#[test]
fn a_channel_banner_is_laid_out_in_its_window() {
    let mut text = TextEngine::bundled_only();
    let window = Rect::new(507.0, 508.0, 1546.0, 424.0);
    for name in [
        "sale",
        "event",
        "recipe",
        "location",
        "carousel",
        "prices",
        "app",
        "wide event",
    ] {
        let (mut card, _) = cards::adapted(name);
        let banner = card.doc.add_format("YouTube banner", 2560, 1440);
        for l in &card.doc.layers {
            let (Some(feed), Some(p)) = (l.placements.get(&card.feed), l.placements.get(&banner))
            else {
                continue;
            };
            let r = p.rect;
            if matches!(l.kind, LayerKind::Text) {
                assert!(
                    r.x >= window.x - 1.0
                        && r.right() <= window.right() + 1.0
                        && r.y >= window.y - 1.0
                        && r.bottom() <= window.bottom() + 1.0,
                    "{name}: {} at {r:?}",
                    l.name
                );
            }
            // What covered the whole card covers the whole banner.
            if feed.rect.w >= 1080.0 && feed.rect.h >= 1350.0 {
                assert!(
                    r.w >= 2560.0 && r.h >= 1440.0,
                    "{name}: {} at {r:?}",
                    l.name
                );
            }
        }
        let tiny: Vec<String> = cards::problems(&card.doc, &mut text, card.feed, banner)
            .into_iter()
            .filter(|p| {
                ["tiny", "lost its spot", "left its box"]
                    .iter()
                    .any(|k| p.starts_with(k))
            })
            .collect();
        assert!(tiny.is_empty(), "{name}: {tiny:?}");
    }
}
