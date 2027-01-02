//! The person's own keys.
//!
//! A shortcut is known by the key it ships with. Changing one does not touch
//! the code that reads keys: a press of the new key is turned into a press of
//! the old one before anything sees it. A command that ships without a key is
//! known by `id` instead, and the app runs it when its key is pressed.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tandem_i18n::{noop, tr};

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

    pub fn modifiers(self) -> Modifiers {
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
        name: noop("Kinwell"),
        keys: &[],
    },
    Preset {
        name: noop("Photoshop"),
        keys: &[
            // Marquee and lasso, which here are one tool.
            ("M", "W"),
            ("L", "W"),
        ],
    },
    Preset {
        name: noop("Illustrator"),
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
        name: noop("Figma"),
        keys: &[
            ("K", "Shift+S"),
            ("Shift+R", "Ctrl+R"),
            ("Ctrl+Y", "Ctrl+Shift+Y"),
            ("Ctrl+/", "Ctrl+K"),
        ],
    },
];

/// What a key stops doing when something else takes it.
#[derive(Debug, PartialEq, Eq)]
pub enum Lost {
    /// What shipped on this key.
    Shipped(Chord),
    /// The command with this id.
    Command(String),
}

/// A command's name in the saved keys, the same in every language. The
/// numbers a command carries as settings, such as how many colours, are left
/// out, so that changing one does not lose the key.
pub fn id_of(command: &impl fmt::Debug) -> String {
    let mut id = String::new();
    let mut setting = false;
    for c in format!("{command:?}").chars() {
        if setting && (c.is_ascii_digit() || c == '.') {
            continue;
        }
        // A minus sign stays: it tells inward from outward.
        setting = setting && c == '-' || c == ' ' && id.ends_with(':');
        id.push(c);
    }
    id
}

/// Something whose key can be changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// What ships on this key.
    Key(Chord),
    /// The command with this id, which ships without a key.
    Command(String),
}

/// Marks a command's id among the saved keys.
const RUN: &str = "run:";

