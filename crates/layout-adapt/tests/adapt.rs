use layout_adapt::*;

fn text(id: &str, rect: Rect, content: &str, size: f32) -> Element {
    let mut t = TextSpec::new(content, size);
    t.align = TextAlign::Center;
    Element::new(id, rect, ElementKind::Text(t))
}

fn image(id: &str, rect: Rect) -> Element {
    Element::new(id, rect, ElementKind::Image(ImageSpec::default()))
}

/// Logo, headline, product photo and a button with its label.
fn promo() -> Design {
    Design {
        format: presets::instagram_post(),
        elements: vec![
            Element::new(
                "bg",
                Rect::new(0.0, 0.0, 1080.0, 1350.0),
                ElementKind::Shape,
            ),
            Element::new(
                "logo",
                Rect::new(80.0, 80.0, 200.0, 70.0),
                ElementKind::Logo,
            ),
            text(
                "title",
                Rect::new(80.0, 220.0, 920.0, 230.0),
                "Summer sale starts today",
                96.0,
            ),
            image("product", Rect::new(80.0, 500.0, 920.0, 560.0)),
            Element::new(
                "button",
                Rect::new(340.0, 1120.0, 400.0, 110.0),
                ElementKind::Shape,
            ),
            text(
                "cta",
                Rect::new(390.0, 1151.0, 300.0, 48.0),
                "Shop now",
                40.0,
            ),
        ],
    }
}

/// Photo across the top, copy underneath.
fn panel() -> Design {
    Design {
        format: presets::instagram_post(),
        elements: vec![
            Element::new(
                "bg",
                Rect::new(0.0, 0.0, 1080.0, 1350.0),
                ElementKind::Shape,
            ),
            image("hero", Rect::new(0.0, 0.0, 1080.0, 760.0)),
            text(
                "kicker",
                Rect::new(90.0, 830.0, 900.0, 43.0),
                "NEW COLLECTION",
                36.0,
            ),
            text(
                "title",
                Rect::new(90.0, 895.0, 900.0, 200.0),
                "Made for slow mornings",
                84.0,
            ),
            text(
                "body",
                Rect::new(140.0, 1130.0, 800.0, 96.0),
                "Soft linen pieces in five warm colours, out this Friday.",
                34.0,
            ),
        ],
    }
}

fn rect(a: &Adaptation, id: &str) -> Rect {
    a.placement(id).unwrap().rect
}

fn inside(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x - 1.0
        && inner.y >= outer.y - 1.0
        && inner.right() <= outer.right() + 1.0
        && inner.bottom() <= outer.bottom() + 1.0
}

#[test]
fn same_shape_under_another_id_keeps_the_layout() {
    for design in [promo(), panel()] {
        // A tiny safe inset that changes nothing forces the full engine to run.
        let mut f = design.format.clone();
        f.id = "copy".into();
        f.safe = Insets::new(0.1, 0.0, 0.0, 0.0);
        let a = adapt(&design, &f);
        assert_ne!(a.arrangement, Arrangement::Original);
        for (e, p) in design.elements.iter().zip(&a.placements) {
            let (r, s) = (e.rect, p.rect);
            let off = (r.x - s.x)
                .abs()
                .max((r.y - s.y).abs())
                .max((r.w - s.w).abs())
                .max((r.h - s.h).abs());
            assert!(off < 1.5, "{}: {r:?} became {s:?}", e.id);
        }
        assert!(a.warnings.is_empty(), "{:?}", a.warnings);
    }
}

#[test]
fn every_preset_gives_a_clean_layout() {
    for design in [promo(), panel()] {
        for f in presets::all() {
            let a = adapt(&design, &f);
            assert_eq!(a.placements.len(), design.elements.len());
            for (e, p) in design.elements.iter().zip(&a.placements) {
                let r = p.rect;
                assert!(
                    [r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()) && r.w > 0.0 && r.h > 0.0,
                    "{} {}: {r:?}",
                    f.id,
                    e.id
                );
                assert!(
                    inside(f.canvas(), r),
                    "{} {}: {r:?} leaves the canvas",
                    f.id,
                    e.id
                );
                if let Some(c) = p.crop {
                    assert!(
                        inside(Rect::new(0.0, 0.0, 1.0, 1.0), c),
                        "{} {}: {c:?}",
                        f.id,
                        e.id
                    );
                }
            }
            let bad: Vec<_> = a
                .warnings
                .iter()
                .filter(|w| !matches!(w, Warning::TextAtMinimumSize { .. }))
                .collect();
            assert!(bad.is_empty(), "{}: {bad:?}", f.id);
        }
    }
}

