use design_import::{ImportOptions, import_bytes};
use tandem_core::raster_tools::{Filter, Step};
use tandem_core::render::render_format;
use tandem_core::vector_tools::effects::Warp as AppWarp;
use tandem_core::vector_tools::paint::{Gradient, GradientKind};
use tandem_core::{Command, FillStyle, LayerKind, Scope, Target, TextEngine, Value};
use tandem_import::{Opened, convert_document, convert_documents, flatten_document};

fn import(svg: &str) -> design_import::ImportedDocument {
    import_bytes(svg.as_bytes(), Some("test"), &ImportOptions::default()).expect("reads")
}

fn open(svg: &str) -> Opened {
    let mut text = TextEngine::bundled_only();
    convert_document(&import(svg), "test", &mut text).expect("converts")
}

const CARD: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="1350">
  <rect id="Background" width="1080" height="1350" fill="#102030"/>
  <rect id="Button" x="340" y="1100" width="400" height="120" rx="60" fill="#ffcc00"/>
  <ellipse id="Dot" cx="200" cy="200" rx="80" ry="80" fill="#ff0000" opacity="0.5"/>
  <text id="Headline" x="540" y="600" text-anchor="middle" font-family="Poppins"
        font-size="90" fill="#ffffff">Big sale</text>
  <path id="Star" d="M800 150 L830 250 L930 250 L850 310 L880 410 L800 350 Z" fill="#00ff88"/>
</svg>"##;

#[test]
fn shapes_and_text_stay_editable() {
    let opened = open(CARD);
    let doc = &opened.document;
    assert_eq!(doc.formats.len(), 1);
    assert_eq!(doc.formats[0].name, "Feed");
    let kinds: Vec<_> = doc
        .layers
        .iter()
        .map(|l| (l.name.as_str(), l.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("Background", LayerKind::Rect),
            ("Button", LayerKind::Rect),
            ("Dot", LayerKind::Ellipse),
            ("Headline", LayerKind::Text),
            ("Star", LayerKind::Path),
        ]
    );
    let format = doc.formats[0].id;
    let button = doc.layers[1].props(format);
    assert_eq!(button.fill, [255, 204, 0, 255]);
    assert_eq!(button.corner_radius, 60.0);
    assert_eq!(doc.layers[2].props(format).opacity, 0.5);
    let headline = &doc.layers[3];
    assert_eq!(headline.props(format).text, "Big sale");
    assert_eq!(headline.props(format).font_size, 90.0);
    let rect = headline.placements[&format].rect;
    assert!((rect.center().0 - 540.0).abs() < 1.0, "{rect:?}");
}

#[test]
fn the_opened_document_looks_like_the_file() {
    let mut text = TextEngine::bundled_only();
    let source = import(CARD);
    let picture = flatten_document(&source, "card".into(), &mut text).unwrap();
    let expected = tiny_skia::Pixmap::decode_png(&picture.png).unwrap();
    let opened = convert_document(&source, "card", &mut text).unwrap();
    let got = render_format(
        &opened.document,
        opened.document.formats[0].id,
        &mut text,
        1.0,
    )
    .unwrap();
    assert_eq!(
        (got.width(), got.height()),
        (expected.width(), expected.height())
    );
    let different = got
        .data()
        .iter()
        .zip(expected.data())
        .filter(|(a, b)| a.abs_diff(**b) > 40)
        .count();
    assert!(
        different < got.data().len() / 500,
        "{different} channel values differ"
    );
}

#[test]
fn a_small_drawing_is_painted_large_enough_to_stay_sharp() {
    let mut text = TextEngine::bundled_only();
    let logo = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="40">
            <rect width="120" height="40" fill="#c33"/>
        </svg>"##,
    );
    let picture = flatten_document(&logo, "logo".into(), &mut text).unwrap();
    assert_eq!(picture.size, (120.0, 40.0));
    let pixels = tiny_skia::Pixmap::decode_png(&picture.png).unwrap();
    assert_eq!((pixels.width(), pixels.height()), (2040, 680));
}

const BOARDS: [(&str, u32); 2] = [("Feed", 1350), ("Story", 1920)];

/// Two artboards, built from two SVGs, the way a PSD with artboards arrives.
fn campaign() -> design_import::ImportedDocument {
    use design_import::{Artboard, Group, Layer, LayerKind, Rect};
    let mut whole =
        import(r#"<svg xmlns="http://www.w3.org/2000/svg" width="2260" height="1920"/>"#);
    for (i, (name, height)) in BOARDS.iter().enumerate() {
        let x = i as u32 * 1180;
        let (logo_y, size, extra) = if i == 0 {
            (60, 90, "")
        } else {
            (
                200,
                120,
                r##"<rect id="Swipe up" x="1600" y="1700" width="200" height="60" fill="#000"/>"##,
            )
        };
        let part = import(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="2260" height="1920">
              <rect id="Logo" x="{}" y="{logo_y}" width="200" height="100" fill="#c00"/>
              <text x="{}" y="900" font-family="Poppins" font-size="{size}">New in</text>
              {extra}
            </svg>"##,
            x + 60,
            x + 60,
        ));
        let template: Layer = part.layers[0].clone();
        whole.layers.push(Layer {
            id: 100 + i as u32,
            name: (*name).to_string(),
            bounds: None,
            kind: LayerKind::Group(Group {
                children: part.layers,
                artboard: Some(Artboard {
                    rect: Rect::new(f64::from(x), 0.0, 1080.0, f64::from(*height)),
                    background: None,
                }),
                pass_through: false,
            }),
            ..template
        });
    }
    whole
}

