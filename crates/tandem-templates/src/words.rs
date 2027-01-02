//! The sample words of the templates in the languages of the app.
//!
//! Each file of `words/` maps an English text, exactly as a template writes it,
//! to the same text in one language. A text left out, such as a brand or a
//! price, stays as it is. A translation keeps the line breaks, and is set
//! smaller where it needs to, so that it takes no more lines than the English
//! it replaces and the design holds in every size.

use std::collections::HashMap;

use crate::adapt;
use crate::model::{Align, Font, Kind, Template, W};
use crate::text::Shaper;

/// A language whose words are bundled.
struct Language {
    /// As the app names it, such as `pt-BR`.
    code: &'static str,
    table: &'static str,
    /// The family that has the letters, where the template's own may not.
    family: Option<&'static str>,
}

macro_rules! language {
    ($code:literal, $family:expr) => {
        Language {
            code: $code,
            table: include_str!(concat!("../words/", $code, ".json")),
            family: $family,
        }
    };
}

const LANGUAGES: [Language; 10] = [
    language!("pt-BR", None),
    language!("es", None),
    language!("fr", None),
    language!("id", None),
    // Of the bundled fonts, only Inter has Cyrillic.
    language!("ru", Some("Inter")),
    // And only Poppins has Devanagari.
    language!("hi", Some("Poppins")),
    language!("zh-CN", Some("Noto Sans SC")),
    language!("bn", Some("Noto Sans Bengali")),
    language!("ar", Some("Vazirmatn")),
    language!("ur", Some("Vazirmatn")),
];

/// The codes of the languages with words of their own.
#[cfg(test)]
pub fn codes() -> impl Iterator<Item = &'static str> {
    LANGUAGES.iter().map(|l| l.code)
}

pub fn table(code: &str) -> HashMap<String, String> {
    LANGUAGES
        .iter()
        .find(|l| l.code == code)
        .map(|l| serde_json::from_str(l.table).expect("a table of words"))
        .unwrap_or_default()
}

/// A translation is not set smaller than this part of the template's size.
const SMALLEST: f32 = 0.5;

/// Letters of scripts with marks above and below need this much room between
/// lines, as a part of the size.
fn leading(code: &str) -> f32 {
    match code {
        "ar" | "ur" | "bn" | "hi" => 1.35,
        "zh-CN" => 1.2,
        _ => 0.0,
    }
}

/// Turns a design over from side to side, as a script read from the right
/// wants it: where things are and which side words hang from, not the pictures
/// themselves. Each slide of a carousel turns in its own place.
fn mirror(t: &mut Template) {
    for layer in &mut t.layers {
        let slide = ((layer.x + layer.w / 2.0) / W).floor().max(0.0) * W;
        layer.x = 2.0 * slide + W - layer.x - layer.w;
        layer.style.align = match layer.style.align {
            Align::Left => Align::Right,
            Align::Center => Align::Center,
            Align::Right => Align::Left,
        };
    }
    for tweak in &mut t.tweaks {
        let format = adapt::formats()
            .into_iter()
            .chain(adapt::stress_formats())
            .find(|f| f.id == tweak.format);
        if let Some(format) = format {
            tweak.rect.0 = format.width - tweak.rect.0 - tweak.rect.2;
        }
    }
}

/// Puts the words of `code` into the templates. Other codes leave them as they
/// are.
pub fn put(code: &str, templates: &mut [Template], shaper: &Shaper) {
    let Some(language) = LANGUAGES.iter().find(|l| l.code == code) else {
        return;
    };
    let table = table(code);
    for t in templates {
        if matches!(code, "ar" | "ur") {
            mirror(t);
        }
        for i in 0..t.layers.len() {
            let layer = &mut t.layers[i];
            let Kind::Text(english) = &layer.kind else {
                continue;
            };
            let english = english.clone();
            let Some(words) = table.get(&english) else {
                continue;
            };
            let was = layer.style.clone();
            let mut style = was.clone();
            if let Some(family) = language.family {
                style.font = Font::Other(family);
            }
            let lines = shaper.line_count_of(&english, &was, was.font_size, layer.w);
            // The marks of Devanagari stand above its line even when alone.
            if lines > 1 || code == "hi" {
                style.line_height = style.line_height.max(leading(code));
            }
            let room = shaper.text_height(&english, &was, was.font_size, layer.w) * 1.08;
            // A little narrower than the box, so that no line ends flush with
            // it, where rounding could push its last word down.
            let wide = layer.w - 3.0;
            let fits = |size: f32| {
                shaper.line_count_of(words, &style, size, wide) <= lines
                    && shaper.longest_word(words, &style, size) <= wide
                    && shaper.text_height(words, &style, size, wide) <= room
            };
            let mut size = was.font_size;
            while size > was.font_size * SMALLEST && !fits(size) {
                size -= was.font_size * 0.025;
            }
            let smaller = size / was.font_size;
            style.font_size = size;
            layer.h = shaper.text_height(words, &style, size, layer.w);
            layer.style = style;
            layer.kind = Kind::Text(words.clone());
            // A size set by hand for one format shrinks by as much.
            let name = layer.name.clone();
            for tweak in t.tweaks.iter_mut().filter(|k| k.layer == name) {
                if let Some(size) = &mut tweak.font_size {
                    *size *= smaller;
                }
            }
        }
    }
}
