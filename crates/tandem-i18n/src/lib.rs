//! The interface texts in every language.
//!
//! The English text is the key: `tr("Save as…")` gives the text in the language
//! in use, or the English one if it has no translation yet. Texts with a value
//! in them use `trf!("Editing {name} only.", name)`. A text that is stored now
//! and shown later, such as one in a `const` table, is marked with [`noop`] and
//! passed to `tr` where it is drawn.
//!
//! `tests/complete.rs` fails when the app holds a text that skips this.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// A language of the interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    English,
    Chinese,
    Hindi,
    Spanish,
    Arabic,
    French,
    Bengali,
    Portuguese,
    Indonesian,
    Urdu,
    Russian,
}

/// Each language with its code, its own name and its translations.
const TABLE: [(Lang, &str, &str, &str); 11] = [
    (Lang::English, "en", "English", "{}"),
    (
        Lang::Chinese,
        "zh-CN",
        "中文（简体）",
        include_str!("../lang/zh-CN.json"),
    ),
    (Lang::Hindi, "hi", "हिन्दी", include_str!("../lang/hi.json")),
    (
        Lang::Spanish,
        "es",
        "Español",
        include_str!("../lang/es.json"),
    ),
    (
        Lang::Arabic,
        "ar",
        "العربية",
        include_str!("../lang/ar.json"),
    ),
    (
        Lang::French,
        "fr",
        "Français",
        include_str!("../lang/fr.json"),
    ),
    (Lang::Bengali, "bn", "বাংলা", include_str!("../lang/bn.json")),
    (
        Lang::Portuguese,
        "pt-BR",
        "Português (Brasil)",
        include_str!("../lang/pt-BR.json"),
    ),
    (
        Lang::Indonesian,
        "id",
        "Bahasa Indonesia",
        include_str!("../lang/id.json"),
    ),
    (Lang::Urdu, "ur", "اردو", include_str!("../lang/ur.json")),
    (
        Lang::Russian,
        "ru",
        "Русский",
        include_str!("../lang/ru.json"),
    ),
];

/// Right-to-left mark: keeps a right-to-left text that starts with a Latin name
/// reading from the right. A text with no Arabic letters, such as `{w} × {h}`,
/// is not given one, or its numbers would swap places.
const RLM: char = '\u{200F}';

impl Lang {
    pub const ALL: [Lang; 11] = [
        Lang::English,
        Lang::Chinese,
        Lang::Hindi,
        Lang::Spanish,
        Lang::Arabic,
        Lang::French,
        Lang::Bengali,
        Lang::Portuguese,
        Lang::Indonesian,
        Lang::Urdu,
        Lang::Russian,
    ];

    fn row(self) -> &'static (Lang, &'static str, &'static str, &'static str) {
        &TABLE[self as usize]
    }

    pub fn code(self) -> &'static str {
        self.row().1
    }

    /// The name of the language in the language itself.
    pub fn name(self) -> &'static str {
        self.row().2
    }

    pub fn is_right_to_left(self) -> bool {
        matches!(self, Lang::Arabic | Lang::Urdu)
    }

    /// The language of a locale such as `pt_BR.UTF-8` or `zh-Hans-CN`.
    pub fn from_locale(locale: &str) -> Option<Lang> {
        let primary = locale.split(['-', '_', '.', '@']).next()?.to_lowercase();
        Lang::ALL
            .into_iter()
            .find(|l| l.code().split('-').next() == Some(primary.as_str()))
    }

    /// The first of the computer's languages that the app speaks.
    pub fn of_computer() -> Lang {
        sys_locale::get_locales()
            .find_map(|locale| Lang::from_locale(&locale))
            .unwrap_or(Lang::English)
    }

    /// The translations, keyed by the English text.
    pub fn texts(self) -> &'static HashMap<String, String> {
        static LOADED: [OnceLock<HashMap<String, String>>; 11] = [const { OnceLock::new() }; 11];
        LOADED[self as usize].get_or_init(|| {
            let mut texts: HashMap<String, String> =
                serde_json::from_str(self.row().3).unwrap_or_default();
            if self.is_right_to_left() {
                for text in texts.values_mut() {
                    if !starts_right_to_left(text) && text.chars().any(is_right_to_left_letter) {
                        text.insert(0, RLM);
                    }
                }
            }
            texts
        })
    }

    /// `text` in this language, or as it is if there is no translation. What
    /// follows `##` only tells apart two uses of one English text, such as
    /// `Group` (the command) and `Group##layer` (the name), and is not shown.
    pub fn translate(self, text: &str) -> &str {
        let english = || text.split_once("##").map_or(text, |(shown, _)| shown);
        match self {
            Lang::English => english(),
            _ => self.texts().get(text).map_or_else(english, String::as_str),
        }
    }
}

