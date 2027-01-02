//! Fails when a text of the app is missing from the translations.
//!
//! It reads the app's source. A text shown to the person must be given to
//! `tr`, `trf!` or `noop`, or to a helper that translates what it is given
//! (`KEY_ARGUMENTS`), and every such text must be in every `lang/*.json`.
//! The crates in `MESSAGE_CRATES` are read too, for their notes and errors,
//! and every other crate must be in `OTHER_CRATES`.
//! Files still waiting to be converted are listed in `tests/pending.txt`; what
//! such a file says on the status bar is checked all the same.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use tandem_i18n::Lang;

/// Calls that take a text to translate, with the places of the text among the
/// arguments. The helpers after `translate` translate what they draw.
const KEY_ARGUMENTS: [(&str, &[usize]); 20] = [
    ("tr", &[0]),
    ("noop", &[0]),
    ("trf", &[0]),
    ("translate", &[0]),
    ("act", &[1]),
    ("item", &[1]),
    ("menu", &[1]),
    ("submenu", &[1]),
    ("heading", &[1]),
    ("fold", &[1]),
    ("field", &[1]),
    ("color_row", &[1]),
    ("swatches", &[1, 3]),
    ("subheading", &[1]),
    ("slider", &[1]),
    ("percent", &[1]),
    ("section", &[1]),
    ("dim", &[1]),
    ("say", &[0]),
    ("note_shared_only", &[0]),
];

/// Calls whose texts are for developers, or are not texts at all.
const NOT_SHOWN: [&str; 12] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "expect",
    "panic",
    "unreachable",
    "eprintln",
    "include_bytes",
    "include_str",
    "env",
    "cfg",
];

struct Found {
    file: PathBuf,
    line: usize,
    text: String,
    key: bool,
    /// Said to the person on the status bar.
    said: bool,
}

/// Whether a literal reads like something written for a person.
fn reads_as_text(text: &str) -> bool {
    let words = text.split_whitespace().count();
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    if letters < 2 {
        return false;
    }
    // File names, such as "Inter-Regular.ttf".
    let file = words == 1
        && text.rsplit_once('.').is_some_and(|(_, end)| {
            ["ttf", "json", "png", "svg", "tandem", "txt", "zip"].contains(&end)
        });
    if file || is_keys(text) {
        return false;
    }
    let capital = text.starts_with(|c: char| c.is_uppercase());
    let lower = text.chars().any(char::is_lowercase);
    // Shortcuts such as "Ctrl+Shift+N" and names such as "PNG" stay as they are.
    let shortcut = words == 1 && text.contains('+');
    !shortcut && ((words > 1 && lower) || (capital && lower))
}

/// Whether a text is only key names, such as "Ctrl+Z, Ctrl+Shift+Z".
fn is_keys(text: &str) -> bool {
    // A lone word such as "Delete" or "Space" is a button, not a key.
    if !text.contains(['+', ',', ' ']) && text.chars().count() > 1 {
        return false;
    }
    text.split([' ', ','])
        .filter(|word| !word.is_empty() && *word != "or")
        .all(|word| {
            word.split('+').all(|key| {
                key.chars().count() <= 1
                    || [
                        "Ctrl", "Cmd", "Shift", "Alt", "Enter", "Tab", "Esc", "Delete", "Space",
                    ]
                    .contains(&key)
                    || (key.starts_with('F') && key[1..].parse::<u8>().is_ok())
            })
        })
}

/// The text of a string literal, or `None` for another kind of literal.
fn string_of(literal: &str) -> Option<String> {
    if let Some(raw) = literal.strip_prefix('r') {
        let raw = raw.trim_matches('#');
        return Some(raw.strip_prefix('"')?.strip_suffix('"')?.to_string());
    }
    let inner = literal.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '0' => out.push('\0'),
            'u' => {
                let hex: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            '\n' => {
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
            }
            other => out.push(other),
        }
    }
    Some(out)
}

