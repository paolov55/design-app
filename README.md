<p align="center">
  <img src="docs/images/logo.svg" alt="Kinwell" width="300">
</p>

# Kinwell Design

**One post, every format.** A desktop design app for Windows and macOS, written in Rust,
where one design is edited in several formats (feed, story, square and others) at the
same time.

![The editor, with one event poster laid out as feed, story, square, link preview and pin](docs/images/editor.png)

Version 1.0 is not released yet. A draft of its notes is in
[docs/releases/1.0.md](docs/releases/1.0.md)
([português](docs/releases/1.0.pt-BR.md)).

## What it does today

* **Every format at once.** Add, move or restyle a layer and it changes in all formats.
  A format can keep its own version of anything, marked in orange.
* **A place to start.** Pick where the post will be published, or take one of 19
  templates, three of them carousels.
* **Photo tools.** Crop, colour and light, levels and curves, filters, looks, selections,
  background removal, retouching and layer effects.
* **Drawing and type.** Pen and shape tools, Pathfinder, gradients, text on a path,
  symbols, tables, charts and QR codes.
* **Files from other programs.** Opens Photoshop, Illustrator, PDF, SVG, PowerPoint and
  picture files.
* **Export.** All formats in one step as PNG, JPG, WebP, TIFF, GIF, AVIF, PDF, SVG, PSD or
  PowerPoint, or one set of files for each row of a spreadsheet.
* **AI.** Connect an assistant such as Claude over MCP, or type requests with your own
  Anthropic API key. Each change it makes can be undone.
* **Eleven languages**, right-to-left ones included.

![A change kept to the story: the other formats are dimmed and the story is marked in orange](docs/images/one-format.png)

| New design | Export |
|---|---|
| ![The first screen, where the formats are picked](docs/images/start.png) | ![The export window, listing every file it will write](docs/images/export.png) |

## Install

Until 1.0 is published there is no download page. Installers are built by GitHub Actions:
open a run of *Actions → Installers* and take one from *Artifacts* (you need to be signed
in to GitHub, and they are kept for 7 days).

* **Windows** 10 or 11, 64-bit: a per-user installer that needs no administrator rights, or
  a portable zip.
* **macOS** 11 or newer: one disk image for Apple silicon and Intel Macs.

