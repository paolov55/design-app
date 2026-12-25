//! The person's own keys.
//!
//! A shortcut is known by the key it ships with. Changing one does not touch
//! the code that reads keys: a press of the new key is turned into a press of
//! the old one before anything sees it.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, Event, Key, Modifiers};

/// A key with the modifiers held for it. `command` is Cmd on macOS and Ctrl
/// elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub command: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: Key,
}

/// The punctuation egui names in words, as menus write it.
const SIGNS: [(Key, &str); 10] = [
    (Key::OpenBracket, "["),
    (Key::CloseBracket, "]"),
    (Key::Equals, "="),
    (Key::Minus, "-"),
    (Key::Semicolon, ";"),
    (Key::Quote, "'"),
    (Key::Backslash, "\\"),
    (Key::Slash, "/"),
    (Key::Backtick, "`"),
    (Key::Comma, ","),
];

impl Chord {
    /// The chord a key press stands for. With Shift held a key may arrive
    /// under the name of the character it types.
    pub fn pressed(key: Key, modifiers: Modifiers) -> Chord {
        let key = match key {
            Key::OpenCurlyBracket => Key::OpenBracket,
            Key::CloseCurlyBracket => Key::CloseBracket,
            Key::Exclamationmark => Key::Num1,
            Key::Questionmark => Key::Slash,
            Key::Pipe => Key::Backslash,
            Key::Colon => Key::Semicolon,
            Key::Plus => Key::Equals,
            key => key,
        };
        Chord {
            command: modifiers.command,
            shift: modifiers.shift,
            alt: modifiers.alt,
            key,
        }
    }

    /// Reads a chord as menus write it, such as `Ctrl+Shift+K` or `]`.
    pub fn parse(text: &str) -> Option<Chord> {
        let mut rest = text;
        let mut modifier = |name: &str| {
            let found = rest.strip_prefix(name);
            rest = found.unwrap_or(rest);
            found.is_some()
        };
        let command = modifier("Ctrl+");
        let alt = modifier("Alt+");
        let shift = modifier("Shift+");
        let key = match rest {
            ">" | "." => Key::Period,
            "<" => Key::Comma,
            _ => match SIGNS.iter().find(|s| s.1 == rest) {
                Some(sign) => sign.0,
                None => Key::from_name(rest)?,
            },
        };
        Some(Chord {
            command,
            shift,
            alt,
            key,
        })
    }

    fn modifiers(self) -> Modifiers {
        let mac = cfg!(target_os = "macos");
        Modifiers {
            alt: self.alt,
            shift: self.shift,
            ctrl: self.command && !mac,
            mac_cmd: self.command && mac,
            command: self.command,
        }
    }

    /// Keys that work the app itself and cannot be moved or taken.
    pub fn reserved(self) -> bool {
        let plain = !self.command && !self.alt;
        matches!(
            self.key,
            Key::Escape
                | Key::Enter
                | Key::Delete
                | Key::Backspace
                | Key::Space
                | Key::ArrowUp
                | Key::ArrowDown
                | Key::ArrowLeft
                | Key::ArrowRight
        ) // The number keys set opacity.
            || plain && !self.shift && is_digit(self.key)
            // The system's copy, cut and paste.
            || self.command && !self.alt && matches!(self.key, Key::C | Key::X | Key::V) && !self.shift
    }

    /// Whether it may be changed to while a text is being typed: it must not
    /// be a letter to type, nor one of the keys that edit the text.
    fn leaves_typing_alone(self) -> bool {
        self.command
            && !matches!(
                self.key,
                Key::A | Key::Z | Key::Y | Key::C | Key::X | Key::V
            )
    }
}

