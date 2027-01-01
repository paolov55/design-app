//! Designs saved by earlier versions of the app keep opening.

use tandem_core::render::render_format;
use tandem_core::{LayerKind, TextEngine, io};

/// Written on 2026-12-24, while the app was called Tandem: two posts and a
/// banner with shapes, text on a path, an edited photo, an adjustment layer, a
/// group, guides, a saved colour and changes made in one format only.
#[test]
fn a_design_from_the_old_name_opens_draws_and_saves_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/old/version2.tandem");
    let doc = io::open(&path).expect("the old file opens");
    assert_eq!(doc.formats.len(), 3);
    assert_eq!(doc.layers.len(), 9);
    assert_eq!(doc.assets.len(), 1);
    assert_eq!(doc.guides.len(), 2);
    assert_eq!(doc.swatches.len(), 1);
    assert!(doc.layers.iter().any(|l| l.kind == LayerKind::Adjustment));
    let mut text = TextEngine::bundled_only();
    for format in &doc.formats {
        assert!(render_format(&doc, format.id, &mut text, 0.25).is_some());
    }
    let again = io::from_json(&io::to_json(&doc).expect("saves")).expect("reopens");
    assert_eq!(again.layers, doc.layers);
    assert_eq!(again.formats, doc.formats);
}
