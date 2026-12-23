//! Text measurement. The engine has no font stack, so the host should implement
//! [`TextMeasurer`] with its real text shaper. [`ApproxMeasurer`] is a fallback
//! based on average glyph widths.

use crate::model::TextSpec;

pub trait TextMeasurer {
    /// Lines needed to set `spec.content` at `font_size` when wrapped to `max_width`.
    fn line_count(&self, spec: &TextSpec, font_size: f32, max_width: f32) -> usize;
    /// Width of the widest unbreakable word at `font_size`.
    fn longest_word_width(&self, spec: &TextSpec, font_size: f32) -> f32;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ApproxMeasurer;

fn glyph_em(c: char) -> f32 {
    match c {
        'i' | 'I' | 'l' | 'í' | 'ì' | '.' | ',' | ';' | ':' | '!' | '\'' | '|' => 0.28,
        'j' | 'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '-' => 0.38,
        ' ' => 0.28,
        'm' | 'w' => 0.84,
        'M' | 'W' | '@' | '%' => 0.90,
        c if c as u32 >= 0x2E80 => 1.0,
        c if c.is_uppercase() => 0.67,
        c if c.is_ascii_digit() => 0.57,
        _ => 0.54,
    }
}

fn width_em(s: &str, letter_spacing: f32) -> f32 {
    s.chars().map(|c| glyph_em(c) + letter_spacing).sum()
}

impl TextMeasurer for ApproxMeasurer {
    fn line_count(&self, spec: &TextSpec, font_size: f32, max_width: f32) -> usize {
        let max_em = max_width / font_size.max(0.01);
        let space = glyph_em(' ') + spec.letter_spacing;
        let mut lines = 0;
        for paragraph in spec.content.split('\n') {
            lines += 1;
            let mut used = 0.0_f32;
            for word in paragraph.split_whitespace() {
                let w = width_em(word, spec.letter_spacing);
                if used == 0.0 {
                    used = w;
                } else if used + space + w <= max_em {
                    used += space + w;
                } else {
                    lines += 1;
                    used = w;
                }
            }
        }
        lines
    }

    fn longest_word_width(&self, spec: &TextSpec, font_size: f32) -> f32 {
        spec.content
            .split_whitespace()
            .map(|w| width_em(w, spec.letter_spacing))
            .fold(0.0, f32::max)
            * font_size
    }
}