#[test]
fn artboards_become_formats_that_share_their_layers() {
    let mut text = TextEngine::bundled_only();
    let opened = convert_document(&campaign(), "campaign", &mut text).unwrap();
    let mut doc = opened.document;
    let formats: Vec<_> = doc
        .formats
        .iter()
        .map(|f| (f.name.clone(), f.height))
        .collect();
    assert_eq!(formats, [("Feed".into(), 1350), ("Story".into(), 1920)]);
    let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
    assert_eq!(doc.layers.len(), 3, "logo and headline are shared");

    let logo = doc.layers[0].clone();
    assert_eq!(logo.placements[&feed].rect.y, 60.0);
    assert_eq!(logo.placements[&story].rect.y, 200.0);
    assert_eq!(logo.placements[&story].rect.x, 60.0);

    let headline = doc.layers[1].clone();
    let size = |layer: &tandem_core::Layer, format| {
        layer.props(format).font_size * layer.placements[&format].scale
    };
    assert!((size(&headline, feed) - 90.0).abs() < 0.1);
    assert!((size(&headline, story) - 120.0).abs() < 0.1);

    let swipe = &doc.layers[2];
    assert!(!swipe.props(feed).visible);
    assert!(swipe.props(story).visible);

    // One edit reaches both formats and each keeps its own layout.
    Command::Set {
        id: headline.id,
        value: Value::Text("Back in stock".into()),
    }
    .apply(
        &mut doc,
        Target {
            format: feed,
            scope: Scope::All,
        },
    )
    .unwrap();
    let headline = doc.layer(headline.id).unwrap();
    assert_eq!(headline.props(story).text, "Back in stock");
    assert!((size(headline, story) - 120.0).abs() < 0.1);
}

/// Two artboards whose layers a designer would expect to stay put.
const CAMPAIGN: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" width="2260" height="1920">
  <g id="Feed" data-artboard="0 0 1080 1350">
    <rect id="Top" x="100" y="80" width="300" height="100" fill="#ff0000"/>
    <rect id="Middle" x="100" y="600" width="300" height="100" fill="#00ff00"/>
    <rect id="Bottom" x="100" y="1200" width="300" height="100" fill="#0000ff"/>
  </g>
</svg>"##;

#[test]
fn layers_shared_by_artboards_stay_where_each_one_had_them() {
    use design_import::{Artboard, Group, LayerKind as Kind, Rect as Area};
    let mut source = import(CAMPAIGN);
    let template = source.layers[0].clone();
    let Kind::Group(group) = &template.kind else {
        panic!("a group");
    };
    // The same three boxes on two artboards, moved down by these amounts.
    let board = |x: f64, height: f64, ys: [f64; 3]| {
        let mut layer = template.clone();
        let mut children = group.children.clone();
        for (child, y) in children.iter_mut().zip(ys) {
            child.transform = design_import::Transform::translate(x, y);
            child.bounds = None;
        }
        let rect = Area::new(x, 0.0, 1080.0, height);
        layer.bounds = Some(rect);
        layer.transform = design_import::Transform::IDENTITY;
        layer.kind = Kind::Group(Group {
            children,
            artboard: Some(Artboard {
                rect,
                background: None,
            }),
            pass_through: false,
        });
        layer
    };
    // The second artboard has the first two exactly where automatic layout
    // would put them, which must not leave them free to be moved again.
    source.layers = vec![
        board(0.0, 1350.0, [0.0, 0.0, 0.0]),
        board(1180.0, 1920.0, [188.8, 266.0, 300.0]),
    ];
    source.width = 2260.0;
    source.height = 1920.0;
    let mut text = TextEngine::bundled_only();
    let doc = convert_document(&source, "campaign", &mut text)
        .unwrap()
        .document;
    assert_eq!(doc.layers.len(), 3);
    let tops = |format: u64| -> Vec<f32> {
        doc.layers
            .iter()
            .map(|l| l.placements[&format].rect.y)
            .collect()
    };
    assert_eq!(tops(doc.formats[0].id), [80.0, 600.0, 1200.0]);
    for (got, wanted) in tops(doc.formats[1].id).iter().zip([268.8, 866.0, 1500.0]) {
        assert!((got - wanted).abs() < 0.1, "{got} instead of {wanted}");
    }
}

#[test]
fn clipping_masks_use_the_apps_own() {
    let mut source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="1350">
  <rect id="Window" x="200" y="200" width="600" height="600" fill="#ffffff"/>
  <text id="Headline" x="100" y="500" font-family="Poppins" font-size="120" fill="#ff0000">Big sale today</text>
</svg>"##,
    );
    source.layers[1].clipped = true;
    let mut text = TextEngine::bundled_only();
    let opened = convert_document(&source, "clip", &mut text).unwrap();
    let doc = &opened.document;
    // The text is still text, clipped to the box below it.
    assert_eq!(doc.layers[1].kind, LayerKind::Text);
    assert!(doc.layers[1].clipped && !doc.layers[0].clipped);
    let got = render_format(doc, doc.formats[0].id, &mut text, 1.0).unwrap();
    // Red letters show, and only inside the box.
    let red: Vec<_> = (0..got.width())
        .flat_map(|x| (0..got.height()).map(move |y| (x, y)))
        .filter(|&(x, y)| {
            let p = got.pixel(x, y).unwrap();
            p.red() > 200 && p.green() < 100
        })
        .collect();
    assert!(!red.is_empty());
    assert!(red.iter().all(|&(x, _)| (200..800).contains(&x)));
}

