//! A picture cropped to a new shape keeps what it shows.

use tandem_core::{Asset, Document, FormatId, LayerId, LayerKind, Props, Rect, Scope, Value};

fn photo(doc: &mut Document, name: &str) -> u64 {
    let path = format!(
        "{}/../tandem-templates/assets/photos/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let data = std::fs::read(path).expect("photo");
    doc.add_asset(Asset::decode(name, data).expect("decodes"))
}

fn focus(doc: &Document, layer: LayerId, format: FormatId) -> [f32; 2] {
    doc.layer(layer).expect("layer").props(format).focus
}

#[test]
fn a_banner_looks_at_the_face_unless_told_otherwise() {
    let mut doc = Document::default();
    let feed = doc.add_format("Feed", 1080, 1350);
    // The cub's face is high and to the right of this one.
    let asset = photo(&mut doc, "leopard-cub.jpg");
    let props = Props {
        asset: Some(asset),
        ..Props::default()
    };
    let full = Rect::new(0.0, 0.0, 1080.0, 1350.0);
    let picture = doc.add_layer(LayerKind::Image, feed, full, props);
    let banner = doc.add_format("Banner", 1500, 500);
    assert_eq!(focus(&doc, picture, feed), [0.5, 0.5]);
    let [x, y] = focus(&doc, picture, banner);
    assert!(x > 0.6 && y < 0.45, "{x} {y}");

    // Another picture is looked at afresh.
    let owl = photo(&mut doc, "barred-owl.jpg");
    doc.set_prop(picture, feed, Scope::All, Value::Asset(Some(owl)));
    assert_ne!(focus(&doc, picture, banner), [x, y]);

    // What a person chooses wins.
    doc.set_prop(picture, feed, Scope::All, Value::Focus([0.2, 0.8]));
    assert_eq!(focus(&doc, picture, banner), [0.2, 0.8]);
}
