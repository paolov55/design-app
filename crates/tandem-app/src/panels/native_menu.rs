//! The menus as a tree, for a menu bar the system draws: the Mac's. It is read
//! from the menu bar the window draws elsewhere, so the two never differ.
// Elsewhere it is built only to be tested.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::path::PathBuf;

use eframe::egui::{self, Event, Key};
use tandem_i18n::tr;

use crate::canvas::Canvas;
use crate::editor::Editor;
use crate::keymap::{Chord, shown_for};

use super::menu::{Command, commands};
use super::{Action, Found};

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Menu {
        title: String,
        children: Vec<Node>,
    },
    Item {
        title: String,
        enabled: bool,
        /// The keys the system may show and listen for.
        chord: Option<Chord>,
        action: Action,
    },
    Line,
}

/// What the app is doing, which decides what can be picked.
#[derive(Clone, Copy, Default)]
pub struct Situation {
    pub start_screen: bool,
    /// A dialog is up, which keeps the window's own menus out of reach.
    pub dialog: bool,
    /// A text field or a text on the canvas has the keyboard.
    pub typing: bool,
}

/// The menus as they stand now.
pub fn menu_tree(
    ctx: &egui::Context,
    editor: &Editor,
    canvas: &Canvas,
    presets: &[&str],
    recent: &[PathBuf],
    now: Situation,
) -> Vec<Node> {
    // A `Ui` of its own, so that reading the menus moves nothing in the window.
    let away = egui::Rect::from_min_size(egui::pos2(-1e4, -1e4), egui::vec2(100.0, 40.0));
    let mut ui = egui::Ui::new(
        ctx.clone(),
        egui::Id::unique("menu-reader"),
        egui::UiBuilder::new().max_rect(away),
    );
    let commands = commands(&mut ui, editor, canvas, presets, recent);
    let shown = |c: &Command| shown_for(ctx, &c.keys, &Found::Run(c.action));
    tree(commands, shown, now)
}

fn tree(commands: Vec<Command>, shown: impl Fn(&Command) -> String, now: Situation) -> Vec<Node> {
    let mut top = Vec::new();
    for command in commands {
        // Quit is under the app's name, where a Mac keeps it.
        if command.action == Action::Quit {
            continue;
        }
        // A recent file says its folder where other commands say their keys.
        let folder = matches!(command.action, Action::OpenRecent(_));
        let chord = if folder {
            None
        } else {
            Chord::parse(&shown(&command)).filter(|c| system_takes(*c))
        };
        // The window's menus tick what is in use where keys would be.
        let ticks = matches!(
            command.action,
            Action::Language(_) | Action::ToggleUpdateCheck
        );
        let ticked = ticks && !command.keys.is_empty();
        let title = match folder {
            true if command.keys.is_empty() => command.name,
            true => format!("{}  ({})", command.name, command.keys),
            false if ticked => format!("{} {}", command.keys, tr(&command.name)),
            false => tr(&command.name).to_string(),
        };
        // The system keeps the keys of a greyed item to itself or not as it
        // likes, so the ones that edit a text are never greyed.
        let usable = !now.dialog && (!now.start_screen || on_the_start_screen(command.action));
        let enabled = chord.is_some_and(edits_text)
            || usable && (command.enabled || now.typing && chord.is_some());

        let mut line = command.after_line;
        let mut level = &mut top;
        for menu in command.menu.split(" › ") {
            let menu = tr(menu);
            let found = level
                .iter()
                .position(|n| matches!(n, Node::Menu { title, .. } if title == menu));
            let at = found.unwrap_or_else(|| {
                draw_line(level, &mut line);
                level.push(Node::Menu {
                    title: menu.to_string(),
                    children: Vec::new(),
                });
                level.len() - 1
            });
            let Node::Menu { children, .. } = &mut level[at] else {
                unreachable!("only menus are looked for");
            };
            level = children;
        }
        draw_line(level, &mut line);
        level.push(Node::Item {
            title,
            enabled,
            chord,
            action: command.action,
        });
    }
    top
}

/// Draws the line still owed, above whatever is added next. A menu does not
/// begin with one.
fn draw_line(level: &mut Vec<Node>, owed: &mut bool) {
    if std::mem::take(owed) && !level.is_empty() {
        level.push(Node::Line);
    }
}

/// Whether two trees differ at most in which items are greyed, so that the
/// menu bar can be kept and only greyed anew.
pub fn same_but_greying(a: &[Node], b: &[Node]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|pair| match pair {
            (
                Node::Menu { title, children },
                Node::Menu {
                    title: other,
                    children: inside,
                },
            ) => title == other && same_but_greying(children, inside),
            (
                Node::Item {
                    title,
                    chord,
                    action,
                    ..
                },
                Node::Item {
                    title: other,
                    chord: keys,
                    action: does,
                    ..
                },
            ) => title == other && chord == keys && action == does,
            (Node::Line, Node::Line) => true,
            _ => false,
        })
}