#[test]
fn turned_shapes_paths_gradients_and_groups_stay_editable() {
    let opened = open(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="1350">
  <defs><linearGradient id="fade" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/>
  </linearGradient></defs>
  <g transform="rotate(-10 540 400)">
    <rect id="Card" x="240" y="300" width="600" height="200" rx="40" fill="#ffcc00"/>
  </g>
  <g id="Badge">
    <path id="Swoosh" d="M200 900 C 400 700 600 1100 880 900" fill="none"
          stroke="#00ff88" stroke-width="12" stroke-linecap="round"/>
    <rect id="Tag" x="300" y="1000" width="400" height="200" fill="url(#fade)"/>
  </g>
  <text id="Title" x="540" y="150" text-anchor="middle" font-family="Poppins" font-size="80"
        transform="rotate(5 540 150)" fill="#ffffff">Turned</text>
</svg>"##,
    );
    let doc = &opened.document;
    let format = doc.formats[0].id;
    let by_name = |name: &str| {
        doc.layers
            .iter()
            .find(|l| l.name == name)
            .unwrap_or_else(|| panic!("no layer called {name}"))
    };

    let card = by_name("Card");
    assert_eq!(card.kind, LayerKind::Rect);
    assert_eq!(card.props(format).corner_radius, 40.0);
    let placed = &card.placements[&format];
    assert!((placed.rotation - -10.0).abs() < 0.01 || (placed.rotation - 350.0).abs() < 0.01);
    assert!((placed.rect.w - 600.0).abs() < 0.01 && (placed.rect.h - 200.0).abs() < 0.01);

    let swoosh = by_name("Swoosh");
    assert_eq!(swoosh.kind, LayerKind::Path);
    let props = swoosh.props(format);
    assert_eq!(
        (props.stroke, props.stroke_width),
        ([0, 255, 136, 255], 12.0)
    );
    assert_eq!(props.line.cap, tandem_core::Cap::Round);

    let tag = by_name("Tag").props(format);
    let tandem_core::FillStyle::Gradient(gradient) = tag.fill_style else {
        panic!("not a gradient");
    };
    let tandem_core::GradientKind::Linear { from, to } = gradient.kind else {
        panic!("not linear");
    };
    assert!(
        (from.y - 0.0).abs() < 1e-6 && (to.y - 1.0).abs() < 1e-6,
        "{from:?} {to:?}"
    );

    let title = by_name("Title");
    assert_eq!(title.kind, LayerKind::Text);
    assert!((title.placements[&format].rotation - 5.0).abs() < 0.01);

    assert_eq!(doc.groups.len(), 1);
    assert_eq!(doc.groups[0].name, "Badge");
    let members: Vec<_> = doc
        .layers
        .iter()
        .filter(|l| l.group == Some(doc.groups[0].id))
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(members, ["Swoosh", "Tag"]);
}

#[test]
fn a_turned_shape_keeps_its_form_in_a_new_format() {
    let mut doc = open(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="1350">
  <g transform="rotate(-10 540 400)">
    <rect x="240" y="300" width="600" height="200" rx="40" fill="#ffcc00"/>
  </g>
</svg>"##,
    )
    .document;
    let story = doc.add_format("Story", 1080, 1920);
    let placed = &doc.layers[0].placements[&story];
    assert_eq!(doc.layers[0].kind, LayerKind::Rect);
    assert!((placed.rect.w / placed.rect.h - 3.0).abs() < 0.01);
    assert!(placed.rotation != 0.0);
}

#[test]
fn layer_styles_become_effects_in_design_units() {
    let mut source = design_import::import_bytes(
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="1350">
  <rect id="Card" x="240" y="300" width="600" height="200" fill="#ffcc00"/>
</svg>"##,
        None,
        &Default::default(),
    )
    .unwrap();
    let shadow = design_import::Effect::DropShadow(design_import::Shadow {
        color: design_import::Color::BLACK,
        blend: design_import::BlendMode::Multiply,
        angle: 90.0,
        distance: 20.0,
        spread: 0.0,
        size: 10.0,
    });
    source.layers[0].style = Some(design_import::LayerStyle {
        fill_opacity: 1.0,
        effects: vec![shadow],
    });
    let mut text = TextEngine::bundled_only();
    let doc = tandem_import::convert_document(&source, "x", &mut text)
        .unwrap()
        .document;
    let format = doc.formats[0].id;
    let layer = &doc.layers[0];
    assert_eq!(layer.kind, LayerKind::Rect);
    let scale = layer.placements[&format].scale;
    let [tandem_core::raster_tools::Effect::DropShadow(shadow)] = &layer.props(format).effects[..]
    else {
        panic!("no shadow");
    };
    assert!((shadow.distance * scale - 20.0).abs() < 0.01);
    assert!((shadow.size * scale - 10.0).abs() < 0.01);
}

#[test]
fn adjustment_layers_change_what_is_under_them() {
    let mut source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
  <rect id="Below" x="0" y="0" width="40" height="40" fill="#ff0000"/>
  <rect id="Base" x="50" y="0" width="40" height="40" fill="#00ff00"/>
  <rect id="Above" x="0" y="50" width="40" height="40" fill="#0000ff"/>
</svg>"##,
    );
    // One adjustment clipped to the middle layer, and one over the two layers
    // at the bottom.
    let invert = |clipped| {
        let mut layer = source.layers[0].clone();
        layer.name = "Invert".into();
        layer.clipped = clipped;
        layer.bounds = None;
        layer.kind = design_import::LayerKind::Adjustment(design_import::Adjustment::Invert);
        layer
    };
    let (clipped, plain) = (invert(true), invert(false));
    source.layers.insert(2, plain);
    source.layers.insert(2, clipped);

    let mut text = TextEngine::bundled_only();
    let doc = convert_document(&source, "x", &mut text).unwrap().document;
    let layers: Vec<_> = doc
        .layers
        .iter()
        .map(|l| (l.kind == LayerKind::Adjustment, l.clipped))
        .collect();
    assert_eq!(
        layers,
        [
            (false, false),
            (false, false),
            (true, true),
            (true, false),
            (false, false)
        ]
    );
    let drawn = render_format(&doc, doc.formats[0].id, &mut text, 1.0).unwrap();
    let at = |x, y| {
        let p = drawn.pixel(x, y).unwrap();
        [p.red(), p.green(), p.blue()]
    };
    assert_eq!(at(20, 20), [0, 255, 255]);
    // Inverted twice: by the clipped layer, then by the one above.
    assert_eq!(at(70, 20), [0, 255, 0]);
    assert_eq!(at(20, 70), [0, 0, 255]);
}

#[test]
fn a_masked_adjustment_layer_keeps_its_mask() {
    let mut source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
  <rect id="Below" x="0" y="0" width="100" height="100" fill="#ff0000"/>
</svg>"##,
    );
    let mut invert = source.layers[0].clone();
    invert.name = "Invert".into();
    invert.bounds = None;
    invert.kind = design_import::LayerKind::Adjustment(design_import::Adjustment::Invert);
    // The left half only.
    invert.mask = Some(design_import::Mask {
        x: 0,
        y: 0,
        width: 50,
        height: 100,
        data: vec![255; 50 * 100],
        default_value: 0,
        enabled: true,
    });
    source.layers.push(invert);

    let mut text = TextEngine::bundled_only();
    let opened = convert_document(&source, "x", &mut text).unwrap();
    assert!(opened.notes.is_empty(), "{:?}", opened.notes);
    let doc = opened.document;
    assert!(doc.layers[1].props(doc.formats[0].id).mask.is_some());
    let drawn = render_format(&doc, doc.formats[0].id, &mut text, 1.0).unwrap();
    let at = |x| {
        let p = drawn.pixel(x, 50).unwrap();
        [p.red(), p.green(), p.blue()]
    };
    assert_eq!(at(20), [0, 255, 255]);
    assert_eq!(at(80), [255, 0, 0]);
    // Where the file shows nothing, the adjustment has nothing to change.
    assert_eq!(doc.background[3], 0);
}

