# vector-tools

UI-free vector editing for Tandem (the "Illustrator side"). Depends only on
`kurbo` (curves) and `linesweeper` (boolean operations), plus optional `serde`.

Coordinates are document pixels, y down; angles are degrees, clockwise.

| Level | Module | What it covers |
|---|---|---|
| Basic | `shapes` | rectangle with live corners (round, inverted, chamfer), ellipse, arc/pie, ring, polygon, star, line, spiral, grids |
| Basic | `path` | editable anchors and handles, SVG path data, bounds, hit distance, fit to a layer box |
| Basic | `edit` | hit test, move anchors and handles, convert anchor, add/delete anchor, reshape segment, scissors, join, live corners |
| Basic | `pen`, `freehand` | pen tool state machine, pencil fitting |
| Intermediate | `boolean` | unite, minus front/back, intersect, exclude, divide, trim, merge, crop, knife |
| Intermediate | `stroke` | caps, joins, dashes, inside/outside, arrowheads, variable width, outline stroke |
| Intermediate | `paint` | colours; linear, radial and conic gradients |
| Intermediate | `arrange` | align, distribute, rotate, scale, shear, reflect |
| Advanced | `offset`, `simplify` | offset path, simplify, smooth, add anchor points |
| Advanced | `clip` | clip geometry, or rasterise a mask for photos and text |
| Advanced | `text_path` | type on a path (positions glyphs; no fonts inside) |
| Advanced | `effects` | warp presets, envelope, twirl, pucker/bloat, zig-zag, roughen, blend, repeat, mirror |

## Plugging into a layer model

```rust
// Store the path in a unit box so each format can stretch it.
let (unit, _) = path.normalized();
// Draw it in a format:
let bez = unit.fit_to(placement_rect).to_bez(); // feed to tiny-skia
```

- Fill with the path's `fill_rule`.
- Strokes: `stroke::render_outline(path, &style)` gives geometry to fill
  non-zero; `stroke::outline` gives the editable "expanded" shape.
- Gradients are in bounding-box units, so they follow the object.
- Every operation returns a new value, so undo is just keeping the old one.
- `boolean` and `offset` return `Result`; on error the input is untouched.

`cargo test --release` runs unit and random stress tests;
`cargo run --release --example vector_preview -- out.png` draws a picture of the tools.

## Limits

- Boolean operations use `linesweeper` 0.5, which calls itself early beta. The
  crate checks result areas and retries, but a rare input may still return
  `Error::Geometry`.
- `knife` leaves a 0.02 px cut.
- Variable-width strokes are built from short straight steps, not curves.
- Offsetting a very thin shape far outwards takes several passes.
