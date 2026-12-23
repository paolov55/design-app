# Tandem

A desktop design app for Windows and macOS, written in Rust, where one design is
edited in several formats (feed, story, square and others) at the same time.

## Run it

```
cargo run --release -p tandem-app              # empty document
cargo run --release -p tandem-app -- --sample  # example campaign in three formats
```

## How editing works

Every format shows the same layers. The switch at the top left (or **Q**) sets the scope:

* **All formats**: changes apply everywhere. Moving something also moves it in the
  formats you have not adjusted by hand.
* **This format**: changes stay in the format you are working on. An orange dot
  marks what differs, and can be reset or applied to all.

Tools and shortcuts follow common design software: V move, T text, R rectangle,
O ellipse, H or Space pan, Z zoom, Ctrl (Cmd on macOS) + Z, C, V, D, Alt+drag to copy.

## Layout

| Path | Content |
|---|---|
| `crates/tandem-core` | Document model, commands, adaptation, renderer, file format, export |
| `crates/tandem-app` | The `tandem` program: window, canvas, panels, shortcuts |
| `crates/tandem-icons` | Icons and app icon |
| `assets/fonts` | Bundled fonts (Inter and Poppins, SIL Open Font License) |

## Tests

```
cargo test --workspace
```

On Linux the build needs the usual X11 or Wayland development packages that
`winit` uses. Windows and macOS need nothing beyond the Rust toolchain.