/// Walks the tokens of a file, noting every literal and the call it is in.
fn walk(
    tokens: TokenStream,
    call: Option<(&str, usize)>,
    hidden: bool,
    said: bool,
    file: &Path,
    found: &mut Vec<Found>,
) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut argument = 0;
    let mut at = 0;
    // Set by `#[cfg(test)]`, until the item it is on ends.
    let mut test_item = false;
    let mut angle = 0_i32;
    while at < tokens.len() {
        match &tokens[at] {
            TokenTree::Punct(p) if p.as_char() == '#' => {
                // An attribute: skip it, noting tests. `#[error("…")]` is
                // the one whose text a person reads.
                let mut next = at + 1;
                if matches!(tokens.get(next), Some(TokenTree::Punct(p)) if p.as_char() == '!') {
                    next += 1;
                }
                if let Some(TokenTree::Group(group)) = tokens.get(next) {
                    let attribute = group.stream().to_string().replace(' ', "");
                    let parts: Vec<TokenTree> = group.stream().into_iter().collect();
                    if let [TokenTree::Ident(name), TokenTree::Group(message)] = parts.as_slice()
                        && name == "error"
                        && !hidden
                    {
                        walk(
                            message.stream(),
                            Some(("error", 0)),
                            hidden,
                            said,
                            file,
                            found,
                        );
                    }
                    test_item |= attribute == "cfg(test)" || attribute == "test";
                    at = next + 1;
                    continue;
                }
            }
            TokenTree::Punct(p) if p.as_char() == ',' && angle == 0 => argument += 1,
            TokenTree::Punct(p) if p.as_char() == ';' => test_item = false,
            TokenTree::Punct(p) if p.as_char() == '<' => angle += 1,
            TokenTree::Punct(p) if p.as_char() == '>' => angle = (angle - 1).max(0),
            TokenTree::Group(group) => {
                // `name(…)`, `name!(…)` and `name![…]` are calls.
                let ident = |i: usize| match tokens.get(i) {
                    Some(TokenTree::Ident(i)) => Some(i.to_string()),
                    _ => None,
                };
                let bang =
                    at >= 1 && matches!(&tokens[at - 1], TokenTree::Punct(p) if p.as_char() == '!');
                let name = if bang {
                    at.checked_sub(2).and_then(ident)
                } else if group.delimiter() == Delimiter::Parenthesis {
                    at.checked_sub(1).and_then(ident)
                } else {
                    None
                };
                let skip = test_item && group.delimiter() == Delimiter::Brace;
                if !skip {
                    let hidden = hidden
                        || name.as_deref().is_some_and(|n| NOT_SHOWN.contains(&n))
                        || (name.as_deref() == Some("unique")
                            || name.as_deref() == Some("id_salt")
                            || name.as_deref() == Some("from_id_salt"));
                    let said = said || name.as_deref() == Some("say");
                    // Tuples, arrays and blocks have no name, and their commas
                    // are not the arguments of the call they are in.
                    let call = name.as_deref().map(|name| (name, 0));
                    walk(group.stream(), call, hidden, said, file, found);
                }
                if skip {
                    test_item = false;
                }
            }
            TokenTree::Literal(literal) => {
                if let Some(text) = string_of(&literal.to_string()) {
                    let key = call.is_some_and(|(name, _)| {
                        KEY_ARGUMENTS
                            .iter()
                            .any(|k| k.0 == name && k.1.contains(&argument))
                    });
                    if key || (!hidden && reads_as_text(&text)) {
                        found.push(Found {
                            file: file.to_path_buf(),
                            line: literal.span().start().line,
                            text,
                            key,
                            said,
                        });
                    }
                }
            }
            _ => {}
        }
        at += 1;
    }
}

