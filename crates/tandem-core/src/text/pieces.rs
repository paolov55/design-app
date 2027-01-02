//! The same layout the canvas draws, as lines of text with their fonts, for
//! file types that keep text editable.

use unicode_bidi::{BidiClass, bidi_class};

use cosmic_text::{CacheKeyFlags, Command, LayoutGlyph, fontdb};
use tiny_skia::{Path, PathBuilder};

use super::TextEngine;
use crate::props::{Props, Rgba};

/// Names one font face. Only meaningful to the engine that returned it.
pub type FontId = fontdb::ID;

/// A stretch of one line that uses a single font, size, colour and lines.
#[derive(Clone)]
pub struct TextPiece {
    pub text: String,
    /// Left edge, from the left of the text box.
    pub x: f32,
    /// From the top of the text box.
    pub baseline: f32,
    pub width: f32,
    /// Font size in pixels.
    pub size: f32,
    pub font: FontId,
    /// The font has no italic, so the glyphs are slanted by
    /// [`FAKE_ITALIC_DEGREES`].
    pub fake_italic: bool,
    /// The colour of a word that has its own; the others follow the layer.
    pub color: Option<Rgba>,
    pub underline: bool,
    pub strikethrough: bool,
    /// The glyph shapes, for variable fonts, whose weight a plain copy of the
    /// font file would not carry.
    pub outline: Option<Path>,
    /// Where the piece starts in its paragraph. Pieces of a line are in the
    /// order they are seen, which for right-to-left writing is not this one.
    pub start: usize,
    /// Punctuation that reads right to left. A program given only the
    /// characters would set them the other way round, so its shapes are here
    /// too, for files that can't take the whole line and order it themselves.
    pub turned: bool,
    /// Emoji and other letters that are pictures in their font, which not
    /// every program or file can show from the characters.
    pub picture: bool,
}

/// What of a right-to-left line must be placed by itself. A program that reads
/// a piece as left-to-right text still sets letters of a right-to-left script
/// correctly, but not what has no direction of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    LeftToRight,
    Letters,
    Spaces,
    Punctuation,
}

fn direction(glyph: &LayoutGlyph, line: &str) -> Direction {
    if !glyph.level.is_rtl() {
        return Direction::LeftToRight;
    }
    let cluster = line.get(glyph.start..glyph.end).unwrap_or_default();
    if cluster.chars().all(char::is_whitespace) {
        Direction::Spaces
    } else if (cluster.chars()).any(|c| matches!(bidi_class(c), BidiClass::R | BidiClass::AL)) {
        Direction::Letters
    } else {
        Direction::Punctuation
    }
}

pub const FAKE_ITALIC_DEGREES: f32 = 14.0;

/// A font face and the file it comes from.
pub struct FontFile {
    pub family: String,
    /// The name other software finds this face by, such as "Inter-Bold".
    pub postscript_name: String,
    pub weight: u16,
    pub italic: bool,
    pub data: Vec<u8>,
    /// Face number inside a font collection.
    pub index: u32,
}