#[test]
fn story_keeps_copy_clear_of_platform_ui() {
    for f in [
        presets::instagram_story(),
        presets::meta_story_ad(),
        presets::tiktok(),
    ] {
        let a = adapt(&promo(), &f);
        assert_eq!(a.arrangement, Arrangement::Stack);
        assert_eq!(rect(&a, "bg"), f.canvas());
        for id in ["logo", "title", "cta", "button"] {
            assert!(inside(f.safe_rect(), rect(&a, id)), "{} {id}", f.id);
        }
        assert!(rect(&a, "logo").bottom() <= rect(&a, "title").y);
        assert!(rect(&a, "title").bottom() <= rect(&a, "product").y);
        assert!(rect(&a, "product").bottom() <= rect(&a, "button").y);
        assert!(
            inside(rect(&a, "button"), rect(&a, "cta")),
            "label stays on its button"
        );
    }
}

#[test]
fn landscape_splits_picture_and_copy() {
    let a = adapt(&promo(), &presets::facebook_post());
    assert_eq!(a.arrangement, Arrangement::Split);
    let photo = rect(&a, "product");
    assert!(photo.right() < rect(&a, "title").x);
    assert!(rect(&a, "title").bottom() < rect(&a, "button").y);
}

#[test]
fn photo_panel_stays_full_bleed_and_turns_sideways() {
    let story = adapt(&panel(), &presets::instagram_story());
    let hero = rect(&story, "hero");
    assert_eq!((hero.x, hero.y, hero.w), (0.0, 0.0, 1080.0));
    assert!(rect(&story, "kicker").y >= hero.bottom());

    let f = presets::x_post();
    let wide = adapt(&panel(), &f);
    let hero = rect(&wide, "hero");
    assert_eq!((hero.x, hero.y, hero.h), (0.0, 0.0, f.height));
    assert!(rect(&wide, "title").x >= hero.right());
}

#[test]
fn landscape_design_stacks_in_a_story() {
    let design = Design {
        format: presets::facebook_post(),
        elements: vec![
            image("photo", Rect::new(60.0, 60.0, 520.0, 510.0)),
            text(
                "title",
                Rect::new(640.0, 180.0, 500.0, 160.0),
                "Weekend workshop",
                64.0,
            ),
            text(
                "date",
                Rect::new(640.0, 380.0, 500.0, 50.0),
                "Saturday at ten",
                36.0,
            ),
        ],
    };
    let f = presets::instagram_story();
    let a = adapt(&design, &f);
    assert!(
        rect(&a, "photo").bottom() <= rect(&a, "title").y,
        "{:?}",
        a.placements
    );
    assert!(rect(&a, "title").bottom() <= rect(&a, "date").y);
    assert!(a.placement("title").unwrap().font_size.unwrap() > 64.0);
    assert!(a.warnings.is_empty(), "{:?}", a.warnings);
}

#[test]
fn text_rewraps_in_a_narrow_target() {
    let design = Design {
        format: presets::facebook_post(),
        elements: vec![text(
            "title",
            Rect::new(100.0, 250.0, 1000.0, 100.0),
            "A headline that fills one whole line",
            56.0,
        )],
    };
    let a = adapt(&design, &presets::instagram_story());
    let p = a.placement("title").unwrap();
    assert!(p.lines.unwrap() > 1);
    assert!(p.rect.right() <= 1015.0 && p.rect.x >= 65.0);
}