#[test]
fn a_cards_shadow_goes_to_its_backdrop() {
    let opened = open(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
  <g id="Card" style="filter: drop-shadow(0px 4px 2px black)">
    <rect id="Backdrop" x="20" y="20" width="100" height="100" fill="white"/>
    <rect id="Dot" x="30" y="30" width="10" height="10" fill="red"/>
  </g>
</svg>"##,
    );
    let effects: Vec<_> = opened
        .document
        .layers
        .iter()
        .map(|l| {
            let format = opened.document.formats[0].id;
            (l.name.as_str(), l.props(format).effects.len())
        })
        .collect();
    assert_eq!(effects, [("Backdrop", 1), ("Dot", 0)]);
}

#[test]
fn files_opened_together_share_their_layers() {
    let card = |height: u32, headline_y: u32| {
        import(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="{height}">
                <text x="100" y="{headline_y}" font-size="90">SALE</text>
            </svg>"##
        ))
    };
    let (feed, story, other) = (card(1350, 300), card(1920, 600), card(1920, 600));
    let files = [(&feed, "a"), (&story, "b"), (&other, "c")];
    let doc = convert_documents(&files, &mut TextEngine::bundled_only())
        .unwrap()
        .document;
    let names: Vec<_> = doc.formats.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Feed", "Story", "c"]);
    assert_eq!(doc.layers.len(), 1);
    let at = |i: usize| doc.layers[0].placements[&doc.formats[i].id].rect.y;
    assert!(at(1) - at(0) > 250.0);
}

#[test]
fn letter_spacing_is_kept() {
    let opened = open(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="1350">
            <text x="100" y="300" font-size="90" letter-spacing="9">SALE</text>
        </svg>"##,
    );
    let doc = &opened.document;
    assert_eq!(doc.layers[0].props(doc.formats[0].id).tracking, 100.0);
}

#[test]
fn a_gradient_mask_fades_what_it_covers() {
    let opened = open(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
  <linearGradient id="g"><stop stop-color="white"/><stop offset="1" stop-color="black"/></linearGradient>
  <mask id="fade" maskUnits="userSpaceOnUse" x="0" y="0" width="200" height="100">
    <rect width="200" height="100" fill="url(#g)"/>
  </mask>
  <rect width="200" height="100" fill="#ff0000" mask="url(#fade)"/>
</svg>"##,
    );
    assert!(
        !opened
            .notes
            .iter()
            .any(|n| n.message.contains("mask was not")),
        "{:?}",
        opened.notes
    );
    let doc = opened.document;
    let mut text = TextEngine::bundled_only();
    let drawn = render_format(&doc, doc.formats[0].id, &mut text, 1.0).unwrap();
    // Over the white canvas, red turns paler as the mask darkens.
    let green = |x| drawn.pixel(x, 50).unwrap().green();
    assert!(green(5) < 20, "{}", green(5));
    assert!((100..160).contains(&green(100)), "{}", green(100));
    assert!(green(195) > 235, "{}", green(195));
}

#[test]
fn text_of_mixed_sizes_becomes_a_layer_for_each() {
    use design_import::{LayerKind as Kind, TextAlign, TextFrame, TextRun, TextStyle};
    let mut source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">
            <text x="500" y="200" font-size="50">x</text>
        </svg>"##,
    );
    let style = |size: f64, color| TextStyle {
        size,
        color: Some(color),
        ..TextStyle::default()
    };
    let white = design_import::Color::WHITE;
    let black = design_import::Color::BLACK;
    let Kind::Text(text) = &mut source.layers[0].kind else {
        panic!("not text");
    };
    // A big line, then two small ones with a word in another color, which
    // their layer keeps as a word style.
    text.content = "SALE\nends friday\nfree delivery".into();
    text.frame = TextFrame::Point;
    text.align = TextAlign::Center;
    text.line_height = None;
    text.runs = [
        (0, 5, 200.0, black),
        (5, 10, 50.0, black),
        (10, 16, 50.0, white),
        (16, 30, 50.0, black),
    ]
    .map(|(start, end, size, color)| TextRun {
        start,
        end,
        style: style(size, color),
    })
    .into();

    let mut engine = TextEngine::bundled_only();
    let doc = convert_document(&source, "x", &mut engine)
        .unwrap()
        .document;
    let format = doc.formats[0].id;
    let got: Vec<_> = doc
        .layers
        .iter()
        .map(|l| {
            let p = l.props(format);
            // Layers keep sizes in design units; the placement scales them.
            let size = (p.font_size * l.placements[&format].scale).round();
            (p.text.clone(), size, p.fill[0])
        })
        .collect();
    assert_eq!(
        got,
        [
            ("SALE".to_string(), 200.0, 0),
            ("ends friday\nfree delivery".to_string(), 50.0, 0),
        ]
    );
    let runs = doc.layers[1].props(format).runs;
    assert_eq!(runs.len(), 1);
    assert_eq!((runs[0].start, runs[0].end), (5, 11));
    assert_eq!(runs[0].fill, Some([255, 255, 255, 255]));
    let rect = |i: usize| doc.layers[i].placements[&format].rect;
    // Lines keep their own spacing: the small ones start below the big one.
    assert!(
        (rect(1).y - rect(0).y - 240.0).abs() < 100.0,
        "{:?} {:?}",
        rect(0),
        rect(1)
    );
}

