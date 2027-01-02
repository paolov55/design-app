//! Busy cards, adapted to other formats the way the app does it, checked for
//! what a designer would otherwise have to fix by hand. To look at them, run
//! the `busy_cards` example.

mod cards;

use tandem_core::props::{Props, TextWrap, Value};
use tandem_core::{Command, LayerKind, LayoutOption, Rect, Scope, Target, TextEngine};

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

/// With the photo behind them, dark words turn light and the photo is shaded,
/// in that format only and only while that layout is chosen.
#[test]
fn words_over_a_photo_are_made_readable() {
    let (card, ids) = cards::adapted("recipe");
    let story = ids[0];
    let mut doc = card.doc;
    let id = |doc: &tandem_core::Document, kind: LayerKind| {
        let dark = |c: [u8; 4]| c[..3].iter().map(|&v| u32::from(v)).sum::<u32>() < 200;
        doc.layers
            .iter()
            .find(|l| l.kind == kind && (kind != LayerKind::Text || dark(l.props(story).fill)))
            .expect("layer")
            .id
    };
    let (words, photo) = (id(&doc, LayerKind::Text), id(&doc, LayerKind::Image));
    let look = |doc: &tandem_core::Document, format| {
        let fill = doc.layer(words).expect("words").props(format).fill;
        let effects = doc.layer(photo).expect("photo").props(format).effects;
        (fill, effects.len())
    };
    let before = look(&doc, story);
    assert!(
        doc.layout_options(story)
            .contains(&LayoutOption::PictureBehind)
    );

    doc.arrange_format(story, LayoutOption::PictureBehind);
    assert_eq!(look(&doc, story), ([255, 255, 255, 255], before.1 + 1));
    assert_eq!(look(&doc, card.feed), before);

    // What the person sets for the format stays on top, also after a resize.
    let target = Target {
        format: story,
        scope: Scope::Format,
    };
    let gold = [242, 184, 75, 255];
    Command::Set {
        id: words,
        value: Value::Fill(gold),
    }
    .apply(&mut doc, target)
    .expect("colour");
    doc.resize_format(story, 1080, 1800);
    assert_eq!(look(&doc, story), (gold, before.1 + 1));

    let copy = doc.duplicate_format(story).expect("copy");
    assert_eq!(
        doc.format(copy).expect("copy").arrangement,
        LayoutOption::PictureBehind
    );

    doc.arrange_format(story, LayoutOption::Automatic);
    assert_eq!(look(&doc, story), (gold, before.1));
}

/// A dark button would be lost on the shade, so it swaps colours with its words.
#[test]
fn a_dark_button_turns_light_on_the_shaded_photo() {
    let (card, ids) = cards::adapted("recipe");
    let story = ids[0];
    let mut doc = card.doc;
    let (ink, white) = ([25, 25, 30, 255], [255, 255, 255, 255]);
    let mut add = |kind, rect, fill, text: &str| {
        let props = Props {
            fill,
            text: text.into(),
            font_size: 34.0,
            ..Props::default()
        };
        doc.add_layer(kind, card.feed, rect, props)
    };
    let pill = Rect::new(80.0, 1220.0, 300.0, 80.0);
    let button = add(LayerKind::Rect, pill, ink, "");
    let label = Rect::new(130.0, 1240.0, 200.0, 34.0);
    let words = add(LayerKind::Text, label, white, "Get tickets");

    doc.arrange_format(story, LayoutOption::PictureBehind);
    let fill = |id, format| doc.layer(id).expect("layer").props(format).fill;
    assert_eq!((fill(button, story), fill(words, story)), (white, ink));
    assert_eq!(
        (fill(button, card.feed), fill(words, card.feed)),
        (ink, white)
    );
}

/// Laying words over what a photo is of would hide it, so that is not offered.
#[test]
fn a_photo_is_not_offered_behind_words_that_would_hide_its_subject() {
    let (card, ids) = cards::adapted("recipe");
    let story = ids[0];
    let mut doc = card.doc;
    let photo = doc
        .layers
        .iter()
        .find(|l| l.kind == LayerKind::Image)
        .expect("photo")
        .id;
    let offered = |doc: &tandem_core::Document| {
        doc.layout_options(story)
            .contains(&LayoutOption::PictureBehind)
    };
    assert!(offered(&doc));

    // A focus below the middle says the subject is where the words go.
    let target = Target {
        format: card.feed,
        scope: Scope::All,
    };
    Command::Set {
        id: photo,
        value: Value::Focus([0.5, 0.6]),
    }
    .apply(&mut doc, target)
    .expect("focus");
    assert!(!offered(&doc));
}

/// A photo that pushes words aside must not do so from behind them, and what a
/// format keeps clear of is up to date as soon as its layout is chosen.
#[test]
fn a_wrapping_photo_laid_behind_lets_the_words_over_it() {
    let (card, ids) = cards::adapted("recipe");
    let story = ids[0];
    let mut doc = card.doc;
    let photo = doc
        .layers
        .iter()
        .find(|l| l.kind == LayerKind::Image)
        .expect("photo")
        .id;
    let target = Target {
        format: card.feed,
        scope: Scope::All,
    };
    let wrap = TextWrap {
        on: true,
        gap: 24.0,
    };
    Command::Set {
        id: photo,
        value: Value::Wrap(wrap),
    }
    .apply(&mut doc, target)
    .expect("wraps");
    doc.arrange_format(story, LayoutOption::PictureBehind);
    let words_wrap = |doc: &tandem_core::Document| {
        doc.layers
            .iter()
            .filter(|l| l.kind == LayerKind::Text)
            .any(|l| !l.placements[&story].around.is_empty())
    };
    assert!(!doc.layer(photo).expect("photo").props(story).wrap.on);
    assert!(!words_wrap(&doc));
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

/// A bottom panel turned into a tall side panel has far more height than its
/// words need. They do not all stick to the top of it.
#[test]
fn words_in_a_tall_side_panel_are_not_left_at_the_top() {
    let (card, ids) = cards::adapted("location");
    let format = |id| card.doc.format(id).expect("format");
    let wide = *ids
        .iter()
        .find(|&&id| format(id).name == "Wide")
        .expect("wide");
    let title = card
        .doc
        .layers
        .iter()
        .find(|l| l.name == "Title")
        .expect("title");
    let y = title.placements[&wide].rect.y;
    assert!(y > 0.22 * 1080.0 && y < 0.4 * 1080.0, "{y}");
}