fn is_digit(key: Key) -> bool {
    matches!(
        key,
        Key::Num0
            | Key::Num1
            | Key::Num2
            | Key::Num3
            | Key::Num4
            | Key::Num5
            | Key::Num6
            | Key::Num7
            | Key::Num8
            | Key::Num9
    )
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.command {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        match SIGNS.iter().find(|s| s.0 == self.key) {
            Some(sign) => f.write_str(sign.1),
            None if self.key == Key::Period => f.write_str("."),
            None => f.write_str(self.key.name()),
        }
    }
}

/// A ready-made set: pairs of the key to press and the shipped key it then
/// stands for.
pub struct Preset {
    pub name: &'static str,
    keys: &'static [(&'static str, &'static str)],
}

pub const PRESETS: [Preset; 4] = [
    Preset {
        name: "Kinwell",
        keys: &[],
    },
    Preset {
        name: "Photoshop",
        keys: &[
            // Marquee and lasso, which here are one tool.
            ("M", "W"),
            ("L", "W"),
        ],
    },
    Preset {
        name: "Illustrator",
        keys: &[
            ("R", "Shift+R"),
            ("S", "Shift+S"),
            ("L", "O"),
            ("\\", "L"),
            ("N", "Shift+P"),
            ("C", "Shift+K"),
            ("Ctrl+Y", "Ctrl+Shift+Y"),
        ],
    },
    Preset {
        name: "Figma",
        keys: &[
            ("K", "Shift+S"),
            ("Shift+R", "Ctrl+R"),
            ("Ctrl+Y", "Ctrl+Shift+Y"),
            ("Ctrl+/", "Ctrl+K"),
        ],
    },
];

/// What each changed key does: the shipped key it stands for, or nothing
/// when its command was moved away from it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keymap {
    keys: Vec<(Chord, Option<Chord>)>,
}

impl Keymap {
    pub fn preset(preset: &Preset) -> Keymap {
        let mut map = Keymap::default();
        for (press, shipped) in preset.keys {
            if let (Some(press), Some(shipped)) = (Chord::parse(press), Chord::parse(shipped)) {
                map.keys.push((press, Some(shipped)));
            }
        }
        map
    }

