//! Letters that are pictures in their own colours, as most emoji are. Outlines
//! can't draw them, so they are drawn apart from the other letters.

use cosmic_text::{LayoutGlyph, SwashContent};
use tiny_skia::{IntSize, PathBuilder, Pixmap, Transform};
use unicode_segmentation::UnicodeSegmentation;

use super::{TextEngine, stretch_of, warped};
use crate::props::Props;

/// The fonts that hold the emoji of macOS, Windows and Linux.
const EMOJI_FONTS: [&str; 3] = ["Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji"];

/// The tallest picture made of one letter, in pixels.
const LARGEST: f32 = 512.0;

/// The one of `families` to set emoji in.
pub(super) fn emoji_family(families: &[String]) -> Option<&'static str> {
    (EMOJI_FONTS.into_iter()).find(|name| families.iter().any(|family| family == name))
}

/// Whether one character as a reader sees it is to be shown as an emoji. Signs
/// such as © or ★ stay letters of their font unless the text asks otherwise.
fn is_emoji(letter: &str) -> bool {
    // U+FE0F asks for the emoji form, U+FE0E for the plain one.
    if letter.contains(['\u{fe0f}', '\u{20e3}']) {
        return true;
    }
    if letter.contains('\u{fe0e}') {
        return false;
    }
    letter.chars().next().is_some_and(|c| {
        matches!(c,
            '\u{231a}' | '\u{231b}' | '\u{23e9}'..='\u{23ec}' | '\u{23f0}' | '\u{23f3}'
            | '\u{25fd}' | '\u{25fe}' | '\u{2614}' | '\u{2615}' | '\u{2648}'..='\u{2653}'
            | '\u{267f}' | '\u{2693}' | '\u{26a1}' | '\u{26aa}' | '\u{26ab}' | '\u{26bd}'
            | '\u{26be}' | '\u{26c4}' | '\u{26c5}' | '\u{26ce}' | '\u{26d4}' | '\u{26ea}'
            | '\u{26f2}' | '\u{26f3}' | '\u{26f5}' | '\u{26fa}' | '\u{26fd}' | '\u{2705}'
            | '\u{270a}' | '\u{270b}' | '\u{2728}' | '\u{274c}' | '\u{274e}'
            | '\u{2753}'..='\u{2755}' | '\u{2757}' | '\u{2795}'..='\u{2797}' | '\u{27b0}'
            | '\u{27bf}' | '\u{2b1b}' | '\u{2b1c}' | '\u{2b50}' | '\u{2b55}'
            | '\u{1f004}' | '\u{1f0cf}' | '\u{1f18e}' | '\u{1f191}'..='\u{1f19a}'
            | '\u{1f1e6}'..='\u{1f1ff}' | '\u{1f201}' | '\u{1f300}'..='\u{1faff}')
    })
}

/// `text` cut where emoji start and end, and whether each piece is emoji.
pub(super) fn split_emoji(text: &str) -> Vec<(&str, bool)> {
    let mut parts = Vec::new();
    let (mut start, mut emoji) = (0, false);
    for (at, letter) in text.grapheme_indices(true) {
        let this = is_emoji(letter);
        if this != emoji && at > start {
            parts.push((&text[start..at], emoji));
            start = at;
        }
        emoji = this;
    }
    parts.push((&text[start..], emoji));
    parts
}

/// A letter that is a picture.
pub struct ColourLetter {
    pub pixels: Pixmap,
    /// Takes the picture's pixels to where the letter is.
    pub place: Transform,
}

impl ColourLetter {
    /// The box the picture fills.
    pub fn bounds(&self) -> Option<tiny_skia::Rect> {
        let (w, h) = (self.pixels.width() as f32, self.pixels.height() as f32);
        tiny_skia::Rect::from_xywh(0.0, 0.0, w, h)?.transform(self.place)
    }

    /// Moves and sizes the picture so that what filled `from` fills `to`.
    pub(crate) fn fit(&mut self, from: tiny_skia::Rect, to: tiny_skia::Rect) {
        let map = Transform::from_translate(-from.x(), -from.y())
            .post_scale(to.width() / from.width(), to.height() / from.height())
            .post_translate(to.x(), to.y());
        self.place = self.place.post_concat(map);
    }
}

impl TextEngine {
    /// How the font holds coloured letters, if it does: as pictures whose
    /// colours are not yet faded by how see-through they are, or as shapes
    /// whose colours are.
    fn colour_font(&mut self, glyph: &LayoutGlyph) -> Option<bool> {
        if let Some(&known) = self.colour_fonts.get(&glyph.font_id) {
            return known;
        }
        let font = self.fonts.get_font(glyph.font_id, glyph.font_weight);
        let found = font.and_then(|font| {
            let font = font.as_swash();
            if font.color_strikes().next().is_some() {
                Some(true)
            } else {
                font.color_palettes().next().map(|_| false)
            }
        });
        self.colour_fonts.insert(glyph.font_id, found);
        found
    }

    /// Whether the letter is a picture, which has no outline to draw.
    pub(super) fn is_picture(&mut self, glyph: &LayoutGlyph) -> bool {
        if self.colour_font(glyph).is_none() {
            return false;
        }
        let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
        let image = self.swash.get_image(&mut self.fonts, key);
        image
            .as_ref()
            .is_some_and(|image| image.content == SwashContent::Color)
    }