#[test]
fn warped_text_is_bent_as_one_piece() {
    use design_import::{LayerKind as Kind, TextRun, TextStyle, Warp, WarpShape};
    let mut source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">
            <text x="100" y="500" font-size="100">x</text>
        </svg>"##,
    );
    let Kind::Text(text) = &mut source.layers[0].kind else {
        panic!("not text");
    };
    // Two sizes would otherwise become two layers, each bent on its own.
    text.content = "BIG sale".into();
    text.runs = [(0, 4, 200.0), (4, 8, 100.0)]
        .map(|(start, end, size)| TextRun {
            start,
            end,
            style: TextStyle {
                size,
                ..TextStyle::default()
            },
        })
        .into();
    text.warp = Some(Warp {
        shape: WarpShape::ArcUpper,
        bend: 0.25,
    });

    let mut engine = TextEngine::bundled_only();
    let doc = convert_document(&source, "x", &mut engine)
        .unwrap()
        .document;
    assert_eq!(doc.layers.len(), 1);
    let warp = doc.layers[0].props(doc.formats[0].id).warp;
    assert_eq!((warp.shape, warp.bend), (AppWarp::ArcUpper, 0.25));
}

#[test]
fn unnamed_shapes_that_look_alike_are_one_layer() {
    // A feed and a story as most programs export them: nothing has a name.
    let file = |height: u32, y: u32, extra: &str| {
        import(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="{height}">
                <rect x="100" y="{y}" width="300" height="200" rx="40" fill="#ff0000"/>
                <circle cx="700" cy="{y}" r="90" fill="#0000ff"/>
                {extra}
            </svg>"##
        ))
    };
    let feed = file(
        1350,
        400,
        r##"<rect width="50" height="50" fill="#00ff00"/>"##,
    );
    let story = file(
        1920,
        900,
        r##"<rect width="60" height="60" fill="#00ff00"/>"##,
    );
    let mut engine = TextEngine::bundled_only();
    let files = [(&feed, "feed"), (&story, "story")];
    let doc = convert_documents(&files, &mut engine).unwrap().document;
    let formats: Vec<_> = doc.formats.iter().map(|f| f.id).collect();
    let on: Vec<usize> = doc
        .layers
        .iter()
        .map(|l| formats.iter().filter(|f| l.props(**f).visible).count())
        .collect();
    // The rectangle and circle are shared; squares of two sizes are not.
    assert_eq!(on.iter().filter(|n| **n == 2).count(), 2, "{on:?}");
    assert_eq!(on.len(), 4, "{on:?}");
}

#[test]
fn underline_and_strikethrough_are_kept() {
    let source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">
            <text x="100" y="200" font-family="Inter" font-size="80" text-decoration="line-through">R$ 99</text>
            <text x="100" y="400" font-family="Inter" font-size="80" text-decoration="underline">Today</text>
        </svg>"##,
    );
    let opened = convert_document(&source, "x", &mut TextEngine::bundled_only()).unwrap();
    let doc = opened.document;
    let got: Vec<_> = doc
        .layers
        .iter()
        .map(|l| {
            let p = l.props(doc.formats[0].id);
            (p.underline, p.strikethrough)
        })
        .collect();
    assert_eq!(got, [(false, true), (true, false)]);
    let notes: Vec<_> = opened.notes.iter().map(|n| &n.message).collect();
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn words_of_another_weight_or_colour_stay_in_one_layer() {
    use design_import::{LayerKind as Kind, TextRun, TextStyle};
    let mut source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">
            <text x="100" y="500" font-family="Inter" font-size="80">x</text>
        </svg>"##,
    );
    let Kind::Text(text) = &mut source.layers[0].kind else {
        panic!("not text");
    };
    let style = |weight, strikethrough, color| TextStyle {
        font_family: "Inter".into(),
        size: 80.0,
        weight,
        strikethrough,
        color: Some(color),
        ..TextStyle::default()
    };
    let black = design_import::Color::BLACK;
    let white = design_import::Color::WHITE;
    // Windows line ends count as one character in the app.
    text.content = "Só de 99\r\npor apenas 49".into();
    let at = |word: &str| text.content.find(word).expect("there");
    let (old, new) = (at("de 99"), at("49"));
    text.runs = [
        (0, old, style(400, false, black)),
        (old, old + 5, style(400, true, black)),
        (old + 5, new, style(400, false, black)),
        (new, new + 2, style(700, false, white)),
    ]
    .map(|(start, end, style)| TextRun { start, end, style })
    .into();

    let mut engine = TextEngine::bundled_only();
    let opened = convert_document(&source, "x", &mut engine).unwrap();
    assert!(opened.notes.is_empty());
    let doc = opened.document;
    assert_eq!(doc.layers.len(), 1);
    let props = doc.layers[0].props(doc.formats[0].id);
    assert_eq!(props.text, "Só de 99\npor apenas 49");
    assert!(!props.bold && !props.strikethrough);
    let got: Vec<_> = props
        .runs
        .iter()
        .map(|r| (r.start, r.end, r.bold, r.strikethrough, r.fill.is_some()))
        .collect();
    assert_eq!(
        got,
        [
            (3, 8, None, Some(true), false),
            (20, 22, Some(true), None, true),
        ]
    );
}

