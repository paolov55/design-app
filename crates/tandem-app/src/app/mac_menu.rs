//! The menus in the Mac's own menu bar. What is in them comes from
//! `panels::menu_tree`; this puts it on screen and takes what is picked.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, ViewportCommand};
use muda::accelerator::{Key, KeyAccelerator, Modifiers, NamedKey};
use muda::{AboutMetadata, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSEventType};
use tandem_i18n::tr;

use super::TandemApp;
use crate::keymap::Chord;
use crate::panels::{self, Action, Answer, Node, Situation, Typed};

/// How often, at most, the menus are read again, in seconds.
const EVERY: f64 = 0.2;

const QUIT: &str = "quit";

pub(super) struct MacMenu {
    /// Kept because the system's menu bar shows it.
    menu: Menu,
    /// The menus after the app's own, in order.
    tops: Vec<Top>,
    /// Items made so far, so that no two ever share an id.
    made: usize,
    /// The picked items' ids, and whether their keys were pressed.
    picked: Receiver<(String, bool)>,
    /// Commands waiting for the frame that runs them.
    asked: Vec<Action>,
    read_at: f64,
}

/// One menu of the bar, as it was last put there.
struct Top {
    node: Node,
    submenu: Submenu,
    /// In the order they appear.
    items: Vec<Entry>,
}

struct Entry {
    id: String,
    item: MenuItem,
    action: Action,
    chord: Option<Chord>,
}

impl MacMenu {
    pub(super) fn new(ctx: &egui::Context) -> MacMenu {
        let (send, picked) = channel();
        let ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let _ = send.send((event.id.0, pressing_a_key()));
            ctx.request_repaint();
        })));
        MacMenu {
            menu: Menu::new(),
            tops: Vec::new(),
            made: 0,
            picked,
            asked: Vec::new(),
            read_at: f64::NEG_INFINITY,
        }
    }

    fn entry(&self, id: &str) -> Option<(Action, Option<Chord>)> {
        let mut entries = self.tops.iter().flat_map(|top| &top.items);
        entries.find(|e| e.id == id).map(|e| (e.action, e.chord))
    }

    /// Brings the menu bar up to date, changing as little of it as it can.
    /// Says whether some change has to wait.
    fn show(&mut self, tree: Vec<Node>) -> bool {
        if tree.len() != self.tops.len() {
            self.build(tree);
            return false;
        }
        let mut waiting = false;
        for (at, node) in tree.into_iter().enumerate() {
            if node == self.tops[at].node {
                continue;
            }
            let new = std::slice::from_ref(&node);
            if panels::same_but_greying(new, std::slice::from_ref(&self.tops[at].node)) {
                let top = &mut self.tops[at];
                for (entry, enabled) in top.items.iter().zip(panels::greying(new)) {
                    entry.item.set_enabled(enabled);
                }
                top.node = node;
            } else if a_menu_is_open() {
                // Taking a menu away while one is open leaves it painted on
                // the screen.
                waiting = true;
            } else if let Some(top) = self.top(node) {
                // The app's own menu comes first.
                self.menu.remove_at(at + 1);
                let _ = self.menu.insert(&top.submenu, at + 1);
                mark_help(&top);
                self.tops[at] = top;
            }
        }
        waiting
    }

    fn build(&mut self, tree: Vec<Node>) {
        let menu = Menu::new();
        add(&menu, &app_menu());
        self.tops = tree.into_iter().filter_map(|node| self.top(node)).collect();
        for top in &self.tops {
            add(&menu, &top.submenu);
        }
        menu.init_for_nsapp();
        self.tops.iter().for_each(mark_help);
        self.menu = menu;
    }

    fn top(&mut self, node: Node) -> Option<Top> {
        let Node::Menu { title, children } = &node else {
            return None;
        };
        let mut items = Vec::new();
        let submenu = self.submenu(title, children, &mut items);
        Some(Top {
            node,
            submenu,
            items,
        })
    }

    fn submenu(&mut self, title: &str, children: &[Node], items: &mut Vec<Entry>) -> Submenu {
        let submenu = Submenu::new(escaped(title), true);
        for node in children {
            match node {
                Node::Line => append(&submenu, &PredefinedMenuItem::separator()),
                Node::Menu { title, children } => {
                    let inside = self.submenu(title, children, items);
                    append(&submenu, &inside);
                }
                Node::Item {
                    title,
                    enabled,
                    chord,
                    action,
                } => {
                    self.made += 1;
                    let id = self.made.to_string();
                    let item = MenuItem::with_id(id.clone(), escaped(title), *enabled, None);
                    set_keys(&item, *chord);
                    append(&submenu, &item);
                    items.push(Entry {
                        id,
                        item,
                        action: *action,
                        chord: *chord,
                    });
                }
            }
        }
        submenu
    }
}

/// Gives the Help menu the system's search through the menus.
fn mark_help(top: &Top) {
    if matches!(&top.node, Node::Menu { title, .. } if title == tr("Help")) {
        top.submenu.set_as_help_menu_for_nsapp();
    }
}

