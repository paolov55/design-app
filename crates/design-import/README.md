# design-import

Reads files designers already have into plain Rust types, with no UI and no
dependency on the app's document model.

| Input | Kept |
| --- | --- |
| SVG, SVGZ (Figma, Illustrator, Inkscape exports) | groups as layers, names, editable text, rectangles, ellipses and paths, fills, gradients, strokes, images (embedded or next to the file), clip paths, opacity, blend modes, hidden and locked layers |
| PSD, PSB | layer tree, artboards, names, visibility, opacity, blend modes, clipping masks, layer and vector masks, editable text, shape and fill layers, pixels, resolution |
| PNG, JPEG, GIF, WebP, TIFF, BMP | one image layer, EXIF rotation applied, DPI for PNG and JPEG |

## Use

```toml
design-import = { path = "../design-import" }           # add features = ["serde"] if needed
```

```rust
use design_import::{import_path, ImportOptions, LayerKind};

let doc = import_path(path, &ImportOptions::default())?;
doc.walk(&mut |layer, depth| match &layer.kind {
    LayerKind::Group(g) => { /* g.artboard is a ready-made format */ }
    LayerKind::Image(raster) => { /* RGBA8, placed by layer.transform */ }
    LayerKind::Text(text) => { /* content + styled runs */ }
    LayerKind::Shape(shape) => { /* geometry + fill + stroke */ }
});
for warning in &doc.warnings { /* show these to the user */ }
```

`import_bytes` does the same from memory, `detect_format` sniffs a file and
`EXTENSIONS` lists what an open dialog should offer. Run it off the UI thread:
a large PSD takes a moment. `cargo run --example inspect -- file.psd` prints
the layer tree and warnings.

## Things to get right when mapping the types

* Layers are ordered **bottom to top**.
* `transform` is absolute (parents already applied). Group `opacity` and
  `visible` are not multiplied into children.
* Point text: the local origin is the anchor on the first baseline. Area text:
  the top-left corner of the box.
* `clipped` is a Photoshop clipping mask. `clip` is a vector clip and `mask` a
  grayscale mask; all three can occur.
* `preview` holds the source app's own pixels for PSD text and shapes. Show
  them when the font is missing, until the user edits the layer. Layer effects
  are not included in them.
* PSD artboards arrive as top-level groups with `artboard` set. Each one is a
  natural "format" (feed, story, …) in a multi-format document.
* `composite` is the whole PSD flattened, when the file has one.

## Not carried over (always reported in `warnings`)

Layer effects (shadows, glows…), adjustment layers, smart object contents
(pixels are kept), SVG filters and masks, SVG patterns other than a single
image, text warp and text on a path, animation, color profiles (colors are not
color-managed).

Known gaps: a text-on-path layer in a PSD is only detected by a heuristic;
AI, PDF, Sketch, Figma (`.fig`) and XD files are not read.