#[test]
fn gradients_on_text_are_kept() {
    let source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">
            <linearGradient id="across">
                <stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/>
            </linearGradient>
            <linearGradient id="down" gradientUnits="userSpaceOnUse" x1="0" y1="340" x2="0" y2="400">
                <stop offset="0" stop-color="#0f0"/><stop offset="1" stop-color="#000"/>
            </linearGradient>
            <text x="100" y="200" font-family="Inter" font-size="80" fill="url(#across)">Sale</text>
            <text x="100" y="400" font-family="Inter" font-size="80" fill="url(#down)">Today</text>
        </svg>"##,
    );
    let opened = convert_document(&source, "x", &mut TextEngine::bundled_only()).unwrap();
    let doc = opened.document;
    let lines: Vec<_> = doc
        .layers
        .iter()
        .map(|l| match l.props(doc.formats[0].id).fill_style {
            FillStyle::Gradient(Gradient {
                kind: GradientKind::Linear { from, to },
                ..
            }) => (from, to),
            other => panic!("{other:?}"),
        })
        .collect();
    // Across the letters' own box, and down to the baseline of the second.
    let (from, to) = lines[0];
    assert!(
        from.x.abs() < 0.01 && (to.x - 1.0).abs() < 0.01,
        "{from:?} {to:?}"
    );
    let (from, to) = lines[1];
    assert!((from.x - to.x).abs() < 0.01 && from.y > 0.0 && to.y > 0.6 && to.y < 1.0);
    let notes: Vec<_> = opened.notes.iter().map(|n| &n.message).collect();
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn text_on_a_line_stays_on_its_line() {
    let source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">
            <defs><path id="ring" d="M 700 500 A 200 200 0 1 1 300 500 A 200 200 0 1 1 700 500 Z"/></defs>
            <text font-family="Inter" font-size="50" text-anchor="middle">
                <textPath href="#ring" startOffset="75%">Round the top</textPath>
            </text>
            <text font-family="Inter" font-size="50">
                <textPath path="M 100 900 L 500 900" startOffset="100">Along</textPath>
            </text>
        </svg>"##,
    );
    let opened = convert_document(&source, "x", &mut TextEngine::bundled_only()).unwrap();
    let doc = opened.document;
    let format = doc.formats[0].id;
    let got: Vec<_> = doc
        .layers
        .iter()
        .map(|l| {
            let props = l.props(format);
            let rect = l.placements[&format].rect;
            (props.text, props.on_path.offset, rect.x, rect.w)
        })
        .collect();
    // Anchored at the top of the ring, where the app starts from; a quarter of
    // the way along the straight line.
    assert_eq!(got[0].0, "Round the top");
    assert!(got[0].1.abs() < 0.01, "{got:?}");
    assert!((got[0].2 - 300.0).abs() < 1.0 && (got[0].3 - 400.0).abs() < 1.0);
    assert!((got[1].1 - 0.25).abs() < 0.001, "{got:?}");
    let notes: Vec<_> = opened.notes.iter().map(|n| &n.message).collect();
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn a_blurred_shape_keeps_its_blur() {
    let source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">
            <g filter="url(#soft)"><circle cx="500" cy="500" r="100" fill="#f00"/></g>
            <filter id="soft"><feFlood flood-opacity="0" result="bg"/>
                <feBlend in="SourceGraphic" in2="bg" result="shape"/>
                <feGaussianBlur stdDeviation="20"/></filter>
        </svg>"##,
    );
    assert!(source.warnings.is_empty(), "{:?}", source.warnings);
    let opened = convert_document(&source, "x", &mut TextEngine::bundled_only()).unwrap();
    let doc = opened.document;
    let layer = &doc.layers[0];
    assert_eq!(layer.kind, LayerKind::Image);
    // The picture has room for the blur around the circle, which is a filter.
    let rect = layer.placements[&doc.formats[0].id].rect;
    assert!(rect.x < 350.0 && rect.w > 300.0, "{rect:?}");
    let props = layer.props(doc.formats[0].id);
    assert_eq!(
        props.edits.steps[0].op,
        Step::from(Filter::GaussianBlur { radius: 20.0 }).op
    );
}

#[test]
fn two_sizes_on_one_line_become_two_layers() {
    let source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">
            <text x="100" y="500" font-family="Inter" font-size="40">R$<tspan font-size="90">99</tspan></text>
        </svg>"##,
    );
    let opened = convert_document(&source, "x", &mut TextEngine::bundled_only()).unwrap();
    let doc = opened.document;
    let words: Vec<_> = doc
        .layers
        .iter()
        .map(|l| l.props(doc.formats[0].id).text)
        .collect();
    assert_eq!(words, ["R$", "99"]);
}

#[test]
fn each_artboard_gets_the_guides_that_cross_it() {
    let guide = |vertical, position| design_import::Guide { vertical, position };
    let mut one =
        import(r##"<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="1080"/>"##);
    one.guides = vec![guide(true, 1000.0), guide(false, 2000.0)];
    let doc = convert_document(&one, "x", &mut TextEngine::bundled_only())
        .unwrap()
        .document;
    // The one below the canvas is left out; the other keeps to the right edge
    // in every format.
    assert_eq!(doc.guides.len(), 1);
    assert_eq!(doc.guides[0].format, None);
    assert_eq!(doc.guides[0].position((1080.0, 1920.0)), 1000.0);
}

#[test]
fn a_blend_mode_over_an_empty_canvas_keeps_showing() {
    let source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <rect width="100" height="100" fill="#f00" style="mix-blend-mode:screen"/>
        </svg>"##,
    );
    let doc = convert_document(&source, "x", &mut TextEngine::bundled_only())
        .unwrap()
        .document;
    assert_eq!(doc.background[3], 0);
}

#[test]
fn raised_characters_stay_raised() {
    let source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">
            <text x="100" y="500" font-family="Inter" font-size="100">99<tspan font-size="50" dy="-40">,90</tspan></text>
        </svg>"##,
    );
    assert!(source.warnings.is_empty(), "{:?}", source.warnings);
    let opened = convert_document(&source, "x", &mut TextEngine::bundled_only()).unwrap();
    let doc = opened.document;
    let tops: Vec<_> = doc
        .layers
        .iter()
        .map(|l| {
            let format = doc.formats[0].id;
            (l.props(format).text, l.placements[&format].rect)
        })
        .collect();
    let [(big, one), (small, two)] = &tops[..] else {
        panic!("{tops:?}");
    };
    assert_eq!((big.as_str(), small.as_str()), ("99", ",90"));
    // The cents start after the number. Left on the baseline, the half-size
    // box would start below the number's.
    assert!(two.x > one.x + 50.0, "{tops:?}");
    assert!(two.y < one.y - 10.0, "{tops:?}");
}

#[test]
fn stripes_become_a_pattern_fill_that_starts_where_they_did() {
    let source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <defs><pattern id="p" width="20" height="20" patternUnits="userSpaceOnUse">
                <rect width="10" height="20" fill="#f00"/></pattern></defs>
            <rect x="10" width="80" height="100" fill="url(#p)"/>
        </svg>"##,
    );
    let mut text = TextEngine::bundled_only();
    let doc = convert_document(&source, "x", &mut text).unwrap().document;
    let format = doc.formats[0].id;
    let tandem_core::FillStyle::Pattern(tile) = doc.layers[0].props(format).fill_style else {
        panic!("{:?}", doc.layers[0].props(format).fill_style);
    };
    assert!(doc.asset(tile.asset).is_some());
    // The stripes sit at 0 to 10, 20 to 30 and so on across the canvas, not
    // from the shape's own left edge.
    let drawn = render_format(&doc, format, &mut text, 1.0).unwrap();
    let red = |x| drawn.pixel(x, 50).unwrap().green() < 128;
    assert!(!red(15) && red(25) && !red(35) && red(45));
}