fn rust_files(folder: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The crates, besides the app, whose messages a person reads: import and
/// export notes and errors. Much else in them is file formats and names saved
/// in designs, so there only a sentence counts as a text.
const MESSAGE_CRATES: [&str; 6] = [
    "ai-bridge",
    "design-export",
    "design-import",
    "tandem-core",
    "tandem-import",
    "vector-tools",
];

/// The crates that are not read, each for a reason. A new crate goes here or
/// in `MESSAGE_CRATES`.
const OTHER_CRATES: [&str; 10] = [
    // Read as a whole.
    "tandem-app",
    // The translations themselves.
    "tandem-i18n",
    // Names of filters and blend modes, checked by `NAMES`; its errors are
    // answers to AI tools.
    "raster-tools",
    // Template names are checked by the app's `every_template_name_is_translated`;
    // the rest is the sample words of the templates.
    "tandem-templates",
    // Product names of sizes, such as "Instagram Story".
    "layout-adapt",
    // No texts for a person.
    "inpaint-model",
    "subject-model",
    "tandem-cursor",
    "tandem-icons",
    "tandem-macos-open",
];

/// Files that name things the app lists in its menus and panels without having
/// the names written in its own source: each name must be in every language.
const NAMES: [&str; 2] = [
    "crates/raster-tools/src/blend.rs",
    "crates/raster-tools/src/catalog.rs",
];

/// The files of those crates where every text counts, sentence or not.
const ALL_TEXT: [&str; 1] = ["crates/tandem-core/src/steps.rs"];

/// Whether a text has two words or more apart from its `{names}`, and is not
/// markup.
fn is_sentence(text: &str) -> bool {
    let mut words = String::new();
    let mut in_name = false;
    for c in text.chars() {
        match c {
            '{' => in_name = true,
            '}' => in_name = false,
            _ if !in_name => words.push(c),
            _ => {}
        }
    }
    let count = words
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphabetic))
        .count();
    count >= 2
        && text.starts_with(|c: char| c.is_alphabetic() || c == '{')
        && !text.contains('<')
        && !text.contains("=\"")
}

fn literals_of(file: &Path) -> Vec<Found> {
    // As the compiler reads it: a Windows checkout ends lines with `\r\n`,
    // which would otherwise end up inside texts written over several lines.
    let source = fs::read_to_string(file).unwrap().replace("\r\n", "\n");
    let tokens: TokenStream = source.parse().unwrap();
    let file = file.strip_prefix(root()).unwrap();
    let mut found = Vec::new();
    walk(tokens, None, false, false, file, &mut found);
    found
}

/// Every literal that is a key or has to become one.
fn literals() -> Vec<Found> {
    let mut files = Vec::new();
    rust_files(&root().join("crates/tandem-app/src"), &mut files);
    files.sort();
    let mut found: Vec<Found> = files.iter().flat_map(|f| literals_of(f)).collect();

    let mut files = Vec::new();
    for name in MESSAGE_CRATES {
        rust_files(&root().join("crates").join(name).join("src"), &mut files);
    }
    files.sort();
    for file in files {
        let all = literals_of(&file);
        // A key repeated in its file is compared with, not shown.
        let keys: BTreeSet<String> = all
            .iter()
            .filter(|f| f.key)
            .map(|f| f.text.clone())
            .collect();
        found.extend(all.into_iter().filter(|f| {
            f.key
                || ALL_TEXT.contains(&name_of(&f.file).as_str())
                || (is_sentence(&f.text) && !keys.contains(&f.text))
        }));
    }
    found
}

/// A file as the lists name it, with `/` on both systems.
fn name_of(file: &Path) -> String {
    file.to_string_lossy().replace('\\', "/")
}

fn list(name: &str) -> BTreeSet<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(name);
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        // A line break in a text is written `\n`.
        .map(|l| l.replace("\\n", "\n"))
        .collect()
}