/// What each changed key does: the shipped key it stands for, or nothing
/// when its command was moved away from it, or a command given a key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keymap {
    keys: Vec<(Chord, Option<Chord>)>,
    /// These come before `keys`, which take over again when one is removed.
    commands: Vec<(Chord, String)>,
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

    /// Whether the shipped keys are changed as `preset` changes them, in
    /// whatever order.
    pub fn is(&self, preset: &Preset) -> bool {
        let shipped = |map: &Keymap| {
            let mut written = map.written();
            written.retain(|press, _| !press.starts_with(RUN));
            written
        };
        shipped(self) == shipped(&Keymap::preset(preset))
    }

    /// Takes the keys of `preset`. Commands keep the keys given to them,
    /// except where the set needs one.
    pub fn switch_to(&mut self, preset: &Preset) {
        let mut map = Keymap::preset(preset);
        map.commands = std::mem::take(&mut self.commands);
        let keys = &map.keys;
        map.commands.retain(|c| keys.iter().all(|k| k.0 != c.0));
        *self = map;
    }

    /// The keys that now run `target`.
    pub fn keys_of(&self, target: &Target) -> Vec<Chord> {
        match target {
            Target::Key(shipped) => self.current(*shipped),
            Target::Command(id) => self.command_key(id).into_iter().collect(),
        }
    }

    /// Moves `target` to `press`.
    pub fn give(&mut self, target: &Target, press: Chord) -> Option<Lost> {
        match target {
            Target::Key(shipped) => self.assign(*shipped, press),
            Target::Command(id) => self.assign_command(id, press),
        }
    }

    /// Puts `target` back as it shipped.
    pub fn restore(&mut self, target: &Target) {
        match target {
            Target::Key(shipped) => {
                self.reset(*shipped);
            }
            Target::Command(id) => self.reset_command(id),
        }
    }

    pub fn differs(&self, target: &Target) -> bool {
        match target {
            Target::Key(shipped) => self.changed(*shipped),
            Target::Command(id) => self.command_key(id).is_some(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.commands.is_empty()
    }

    fn entry(&self, press: Chord) -> Option<Option<Chord>> {
        self.keys.iter().find(|k| k.0 == press).map(|k| k.1)
    }

    /// The command that pressing `press` was given to run.
    fn command_on(&self, press: Chord) -> Option<&str> {
        let found = self.commands.iter().find(|c| c.0 == press);
        found.map(|c| c.1.as_str())
    }

    /// The shipped key that pressing `press` stands for.
    pub fn does(&self, press: Chord) -> Option<Chord> {
        if self.command_on(press).is_some() {
            return None;
        }
        self.entry(press).unwrap_or(Some(press))
    }

    /// The key given to the command with this id.
    pub fn command_key(&self, id: &str) -> Option<Chord> {
        self.commands.iter().find(|c| c.1 == id).map(|c| c.0)
    }

    /// The keys that now run what shipped on `shipped`.
    pub fn current(&self, shipped: Chord) -> Vec<Chord> {
        let own = self.entry(shipped).is_none().then_some(shipped);
        let added = self.keys.iter().filter(|k| k.1 == Some(shipped));
        let mut keys: Vec<Chord> = own.into_iter().chain(added.map(|k| k.0)).collect();
        keys.retain(|k| self.command_on(*k).is_none());
        keys
    }

    fn set(&mut self, press: Chord, does: Option<Chord>) {
        self.keys.retain(|k| k.0 != press);
        if does != Some(press) {
            self.keys.push((press, does));
        }
    }

    /// Moves what shipped on `shipped` to `press` alone. Returns the shipped
    /// key of whatever had `press` before and has lost it.
    pub fn assign(&mut self, shipped: Chord, press: Chord) -> Option<Lost> {
        let command = self.command_on(press).map(|id| Lost::Command(id.into()));
        let other = self.does(press).filter(|d| *d != shipped);
        let lost = command.or(other.map(Lost::Shipped));
        self.commands.retain(|c| c.0 != press);
        self.clear(shipped);
        self.set(press, Some(shipped));
        lost
    }

    /// Gives the command with this id the key `press` alone.
    pub fn assign_command(&mut self, id: &str, press: Chord) -> Option<Lost> {
        let lost = match self.command_on(press) {
            Some(other) if other != id => Some(Lost::Command(other.into())),
            _ => self.does(press).map(Lost::Shipped),
        };
        self.commands.retain(|c| c.0 != press && c.1 != id);
        self.commands.push((press, id.into()));
        lost
    }

    /// Takes the command's key away, giving it back to whatever had it.
    pub fn reset_command(&mut self, id: &str) {
        self.commands.retain(|c| c.1 != id);
    }

    /// Leaves what shipped on `shipped` without a key.
    pub fn clear(&mut self, shipped: Chord) {
        self.keys.retain(|k| k.1 != Some(shipped));
        if self.entry(shipped).is_none() {
            self.set(shipped, None);
        }
    }

    /// Gives what shipped on `shipped` its own key back, and only that.
    pub fn reset(&mut self, shipped: Chord) -> Option<Lost> {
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
    /// `frame` is the modifiers held, which the shortcuts also read. Returns
    /// the ids of the commands whose keys were pressed.
    #[must_use]
    pub fn translate(
        &self,
        events: &mut Vec<Event>,
        frame: &mut Modifiers,
        typing: bool,
    ) -> Vec<String> {
        let mut run = Vec::new();
        if self.is_empty() {
            return run;
        }
        events.retain_mut(|event| {
            let Event::Key {
                key,
                pressed,
                repeat,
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
            if let Some(id) = self.command_on(press) {
                if !*repeat {
                    run.push(id.to_string());
                }
                return false;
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
        run
    }

    fn written(&self) -> BTreeMap<String, Option<String>> {
        let keys = self.keys.iter();
        let keys = keys.map(|(press, does)| (press.to_string(), does.map(|d| d.to_string())));
        let commands = self.commands.iter();
        let commands = commands.map(|(press, id)| (format!("{RUN}{id}"), Some(press.to_string())));
        keys.chain(commands).collect()
    }

    fn read(written: BTreeMap<String, Option<String>>) -> Keymap {
        let mut map = Keymap::default();
        for (press, does) in written {
            if let Some(id) = press.strip_prefix(RUN) {
                let key = does.as_deref().and_then(Chord::parse);
                if let Some(key) = key.filter(|k| !k.reserved()) {
                    map.commands.push((key, id.to_string()));
                }
                continue;
            }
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

fn published(ctx: &egui::Context) -> Option<Arc<Keymap>> {
    ctx.data(|d| d.get_temp::<Arc<Keymap>>(id()))
}

/// A shortcut's text as it should be shown now.
pub fn shown(ctx: &egui::Context, text: &str) -> String {
    // A worded hint is translated whole; in "F or Shift+O" only the "or" is.
    let words = tr(text);
    let keys = match published(ctx) {
        Some(map) => map.shown(words),
        None => words.to_string(),
    };
    keys.replace(" or ", &format!(" {} ", tr("or")))
}

/// The same for a command, which may have been given a key of its own when
/// `text` is empty.
pub fn shown_for(ctx: &egui::Context, text: &str, command: &impl fmt::Debug) -> String {
    if !text.is_empty() {
        return shown(ctx, text);
    }
    let key = published(ctx).and_then(|map| map.command_key(&id_of(command)));
    key.map_or_else(String::new, |k| k.to_string())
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
        assert_eq!(
            map.assign(chord("T"), chord("R")),
            Some(Lost::Shipped(chord("R")))
        );
        assert_eq!(map.current(chord("T")), [chord("R")]);
        assert_eq!(map.current(chord("R")), []);
        assert_eq!(map.does(chord("T")), None);
        assert_eq!(map.shown("R or M"), "— or M");
        assert_eq!(map.shown("T"), "R");
        // Moving again gives the rectangle its key back.
        assert_eq!(
            map.assign(chord("T"), chord("Y")),
            Some(Lost::Shipped(chord("Y")))
        );
        assert_eq!(map.does(chord("R")), Some(chord("R")));
        // Resetting the rectangle takes R back and leaves text without a key.
        map.assign(chord("T"), chord("R"));
        assert_eq!(map.reset(chord("R")), Some(Lost::Shipped(chord("T"))));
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
            assert!(map.translate(&mut events, &mut frame, typing).is_empty());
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
        assert!(
            map.translate(&mut events, &mut Modifiers::NONE.clone(), false)
                .is_empty()
        );
        assert!(events.is_empty());
    }

    #[test]
    fn a_command_without_a_key_can_be_given_one() {
        #[derive(Debug)]
        #[allow(dead_code)]
        enum Command {
            Join,
            Trace { colors: u8 },
        }
        assert_eq!(id_of(&Command::Join), "Join");
        assert_eq!(id_of(&Command::Trace { colors: 6 }), "Trace { colors:  }");
        // Effects are told apart by their number; inward from outward by sign.
        assert_eq!(id_of(&Some(3)), "Some(3)");
        #[derive(Debug)]
        #[allow(dead_code)]
        struct Offset {
            distance: f32,
        }
        assert_eq!(id_of(&Offset { distance: -2.5 }), "Offset { distance: - }");

        let mut map = Keymap::default();
        // T belongs to Text until the command takes it, and again after.
        assert_eq!(
            map.assign_command("Join", chord("T")),
            Some(Lost::Shipped(chord("T")))
        );
        assert_eq!(map.command_key("Join"), Some(chord("T")));
        assert_eq!(map.current(chord("T")), []);
        let mut events = vec![Event::Key {
            key: Key::T,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }];
        let run = map.translate(&mut events, &mut Modifiers::NONE.clone(), false);
        assert_eq!(run, ["Join"]);
        assert!(events.is_empty());
        assert_eq!(Keymap::read(map.written()), map);
        // A shipped shortcut moved onto its key takes it from the command.
        assert_eq!(
            map.assign(chord("V"), chord("T")),
            Some(Lost::Command("Join".into()))
        );
        assert_eq!(map.command_key("Join"), None);
        map.reset(chord("V"));
        map.assign_command("Join", chord("Ctrl+Alt+J"));
        map.reset_command("Join");
        assert_eq!(map.current(chord("T")), [chord("T")]);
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