#[test]
fn the_group_around_the_whole_design_is_not_kept() {
    let source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="500" height="500">
            <g id="Card">
                <rect width="500" height="500" fill="#fff"/>
                <g id="Button">
                    <rect x="100" y="400" width="300" height="60" fill="#c00"/>
                    <circle cx="130" cy="430" r="20" fill="#000"/>
                </g>
            </g>
        </svg>"##,
    );
    let doc = convert_document(&source, "x", &mut TextEngine::bundled_only())
        .unwrap()
        .document;
    let names: Vec<_> = doc.groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["Button"]);
}

#[test]
fn typed_bullets_and_small_caps_stay_editable() {
    use design_import::LayerKind as Kind;
    use tandem_core::{ListStyle, TypeFeatures};
    let mut source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">
            <text x="100" y="200" font-size="50">x</text>
        </svg>"##,
    );
    let Kind::Text(text) = &mut source.layers[0].kind else {
        panic!("not text");
    };
    text.content = "• Fresh bread\n\n• Open late".into();
    text.runs[0].end = text.content.len();
    text.runs[0].style.small_caps = true;
    let mut engine = TextEngine::bundled_only();
    let props = |source: &design_import::ImportedDocument, engine: &mut TextEngine| {
        let doc = convert_document(source, "x", engine).unwrap().document;
        doc.layers[0].props(doc.formats[0].id)
    };
    let got = props(&source, &mut engine);
    assert_eq!(got.text, "Fresh bread\n\nOpen late");
    assert_eq!(got.list, ListStyle::Bullets);
    assert_eq!(
        got.features,
        TypeFeatures {
            small_caps: true,
            ..TypeFeatures::default()
        }
    );

    // Numbers out of order are the words of the text, and so is one marker.
    for words in ["2. Bread\n3. Cake", "• Bread"] {
        let Kind::Text(text) = &mut source.layers[0].kind else {
            panic!("not text");
        };
        text.content = words.into();
        text.runs[0].end = words.len();
        let got = props(&source, &mut engine);
        assert_eq!((got.text.as_str(), got.list), (words, ListStyle::Off));
    }
}

