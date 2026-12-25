# design-export

Saves every format of a design at once. No UI and no dependency on the app's code.

| File type | Input | Keeps | Can't keep (reported in the notes) |
|---|---|---|---|
| PNG | pixels | transparency, DPI, color profile | layers, editable text |
| JPG | pixels | DPI, color profile, CMYK | transparency, layers, editable text |
| WebP | pixels | transparency, color profile | layers, editable text, DPI |
| TIFF | pixels | transparency (not in CMYK), DPI, color profile, CMYK | layers, editable text |
| GIF | pixels | 256 colors (dithered), on/off transparency | profile, DPI, animation |
| AVIF | pixels | transparency, small files | profile (written as sRGB), DPI |
| PDF | scene | shapes, gradients, clips, blend modes, editable text with embedded font subsets, CMYK | layer names; shadows and blurs (need a fallback picture) |
| SVG | scene | layer names, shapes, gradients, clips, editable text, optional embedded fonts | some apps ignore its blend modes and filters |
| PSD | layers | layers with names, blend modes, opacity, visibility and clipping masks; on request, editable plain text, adjustment layers with their masks, layer effects as layer styles, and shape layers; transparency, DPI, RGB profile | gradient-filled shapes and styled text (those layers are pixels), CMYK |

Image options: quality, scales (`1x`, `2x`, fixed width or height), file size limit (lowers
quality, then PNG colors, then pixel size if allowed), sRGB / Display P3 / Adobe RGB / custom ICC.

## Use

```rust
use design_export::*;

let boards = vec![
    Artboard::new("Feed", 1080, 1350)
        // Called once per scale. Return straight-alpha RGBA; for tiny-skia use
        // Raster::from_premultiplied_rgba8(w, h, pixmap.take()).
        .with_renderer(|size| render_feed(size.scale))
        // Only needed for PDF and SVG.
        .with_scene(feed_scene)
        // Only needed for PSD: each layer alone, and the finished picture.
        .with_layers(|size| feed_layers(size.scale)),
];
let request = ExportRequest::new("Summer sale", vec![
    OutputSpec::image(ImageSettings::png(), &[1.0, 2.0]),
    OutputSpec::image(ImageSettings { max_bytes: Some(500_000), ..ImageSettings::jpeg(90) }, &[1.0]),
    OutputSpec::new(Output::Pdf(PdfSettings { combine: true, ..Default::default() })),
    OutputSpec::new(Output::Svg(SvgSettings::default())),
]);

let files = plan(&boards, &request)?;                 // names and sizes, for the dialog
let report = export(&boards, &request, folder, Control::default())?;  // blocking; run off the UI thread
for (note, paths) in report.summary() { /* note.severity, note.layer, note.message */ }
```

- `Control { cancel, progress }` gives a progress bar and a Cancel button.
- `ExportReport::lost_anything()` says whether to draw attention to the notes.
- `encode_image(&raster, &settings)` returns bytes without writing, for a live size preview.
- `ExportRequest` is serde-deserializable, so an AI or MCP command can send it as JSON.
- File names: `{name} {format} {w} {h} {scale} {at_scale} {n:02} {date} {type}`, modifiers
  `:lower :upper :slug`, `/` for subfolders. Default `{name}-{format}{at_scale}`.
- Existing files are kept by default (`OnExisting::KeepBoth`); `Replace` and `Skip` also exist.

## Building a Scene

Coordinates are artboard pixels, nodes are bottom to top, and each node has its own `transform`.

- One node per visible layer, `name` = layer name. Leave hidden layers out.
- Rotation about the center: `Transform::rotate_about(deg, x + w / 2.0, y + h / 2.0)`.
- Text: one `TextRun` per laid-out line (or styled piece), with `x`, baseline `y`, the line's
  advance `width`, and an index into `Scene::fonts` (the same font files the renderer uses).
  For cosmic-text: `run.line_y` is the baseline, the first glyph's `x` the left edge and
  `run.line_w` the width.
- Images: pass the original PNG/JPG bytes to avoid recompression, or `Pixels` when the photo
  needs EXIF rotation. Crop with `Node::clip`.
- Shadows: set `effects`, and for PDF add `fallback` with `FallbackMode::Behind` (a picture of
  just the shadow) so the layer stays editable.

## Limits

- Colors in are assumed sRGB. PDF is written as sRGB or CMYK; the P3 and Adobe RGB choices
  apply to image files only.
- Text is shaped with the one font given per run (no fallback fonts); missing characters are reported.
- A font whose license forbids embedding is written as shapes.
- `PdfSettings::bleed_mm` and `crop_marks` are for print. GIF files are still pictures.

## Check

`cargo test -p design-export`. Demo:
`cargo run --release -p design-export --example export_demo -- out regular.ttf bold.ttf [cmyk.icc]`.

Building needs the usual C compiler of each system (MSVC or Xcode tools) for libwebp.
jpeg-encoder carries the IJG license notice, which the app's credits should include.