/// Whether the first letter of a text belongs to the Arabic script.
fn starts_right_to_left(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(is_right_to_left_letter)
}

fn is_right_to_left_letter(c: char) -> bool {
    c.is_alphabetic() && matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FEFF}')
}

static CURRENT: AtomicU8 = AtomicU8::new(Lang::English as u8);

/// The language in use. English until [`set`] is called.
pub fn current() -> Lang {
    Lang::ALL[usize::from(CURRENT.load(Ordering::Relaxed))]
}

pub fn set(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

/// `text` in the language in use.
pub fn tr(text: &str) -> &str {
    current().translate(text)
}

/// `items` written one after the other, with the comma of the language in use.
pub fn join<S: AsRef<str>>(items: &[S]) -> String {
    let comma = match current() {
        Lang::Arabic | Lang::Urdu => "، ",
        Lang::Chinese => "、",
        _ => ", ",
    };
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    items.join(comma)
}

/// Marks a text that is translated later, where it is shown.
pub const fn noop(text: &str) -> &str {
    text
}

/// Puts values where a translated text names them: `{name}`.
pub fn fill(text: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let value = rest.find('}').and_then(|close| {
            let name = &rest[1..close];
            let value = values.iter().find(|v| v.0 == name)?;
            Some((&value.1, close))
        });
        match value {
            Some((value, close)) => {
                out.push_str(value);
                rest = &rest[close + 1..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A translated text with values in it: `trf!("{count} layers", count)` or
/// `trf!("Editing {name}.", name = format.name())`.
#[macro_export]
macro_rules! trf {
    ($text:literal $(, $name:ident $(= $value:expr)?)+ $(,)?) => {
        $crate::fill(
            $crate::tr($text),
            &[$((stringify!($name), $crate::value!($name $(, $value)?))),+],
        )
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! value {
    ($name:ident) => {
        ::std::string::ToString::to_string(&$name)
    };
    ($name:ident, $value:expr) => {
        ::std::string::ToString::to_string(&$value)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales_of_both_systems_are_understood() {
        assert_eq!(Lang::from_locale("pt_BR.UTF-8"), Some(Lang::Portuguese));
        assert_eq!(Lang::from_locale("pt-PT"), Some(Lang::Portuguese));
        assert_eq!(Lang::from_locale("zh-Hans-CN"), Some(Lang::Chinese));
        assert_eq!(Lang::from_locale("ar"), Some(Lang::Arabic));
        assert_eq!(Lang::from_locale("C"), None);
    }

    #[test]
    fn only_right_to_left_words_are_marked_as_such() {
        for lang in [Lang::Arabic, Lang::Urdu] {
            for text in lang.texts().values() {
                let arabic = text.chars().any(is_right_to_left_letter);
                assert!(arabic || !text.starts_with(RLM), "{text:?}");
            }
        }
    }

    #[test]
    fn values_go_where_the_translation_names_them() {
        let values = [("a", "1".to_string()), ("b", "{a}".to_string())];
        assert_eq!(fill("{b} of {a}, {c} {", &values), "{a} of 1, {c} {");
    }

    #[test]
    fn the_table_is_in_the_order_of_the_languages() {
        for lang in Lang::ALL {
            assert_eq!(lang.row().0, lang);
        }
    }
}