#[test]
fn constraints_hold_to_their_edges() {
    let design = Design {
        format: presets::instagram_square(),
        elements: vec![
            Element::new(
                "tag",
                Rect::new(900.0, 960.0, 130.0, 70.0),
                ElementKind::Shape,
            )
            .constraints(HConstraint::Right, VConstraint::Bottom),
            Element::new(
                "rule",
                Rect::new(60.0, 540.0, 960.0, 8.0),
                ElementKind::Shape,
            )
            .constraints(HConstraint::Stretch, VConstraint::Center),
        ],
    };
    let f = presets::presentation();
    let a = adapt(&design, &f);
    let tag = rect(&a, "tag");
    assert!(
        (f.width - tag.right() - 50.0).abs() < 1.0 && (f.height - tag.bottom() - 50.0).abs() < 1.0,
        "{tag:?}"
    );
    let rule = rect(&a, "rule");
    assert!(
        (rule.x - 60.0).abs() < 1.0 && (rule.right() - (f.width - 60.0)).abs() < 1.0,
        "{rule:?}"
    );
}

#[test]
fn manual_nudge_survives_a_change_to_the_shared_design() {
    let mut design = promo();
    let story = presets::instagram_story();
    let mut overrides = OverrideSet::default();

    let before = adapt(&design, &story);
    let p = before.placement("title").unwrap();
    let moved = Rect::new(p.rect.x + 10.0, p.rect.y - 40.0, p.rect.w, p.rect.h);
    overrides.record(
        &story,
        &design.elements[2],
        p,
        Edit {
            rect: Some(moved),
            ..Default::default()
        },
    );
    let stored = overrides.get(&story.id, "title").unwrap();
    assert!(
        stored.offset.is_some() && stored.size.is_none(),
        "{stored:?}"
    );

    // The copy changes in the shared design.
    let ElementKind::Text(t) = &mut design.elements[2].kind else {
        unreachable!()
    };
    t.content = "Winter sale starts today".into();
    t.font_size = 90.0;

    let opts = Options {
        overrides: Some(&overrides),
        ..Default::default()
    };
    let after = adapt_with(&design, &story, opts);
    let p = after.placement("title").unwrap();
    assert!(p.overridden);
    assert!((p.rect.x - p.auto_rect.x - 10.0).abs() < 0.01);
    assert!((p.rect.y - p.auto_rect.y + 40.0).abs() < 0.01);
    assert!(
        after
            .warnings
            .contains(&Warning::SourceChangedSinceOverride { id: "title".into() })
    );

    // Other formats are untouched.
    let square = adapt_with(&design, &presets::instagram_square(), opts);
    assert!(square.placements.iter().all(|p| !p.overridden));

    overrides.reset(&story.id, "title");
    assert_eq!(overrides, OverrideSet::default());
}

#[test]
fn hidden_element_lets_the_rest_close_up() {
    let story = presets::instagram_story();
    let mut overrides = OverrideSet::default();
    overrides.set_hidden(&story.id, "product", true);
    let a = adapt_with(
        &promo(),
        &story,
        Options {
            overrides: Some(&overrides),
            ..Default::default()
        },
    );
    assert!(!a.placement("product").unwrap().visible);
    let gap = rect(&a, "button").y - rect(&a, "title").bottom();
    assert!(gap < 300.0, "gap of {gap} left where the photo was");
    overrides.set_hidden(&story.id, "product", false);
    assert_eq!(overrides, OverrideSet::default());
}

#[test]
fn overrides_apply_in_the_source_format_and_can_lock() {
    let design = promo();
    let mut overrides = OverrideSet::default();
    overrides.lock(
        &design.format,
        &design.elements[1],
        Rect::new(500.0, 40.0, 200.0, 70.0),
    );
    let a = adapt_with(
        &design,
        &design.format,
        Options {
            overrides: Some(&overrides),
            ..Default::default()
        },
    );
    assert_eq!(a.arrangement, Arrangement::Original);
    let r = rect(&a, "logo");
    assert!((r.x - 500.0).abs() < 0.01 && (r.y - 40.0).abs() < 0.01);
}

#[test]
fn focal_point_drives_the_crop() {
    let mut design = panel();
    design.elements[1].kind = ElementKind::Image(ImageSpec {
        focal: (0.9, 0.5),
        natural_size: Some((4000.0, 2000.0)),
        ..Default::default()
    });
    let a = adapt(&design, &presets::instagram_story());
    let crop = a.placement("hero").unwrap().crop.unwrap();
    assert!((crop.x + crop.w - 1.0).abs() < 0.001, "{crop:?}");
}