fn a_menu_is_open() -> bool {
    MainThreadMarker::new()
        .and_then(|main| NSApplication::sharedApplication(main).mainMenu())
        .and_then(|menu| menu.highlightedItem())
        .is_some()
}

/// The menu under the app's name, which every Mac app has.
fn app_menu() -> Submenu {
    let menu = Submenu::new("Kinwell Design", true);
    let about = AboutMetadata {
        name: Some("Kinwell Design".into()),
        version: Some(env!("CARGO_PKG_VERSION").into()),
        ..Default::default()
    };
    append(
        &menu,
        &PredefinedMenuItem::about(Some(tr("About Kinwell Design")), Some(about)),
    );
    append(&menu, &PredefinedMenuItem::separator());
    append(&menu, &PredefinedMenuItem::services(Some(tr("Services"))));
    append(&menu, &PredefinedMenuItem::separator());
    append(
        &menu,
        &PredefinedMenuItem::hide(Some(tr("Hide Kinwell Design"))),
    );
    append(
        &menu,
        &PredefinedMenuItem::hide_others(Some(tr("Hide Others"))),
    );
    append(&menu, &PredefinedMenuItem::show_all(Some(tr("Show All"))));
    append(&menu, &PredefinedMenuItem::separator());
    // Not the system's Quit, which would close without asking to save.
    let quit = MenuItem::with_id(QUIT, tr("Quit Kinwell Design"), true, None);
    set_keys(&quit, Chord::parse("Ctrl+Q"));
    append(&menu, &quit);
    menu
}

fn add(menu: &Menu, item: &dyn IsMenuItem) {
    // Only a kind of item the Mac cannot have is refused.
    let _ = menu.append(item);
}

fn append(menu: &Submenu, item: &dyn IsMenuItem) {
    let _ = menu.append(item);
}

/// A lone `&` in a menu's text marks a letter to underline elsewhere.
fn escaped(title: &str) -> String {
    title.replace('&', "&&")
}

fn set_keys(item: &MenuItem, chord: Option<Chord>) {
    let Some(chord) = chord else {
        return;
    };
    let key = match panels::typed(chord) {
        Some(Typed::Character(character)) => Key::Character(character.to_string()),
        Some(Typed::Function(number)) => match function_key(number) {
            Some(key) => Key::Named(key),
            None => return,
        },
        None => return,
    };
    let mut modifiers = Modifiers::empty();
    modifiers.set(Modifiers::META, chord.command);
    modifiers.set(Modifiers::ALT, chord.alt);
    modifiers.set(Modifiers::SHIFT, chord.shift);
    // Without them in the menu the keys still reach the window.
    let _ = item.set_key_accelerator(Some(KeyAccelerator::new(modifiers, key)));
}

fn function_key(number: u8) -> Option<NamedKey> {
    use NamedKey::*;
    let keys = [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12];
    keys.get(usize::from(number).checked_sub(1)?).copied()
}

/// Whether the item being picked was picked with its keys.
fn pressing_a_key() -> bool {
    MainThreadMarker::new()
        .and_then(|main| NSApplication::sharedApplication(main).currentEvent())
        .is_some_and(|event| event.r#type() == NSEventType::KeyDown)
}

impl TandemApp {
    /// Turns what was picked into input, before the frame reads it.
    pub(super) fn mac_menu_input(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        while let Ok((id, by_key)) = self.mac_menu.picked.try_recv() {
            let (action, chord) = match self.mac_menu.entry(&id) {
                Some(entry) => entry,
                None if id == QUIT => (Action::Quit, Chord::parse("Ctrl+Q")),
                None => continue,
            };
            match panels::answer(action, chord, by_key, self.start.is_some()) {
                Answer::Run(action) => self.mac_menu.asked.push(action),
                Answer::Press(events) => input.events.extend(events),
                Answer::AskClipboard => ctx.send_viewport_cmd(ViewportCommand::RequestPaste),
            }
        }
    }

    /// Runs the picked commands and keeps the menu bar up to date.
    pub(super) fn mac_menu_frame(&mut self, ctx: &egui::Context) {
        let dialog = ctx.memory(|m| m.top_modal_layer().is_some());
        for action in std::mem::take(&mut self.mac_menu.asked) {
            if !dialog || action == Action::Quit {
                self.run(ctx, action);
            }
        }
        let now = ctx.input(|i| i.time);
        let due = self.mac_menu.read_at + EVERY;
        if now < due {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(due - now));
            return;
        }
        self.mac_menu.read_at = now;
        let situation = Situation {
            start_screen: self.start.is_some(),
            dialog,
            typing: ctx.egui_wants_keyboard_input() || self.canvas.is_editing_text(),
        };
        let presets: Vec<&str> = self.export_presets.offered().collect();
        let tree = panels::menu_tree(
            ctx,
            &self.editor,
            &self.canvas,
            &presets,
            self.recent.files(),
            situation,
        );
        if self.mac_menu.show(tree) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(EVERY));
        }
    }
}
