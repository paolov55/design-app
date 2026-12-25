# layout-adapt

Takes a design made in one format and lays it out in others (story, square,
banner and so on). Pure Rust, no UI, no font stack; the only dependency is
optional `serde` (on by default).

## Using it

```toml
layout-adapt = { path = "../layout-adapt" }
```

```rust
use layout_adapt::*;

// 1. Describe the shared design in its source format (back to front).
let design = Design { format: presets::instagram_post(), elements };

// 2. Lay it out in every open artboard. Cheap enough to run on each edit.
let opts = Options { measurer: &my_text_shaper, overrides: Some(&overrides) };
let story = adapt_with(&design, &presets::instagram_story(), opts);
for p in &story.placements {
    // p.id, p.rect, p.font_size, p.crop, p.scale, p.rotation, p.visible
}

// 3. The designer drags or resizes something on the story artboard.
overrides.record(&presets::instagram_story(), element, story.placement(&element.id).unwrap(),
    Edit { rect: Some(new_rect), ..Default::default() });
```

- `Placement` rects are target pixels. Multiply stroke widths, corner radii and
  shadows by `p.scale`. `p.crop` is the visible part of a picture in 0..1 units.
- Changes to content (copy, picture, colour) belong in the shared `Design`.
  Moves, resizes, font size, rotation and hiding on one artboard go into
  `OverrideSet`, which is stored as differences so they survive later edits to
  the design. `reset(format_id, element_id)` returns an element to automatic.
- Implement `TextMeasurer` with the app's real text shaper. `ApproxMeasurer`
  only estimates glyph widths.
- `Role` and Figma-style `Constraints` on an element override the guesswork;
  expose them in the inspector panel. `group` keeps elements together.
- `Adaptation::warnings` lists what needs a designer's eye on that artboard.
- `presets::all()` is the "new artboard" menu.

## What the engine does

| Element | Behaviour |
|---|---|
| Covers the whole canvas | Fills the new canvas, cropped around the focal point |
| Touches three edges (photo half, footer bar) | Stays on an edge; a large one turns sideways on wide canvases |
| Small wordless shape inside a photo panel (a pin on a map) | Follows that spot of the picture through the new crop |
| Sits on such a panel | Keeps its relative spot on it; on a large panel where that would collide or push text to the side, it is restacked with the same margins |
| Sticker straddling a panel edge | Keeps straddling it, at a readable size, sliding along if it would cover text |
| Strip across the canvas with a label on it | Stays edge to edge, label and all |
| Words alone, a headline and plenty after it, on a landscape canvas | Headline in the left column, the rest in the right |
| A design mostly in Arabic or Hebrew | Every rule here runs the other way round: what would go left goes right. Pictures and texts themselves are not flipped |
| Two columns on a landscape canvas, moving to a taller one | The second column goes under the first |
| Pictures tiled with thin gutters (a collage) | Stay one grid; its frame may be cropped to fit |
| Shapes of one height set close together (buttons, tags, stat tiles, a strip of partner logos) | Keep their arrangement and scale as one |
| An upright line with marks strung on it and words beside (a timeline) | Moves and scales as one |
| Marks linked by short level lines, with words under each (numbered steps) | Move and scale as one |
| A row of texts too wide for a column | Narrows its boxes before breaking into lines |
| Accent bar beside a text | The text rewraps and the bar follows its height |
| Small picture or badge with words beside it (speaker and name, number and list item) | Moves and scales as one, never stacked or pulled apart |
| Pictures side by side with short lines under them (names under portraits) | Each moves and scales as one with its caption |
| Small picture on its own (an avatar) | Keeps its shape and never becomes a column |
| Text card low or high on a full photo | Moves to one side on wide canvases, away from the photo's focal point |
| Logo at top or bottom, corner badge, fine print | Stays pinned |
| Ornament bleeding off the canvas | Keeps its distance to the nearest edge |
| Has constraints | Follows them |
| A picture squeezed to fit a shorter format | Narrows as well once it would be 1.6 times as thin as designed, so it is not left as a strip |
| Target whose safe area is under 30% of the canvas (a YouTube banner) | Laid out inside that window, with thin margins and type sized to fill it; backgrounds and pictures that ran edge to edge carry on to the canvas edges |
| Words drawn as outlines (`Lettering`) | Kept whole like a logo and placed as text is; lines of one paragraph stay together |
| A name at one side and its price at the other | Stay on one line while the two fit, however far apart they were |
| Everything else | Flows: restacked in one column, or split into picture and copy on landscape canvases; text rewraps and shrinks, picture frames flex |

## Other arrangements

`alternatives` returns the automatic result and, beside it, those made with one choice
taken differently (`Options.variant`): the two sides swapped, one column on a wide canvas,
pictures first or last, the main picture behind everything (the host has to keep the words
readable; the app adds a shade and light type), larger type or more space. Only those are listed that look
different, add no warning, keep type at 80% of the automatic size or more, and keep together
what belongs together: shared left edges, rows, a headline and the line under it, and both
halves of a wide canvas in use.

`cargo run -p layout-adapt --example preview -- out` writes SVG sheets of two sample designs in
seven formats. `cargo test -p layout-adapt` covers the behaviour above.

## Known limits

- The rules are heuristics, tested on simple card designs. Dense or unusual
  compositions will need overrides.
- Text inside a group (for example a label on a button) scales with the group
  and does not rewrap, except for a text with accent bars beside it. The app
  passes on only the designer's small groups that have pieces side by side (a
  price set in pieces, stars beside their score); other groups are for tidying
  the layer list and are ignored. Rotated
  elements scale uniformly.
- A `TextMeasurer` should wrap the way the renderer does, also between words
  written without spaces (Chinese, Japanese). The engine leaves one pixel to
  spare on the boxes it sizes.
- Right to left is judged for the whole design, by which way most of its
  letters run. Words drawn as outlines don't count.
- Profile pictures that overlap LinkedIn, X and Facebook covers are not
  modelled as unsafe areas.

## Preset sources (checked 2026-12-23)

Third-party summaries, not the platforms' own pages:

- Instagram sizes and organic story margins:
  <https://www.post-bridge.com/blog/instagram-post-sizes>
- Meta ad safe zone (14% top, 35% bottom, 6% sides):
  <https://terrads.com/blog/meta-safe-zones-are-percentages>
- TikTok safe zone: <https://www.manypixels.co/blog/social-media-design/tiktok-ad-specs>
- Facebook, LinkedIn, X, YouTube, Pinterest, Threads:
  <https://www.linearity.io/guide/social-media-image-sizes/>

WhatsApp Status reuses the Instagram story values and was not checked separately.