#[test]
fn an_underline_does_not_raise_point_text() {
    let top = |decoration: &str| {
        let opened = open(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="400">
                <text x="20" y="200" font-size="80" {decoration}>Sale</text>
            </svg>"##
        ));
        let doc = opened.document;
        doc.layers[0].placements[&doc.formats[0].id].rect.y
    };
    assert_eq!(top(r#"text-decoration="underline""#), top(""));
}

#[test]
fn boxed_text_keeps_its_place_and_word_sizes() {
    use design_import::{LayerKind as Kind, TextAnchor, TextFrame, TextRun};
    let mut source = import(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000">
            <text x="100" y="200" font-size="50">x</text>
        </svg>"##,
    );
    let Kind::Text(text) = &mut source.layers[0].kind else {
        panic!("not text");
    };
    text.content = "Big small".into();
    let mut big = text.runs[0].style.clone();
    big.size = 100.0;
    let small = text.runs[0].style.clone();
    text.runs = vec![
        TextRun {
            start: 0,
            end: 4,
            style: small,
        },
        TextRun {
            start: 4,
            end: 9,
            style: big,
        },
    ];
    text.frame = TextFrame::Area {
        width: 800.0,
        height: 600.0,
    };
    let mut engine = TextEngine::bundled_only();
    let mut placed = |anchor| {
        let mut source = source.clone();
        let Kind::Text(text) = &mut source.layers[0].kind else {
            panic!("not text");
        };
        text.anchor = anchor;
        let doc = convert_document(&source, "x", &mut engine)
            .unwrap()
            .document;
        assert_eq!(doc.layers.len(), 1);
        let format = doc.formats[0].id;
        let props = doc.layers[0].props(format);
        // Five of the nine letters are the big ones, so they set the size.
        // Layers keep sizes in design units; the placement scales them.
        let scale = doc.layers[0].placements[&format].scale;
        assert_eq!((props.font_size * scale).round(), 100.0);
        assert_eq!(props.runs.len(), 1);
        assert_eq!(props.runs[0].scale, Some(0.5));
        doc.layers[0].placements[&format].rect
    };
    let top = placed(TextAnchor::Top);
    let middle = placed(TextAnchor::Middle);
    let bottom = placed(TextAnchor::Bottom);
    assert!((bottom.y + bottom.h - top.y - 600.0).abs() < 1.0);
    assert!((middle.y - (top.y + bottom.y) / 2.0).abs() < 1.0);
}

#[test]
fn spaced_out_point_text_stays_on_one_line() {
    let opened = open(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="1350">
            <text x="100" y="300" font-size="60" letter-spacing="24">and tall</text>
        </svg>"##,
    );
    let doc = &opened.document;
    let format = doc.formats[0].id;
    let layer = &doc.layers[0];
    let props = layer.props(format);
    let placement = &layer.placements[&format];
    let pieces =
        TextEngine::new().pieces(&props, props.font_size * placement.scale, placement.rect.w);
    let first = pieces.first().unwrap().baseline;
    assert!(pieces.iter().all(|p| p.baseline == first), "wrapped");
}

#[test]
fn a_placed_file_says_which_fonts_are_missing() {
    let file = std::env::temp_dir().join(format!("kinwell-font-{}.svg", std::process::id()));
    let markup = r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="100">
        <text x="10" y="60" font-family="Nonexistent Grotesk" font-size="40">Hi</text></svg>"#;
    std::fs::write(&file, markup).unwrap();
    let flat = tandem_import::flatten(&file, &mut tandem_core::TextEngine::new()).unwrap();
    std::fs::remove_file(&file).unwrap();
    let missing: Vec<_> = flat.notes.iter().filter(|n| n.missing_font).collect();
    assert_eq!(missing.len(), 1, "{:?}", flat.notes.len());
    assert!(missing[0].message.contains("Nonexistent Grotesk"));
}

#[test]
fn pdf_lines_keep_their_width_in_a_stand_in_font() {
    // A font nobody has, whose lines the file draws narrower than any stand-in.
    let content = "BT /F 40 Tf 70 Tz 20 100 Td (Lines keep their width) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 200] \
         /Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R >>"
            .to_string(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len() + 1
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Nowhere >>".to_string(),
    ];
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut table = String::new();
    for (i, body) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", file.len());
        file.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let start = file.len();
    file.extend_from_slice(
        format!(
            "xref\n0 6\n0000000000 65535 f \n{table}trailer\n<< /Size 6 /Root 1 0 R >>\n\
             startxref\n{start}\n%%EOF\n"
        )
        .as_bytes(),
    );
    let mut text = TextEngine::bundled_only();
    let opened = tandem_import::open_bytes(&file, "narrow.pdf", &mut text).unwrap();
    let layer = &opened.document.layers[0];
    let format = opened.document.formats[0].id;
    let tracking = layer.props(format).tracking;
    assert!(tracking < -60.0, "{tracking}");
}

#[test]
fn a_pdf_button_label_is_centred_with_room_for_other_words() {
    // A 200 × 50 button with its label in the middle, and a line at the left.
    let content = "0.8 g 200 80 200 50 re f 0 g \
        BT /F 20 Tf 261.65 97 Td (Buy now) Tj ET BT /F 20 Tf 20 20 Td (Left) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 200] \
         /Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R >>"
            .to_string(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len() + 1
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut table = String::new();
    for (i, body) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", file.len());
        file.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let start = file.len();
    file.extend_from_slice(
        format!(
            "xref\n0 6\n0000000000 65535 f \n{table}trailer\n<< /Size 6 /Root 1 0 R >>\n\
             startxref\n{start}\n%%EOF\n"
        )
        .as_bytes(),
    );
    let mut text = TextEngine::bundled_only();
    let opened = tandem_import::open_bytes(&file, "card.pdf", &mut text).unwrap();
    let document = &opened.document;
    let format = document.formats[0].id;
    let find = |words: &str| {
        let layer = document
            .layers
            .iter()
            .find(|l| l.props(format).text == words);
        let layer = layer.unwrap();
        (layer.props(format).align, layer.placements[&format].rect)
    };
    let (align, rect) = find("Buy now");
    assert_eq!(align, tandem_core::TextAlign::Center);
    // Centred on the button, and wider than the words.
    assert!((rect.x + rect.w / 2.0 - 300.0).abs() < 2.0, "{rect:?}");
    assert!(rect.w > 90.0, "{rect:?}");
    let (align, rect) = find("Left");
    assert_eq!(align, tandem_core::TextAlign::Left);
    assert!((rect.x - 20.0).abs() < 1.0, "{rect:?}");
}

/// The words of each layer, with the text layer's own line spacing.
fn words(opened: &Opened) -> Vec<(String, f32)> {
    let doc = &opened.document;
    let format = doc.formats[0].id;
    doc.layers
        .iter()
        .filter(|l| l.kind == LayerKind::Text)
        .map(|l| (l.props(format).text, l.props(format).line_height))
        .collect()
}

#[test]
fn right_to_left_words_placed_one_by_one_are_one_line() {
    // As the app's own SVG export writes Hebrew: the first word furthest right.
    let opened = open(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="400">
            <text><tspan x="700" y="200" font-size="50">שלום</tspan><tspan x="680" y="200" font-size="50"> </tspan><tspan x="550" y="200" font-size="50">עולם</tspan></text>
        </svg>"##,
    );
    let doc = &opened.document;
    assert_eq!(words(&opened), [("שלום עולם".to_string(), 1.2)]);
    let rect = doc.layers[0].placements[&doc.formats[0].id].rect;
    assert!((rect.x - 550.0).abs() < 2.0, "{rect:?}");
}

#[test]
fn a_line_left_empty_between_placed_lines_comes_back() {
    let opened = open(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="600">
            <text font-size="40"><tspan x="50" y="100">One</tspan><tspan x="50" y="150">Two</tspan><tspan x="50" y="250">Three</tspan></text>
        </svg>"##,
    );
    assert_eq!(words(&opened), [("One\nTwo\n\nThree".to_string(), 1.25)]);
}

#[test]
fn a_shape_and_its_outline_drawn_apart_become_one_layer() {
    let opened = open(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="500" height="500">
            <g><g><ellipse cx="250" cy="250" rx="100" ry="80" fill="#ff0000"/></g>
            <g><ellipse cx="250" cy="250" rx="100" ry="80" fill="none" stroke="#000000" stroke-width="8"/></g></g>
        </svg>"##,
    );
    let doc = &opened.document;
    let [layer] = &doc.layers[..] else {
        panic!("{:?}", doc.layers.len());
    };
    let props = layer.props(doc.formats[0].id);
    assert_eq!(layer.kind, LayerKind::Ellipse);
    assert_eq!(props.fill, [255, 0, 0, 255]);
    assert!(props.stroke_width > 0.0, "{}", props.stroke_width);
}

#[test]
fn outlines_of_simple_shapes_are_editable_as_those_shapes() {
    // An ellipse and a turned rectangle written as plain paths.
    let opened = open(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="500" height="500">
            <path d="M200 100 C200 127.614 155.228 150 100 150 C44.772 150 0 127.614 0 100 C0 72.386 44.772 50 100 50 C155.228 50 200 72.386 200 100 Z" fill="#000"/>
            <path d="M300 300 L386.6 350 L366.6 384.641 L280 334.641 Z" fill="#000"/>
        </svg>"##,
    );
    let doc = &opened.document;
    let format = doc.formats[0].id;
    let kinds: Vec<_> = doc.layers.iter().map(|l| l.kind).collect();
    assert_eq!(kinds, [LayerKind::Ellipse, LayerKind::Rect]);
    let turned = &doc.layers[1].placements[&format];
    assert!((turned.rotation - 30.0).abs() < 0.1, "{}", turned.rotation);
    assert!((turned.rect.w - 100.0).abs() < 0.1 && (turned.rect.h - 40.0).abs() < 0.1);
}