#[cfg(feature = "serde")]
#[test]
fn designs_and_overrides_round_trip_through_json() {
    let design = promo();
    let back: Design = serde_json::from_str(&serde_json::to_string(&design).unwrap()).unwrap();
    assert_eq!(back, design);
    let mut overrides = OverrideSet::default();
    overrides.set_hidden("instagram-story", "logo", true);
    let back: OverrideSet =
        serde_json::from_str(&serde_json::to_string(&overrides).unwrap()).unwrap();
    assert_eq!(back, overrides);
}

/// Odd inputs must not panic or produce NaN.
#[test]
fn survives_degenerate_input() {
    let design = Design {
        format: Format::new("tiny", "Tiny", 100.0, 100.0),
        elements: vec![
            text("empty", Rect::new(10.0, 10.0, 0.0, 0.0), "", 0.0),
            image("flat", Rect::new(50.0, 50.0, 20.0, 0.0)),
            text(
                "long",
                Rect::new(-500.0, 0.0, 50.0, 10.0),
                "Pneumonoultramicroscopicsilicovolcanoconiosis",
                40.0,
            ),
        ],
    };
    for f in presets::all() {
        for p in adapt(&design, &f).placements {
            assert!(
                [p.rect.x, p.rect.y, p.rect.w, p.rect.h]
                    .iter()
                    .all(|v| v.is_finite()),
                "{p:?}"
            );
        }
    }
    assert!(
        adapt(
            &Design {
                format: design.format,
                elements: vec![]
            },
            &presets::tiktok()
        )
        .placements
        .is_empty()
    );
}

fn shape(id: &str, rect: Rect) -> Element {
    Element::new(id, rect, ElementKind::Shape)
}

/// A 1080 by 1350 post over a plain background.
fn post(elements: Vec<Element>) -> Design {
    let mut all = vec![shape("bg", Rect::new(0.0, 0.0, 1080.0, 1350.0))];
    all.extend(elements);
    Design {
        format: presets::instagram_post(),
        elements: all,
    }
}

fn left_text(id: &str, rect: Rect, content: &str, size: f32) -> Element {
    let mut e = text(id, rect, content, size);
    if let ElementKind::Text(t) = &mut e.kind {
        t.align = TextAlign::Left;
    }
    e
}

#[test]
fn sticker_stays_on_the_edge_it_straddles() {
    let design = post(vec![
        image("photo", Rect::new(0.0, 0.0, 1080.0, 760.0)),
        shape("panel", Rect::new(0.0, 760.0, 1080.0, 590.0)),
        left_text(
            "title",
            Rect::new(72.0, 900.0, 800.0, 130.0),
            "Open day",
            100.0,
        ),
        shape("sticker", Rect::new(830.0, 660.0, 200.0, 200.0)),
    ]);
    for format in [presets::instagram_story(), presets::youtube_thumbnail()] {
        let a = adapt(&design, &format);
        let (photo, sticker) = (rect(&a, "photo"), rect(&a, "sticker"));
        let unit = format.width.min(format.height) / 1080.0;
        assert!(sticker.w > 120.0 * unit, "{}: {sticker:?}", format.id);
        // Part of it is on the photo and part of it is off.
        let on_photo = sticker.intersection_area(&photo) / sticker.area();
        assert!(
            (0.1..0.99).contains(&on_photo),
            "{}: {sticker:?} {photo:?}",
            format.id
        );
    }
}

#[test]
fn labelled_band_keeps_spanning_the_canvas() {
    let design = post(vec![
        text(
            "title",
            Rect::new(90.0, 200.0, 900.0, 240.0),
            "Half price",
            200.0,
        ),
        shape("band", Rect::new(0.0, 900.0, 1080.0, 130.0)),
        text(
            "label",
            Rect::new(240.0, 940.0, 600.0, 50.0),
            "WINTER SALE",
            40.0,
        ),
    ]);
    for format in [presets::instagram_story(), presets::youtube_thumbnail()] {
        let a = adapt(&design, &format);
        let (band, label) = (rect(&a, "band"), rect(&a, "label"));
        assert!(band.x.abs() < 1.0 && (band.w - format.width).abs() < 1.0);
        assert!(inside(band, label), "{}: {label:?} {band:?}", format.id);
    }
}