    /// The picture of a letter whose left end of the baseline is at `(x, y)`,
    /// made `zoom` times its size so that it stays sharp when drawn so large.
    /// `stretch` widens it.
    pub(super) fn picture(
        &mut self,
        glyph: &LayoutGlyph,
        (x, y): (f32, f32),
        stretch: f32,
        zoom: f32,
    ) -> Option<ColourLetter> {
        let faded = self.colour_font(glyph)?;
        let zoom = zoom.min(LARGEST / glyph.font_size.max(1.0)).max(0.01);
        let key = glyph.physical((0.0, 0.0), zoom).cache_key;
        let image = self.swash.get_image_uncached(&mut self.fonts, key)?;
        if image.content != SwashContent::Color {
            return None;
        }
        let at = image.placement;
        let mut data = image.data;
        if faded {
            for pixel in data.chunks_exact_mut(4) {
                let a = u16::from(pixel[3]);
                for c in &mut pixel[..3] {
                    *c = ((u16::from(*c) * a + 127) / 255) as u8;
                }
            }
        } else {
            for pixel in data.chunks_exact_mut(4) {
                let a = pixel[3];
                for c in &mut pixel[..3] {
                    *c = (*c).min(a);
                }
            }
        }
        let pixels = Pixmap::from_vec(data, IntSize::from_wh(at.width, at.height)?)?;
        let place = Transform::from_row(
            stretch / zoom,
            0.0,
            0.0,
            1.0 / zoom,
            x + at.left as f32 * stretch / zoom,
            y - at.top as f32 / zoom,
        );
        Some(ColourLetter { pixels, place })
    }

    /// The picture letters of a text, placed from the top left corner of its
    /// box as `path` places the others, unbent.
    pub fn colour_letters(
        &mut self,
        props: &Props,
        size: f32,
        width: f32,
        zoom: f32,
    ) -> Vec<ColourLetter> {
        if !self.may_have_pictures(props) {
            return Vec::new();
        }
        let k = stretch_of(props);
        let lines = self.lines(props, size, width);
        let mut letters = Vec::new();
        for run in &lines {
            for glyph in &run.glyphs {
                let x = glyph.x + glyph.font_size * glyph.x_offset * k;
                let y = run.line_y + glyph.y - glyph.font_size * glyph.y_offset;
                letters.extend(self.picture(glyph, (x, y), k, zoom));
            }
        }
        if props.is_warped() && !letters.is_empty() {
            self.bend_letters(&mut letters, props, size, width);
        }
        letters
    }

    /// Moves picture letters to where bending the text takes their boxes.
    fn bend_letters(&mut self, letters: &mut [ColourLetter], props: &Props, size: f32, width: f32) {
        let mut straight = props.clone();
        straight.warp.bend = 0.0;
        // The text bends as a whole: its other letters and these.
        let whole = (letters.iter().filter_map(ColourLetter::bounds))
            .chain(self.path(&straight, size, width).map(|path| path.bounds()))
            .reduce(around);
        let Some(whole) = whole else {
            return;
        };
        for letter in letters {
            if let Some(flat) = letter.bounds()
                && let Some(bent) = warped(&PathBuilder::from_rect(flat), props.warp, whole)
            {
                letter.fit(flat, bent.bounds());
            }
        }
    }

    /// Whether any letter of the text is a picture.
    pub fn has_pictures(&mut self, props: &Props) -> bool {
        if !self.may_have_pictures(props) {
            return false;
        }
        let buffer = self.layout(props, 64.0, 1.0e6);
        let glyphs: Vec<LayoutGlyph> = (buffer.layout_runs())
            .flat_map(|run| run.glyphs.iter().cloned())
            .collect();
        glyphs.iter().any(|glyph| self.is_picture(glyph))
    }

    /// The box around all the text draws, from the top left of its box.
    pub fn ink(&mut self, props: &Props, size: f32, width: f32) -> Option<tiny_skia::Rect> {
        let letters = self.path(props, size, width).map(|path| path.bounds());
        let pictures = self.colour_letters(props, size, width, 1.0);
        (pictures.iter().filter_map(ColourLetter::bounds))
            .chain(letters)
            .reduce(around)
    }

    /// A quick no for text that is all letters, which is nearly all of it.
    pub fn may_have_pictures(&self, props: &Props) -> bool {
        props.text.chars().any(|c| c >= '\u{2000}')
    }
}

/// The box around two boxes.
fn around(a: tiny_skia::Rect, b: tiny_skia::Rect) -> tiny_skia::Rect {
    tiny_skia::Rect::from_ltrb(
        a.left().min(b.left()),
        a.top().min(b.top()),
        a.right().max(b.right()),
        a.bottom().max(b.bottom()),
    )
    .unwrap_or(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_are_told_apart_from_signs() {
        assert_eq!(
            split_emoji("Oi 🔥🎉 tudo"),
            [("Oi ", false), ("🔥🎉", true), (" tudo", false)]
        );
        for emoji in ["❤\u{fe0f}", "👩‍👩‍👧", "🇧🇷", "👍🏽", "1\u{fe0f}\u{20e3}", "☕"]
        {
            assert_eq!(split_emoji(emoji), [(emoji, true)], "{emoji}");
        }
        for sign in ["© ® ™ ★ ✓ → ❤ ☎ 123 #", "ção — “aspas” 你好", ""] {
            assert_eq!(split_emoji(sign), [(sign, false)], "{sign}");
        }
        assert!(emoji_family(&["Inter".into()]).is_none());
    }
}
