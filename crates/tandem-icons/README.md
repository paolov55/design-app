# tandem-icons

`brand/kinwell.svg` is the Kinwell logo; the app icons use its "k".

Original icon set and app icon for the Tandem editor, drawn from
`design-app-docs/interface/interface.md`. It replaces `design-app-docs/interface/icons/`:
the 23 names used there are unchanged.

## Using it

Add the crate as `crates/tandem-icons`. It has no dependencies by default.

With egui (needs `egui_extras` with the `svg` feature, and `egui_extras::install_image_loaders(ctx)`):

```rust
use tandem_icons::Icon;

let source = egui::ImageSource::Bytes {
    uri: Icon::Move.uri().into(),
    bytes: Icon::Move.svg().as_bytes().into(),
};
ui.add(egui::Image::new(source).fit_to_exact_size(egui::Vec2::splat(20.0)).tint(colour));
```

Without `egui_extras`: enable the `raster` feature, call `Icon::Move.rgba(physical_px)` and upload
the result as a texture (`egui::ColorImage::from_rgba_unmultiplied`).

Window icon:

```rust
let icon = eframe::icon_data::from_png_bytes(tandem_icons::app::WINDOW_PNG)?;
let viewport = egui::ViewportBuilder::default().with_icon(icon);
```

The image snippet was checked against egui and egui_extras 0.38.1 (all 90 icons load); the
window icon lines were not compiled.

## Names

`svg/<name>.svg`, and `Icon::<NameInCamelCase>` in Rust.

| Area | Names |
|---|---|
| Tool rail | `move` `format` `text` `rectangle` `ellipse` `line` `image` `eyedropper` `hand` `zoom` |
| Later tools | `pen` `crop` `zoom-out` |
| Scope | `scope-all` (All formats) `scope-one` (This format) `apply-to-all` `reset-shared` |
| Format presets | `preset-feed` `preset-story` `preset-square` `preset-tall` `preset-wide` `preset-link` `preset-thumbnail` `preset-custom` |
| Formats | `resize-format` `safe-zones` |
| Layers | `eye` `eye-off` `lock` `unlock` `group` `ungroup` `bring-forward` `send-backward` `bring-to-front` `send-to-back` |
| Align | `align-left` `align-hcenter` `align-right` `align-top` `align-vcenter` `align-bottom` `distribute-h` `distribute-v` |
| Text | `text-align-left` `text-align-center` `text-align-right` `text-valign-top` `text-valign-middle` `text-valign-bottom` `bold` `italic` `underline` `strikethrough` `font-size` `line-height` |
| Inspector | `rotation` `corner-radius` `opacity` `stroke-width` |
| File, edit | `file-new` `file-open` `save` `save-as` `export` `export-all` `undo` `redo` `cut` `copy` `paste` `paste-in-place` `duplicate` `delete` `rename` |
| View | `fit-all` `fit-selection` `panels` `snapping` |
| Controls | `plus` `minus` `close` `check` `chevron-up` `chevron-down` `chevron-left` `chevron-right` `more` `grip` `search` `settings` `help` `info` `warning` |

## Drawing rules

24 px grid, 1.75 stroke, round caps and joins, pure white only. Colour comes from the tint:
secondary text colour normally, white on the active tool, `#111111` on the blue or orange scope fill.
The override dot and count pill are drawn by the UI, not by an icon.

## App icon (`app-icon/`)

Two formats of one design: a blue feed card and an orange story card.

| File | For |
|---|---|
| `kinwell.ico` | Windows executable and installer (16 to 256) |
| `kinwell.icns` | macOS `.app` bundle (16 to 1024, with the macOS margin from 64 up) |
| `kinwell-document.ico`, `.icns` | `.kinwell` (and older `.tandem`) file association |
| `png/kinwell-<size>.png` | Window icon, Linux, store art |
| `kinwell.svg`, `kinwell-mac.svg`, `kinwell-<16..32>.svg` | Sources. The small ones are fitted to whole pixels |

## Commands

```
cargo test --features raster
cargo run --features raster --example build_assets    # rebuild PNG, ICO, ICNS
cargo run --features raster --example contact_sheet   # rebuild preview/
```
