# design-import

Reads files designers already have into plain Rust types, with no UI and no
dependency on the app's document model.

| Input | Kept |
| --- | --- |
| SVG, SVGZ (Figma, Illustrator, Inkscape exports) | groups as layers, names, editable text, rectangles, ellipses and paths, fills, gradients, strokes, images (embedded or next to the file), clip paths, opacity, blend modes, hidden and locked layers |
| PDF, AI (saved with PDF content) | each page or Illustrator artboard as an artboard, layers (including hidden ones), editable text joined back into lines and paragraphs, rectangles, ellipses and paths, fills, gradients, strokes, images, clip paths, opacity, blend modes |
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
  grayscale mask; all three can occur. A painted mask's density and feather are
  already applied to it; those of a vector mask are reported instead.
* `preview` holds the source app's own pixels for PSD text and shapes. Show
  them when the font is missing, until the user edits the layer. Layer effects
  are not included in them.
* PSD artboards arrive as top-level groups with `artboard` set. Each one is a
  natural "format" (feed, story, …) in a multi-format document.
* `composite` is the whole PSD flattened, when the file has one.

## Layer styles

Photoshop's shadows, glows, stroke, color and gradient overlays and bevel are
in `Layer::style`, in document pixels and with the shared light angle already
applied. When a style is present, `opacity` leaves out Fill, which is in
`style.fill_opacity`.

## Adjustment layers

In RGB PSD files, brightness/contrast, levels, curves, exposure, hue/saturation,
color balance, black and white, vibrance, photo filter, channel mixer, gradient
map, invert, posterize and threshold come out as `LayerKind::Adjustment`.
`tandem-import` turns them into the app's adjustment layers, with their masks and
clipping. Inside a group that keeps its adjustments to itself (not pass-through,
faded or masked), each one is applied to what lies under it instead: pictures get
an editable photo step, plain colors are changed, and masked ones are dropped.

In SVG, drop and inner shadow filters (as Figma and CSS write them) become the
same kind of style.

## Color

Everything comes out in sRGB. Embedded ICC profiles of PNG, JPEG (CMYK
included), WebP, TIFF and 8 or 16 bit PSD files are applied to pixels, fills,
gradients and text. A profile that cannot be applied, and CMYK without one, is
reported in `warnings`. Profiles in images other than PNG, JPEG, WebP and TIFF,
and in 32 bit PSD files, are ignored.

## Not carried over (always reported in `warnings`)

Satin and pattern effects, contours and noise in other effects, the old `lrFX`
effects block, selective color and color lookup adjustments, adjustment layers
in documents that are not RGB, smart object contents (pixels are kept), SVG
filter effects other than shadows, SVG patterns other than a single image,
shell, fish, fisheye, twist and vertical text warps, text on a path, animation.

From PDF and AI: soft masks with a transfer curve or a light backdrop, gradient
meshes, repeating patterns, gradients on text, comments and form fields, and
invisible text are reported. Horizontally stretched text is shown unstretched.
Fonts that are not in the file are matched by name.

Known gaps: a text-on-path layer in a PSD is only detected by a heuristic; a
PDF does not say where a paragraph starts and ends, so text is grouped by how
it is set; password-protected PDFs, EPS and PostScript-only AI files, Sketch,
Figma (`.fig`) and XD files are not read.
