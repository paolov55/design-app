# Starter templates

Twenty-four ready-made designs, each in Feed (1080 x 1350), Story (1080 x 1920),
Square (1080 x 1080), Link preview (1200 x 628) and Pin (1000 x 1500). Three of
them are carousels: Feed, Story and Square hold every slide side by side, and
the other two show the cover.

```rust
let library = tandem_templates::Library::new();
for info in library.list() {
    println!("{}: {}", info.title, info.about);
}
let document = library.document("otter-weekend").unwrap();
```

A template is code (`src/templates.rs`, `src/posts.rs`, `src/occasions.rs` and
`src/carousels.rs`),
not a saved file. It is authored once in
Feed; `layout-adapt` lays it out in the other formats when it is opened, and the
template's hand corrections (`Tweak`) are applied on top. Nothing goes stale when
the file format changes, and an engine improvement reaches the templates at once.
After changing the engine or a template, look at the result:

```
cargo run --release -p tandem-templates --example export -- out
cargo run --release -p tandem-templates --example export -- out --engine-only
```

A carousel is drawn with its slides 1080 apart on one Feed canvas. The other
sizes are added the way the app adds them, so `tandem-core` lays them out slide
by slide, and there are no hand corrections.

No layer is marked custom, so edits made in "All formats" reach every format.

Two limits of the document model shape the designs: layers cannot rotate, and
images are always center-cropped, so photos are cropped around their subject
before they are embedded.

A new template needs its title and description in every file under
`crates/tandem-i18n/lang`; a test in the app fails otherwise.

All brands, people, places and offers in the copy are invented. Photo licenses
are in `LICENSES.md`.

## Sample words in other languages

`words/<code>.json` maps each English text of a template, exactly as written,
to one language. `Library::in_language` puts them in before text is measured,
sets a translation smaller where it would take more lines, draws with a bundled
font that has the script, and mirrors the layout for Arabic and Urdu. Layer
names stay in English.

A new template needs its texts in every file: `cargo test -p tandem-templates`
lists what is missing, and checks that no translated text runs into another.
Brands, handles and prices are left out; add a new brand to `stays` in
`src/lib.rs`.
