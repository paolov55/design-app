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
