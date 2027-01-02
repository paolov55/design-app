//! Finding a command by name, including the name Photoshop or Illustrator
//! gives it.

use crate::looks::Looks;
use std::path::PathBuf;
use tandem_i18n::{noop, tr, trf};

use eframe::egui::{self, Align2, Key, Modifiers, RichText, vec2};

use crate::canvas::Canvas;
use crate::editor::{Editor, Tool};
use crate::keymap::{Chord, Target, id_of};
use crate::theme;

use super::menu::{Command, commands};
use super::*;

/// The open search: what is typed and which result is marked.
#[derive(Default)]
pub struct Search {
    query: String,
    at: usize,
}

/// What a line of the results does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found {
    Run(Action),
    Tool(Tool),
}

/// How the search ended.
pub enum Outcome {
    Stay,
    Close,
    Pick(Found),
}

/// Other names for commands and tools, mostly Adobe's. Keyed by ours.
const ALSO: &[(&str, &str)] = &[
    (noop("Make symbol"), noop("create component")),
    (
        noop("Reset own changes"),
        noop("reset to shared link again revert override"),
    ),
    (noop("Content-aware fill"), noop("delete object patch heal")),
    (noop("Replace image…"), noop("relink swap picture")),
    (noop("Leave outline view"), noop("preview")),
    (noop("Move"), noop("selection tool")),
    (noop("Edit points"), noop("direct selection tool anchor")),
    (noop("Subject"), noop("select subject object")),
    (
        noop("Distort corners"),
        noop("perspective free transform mockup"),
    ),
    (noop("Make 3D"), noop("extrude rotate depth")),
    (
        noop("Export from spreadsheet…"),
        noop("data merge variables data sets bulk create csv"),
    ),
    (
        noop("Package…"),
        noop("collect for output fonts links hand off share folder"),
    ),
    (noop("Format"), noop("artboard")),
    (
        noop("Select part of a picture"),
        noop("marquee lasso magic wand object selection"),
    ),
    (noop("Healing"), noop("spot healing remove tool")),
    (noop("Clone stamp"), noop("rubber stamp")),
    (noop("Measure"), noop("ruler tool")),
    (noop("Comment"), noop("note annotation tool")),
    (noop("Hand"), noop("pan")),
    (
        noop("Save to library"),
        noop("add to creative cloud libraries logo asset"),
    ),
    (noop("Paint bucket"), noop("live paint bucket fill")),
    (noop("Scale"), noop("resize transform")),
    (noop("Reflect"), noop("mirror flip")),
    (noop("Path eraser"), noop("erase path")),
    (noop("Width"), noop("variable width stroke profile")),
    (noop("Crop image"), noop("crop tool")),
    (noop("Text"), noop("type tool")),
    (noop("Place image"), noop("import place embedded")),
    (
        noop("Place image or design…"),
        noop("import open as layer place embedded"),
    ),
    (
        noop("Export all formats…"),
        noop("export as save for web export for screens"),
    ),
    ("PNG…", noop("quick export")),
    (noop("Copy format as picture"), noop("copy merged")),
    (noop("Paste in place"), noop("paste on top")),
    (noop("Duplicate"), noop("copy layer layer via copy")),
    (noop("Deselect"), noop("select none")),
    (noop("Inverse"), noop("invert selection")),
    (noop("Increase size"), noop("font size bigger larger text")),
    (noop("Decrease size"), noop("font size smaller text")),
    (noop("Centre text"), noop("center align paragraph")),
    (noop("Align text left"), noop("paragraph")),
    (noop("Align text right"), noop("paragraph")),
    (
        noop("Create outlines"),
        noop("type outlines convert to shape"),
    ),
    (
        noop("Convert to path"),
        noop("expand appearance convert to curves"),
    ),
    (
        noop("Unite"),
        noop("merge shapes combine shapes union boolean"),
    ),
    (
        noop("Subtract front"),
        noop("minus front boolean difference"),
    ),
    (noop("Intersect"), noop("boolean")),
    (noop("Exclude overlap"), noop("boolean xor")),
    (noop("Colours"), noop("live trace vectorize")),
    (noop("Black and white"), noop("live trace vectorize")),
    (noop("Put text on path"), noop("type on a path")),
    (
        noop("UPPERCASE"),
        noop("all caps capital letters change case"),
    ),
    (noop("lowercase"), noop("small letters change case")),
    (noop("Title Case"), noop("capitalize words change case")),
    (noop("Sentence case"), noop("change case")),
    (noop("Small caps"), noop("opentype small capitals")),
    (noop("Stylistic alternates"), noop("opentype glyphs")),
    (noop("Ligatures on or off"), noop("opentype")),
    (noop("Bulleted list"), noop("bullets and numbering")),
    (noop("Numbered list"), noop("bullets and numbering")),
    (
        noop("Flow text inside shape"),
        noop("area type wrap in shape"),
    ),
    (
        noop("Chart…"),
        noop("graph tool column bar line pie donut infographic"),
    ),
    (noop("Edit chart…"), noop("graph data numbers")),
    (
        noop("Table…"),
        noop("rows columns cells price list schedule"),
    ),
    (noop("Edit table…"), noop("rows columns cells refit")),
    (
        noop("Auto layout"),
        noop("stack spacing padding button figma"),
    ),
    (noop("Remove auto layout"), noop("stack spacing padding")),
    (noop("QR code…"), noop("link url scan barcode generator")),
    (noop("Edit QR code…"), noop("link url change")),
    (
        noop("Fit into top shape"),
        noop("envelope distort make with top object warp text"),
    ),
    (noop("Bring forward"), noop("arrange order")),
    (noop("Send backward"), noop("arrange order")),
    (noop("Bring to front"), noop("arrange order")),
    (noop("Send to back"), noop("arrange order")),
    (noop("Group"), noop("group layers")),
    (noop("Lock or unlock"), noop("lock layer")),
    (noop("Hide or show"), noop("visibility")),
    (
        noop("Black & White"),
        noop("desaturate grayscale greyscale"),
    ),
    (noop("Invert"), noop("negative")),
    (noop("Auto tone"), noop("auto levels")),
    (noop("Remove background"), noop("cut out select subject")),
    (noop("Levels"), noop("tonal range")),
    (noop("Hue/Saturation"), noop("colorize recolor")),
    (noop("Actual size"), noop("100% actual pixels zoom")),
    (noop("Fit all formats"), noop("zoom to fit on screen")),
    (noop("Fit selection"), noop("zoom to selection")),
    (noop("Outline view"), noop("wireframe preview mode")),
    (noop("Show or hide panels"), noop("hide interface")),
    (noop("Keyboard shortcuts"), noop("hotkeys keys")),
    (noop("AI assistant"), noop("generative prompt firefly")),
    (noop("Open sample"), noop("example demo")),
    (
        noop("Change shortcuts…"),
        noop("customize keyboard shortcuts hotkeys keymap"),
    ),
    (noop("Drop shadow"), noop("layer style effects stylize")),
    (noop("Glow"), noop("layer style effects outer glow")),
    (
        noop("Stroke around"),
        noop("layer style effects stroke outline"),
    ),
    (noop("Inner shadow"), noop("layer style effects")),
    (noop("Inner glow"), noop("layer style effects")),
    (noop("Color overlay"), noop("layer style effects colour")),
    (noop("Gradient overlay"), noop("layer style effects")),
    (noop("Bevel and emboss"), noop("layer style effects 3d")),
];