/// Which items are greyed, in the order they appear.
pub fn greying(nodes: &[Node]) -> Vec<bool> {
    let mut all = Vec::new();
    for node in nodes {
        match node {
            Node::Menu { children, .. } => all.extend(greying(children)),
            Node::Item { enabled, .. } => all.push(*enabled),
            Node::Line => {}
        }
    }
    all
}

/// The character a chord is written with, or the number of its function key.
pub enum Typed {
    Character(char),
    Function(u8),
}

pub fn typed(chord: Chord) -> Option<Typed> {
    let text = Chord {
        command: false,
        shift: false,
        alt: false,
        ..chord
    }
    .to_string();
    let mut characters = text.chars();
    match (characters.next()?, characters.as_str()) {
        (one, "") => Some(Typed::Character(one.to_ascii_lowercase())),
        ('F', number) => number.parse().ok().map(Typed::Function),
        _ => None,
    }
}

/// Whether the menu bar may hold the keys. It takes them before the window
/// sees them, so a key that types a letter stays out of it.
fn system_takes(chord: Chord) -> bool {
    match typed(chord) {
        Some(Typed::Character(_)) => chord.command,
        Some(Typed::Function(_)) => true,
        None => false,
    }
}

/// Keys a text field answers to as well.
fn edits_text(chord: Chord) -> bool {
    chord.command
        && !chord.alt
        && matches!(
            chord.key,
            Key::A | Key::C | Key::X | Key::V | Key::Z | Key::Y
        )
}

fn on_the_start_screen(action: Action) -> bool {
    matches!(
        action,
        Action::New
            | Action::NewFromTemplate
            | Action::Open
            | Action::OpenSample
            | Action::OpenRecent(_)
            | Action::ClearRecent
            | Action::Language(_)
            | Action::ToggleUpdateCheck
    )
}

/// What the app does about an item that was picked.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Run(Action),
    /// Behave as if the keys had reached the window.
    Press(Vec<Event>),
    /// Cmd+V: the system is asked for what it holds.
    AskClipboard,
}

/// `by_key` is whether the item's keys were pressed rather than the item
/// clicked. Pressed keys go the way they would without a menu bar, so that
/// they still mean what the tool or the field in use takes them for.
pub fn answer(action: Action, chord: Option<Chord>, by_key: bool, start_screen: bool) -> Answer {
    match chord {
        Some(chord) if action != Action::Quit && (edits_text(chord) || by_key && !start_screen) => {
            press(chord)
        }
        _ => Answer::Run(action),
    }
}

