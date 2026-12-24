use design_import::{ImportOptions, import_bytes};
use tandem_core::render::render_format;
use tandem_core::{Command, LayerKind, Scope, Target, TextEngine, Value};
use tandem_import::{Opened, convert_document, flatten_document};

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
fn simple_parts_stay_editable_and_the_rest_becomes_pictures() {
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
            ("Star", LayerKind::Image),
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
    assert!(!opened.notes.is_empty());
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