fn also(name: &str) -> &'static str {
    ALSO.iter().find(|a| a.0 == name).map_or("", |a| a.1)
}

struct Line {
    place: String,
    name: String,
    keys: String,
    enabled: bool,
    found: Found,
}

/// Everything that can be searched: the menus as they are now and the tools.
fn everything(commands: Vec<Command>) -> Vec<Line> {
    // A command in two menus, such as Create outlines, is listed once.
    let mut seen: Vec<(String, Action)> = Vec::new();
    let mut lines: Vec<Line> = commands
        .into_iter()
        .filter(|c| {
            let new = !seen.iter().any(|s| s.0 == c.name && s.1 == c.action);
            seen.push((c.name.clone(), c.action));
            new
        })
        .map(|c| Line {
            place: c.menu,
            name: c.name,
            keys: c.keys,
            enabled: c.enabled,
            found: Found::Run(c.action),
        })
        .collect();
    lines.extend(tool_rail::tools().map(|(tool, name, keys)| Line {
        place: noop("Tool").into(),
        name: name.into(),
        keys: keys.into(),
        enabled: true,
        found: Found::Tool(tool),
    }));
    lines
}

/// Where a command is, such as "Object › Pathfinder", in the language in use.
fn shown_place(place: &str) -> String {
    let parts: Vec<&str> = place.split(" › ").map(tr).collect();
    parts.join(" › ")
}

