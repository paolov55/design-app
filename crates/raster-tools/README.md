# raster-tools

Photoshop-style photo editing for Tandem, with no UI and no dependency on the app.
Edition 2024; depends on `serde`, `serde_json`, `rayon`, `base64`.

## The model
- `Image`: RGBA8, straight alpha. `Image::from_premultiplied` / `to_premultiplied` bridge to `tiny-skia`.
- The photo is never changed. Edits are an `EditStack` of `Step`s (on/off, opacity, blend mode,
  mask), stored in the document with serde.
- Each format has its own `Framing` (crop, straighten, flip), so one photo serves feed and story.
  `local` steps are for edits only one format has (maps to the app's "This format" scope).
- All coordinates and radii in shared steps are full-resolution source pixels.
  `Framing::output_to_source` converts a click on a format into them.

## Calling it
```rust
let photo = Arc::new(Image::from_rgba8(w, h, rgba).unwrap());
let mut renderer = Renderer::default();            // keep one; it caches per step
let mut shared = EditStack::default();
shared.push(create_step("exposure", &json!({"exposure": 0.4}))?);
let framing = Framing::cover(w, h, 1080, 1920, suggest_focus(&photo));
let pixels = renderer.render_format(photo_id, &photo, FormatView {
    shared: &shared, framing: &framing, local: &EditStack::default(),
    width: 1080, height: 1920, local_scale: 1.0,   // smaller size + scale for previews
});
```

## For menus, sliders and AI/MCP
`catalog()` lists every step tool (adjustments, filters, retouching, painting) with level, menu group, parameter ranges and
defaults (it serializes to JSON). `create_step(id, params)` validates and builds a step.
A step in JSON:
```json
{"op":"adjust","type":"exposure","exposure":0.4,"opacity":0.8,"blend":"soft_light",
 "mask":{"parts":[{"type":"ellipse","rect":{"x":10,"y":10,"w":300,"h":300}}],"feather":20}}
```

## Retouching
Steps like any other (`Retouch::{CloneStamp, Healing, SpotHealing, ContentAwareFill, Smudge, RedEye}`),
with strokes in source pixels. Content-aware fill takes up to about 1 s on 2000 px, so run it off the UI thread.

`Retouch::Patch` lays pixels made elsewhere over a region, carried in the step itself. For a
model that redraws part of a picture, `redraw_input` cuts out what it is shown and
`Redraw::step` turns its answer into the step; the app does this with `inpaint-model`.

## Layer effects
For any layer's pixels (text, shapes, cut-outs), not only photos. Prefer `LayerStyle::draw`, which
blends each effect with the artwork underneath; `apply_effects` returns a padded image and offset.
Cache the result while layer and style are unchanged (50-300 ms on a full-size layer).
```json
{"effects":[{"type":"drop_shadow"},{"type":"stroke"}],"fill_opacity":1}
```

## Speed
Blur, median and motion blur are too slow to drag a slider at 24 MP: preview with a reduced
`width`/`height` (and `local_scale`), and render full size on export.

## Other entry points
`composite` (layer over layer with any of the 27 blend modes), `select::*` (marquee, lasso, magic
wand, color range, grow, feather, outline for marching ants), `histogram`, `auto_tone`,
`auto_contrast`, `parse_cube`, `transform::{resize, rotate_quarter, warp_perspective}`.

`cargo test` runs the checks; `cargo run --example raster_preview -- photo.png out.png` draws a contact sheet.
