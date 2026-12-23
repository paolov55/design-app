//! Writes every template as a `.tandem` file with a picture of all its formats.
//!
//! `cargo run --release -p tandem-templates --example export -- FOLDER`
//! Add `--engine-only` to see the layout engine without hand corrections, in the
//! stress-test formats too.

mod sheet;

use std::path::PathBuf;

use tandem_core::{TextEngine, io, render::render_format};

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| "templates-out".into()));
    let engine_only = args.next().as_deref() == Some("--engine-only");
    std::fs::create_dir_all(&out).expect("output folder");

    let library = tandem_templates::Library::new();
    let mut text = TextEngine::bundled_only();
    for info in library.list() {
        let doc = if engine_only {
            library.document_engine_only(info.slug)
        } else {
            library.document(info.slug)
        }
        .expect("listed template");
        io::save(&doc, &out.join(format!("{}.tandem", info.slug))).expect("save");
        let shots: Vec<_> = doc
            .formats
            .iter()
            .map(|f| render_format(&doc, f.id, &mut text, 1.0).expect("render"))
            .collect();
        sheet::sheet(&shots, 620)
            .save_png(out.join(format!("{}.png", info.slug)))
            .expect("write picture");
        println!("{}", info.slug);
    }
}