/// The lines that hold every word typed, the closest first.
fn matching(lines: Vec<Line>, query: &str) -> Vec<Line> {
    let query = folded(query.trim());
    let mut ranked: Vec<_> = lines
        .into_iter()
        .filter_map(|line| {
            let name = folded(tr(&line.name));
            let english = folded(&line.name);
            let other = folded(&format!("{} {}", also(&line.name), tr(also(&line.name))));
            // Found by the words of either language.
            let all = format!(
                "{} {} {name} {english} {other}",
                folded(&line.place),
                folded(&shown_place(&line.place)),
            );
            if !query.split_whitespace().all(|word| all.contains(word)) {
                return None;
            }
            let rank = if name.starts_with(&query) || english.starts_with(&query) {
                0
            } else if name.contains(&query) || english.contains(&query) {
                1
            } else if other.contains(&query) {
                2
            } else {
                3
            };
            let rank = if query.is_empty() { 0 } else { rank };
            Some(((rank, !line.enabled && !query.is_empty()), line))
        })
        .collect();
    ranked.sort_by_key(|r| r.0);
    ranked.into_iter().map(|r| r.1).collect()
}

pub fn command_search(
    ctx: &egui::Context,
    search: &mut Search,
    editor: &Editor,
    canvas: &Canvas,
    presets: &[&str],
    recent: &[std::path::PathBuf],
) -> Outcome {
    let area = egui::Modal::default_area(egui::Id::unique("command-search"))
        .anchor(Align2::CENTER_TOP, vec2(0.0, 72.0));
    let modal = egui::Modal::new(egui::Id::unique("command-search"))
        .area(area)
        .show(ctx, |ui| {
            ui.set_width(460.0);
            let listed = commands(ui, editor, canvas, presets, recent);
            let lines = matching(everything(listed), &search.query);
            // Before the text field, which would move its caret with these.
            let (down, up, enter) = ui.input_mut(|i| {
                let mut pressed = |k| i.consume_key(Modifiers::NONE, k);
                (
                    pressed(Key::ArrowDown),
                    pressed(Key::ArrowUp),
                    pressed(Key::Enter),
                )
            });
            let field = egui::TextEdit::singleline(&mut search.query)
                .hint_text(tr("Search tools and commands"))
                .desired_width(f32::INFINITY);
            let response = ui.add(field);
            crate::panels::field_name(ui, &response, tr("Search tools and commands"));
            response.request_focus();
            if response.changed() {
                search.at = 0;
            }
            let last = lines.len().saturating_sub(1);
            search.at = (search.at + usize::from(down)).saturating_sub(usize::from(up));
            search.at = search.at.min(last);

            let mut picked = lines
                .get(search.at)
                .filter(|l| enter && l.enabled)
                .map(|l| l.found);
            let height = (ctx.content_rect().height() - 220.0).clamp(120.0, 420.0);
            egui::ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (at, line) in lines.iter().enumerate() {
                        let row = row(ui, line, at == search.at);
                        if at == search.at && (down || up) {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() && line.enabled {
                            picked = Some(line.found);
                        }
                    }
                    if lines.is_empty() {
                        ui.label(RichText::new(tr("Nothing has that name.")).color(theme::DIM));
                    }
                });
            picked
        });
    match modal.inner {
        Some(found) => Outcome::Pick(found),
        None if modal.should_close() => Outcome::Close,
        None => Outcome::Stay,
    }
}