    /// Whether these are the keys of `preset`, in whatever order.
    pub fn is(&self, preset: &Preset) -> bool {
        self.written() == Keymap::preset(preset).written()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    fn entry(&self, press: Chord) -> Option<Option<Chord>> {
        self.keys.iter().find(|k| k.0 == press).map(|k| k.1)
    }

    /// The shipped key that pressing `press` stands for.
    pub fn does(&self, press: Chord) -> Option<Chord> {
        self.entry(press).unwrap_or(Some(press))
    }

    /// The keys that now run what shipped on `shipped`.
    pub fn current(&self, shipped: Chord) -> Vec<Chord> {
        let own = self.entry(shipped).is_none().then_some(shipped);
        let added = self.keys.iter().filter(|k| k.1 == Some(shipped));
        own.into_iter().chain(added.map(|k| k.0)).collect()
    }

    fn set(&mut self, press: Chord, does: Option<Chord>) {
        self.keys.retain(|k| k.0 != press);
        if does != Some(press) {
            self.keys.push((press, does));
        }
    }

    /// Moves what shipped on `shipped` to `press` alone. Returns the shipped
    /// key of whatever had `press` before and has lost it.
    pub fn assign(&mut self, shipped: Chord, press: Chord) -> Option<Chord> {
        let lost = self.does(press).filter(|d| *d != shipped);
        self.clear(shipped);
        self.set(press, Some(shipped));
        lost
    }

    /// Leaves what shipped on `shipped` without a key.
    pub fn clear(&mut self, shipped: Chord) {
        self.keys.retain(|k| k.1 != Some(shipped));
        if self.entry(shipped).is_none() {
            self.set(shipped, None);
        }
    }

    /// Gives what shipped on `shipped` its own key back, and only that.
    pub fn reset(&mut self, shipped: Chord) -> Option<Chord> {
        self.assign(shipped, shipped)
    }

    pub fn changed(&self, shipped: Chord) -> bool {
        self.current(shipped) != [shipped]
    }

    /// A menu's text for a shortcut, such as `R or M`, with the keys that
    /// work now in place of those that changed.
    pub fn shown(&self, text: &str) -> String {
        if self.is_empty() {
            return text.to_string();
        }
        if let Some(chord) = Chord::parse(text) {
            if !self.changed(chord) {
                return text.to_string();
            }
            let current: Vec<String> = self.current(chord).iter().map(Chord::to_string).collect();
            return if current.is_empty() {
                "—".to_string()
            } else {
                current.join("/")
            };
        }
        for between in [", ", " or "] {
            if text.contains(between) {
                let parts: Vec<String> = text.split(between).map(|p| self.shown(p)).collect();
                return parts.join(between);
            }
        }
        text.to_string()
    }

    /// Turns presses of changed keys into presses of the shipped ones.
    /// `frame` is the modifiers held, which the shortcuts also read.
    pub fn translate(&self, events: &mut Vec<Event>, frame: &mut Modifiers, typing: bool) {
        if self.is_empty() {
            return;
        }
        events.retain_mut(|event| {
            let Event::Key {
                key,
                pressed,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            let press = Chord::pressed(*key, *modifiers);
            if typing && !press.leaves_typing_alone() {
                return true;
            }
            if !*pressed {
                // Modifiers are often let go first, so go by the key alone.
                let moved = self.keys.iter().find(|k| k.0.key == press.key);
                if let Some((_, Some(shipped))) = moved {
                    *key = shipped.key;
                }
                return true;
            }
            match self.entry(press) {
                Some(Some(shipped)) => {
                    *key = shipped.key;
                    *modifiers = shipped.modifiers();
                    *frame = shipped.modifiers();
                    true
                }
                Some(None) => false,
                None => true,
            }
        });
    }

    fn written(&self) -> BTreeMap<String, Option<String>> {
        let keys = self.keys.iter();
        keys.map(|(press, does)| (press.to_string(), does.map(|d| d.to_string())))
            .collect()
    }

    fn read(written: BTreeMap<String, Option<String>>) -> Keymap {
        let mut map = Keymap::default();
        for (press, does) in written {
            let Some(press) = Chord::parse(&press).filter(|p| !p.reserved()) else {
                continue;
            };
            match does {
                None => map.keys.push((press, None)),
                Some(does) => {
                    if let Some(does) = Chord::parse(&does) {
                        map.keys.push((press, Some(does)));
                    }
                }
            }
        }
        map
    }

    /// Next to the app's other files.
    pub fn default_path() -> Option<PathBuf> {
        let recovery = crate::app::recovery_folder()?;
        Some(recovery.parent()?.join("keys.json"))
    }

    /// A file that is missing or cannot be read gives the shipped keys.
    pub fn load(path: Option<&PathBuf>) -> Keymap {
        let written = path
            .and_then(|p| fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        written.map(Keymap::read).unwrap_or_default()
    }

    /// If it cannot be written, the keys last until the app closes.
    pub fn save(&self, path: Option<&PathBuf>) {
        let Some(path) = path else {
            return;
        };
        if let Some(folder) = path.parent() {
            let _ = fs::create_dir_all(folder);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.written()) {
            let _ = fs::write(path, bytes);
        }
    }
}

fn id() -> egui::Id {
    egui::Id::unique("keymap")
}

/// Keeps the keys where menus and tooltips can read them.
pub fn publish(ctx: &egui::Context, map: &Keymap) {
    ctx.data_mut(|d| d.insert_temp(id(), Arc::new(map.clone())));
}

/// A shortcut's text as it should be shown now.
pub fn shown(ctx: &egui::Context, text: &str) -> String {
    match ctx.data(|d| d.get_temp::<Arc<Keymap>>(id())) {
        Some(map) => map.shown(text),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).unwrap()
    }

    #[test]
    fn chords_read_back_as_written() {
        for text in [
            "V",
            "Shift+`",
            "Ctrl+Shift+K",
            "Ctrl+Alt+Shift+D",
            "Ctrl+=",
            "Ctrl+'",
            "Ctrl+\\",
            "Ctrl+1",
            "[",
        ] {
            assert_eq!(chord(text).to_string(), text);
        }
        for (_, key, press) in PRESETS
            .iter()
            .flat_map(|p| p.keys.iter().map(move |(press, key)| (p.name, key, press)))
        {
            assert!(!chord(press).reserved(), "{press}");
            chord(key);
        }
    }

    #[test]
    fn a_taken_key_leaves_its_old_command_without_one_until_reset() {
        let mut map = Keymap::default();
        // Text onto R, which the rectangle has.
        assert_eq!(map.assign(chord("T"), chord("R")), Some(chord("R")));
        assert_eq!(map.current(chord("T")), [chord("R")]);
        assert_eq!(map.current(chord("R")), []);
        assert_eq!(map.does(chord("T")), None);
        assert_eq!(map.shown("R or M"), "— or M");
        assert_eq!(map.shown("T"), "R");
        // Moving again gives the rectangle its key back.
        assert_eq!(map.assign(chord("T"), chord("Y")), Some(chord("Y")));
        assert_eq!(map.does(chord("R")), Some(chord("R")));
        // Resetting the rectangle takes R back and leaves text without a key.
        map.assign(chord("T"), chord("R"));
        assert_eq!(map.reset(chord("R")), Some(chord("T")));
        assert_eq!(map.current(chord("R")), [chord("R")]);
        assert_eq!(map.current(chord("T")), []);
        map.reset(chord("T"));
        assert_eq!(map, Keymap::default());
    }

    #[test]
    fn a_changed_key_arrives_as_the_shipped_one() {
        let map = Keymap::preset(&PRESETS[2]);
        let press = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let turned = |event: Event, typing: bool| {
            let mut events = vec![event];
            let mut frame = Modifiers::NONE;
            map.translate(&mut events, &mut frame, typing);
            events.first().map(|e| match e {
                Event::Key { key, modifiers, .. } => (*key, modifiers.shift, frame.shift),
                _ => unreachable!(),
            })
        };
        // Illustrator's R rotates; its L draws an ellipse.
        let rotate = Some((Key::R, true, true));
        assert_eq!(turned(press(Key::R, Modifiers::NONE), false), rotate);
        let ellipse = Some((Key::O, false, false));
        assert_eq!(turned(press(Key::L, Modifiers::NONE), false), ellipse);
        // A letter being typed stays a letter.
        let typed = Some((Key::R, false, false));
        assert_eq!(turned(press(Key::R, Modifiers::NONE), true), typed);
        // A command moved off its key no longer answers to it.
        let mut map = Keymap::default();
        map.assign(chord("Ctrl+K"), chord("Ctrl+P"));
        let mut events = vec![press(Key::K, Modifiers::COMMAND)];
        map.translate(&mut events, &mut Modifiers::NONE.clone(), false);
        assert!(events.is_empty());
    }

    #[test]
    fn changed_keys_are_kept_for_the_next_run() {
        let folder = std::env::temp_dir().join(format!("tandem-keys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let path = folder.join("app").join("keys.json");
        assert!(Keymap::load(Some(&path)).is_empty());
        let mut map = Keymap::preset(&PRESETS[3]);
        map.assign(chord("T"), chord("Shift+T"));
        map.save(Some(&path));
        let again = Keymap::load(Some(&path));
        assert_eq!(again.written(), map.written());
        Keymap::preset(&PRESETS[2]).save(Some(&path));
        assert!(Keymap::load(Some(&path)).is(&PRESETS[2]));
        fs::write(&path, "not json").unwrap();
        assert!(Keymap::load(Some(&path)).is_empty());
        let _ = fs::remove_dir_all(&folder);
    }
}
