# Changed copy of epaint 0.38.1

egui lays all text out from left to right, so Arabic and Urdu would read in the
wrong order. This copy of [epaint](https://crates.io/crates/epaint) 0.38.1 (MIT
OR Apache-2.0, by Emil Ernerfeldt and the egui authors) adds right-to-left text:

* `src/text/bidi.rs` (new): levels of the Unicode bidirectional algorithm,
  splitting runs by direction, and putting each row in reading order.
* `src/text/text_layout.rs`: calls into it, and tells harfrust the direction.
* `src/text/text_layout_types.rs`: `Glyph` keeps where to move it.
* `Cargo.toml`: depends on `unicode-bidi`; benches are left out.

Text without right-to-left letters is laid out exactly as before. Text cursors
and selections still count from the left.

When egui is upgraded, apply the same changes to the new epaint, or remove this
folder and the `[patch.crates-io]` entry if egui handles right-to-left text.