/// True when the font has axes such as weight that change its shapes.
fn is_variable(data: &[u8], index: u32) -> bool {
    let u32_at = |at: usize| {
        data.get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let start = if data.starts_with(b"ttcf") {
        match u32_at(12 + index as usize * 4) {
            Some(offset) => offset,
            None => return false,
        }
    } else {
        0
    };
    let Some(count) = data.get(start + 4..start + 6) else {
        return false;
    };
    let count = usize::from(u16::from_be_bytes([count[0], count[1]]));
    (0..count).any(|i| {
        let at = start + 12 + i * 16;
        data.get(at..at + 4) == Some(b"fvar")
    })
}

impl TextEngine {
    pub fn font_file(&self, id: FontId) -> Option<FontFile> {
        let face = self.fonts.db().face(id)?;
        let family = face.families.first()?.0.clone();
        let postscript_name = face.post_script_name.clone();
        let (weight, italic) = (face.weight.0, face.style != fontdb::Style::Normal);
        self.fonts.db().with_face_data(id, |data, index| FontFile {
            family,
            postscript_name,
            weight,
            italic,
            data: data.to_vec(),
            index,
        })
    }

    /// The lines of a text layer, split where the font changes. `size` is the
    /// font size in pixels and `width` the width of the box.
    pub fn pieces(&mut self, props: &Props, size: f32, width: f32) -> Vec<TextPiece> {
        let lines = self.lines(props, size, width);
        let marks = super::marks(props);
        let marked = |g: &LayoutGlyph| marks.get(g.metadata).copied().unwrap_or_default();
        let mut pieces = Vec::new();
        for run in &lines {
            // A tab is only room: no font draws it, and what follows it is
            // placed on its own.
            let tab = |g: &LayoutGlyph| run.text.get(g.start..g.end) == Some("\t");
            let alike = |a: &LayoutGlyph, b: &LayoutGlyph| {
                tab(a) == tab(b)
                    && direction(a, &run.text) == direction(b, &run.text)
                    && a.font_id == b.font_id
                    && a.font_size == b.font_size
                    && a.color_opt == b.color_opt
                    && marked(a) == marked(b)
            };
            for glyphs in run.glyphs.chunk_by(alike).filter(|g| !tab(&g[0])) {
                // Right-to-left glyphs come in visual order, so take the extremes.
                let start = glyphs.iter().map(|g| g.start).min().unwrap_or(0);
                let end = glyphs.iter().map(|g| g.end).max().unwrap_or(0);
                let Some(text) = run.text.get(start..end).filter(|t| !t.is_empty()) else {
                    continue;
                };
                let first = &glyphs[0];
                let variable = self
                    .fonts
                    .db()
                    .with_face_data(first.font_id, is_variable)
                    .unwrap_or(false);
                let mut outline = PathBuilder::new();
                // Another program would not choose the same letters by itself.
                let shaped = props.features.small_caps || props.features.alternates;
                // A picture letter has no outline: it goes out as text.
                let turned = direction(first, &run.text) == Direction::Punctuation;
                let picture = self.is_picture(first);
                if (variable || shaped || turned) && !picture {
                    for glyph in glyphs {
                        let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
                        let x = glyph.x + glyph.font_size * glyph.x_offset;
                        let y = run.line_y + glyph.y - glyph.font_size * glyph.y_offset;
                        let Some(commands) = self.swash.get_outline_commands(&mut self.fonts, key)
                        else {
                            continue;
                        };
                        for command in commands {
                            match command {
                                Command::MoveTo(p) => outline.move_to(x + p.x, y - p.y),
                                Command::LineTo(p) => outline.line_to(x + p.x, y - p.y),
                                Command::QuadTo(c, p) => {
                                    outline.quad_to(x + c.x, y - c.y, x + p.x, y - p.y)
                                }
                                Command::CurveTo(a, b, p) => outline.cubic_to(
                                    x + a.x,
                                    y - a.y,
                                    x + b.x,
                                    y - b.y,
                                    x + p.x,
                                    y - p.y,
                                ),
                                Command::Close => outline.close(),
                            }
                        }
                    }
                }
                let left = glyphs.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
                pieces.push(TextPiece {
                    text: text.to_string(),
                    x: left,
                    baseline: run.line_y,
                    width: glyphs.iter().map(|g| g.w).sum(),
                    size: first.font_size,
                    font: first.font_id,
                    fake_italic: first.cache_key_flags.contains(CacheKeyFlags::FAKE_ITALIC),
                    color: first.color_opt.map(super::rgba),
                    underline: marked(first).0,
                    strikethrough: marked(first).1,
                    outline: outline.finish(),
                    start,
                    turned,
                    picture,
                });
            }
        }
        // Warped letters no longer sit on lines of type, so they go out as
        // one shape for each colour. So do letters sent as outlines when lines
        // cross them.
        let lined = pieces.iter().any(|p| p.underline || p.strikethrough);
        // Nor would the lines run on under emoji that are set as pictures.
        let shapes_or_pictures = pieces.iter().any(|p| p.outline.is_some() || p.picture);
        if (props.is_warped() || (lined && shapes_or_pictures))
            && let Some(mut whole) = pieces.first().cloned()
        {
            whole.text = props.text.clone();
            let shapes = self.coloured_paths(props, size, width);
            return shapes
                .into_iter()
                .map(|(color, outline)| TextPiece {
                    color,
                    outline: Some(outline),
                    ..whole.clone()
                })
                .collect();
        }
        pieces
    }
}