#[test]
fn accent_bar_stays_beside_its_paragraph() {
    let design = post(vec![
        shape("bar", Rect::new(72.0, 700.0, 6.0, 190.0)),
        left_text(
            "body",
            Rect::new(108.0, 700.0, 860.0, 190.0),
            "A long paragraph about owls that wraps over several lines and \
             keeps going so that a narrower box needs more of them.",
            34.0,
        ),
    ]);
    for format in [presets::instagram_story(), presets::youtube_thumbnail()] {
        let a = adapt(&design, &format);
        let (bar, body) = (rect(&a, "bar"), rect(&a, "body"));
        assert!(bar.right() <= body.x, "{}: {bar:?} {body:?}", format.id);
        assert!((bar.y - body.y).abs() < 2.0);
        assert!((bar.bottom() - body.bottom()).abs() < 4.0);
    }
}

#[test]
fn low_card_moves_aside_on_a_wide_photo() {
    let design = post(vec![
        image("photo", Rect::new(0.0, 0.0, 1080.0, 1350.0)),
        shape("card", Rect::new(60.0, 900.0, 960.0, 390.0)),
        left_text(
            "title",
            Rect::new(110.0, 960.0, 860.0, 100.0),
            "Meet the cub",
            80.0,
        ),
    ]);
    let format = presets::youtube_thumbnail();
    let a = adapt(&design, &format);
    let card = rect(&a, "card");
    assert!(card.w <= 0.5 * format.width, "{card:?}");
    assert!(card.x > 0.5 * format.width || card.right() < 0.5 * format.width);
}

#[test]
fn a_right_to_left_design_is_laid_out_as_a_mirror_image() {
    // The same promo drawn both ways, with as many letters in each text.
    let mut latin = promo();
    for e in &mut latin.elements {
        if let ElementKind::Text(t) = &mut e.kind {
            t.align = TextAlign::Left;
        }
    }
    let mut arabic = latin.clone();
    let width = arabic.format.width;
    for e in &mut arabic.elements {
        e.rect.x = width - e.rect.right();
        if let ElementKind::Text(t) = &mut e.kind {
            t.align = TextAlign::Right;
            t.content = t
                .content
                .chars()
                .map(|c| if c.is_alphabetic() { 'م' } else { c })
                .collect();
        }
    }
    let targets = [
        presets::x_post(),
        presets::instagram_story(),
        presets::youtube_banner(),
    ];
    for target in targets {
        let (a, b) = (adapt(&latin, &target), adapt(&arabic, &target));
        for (p, q) in a.placements.iter().zip(&b.placements) {
            let mirrored = target.width - p.rect.right();
            assert!(
                (q.rect.x - mirrored).abs() < 0.5 && (q.rect.y - p.rect.y).abs() < 0.5,
                "{} in {}: {:?} {:?}",
                p.id,
                target.name,
                p.rect,
                q.rect
            );
        }
    }
}

#[test]
fn alternatives_look_different_and_are_no_worse() {
    for design in [promo(), panel()] {
        for format in [
            presets::instagram_square(),
            presets::instagram_story(),
            presets::youtube_thumbnail(),
        ] {
            let all = alternatives(&design, &format, Options::default());
            assert_eq!(all[0].0, Variant::Automatic);
            assert_eq!(all[0].1, adapt(&design, &format));
            for (i, (option, result)) in all.iter().enumerate() {
                assert!(
                    result.warnings.len() <= all[0].1.warnings.len(),
                    "{option:?} in {format:?}: {:?}",
                    result.warnings
                );
                for (other, earlier) in &all[..i] {
                    assert_ne!(
                        result.placements, earlier.placements,
                        "{option:?} {other:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_wide_format_can_have_the_picture_on_either_side() {
    let format = presets::youtube_thumbnail();
    let side = |variant| {
        let options = Options {
            variant,
            ..Options::default()
        };
        let a = adapt_with(&panel(), &format, options);
        rect(&a, "hero").cx()
    };
    let (auto, swapped) = (side(Variant::Automatic), side(Variant::Swapped));
    assert!((auto < format.width / 2.0) != (swapped < format.width / 2.0));
}