/// One result: its name, where it lives, and its keys.
fn row(ui: &mut egui::Ui, line: &Line, marked: bool) -> egui::Response {
    let size = vec2(ui.available_width(), 28.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    super::widgets::named(&response, marked, tr(&line.name));
    if marked || response.hovered() {
        ui.painter().rect_filled(rect, 4.0, theme::ROW_ACTIVE);
    }
    let color = if line.enabled {
        theme::TEXT
    } else {
        theme::DIM
    };
    let font = egui::FontId::proportional(12.5);
    let rtl = crate::mirror::rtl();
    let start = crate::mirror::align(rtl, Align2::LEFT_CENTER);
    let at = |x: f32| egui::pos2(crate::mirror::flip_x(rtl, rect, x), rect.center().y);
    let name = ui
        .painter()
        .text(at(rect.left() + 8.0), start, tr(&line.name), font, color);
    let small = egui::FontId::proportional(11.0);
    // Where it lives follows the name.
    let after = if rtl {
        name.left_center() - vec2(10.0, 0.0)
    } else {
        name.right_center() + vec2(10.0, 0.0)
    };
    ui.painter().text(
        after,
        start,
        shown_place(&line.place),
        small.clone(),
        theme::DIM,
    );
    let command = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    ui.painter().text(
        at(rect.right() - 8.0),
        crate::mirror::align(rtl, Align2::RIGHT_CENTER),
        crate::keymap::shown_for(ui.ctx(), &line.keys, &line.found).replace("Ctrl", command),
        small,
        theme::DIM,
    );
    response
}

/// Shortcuts with no menu entry of their own, as the app ships them.
const UNLISTED: &[(&str, &str)] = &[
    ("Q", noop("All formats / this format")),
    ("N", noop("Next format")),
    ("Shift+N", noop("Previous format")),
    ("D", noop("Default colours")),
    ("X", noop("Swap fill and line colours")),
    ("U", noop("Rectangle")),
    ("Shift+O", noop("Format")),
    ("Ctrl+Y", noop("Redo")),
    ("Ctrl+Shift+A", noop("Deselect")),
    ("Ctrl+Shift+P", noop("Place image")),
    ("Ctrl+Alt+E", noop("Export again")),
    ("Ctrl+2", noop("Lock")),
    ("Ctrl+3", noop("Hide")),
    ("Shift+0", noop("Actual size")),
];

/// Whether a command names something of the person's, such as a recent file,
/// which would not be the same thing later.
fn passing(action: Action) -> bool {
    matches!(
        action,
        Action::OpenRecent(_)
            | Action::ExportPreset(_)
            | Action::ExportFormat(_)
            | Action::ApplyLook(Looks::READY..)
            | Action::DeleteLook(_)
    )
}

/// Everything that can have a shortcut, with its name: the tools, then the
/// menus, then the keys no menu shows. Keys used by two commands are one line.
pub fn shortcut_list(
    ui: &mut egui::Ui,
    editor: &Editor,
    canvas: &Canvas,
    presets: &[&str],
    recent: &[PathBuf],
) -> Vec<(Target, String)> {
    // Names are compared in English and translated once the list is made.
    type Name = (Option<String>, String);
    let bare = |name: &str| name.trim_end_matches('…').to_string();
    let mut list: Vec<(Target, Vec<Name>)> = Vec::new();
    let mut add = |target: Target, menu: Option<&str>, name: &str, join: bool| {
        let new = (menu.map(str::to_string), name.to_string());
        match list.iter_mut().find(|row| row.0 == target) {
            // A menu may spell out what a tool's name says in short.
            Some(row) if join && !row.1.iter().any(|n| bare(name).starts_with(&bare(&n.1))) => {
                row.1.push(new);
            }
            Some(_) => {}
            None => list.push((target, vec![new])),
        }
    };
    // A tool may have two keys, as in `R or M`.
    let chords = |keys: &str| -> Vec<Chord> {
        let parts = keys.split(" or ").flat_map(|p| p.split(", "));
        parts
            .filter_map(Chord::parse)
            .filter(|c| !c.reserved())
            .collect()
    };
    for (tool, name, keys) in tool_rail::tools() {
        if keys.is_empty() {
            add(
                Target::Command(id_of(&Found::Tool(tool))),
                None,
                name,
                false,
            );
        }
        for chord in chords(keys) {
            add(Target::Key(chord), None, name, true);
        }
    }
    for command in commands(ui, editor, canvas, presets, recent) {
        if passing(command.action) {
            continue;
        }
        if command.keys.is_empty() {
            let id = id_of(&Found::Run(command.action));
            // An effect's menu line says Remove while the layer has it.
            let name = match command.action {
                Action::Effect(which) => EFFECTS[which],
                _ => &command.name,
            };
            add(
                Target::Command(id),
                Some(command.menu.as_ref()),
                name,
                false,
            );
        }
        for chord in chords(&command.keys) {
            add(Target::Key(chord), None, &command.name, true);
        }
    }
    for (keys, name) in UNLISTED {
        for chord in chords(keys) {
            add(Target::Key(chord), None, name, false);
        }
    }
    let said = |(menu, name): &Name| {
        let name = tr(name).trim_end_matches('…');
        match menu {
            Some(menu) => trf!("{menu} › {name}", menu = shown_place(menu), name),
            None => name.to_string(),
        }
    };
    let joined = |names: Vec<Name>| {
        let names = names.iter().map(said);
        names.reduce(|row, name| trf!("{row} / {name}", row, name))
    };
    list.into_iter()
        .map(|(target, names)| (target, joined(names).unwrap_or_default()))
        .collect()
}

/// What the commands with these ids do now, leaving out those greyed in the
/// menus.
pub fn keyed(
    ui: &mut egui::Ui,
    editor: &Editor,
    canvas: &Canvas,
    presets: &[&str],
    recent: &[PathBuf],
    ids: &[String],
) -> Vec<Found> {
    let commands = commands(ui, editor, canvas, presets, recent);
    let tools: Vec<Found> = tool_rail::tools()
        .map(|(tool, ..)| Found::Tool(tool))
        .collect();
    let found = |id: &String| {
        let runs = commands.iter().filter(|c| c.enabled);
        let mut all = runs
            .map(|c| Found::Run(c.action))
            .chain(tools.iter().copied());
        all.find(|f| id_of(f) == *id)
    };
    ids.iter().filter_map(found).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Document, TextEngine};

    fn lines() -> Vec<Line> {
        let editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let canvas = Canvas::default();
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut listed = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            listed = commands(ui, &editor, &canvas, &[], &[]);
        });
        output.textures_delta.clear();
        everything(listed)
    }

    fn first(query: &str) -> (String, String) {
        let line = matching(lines(), query).swap_remove(0);
        (line.place, line.name)
    }

    #[test]
    fn menus_submenus_and_tools_are_found_by_either_name() {
        let found = |place: &str, name: &str| (place.to_string(), name.to_string());
        assert_eq!(first("unite"), found("Object › Pathfinder", "Unite"));
        // With no picture picked, what can be used now comes first.
        let layer = "Image › New adjustment layer";
        assert_eq!(first("desaturate"), found(layer, "Black & White"));
        assert_eq!(first("artboard"), found("Tool", "Format"));
        assert_eq!(first("direct sel"), found("Tool", "Edit points"));
        assert_eq!(first("gauss"), found("Filter › Blur", "Gaussian Blur"));
        assert!(matching(lines(), "qqqq").is_empty());
        // What needs a selection is listed all the same, greyed.
        assert!(!matching(lines(), "align left")[0].enabled);
    }

    #[test]
    fn a_key_given_to_a_command_cannot_reach_another() {
        let lines = lines();
        for line in &lines {
            let same = lines
                .iter()
                .filter(|l| id_of(&l.found) == id_of(&line.found));
            for other in same {
                assert_eq!(other.found, line.found, "{}", id_of(&line.found));
            }
        }
    }

    #[test]
    fn every_other_name_belongs_to_something() {
        let lines = lines();
        // These need something selected to show under this name.
        let conditional = ["Create outlines", "PNG…", "Leave outline view"];
        for (name, _) in ALSO {
            let there = lines.iter().any(|l| l.name == *name);
            assert!(there || conditional.contains(name), "{name}");
        }
    }
}