The builds are not signed yet, so each system warns before the first start:
[how to open an unsigned build](docs/BUILDING.md#opening-an-unsigned-build).

## Run it

```
cargo run --release -p tandem-app              # empty document
cargo run --release -p tandem-app -- --sample  # example campaign in three formats
```

**File > New from template** (Ctrl+Shift+N, Cmd on macOS) starts from one of the
designs in `crates/tandem-templates`.

## How editing works

Every format shows the same layers. The bar above the canvas (or **Q**) sets the scope:

* **All formats**: changes apply everywhere. Moving something also moves it in the
  formats you have not adjusted by hand.
* **One format**, picked by its name: changes stay in the format you are working on. An
  orange mark shows what differs, and it can be linked again or applied to all.

Tools and shortcuts follow common design software: V move, T text, R rectangle,
O ellipse, H or Space pan, Z zoom, Ctrl (Cmd on macOS) + Z, C, V, D, Alt+drag to copy.

The Gradient tool (G) draws the selected shape's gradient over it: drag its ends, drag or
Alt-click its colour stops, and click the line to add one.

Moving a layer snaps to edges, centres and equal gaps; hold Alt over another layer to
measure to it. Rulers (Ctrl+R) give draggable guides: one pulled out in "All formats"
keeps its distance to the same edge in every format. **View > Guides and grid > Layout grid**
adds columns and rows that scale with each format.

Ctrl+G groups layers. A click takes the whole group, a double-click (or Enter) goes into
it and Ctrl+click reaches a layer directly. A group aligns and distributes as one. Grouping
is the same in every format. A selected group has its own opacity and blend mode: it
fades and blends as one object, and "Pass through" (the start) lets each layer blend with
what is under the group. Both can differ between formats.

A format 1080 wide for each slide, and no taller than a story, is a carousel. **Object >
Carousel** adds, copies, moves and deletes slides, as do the buttons under the format. In
"All formats" every format with as many slides changes with it. A picture or shape can
run from one slide into the next, and the export cuts the slides apart, numbered (ticked by
default for a design with a carousel).

Unsaved work is copied aside every few seconds. If the app stops without closing,
it offers that copy at the next start. Your own file is only written when you save.

A format other than the one the design was made in can be arranged in more than one way.
With nothing selected, **Layout** in the panel on the right shows each as a small picture,
such as the two sides swapped, a single column, larger type, or the photo behind the words
(with a shade on it and light type so that they stay readable). The format keeps the one
picked, and later changes to the design follow it.

To start from designs made elsewhere, open a Photoshop, Illustrator, PDF or SVG file.
Pick or drop several at once, such as a feed and a story version of one card, and they become
one design with a format for each, sharing the layers they have in common.

**Help > How to use Kinwell** walks through the common jobs and says where things are
for someone coming from other design software. It is written in `panels/help.rs`.

## Pictures

Select an image to crop it (**C**), rotate, flip, straighten and adjust its colours, from the
panel on the right or the Image menu. The picture itself is never changed. Every format crops
the same picture to its own shape; **Position** chooses which part stays in view.

The **Filter** menu blurs, sharpens, adds noise, reduces the grain of photos taken in poor light (**Reduce Noise**) and more. Each filter stays in the panel's
list, where its settings and strength can be changed or switched off later. Layers have all
of Photoshop's blend modes.

**Levels** (**Ctrl+L**) and **Curves** (**Ctrl+M**) work over the picture's histogram. **More**, or
Image → Adjustments, has colour balance, photo filter, channel mixer, gradient map, black and
white, posterize and threshold.

**Image → Looks** (also in the picture panel) gives the selected pictures a ready-made style
(warm, cool, vivid, soft matte, faded film, black and white), in place of their colour and light
settings. **Save as look** keeps one picture's settings under a name, to give to others, so a
series of posts matches. Brush work, masked adjustments, blurs and distortions stay as they were.
To do the same without naming a look, use **Image → Copy adjustments** on one picture, select
the others and **Paste adjustments**; this takes noise reduction along too.

**Hue/Saturation** can change one family of colours alone (reds, yellows, greens, cyans, blues
or magentas), for example to shift a product's colour and leave the rest of the photo.

**Image → New adjustment layer** adds one as a layer instead, which changes everything below
it. Its opacity, blend mode and box say how much and where; it can fade towards the top or
bottom, or be limited to the layer under it. With one selected, the eraser keeps it off what you
brush over and the brush brings it back.

The selection tool (**W**) picks part of a picture with a rectangle, ellipse, lasso, quick
selection (paint inside a subject and it grows to where the colours end), magic
wand, by painting over it or by colour range, and **Expand** and **Soft edge** in the panel move or soften its edge. Adjustments and
filters then apply only there, or the rest can be masked away. **Ctrl+J** copies what is selected
to a new layer, with the picture left as it was, and
**Ctrl+Shift+J** cuts it out into one. Dragging the selected part with the
Move tool cuts it out and moves it (Alt drags a copy). **Fade bottom** and **Fade top** make a picture
fade out behind text. **Remove background** cuts a subject out from a plain background, with a
slider for how much goes. **Brush the mask** fixes the
rest by hand: the brush brings back and the eraser hides.
**Select subject** finds the subject with a small AI model that runs on your computer (no picture
is sent anywhere), and **Remove background** uses it when the backdrop is not plain. The
**Refine edge** slider lets a selection or mask follow hair and fur.
**Centre on subject** in the panel finds the subject the same way and keeps it, head first, in
view wherever a format crops the picture.
**Image > Distort corners** drags a picture's four corners, to lay it onto a screen or a wall.
Drag inside a selection to move its outline; **Image > Crop to selection** keeps the box around it. Masks stick to the picture, so
they cover the same things in every format. With a selection, **Delete** clears what is selected
and keeps the layer, and **Alt+Delete** fills it with the brush's colour.

Paint on a picture with the **brush** (**B**) or **eraser** (**E**), copy one part over another
with the **clone stamp** (**S**, Alt+click what to copy), or repair it with the **healing** tools
(**J**): spot healing, healing, smudge and red eye. The same group has **dodge**, **burn** and
**sponge**, which lighten, darken and take out or add colour where you brush, and **blur** and **sharpen**. **Liquify** pushes the picture the way you drag, or swells, draws in or twirls what is under the brush. **[** and **]** change the brush size.
To paint on the design itself, brush where there is no picture, or use **Object > New paint
layer** (**Ctrl+Alt+Shift+N**): a see-through picture the size of the format.
**Content-aware fill** removes what is selected. For larger objects, **Remove object (AI)**
draws the background with the LaMa network on your own computer: the first time, the app
asks before downloading it (208 MB from huggingface.co, checked before every use), and you
can delete it again. The picture is never sent anywhere. Strokes and removals are edits like
any other, so the picture stays untouched and they appear in every format.

Any layer can take **Effects**: drop shadow, glow, stroke, inner shadow, inner glow, colour and
gradient overlays, and bevel. Their sizes follow each format's scale.

## AI assistant

**Ask AI** (top right) opens the assistant.

* Prompts typed there use your own Anthropic API key, kept in the system's password store.
* **Allow AI connections** lets an assistant on the same computer, such as Claude, edit
  the open design over MCP. It is off each time the app starts, unless the person ticks
  **Keep this on when Kinwell Design starts**.
* Under **Connect an assistant (MCP)** are the steps for Claude Desktop, Claude Code or
  another assistant, a line saying who has connected, and **Check the connection**, which
  tries the link the way an assistant does and says what to fix. No API key is needed.

Under **Pictures and export** the person adds pictures the AI may place and chooses a folder
it may export to. It cannot open or write any other file.

An assistant can also make one version of the design per row it is given (names, prices,
pictures from the allowed list) into that folder, at most 25 rows at a time.

Comments pinned with the **Comment** tool can be handed to the assistant with **Let the AI
handle them**. It marks each one done, and the window shows what changed in every format,
with one button to undo all of it.

Each change made by the AI is one undo step.

## Layout

| Path | Content |
|---|---|
| `crates/tandem-core` | Document model, commands, adaptation, renderer, file format, export |
| `crates/tandem-app` | The `kinwell-design` program: window, canvas, panels, shortcuts |
| `crates/tandem-icons` | Icons and app icon |
| `crates/tandem-macos-open` | Files opened from Finder on macOS |
| `packaging` | Windows installer and macOS disk image |
| `crates/tandem-templates` | Starter designs, each laid out in five formats |
| `crates/tandem-i18n` | The interface texts in every language (see Languages below) |
| `vendor/epaint` | egui's text layout with right-to-left added (see its README-PATCH) |
| `crates/layout-adapt` | Lays a design out in another format (no UI, no app types) |
| `crates/design-export` | PNG, JPG, WebP, TIFF, GIF, AVIF, PDF, SVG and layered PSD (optionally with editable text and adjustment layers) export of every format at once, with ready-made and saved presets (File > Export with preset, or `kinwell-design --export FOLDER design.kinwell --preset NAME`), the last export repeated in one step, wide formats cut into carousel slides, one ZIP of the results, and the selection alone as a transparent PNG or an SVG (File > Export selection) |
| `crates/vector-tools` | Paths: editing, Pathfinder, offsets and shape effects |
| `crates/subject-model`, `crates/inpaint-model` | The on-device AI that finds a subject and fills in a removed object |
| `crates/raster-tools` | Photo editing: framing, adjustments, filters, masks, retouching, layer effects |
| `crates/design-import` | Reads SVG, PSD, PDF, Illustrator and image files made in other software |
| `crates/tandem-import` | Turns those files into Tandem designs, with artboards as formats |
| `crates/ai-bridge` | AI access: local MCP server and in-app prompt (see its README) |
| `assets/fonts` | Bundled fonts (Inter, Poppins, Anton, DM Serif Display for designs; Urbanist and JetBrains Mono for the interface, with Noto and Vazirmatn for other scripts; SIL Open Font License) |

## Languages

The interface speaks English, Chinese, Hindi, Spanish, Arabic, French,
Bengali, Portuguese (Brazil), Indonesian, Urdu and Russian. It follows the
computer's language; Edit > Preferences > Language chooses another. Import and export notes,
error messages and the Windows installer are translated too (the installer has
no Bengali or Urdu). New layers are named in the language in use; names saved in
a design never change. What AI tools are told and answer stays in English.

Write interface texts in English and pass them through `tandem-i18n`:

```rust
ui.button(tr("Save as…"));
ui.label(trf!("Editing {name} only.", name = format.name));
const SHAPES: [&str; 2] = [noop("Round"), noop("Square")]; // tr() where drawn
ui.button(tr("Fill##do")); // shown as "Fill"; translated apart from the noun
```

Then add the English text as a key, with its translation, to every file in
`crates/tandem-i18n/lang`. `cargo test -p tandem-i18n` fails and lists what is
missing. It also fails when a text in the app's source skips `tr`. In
`design-export`, `design-import`, `tandem-core`, `tandem-import` and
`ai-bridge` it asks only for texts of two words or more, so wrap a one-word
message there yourself. Texts that no
translation should change (paths, key names) go in
`crates/tandem-i18n/tests/untranslated.txt`. A helper that translates what it is
given goes in `KEY_ARGUMENTS` in `tests/complete.rs`. The files that are not
converted yet, or stay in English, are listed in `tests/pending.txt`.

## Installers

See [docs/BUILDING.md](docs/BUILDING.md) to build the Windows installer and the
macOS disk image, and [docs/SIGNING.md](docs/SIGNING.md) for what signing needs.

## Tests

```
cargo test --workspace
```

On Linux the build needs the usual X11 or Wayland development packages that
`winit` uses. Windows and macOS need nothing beyond the Rust toolchain.

## Adding a part

A new library goes in its own crate under `crates/`. In the app, each area has its
own file, so work on different features rarely touches the same lines:

| To add | Edit |
|---|---|
| A menu item or button action | `Action` in `panels/mod.rs`, the menu in `panels/menu.rs`, the handler in `app/actions.rs` |
| A tool | `Tool` in `editor.rs`, the button in `panels/tool_rail.rs`, the pointer work in `canvas/pointer.rs` |
| A property of a layer | the list in `tandem-core/src/props.rs`, drawing in `render.rs`, controls in `panels/inspector.rs` |
| A kind of edit | `Command` in `tandem-core/src/command.rs` |

Every change to a document goes through a `Command`, so it can be undone, respects
the scope, and is available to AI tools. `Editor::apply_batch` applies several
commands as one undo step.
