//! The sample words of the templates in the languages of the app.
//!
//! Each file of `words/` maps an English text, exactly as a template writes it,
//! to the same text in one language. A text left out, such as a brand or a
//! price, stays as it is. A translation keeps the line breaks, and is set
//! smaller where it needs to, so that it takes no more lines than the English
//! it replaces and the design holds in every size.

use std::collections::HashMap;

use crate::adapt;
use crate::model::{Align, Font, Kind, Layer, Template, W};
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
/// Where the nearest text under layer `i` starts, if there is one.
fn next_text(layers: &[Layer], i: usize) -> Option<f32> {
    let above = &layers[i];
    layers
        .iter()
        .filter(|l| matches!(l.kind, Kind::Text(_)))
        .filter(|l| l.y > above.y && l.x < above.x + above.w && above.x < l.x + l.w)
        .map(|l| l.y)
        .min_by(f32::total_cmp)
}

/// A line is laid out in the direction of its first letter, so an Arabic or
/// Urdu line that opens with a Latin name needs to be told where it starts.
fn right_to_left(words: &str) -> String {
    let arabic = |c: char| matches!(c, '\u{0600}'..='\u{06FF}');
    words
        .split('\n')
        .map(|line| {
            let first = line.chars().find(|c| c.is_alphabetic());
            if line.chars().any(arabic) && first.is_some_and(|c| !arabic(c)) {
                format!("\u{200F}{line}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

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
            let next = next_text(&t.layers, i);
            let layer = &mut t.layers[i];
            let Kind::Text(english) = &layer.kind else {
                continue;
            };
            let english = english.clone();
            let Some(words) = table.get(&english) else {
                continue;
            };
            let words = &if matches!(code, "ar" | "ur") {
                right_to_left(words)
            } else {
                words.clone()
            };
            let was = layer.style.clone();
            let mut style = was.clone();
            // A figure such as "1,000" keeps its face and its leading.
            let letters = words.chars().any(char::is_alphabetic);
            if let Some(family) = language.family
                && letters
            {
                style.font = Font::Other(family);
            }
            let lines = shaper.line_count_of(&english, &was, was.font_size, layer.w);
            // The marks of Devanagari stand above a line even when it is alone.
            if letters && (lines > 1 || code == "hi") {
                style.line_height = style.line_height.max(leading(code));
            }
            // A little taller than the English is fine, down to the next text.
            let tall = shaper.text_height(&english, &was, was.font_size, layer.w);
            let room = (tall * 1.08).min(next.map_or(f32::MAX, |y| (y - layer.y).max(tall)));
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
            // Small Devanagari reaches higher than Latin capitals, which can
            // be enough to put it under a Story's top buttons.
            if code == "hi" && letters && lines == 1 && was.font == Font::Sans {
                layer.y += size * 0.08;
            }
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
