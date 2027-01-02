//! Measures text with the app's own text engine, so that box heights here match
//! what the app draws.

use std::cell::RefCell;

use layout_adapt::{TextMeasurer, TextSpec};
use tandem_core::{Props, TextEngine};

use crate::model::Style;

pub struct Shaper {
    engine: RefCell<TextEngine>,
}

/// Carried through the layout engine in `TextSpec::style_key`.
pub fn style_key(s: &Style) -> String {
    format!("{}|{}|{}", s.font.family(), s.bold, s.italic)
}

fn from_key(key: &str, text: &str) -> Props {
    let mut parts = key.split('|');
    let family = parts.next().unwrap_or_default();
    Props {
        text: text.into(),
        font_family: family.into(),
        bold: parts.next() == Some("true"),
        italic: parts.next() == Some("true"),
        ..Props::default()
    }
}

impl Shaper {
    /// Bundled fonts only, so a template looks the same on every computer.
    pub fn new() -> Self {
        Shaper {
            engine: RefCell::new(TextEngine::bundled_only()),
        }
    }

    fn lines(&self, props: &Props, size: f32, width: f32) -> usize {
        let h = self.engine.borrow_mut().height(props, size, width);
        (h / (size * props.line_height)).round().max(1.0) as usize
    }

    pub fn text_height(&self, content: &str, style: &Style, size: f32, width: f32) -> f32 {
        let props = Props {
            line_height: style.line_height,
            ..from_key(&style_key(style), content)
        };
        self.engine.borrow_mut().height(&props, size, width)
    }

    /// How many lines `content` takes in a box `width` wide.
    pub fn line_count_of(&self, content: &str, style: &Style, size: f32, width: f32) -> usize {
        let props = Props {
            line_height: style.line_height,
            ..from_key(&style_key(style), content)
        };
        // Half a pixel of slack keeps rounding from adding a line.
        self.lines(&props, size, width + 0.5)
    }

    /// The width of the longest word that may not be broken. Chinese breaks
    /// between any two characters.
    pub fn longest_word(&self, content: &str, style: &Style, size: f32) -> f32 {
        content
            .split_whitespace()
            .filter(|word| word.chars().all(|c| u32::from(c) < 0x2E80))
            .filter_map(|word| {
                let props = from_key(&style_key(style), word);
                let path = self.engine.borrow_mut().path(&props, size, 100_000.0)?;
                Some(path.bounds().right())
            })
            .fold(0.0, f32::max)
    }

    #[cfg(test)]
    pub fn engine(&self) -> std::cell::RefMut<'_, TextEngine> {
        self.engine.borrow_mut()
    }
}

impl TextMeasurer for Shaper {
    fn line_count(&self, spec: &TextSpec, font_size: f32, max_width: f32) -> usize {
        // Half a pixel of slack keeps rounding from adding a line.
        self.lines(
            &from_key(&spec.style_key, &spec.content),
            font_size,
            max_width + 0.5,
        )
    }

    fn longest_word_width(&self, spec: &TextSpec, font_size: f32) -> f32 {
        spec.content
            .split_whitespace()
            .filter_map(|w| {
                let props = from_key(&spec.style_key, w);
                let path = self
                    .engine
                    .borrow_mut()
                    .path(&props, font_size, 100_000.0)?;
                Some(path.bounds().right())
            })
            .fold(0.0, f32::max)
    }
}