#[test]
fn every_text_of_the_app_goes_through_the_translations() {
    let pending = list("pending.txt");
    let as_is = list("untranslated.txt");
    let skipped: Vec<String> = literals()
        .into_iter()
        .filter(|f| !f.key && !as_is.contains(&f.text))
        .filter(|f| f.said || !pending.contains(&name_of(&f.file)))
        .map(|f| format!("{}:{}: {:?}", f.file.display(), f.line, f.text))
        .collect();
    assert!(
        skipped.is_empty(),
        "these texts are not translated. Wrap them in tr(), trf!() or noop() and add them to \
         crates/tandem-i18n/lang, or, if no person reads them, to tests/untranslated.txt:\n{}",
        skipped.join("\n")
    );
}

/// The names between braces that a text expects values for.
fn placeholders(text: &str) -> BTreeSet<&str> {
    text.split('{')
        .skip(1)
        .filter_map(|part| part.split_once('}'))
        .map(|part| part.0)
        .collect()
}

#[test]
fn every_language_has_every_text() {
    // Files in `pending.txt` too: what is marked there is translated.
    let as_is = list("untranslated.txt");
    let names = NAMES.iter().flat_map(|n| {
        let mut found = literals_of(&root().join(n));
        found.retain(|f| !as_is.contains(&f.text));
        assert!(!found.is_empty(), "no names in {n}");
        found.into_iter().map(|f| Found { key: true, ..f })
    });
    let keys: BTreeMap<String, String> = literals()
        .into_iter()
        .chain(names)
        .filter(|f| f.key)
        .map(|f| (f.text, format!("{}:{}", f.file.display(), f.line)))
        .collect();
    let mut problems = Vec::new();
    for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::English) {
        let texts = lang.texts();
        for (key, place) in &keys {
            match texts.get(key) {
                None => problems.push(format!("{}: no {key:?} ({place})", lang.code())),
                Some(text) if placeholders(text) != placeholders(key) => problems.push(format!(
                    "{}: {key:?} has other {{names}} in {text:?}",
                    lang.code()
                )),
                Some(_) => {}
            }
        }
    }
    let count = problems.len();
    problems.truncate(60);
    assert!(count == 0, "{count} problems:\n{}", problems.join("\n"));
}

#[test]
fn every_crate_is_read_or_left_out_on_purpose() {
    let missing: Vec<String> = fs::read_dir(root().join("crates"))
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            let name = name.as_str();
            !MESSAGE_CRATES.contains(&name) && !OTHER_CRATES.contains(&name)
        })
        .collect();
    assert!(
        missing.is_empty(),
        "add these crates to MESSAGE_CRATES or OTHER_CRATES: {missing:?}"
    );
}

#[test]
fn literals_are_told_apart() {
    let source = r#"
        fn show() {
            ui.label("Not wrapped yet");
            ui.label(tr("Save"));
            act(ui, tr("Open…"), "Ctrl+Shift+O");
            let id = egui::Id::unique("some long id");
            let x = trf!("{n} layers", n);
            #[error("The file is gone")]
            #[error("{}", tr("No room"))]
            struct Failed;
            let ids = ["fill-kind", "PNG"];
            editor.say(format!("Said to {who}"));
        }
        #[cfg(test)]
        mod tests {
            const A: &str = "Only in tests";
        }
    "#;
    let mut found = Vec::new();
    walk(
        source.parse().unwrap(),
        None,
        false,
        false,
        Path::new("x.rs"),
        &mut found,
    );
    let said: Vec<&str> = found
        .iter()
        .filter(|f| f.said)
        .map(|f| f.text.as_str())
        .collect();
    assert_eq!(said, ["Said to {who}"]);
    let found: Vec<(&str, bool)> = found.iter().map(|f| (f.text.as_str(), f.key)).collect();
    assert_eq!(
        found,
        [
            ("Not wrapped yet", false),
            ("Save", true),
            ("Open…", true),
            ("{n} layers", true),
            ("The file is gone", false),
            ("No room", true),
            ("Said to {who}", false),
        ]
    );
}