/// The events the window would have had for the chord.
fn press(chord: Chord) -> Answer {
    let plain = chord.command && !chord.shift && !chord.alt;
    match chord.key {
        Key::C if plain => Answer::Press(vec![Event::Copy]),
        Key::X if plain => Answer::Press(vec![Event::Cut]),
        Key::V if plain => Answer::AskClipboard,
        key => Answer::Press(
            [true, false]
                .map(|pressed| Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: chord.modifiers(),
                })
                .into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Document, TextEngine};

    fn command(menu: &str, name: &str, keys: &str, enabled: bool, action: Action) -> Command {
        Command {
            menu: menu.to_string(),
            name: name.to_string(),
            keys: keys.to_string(),
            enabled,
            action,
            after_line: false,
        }
    }

    fn built(commands: Vec<Command>, now: Situation) -> Vec<Node> {
        tree(commands, |c| c.keys.clone(), now)
    }

    fn items(nodes: &[Node]) -> Vec<(&str, bool, bool)> {
        let mut found = Vec::new();
        for node in nodes {
            match node {
                Node::Menu { children, .. } => found.extend(items(children)),
                Node::Item {
                    title,
                    enabled,
                    chord,
                    ..
                } => found.push((title.as_str(), *enabled, chord.is_some())),
                Node::Line => found.push(("-", false, false)),
            }
        }
        found
    }

    #[test]
    fn the_whole_menu_bar_is_read_from_the_window_s_menus() {
        let editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let canvas = Canvas::default();
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut top = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let now = Situation::default();
            top = menu_tree(ui.ctx(), &editor, &canvas, &[], &[], now);
        });
        output.textures_delta.clear();

        let titles: Vec<&str> = top
            .iter()
            .map(|node| match node {
                Node::Menu { title, .. } => title.as_str(),
                _ => panic!("only menus at the top: {node:?}"),
            })
            .collect();
        let menus = [
            "File", "Edit", "Object", "Type", "Select", "Image", "Filter", "View", "Help",
        ];
        assert_eq!(titles, menus);
        // Lines stand between groups, never first, last or twice in a row.
        fn check(nodes: &[Node]) {
            assert!(!matches!(nodes.first(), Some(Node::Line)));
            assert!(!matches!(nodes.last(), Some(Node::Line)));
            assert!(!nodes.windows(2).any(|w| w == [Node::Line, Node::Line]));
            for node in nodes {
                if let Node::Menu { children, .. } = node {
                    check(children);
                }
            }
        }
        check(&top);
        let Node::Menu { children, .. } = &top[0] else {
            unreachable!();
        };
        assert!(children.contains(&Node::Line));
        assert!(children.iter().any(|node| matches!(
            node,
            Node::Item {
                enabled: true,
                chord: Some(_),
                action: Action::Save,
                ..
            }
        )));
    }

    #[test]
    fn commands_are_grouped_under_their_menus() {
        let top = built(
            vec![
                command("File", "New", "Ctrl+N", true, Action::New),
                command(
                    "File › Open recent",
                    "a.tandem",
                    "Work",
                    true,
                    Action::OpenRecent(0),
                ),
                command("File", "Save", "Ctrl+S", true, Action::Save),
                command("Edit", "Undo", "Ctrl+Z", false, Action::Undo),
            ],
            Situation::default(),
        );
        let [Node::Menu { title, children }, Node::Menu { .. }] = top.as_slice() else {
            panic!("two menus: {top:?}");
        };
        assert_eq!(title, "File");
        assert_eq!(children.len(), 3);
        assert_eq!(
            items(&top),
            [
                ("New", true, true),
                ("a.tandem  (Work)", true, false),
                ("Save", true, true),
                // Never greyed: a text field undoes with the same keys.
                ("Undo", true, true),
            ]
        );
    }

    #[test]
    fn lines_stand_between_groups_and_never_on_top() {
        let after_line = |menu, name| Command {
            after_line: true,
            ..command(menu, name, "", true, Action::Save)
        };
        let top = built(
            vec![
                after_line("File", "Save"),
                after_line("File", "Save as…"),
                after_line("File › Export selection", "SVG…"),
            ],
            Situation::default(),
        );
        let [Node::Menu { children, .. }] = top.as_slice() else {
            panic!("one menu: {top:?}");
        };
        assert_eq!(children[1], Node::Line);
        // Above the menu inside, not at the top of it.
        assert_eq!(children[3], Node::Line);
        assert!(matches!(&children[4], Node::Menu { children, .. } if children.len() == 1));
    }

    #[test]
    fn keys_that_type_a_letter_stay_out_of_the_menu_bar() {
        let takes = |text: &str| Chord::parse(text).is_some_and(system_takes);
        let written = |text| Chord::parse(text).and_then(typed);
        assert!(matches!(
            written("Ctrl+Shift+K"),
            Some(Typed::Character('k'))
        ));
        assert!(matches!(written("F11"), Some(Typed::Function(11))));
        for yes in ["Ctrl+N", "Ctrl+Shift+]", "Ctrl+Alt+Shift+D", "Ctrl+=", "F5"] {
            assert!(takes(yes), "{yes}");
        }
        for no in [
            "V",
            "Shift+M",
            "Q",
            "]",
            "Alt+W",
            "Del",
            "Ctrl+Delete",
            "Work",
        ] {
            assert!(!takes(no), "{no}");
        }
    }

    #[test]
    fn the_start_screen_offers_only_what_opens_a_design() {
        let now = Situation {
            start_screen: true,
            ..Default::default()
        };
        let top = built(
            vec![
                command("File", "Open…", "Ctrl+O", true, Action::Open),
                command("File", "Save", "Ctrl+S", true, Action::Save),
            ],
            now,
        );
        assert_eq!(items(&top), [("Open…", true, true), ("Save", false, true)]);
    }

    #[test]
    fn greying_alone_keeps_the_menu_bar() {
        let with = |enabled, name| {
            built(
                vec![command("Object", name, "", enabled, Action::Duplicate)],
                Situation::default(),
            )
        };
        let grey = with(false, "Duplicate");
        let live = with(true, "Duplicate");
        assert!(same_but_greying(&grey, &live));
        assert!(!same_but_greying(&grey, &with(true, "Copy twice")));
        assert_eq!((greying(&grey), greying(&live)), (vec![false], vec![true]));
    }

    #[test]
    fn a_pressed_key_goes_the_way_it_would_without_the_menu_bar() {
        let chord = |text| Chord::parse(text);
        let save = answer(Action::Save, chord("Ctrl+S"), true, false);
        let Answer::Press(events) = save else {
            panic!("{save:?}");
        };
        assert!(matches!(
            events.as_slice(),
            [
                Event::Key {
                    key: Key::S,
                    pressed: true,
                    ..
                },
                Event::Key {
                    key: Key::S,
                    pressed: false,
                    ..
                },
            ]
        ));
        // A click runs the command, as it does in the window's own menus.
        assert_eq!(
            answer(Action::Save, chord("Ctrl+S"), false, false),
            Answer::Run(Action::Save)
        );
        // Copy, cut and paste reach a field whichever way they were picked.
        assert_eq!(
            answer(Action::Copy, chord("Ctrl+C"), false, false),
            Answer::Press(vec![Event::Copy])
        );
        assert_eq!(
            answer(Action::Paste, chord("Ctrl+V"), true, true),
            Answer::AskClipboard
        );
        // Quitting never depends on who has the keyboard.
        assert_eq!(
            answer(Action::Quit, chord("Ctrl+Q"), true, false),
            Answer::Run(Action::Quit)
        );
    }
}
