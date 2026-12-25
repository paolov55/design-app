//! Shaping, outlines and embedding rights for scene fonts.

use rustybuzz::ttf_parser::{self, GlyphId, OutlineBuilder};
use tandem_i18n::trf;
use unicode_script::{Script, UnicodeScript};

use crate::report::{NoteKind, Notes};
use crate::scene::{Align, FontFace, PathCmd, TextRun};

pub(crate) struct Glyph {
    pub id: u16,
    /// Byte range of the source characters.
    pub cluster: std::ops::Range<usize>,
    /// In pixels.
    pub x_advance: f32,
    pub x_offset: f32,
    pub y_offset: f32,
}

pub(crate) struct Shaped {
    pub glyphs: Vec<Glyph>,
    pub width: f32,
    /// Characters the font has no glyph for.
    pub missing: Vec<char>,
}

impl Shaped {
    /// Where this run starts so that it keeps the caller's anchor point.
    pub fn start_x(&self, run: &TextRun, align: Align) -> f32 {
        match (run.width, align) {
            (Some(w), Align::Center) => run.x + (w - self.width) / 2.0,
            (Some(w), Align::Right) => run.x + w - self.width,
            _ => run.x,
        }
    }
}

struct Segment {
    range: std::ops::Range<usize>,
    right_to_left: bool,
    script: Option<Script>,
}

/// Split a line into pieces of one direction and script, in the order they
/// appear from left to right.
fn segments(text: &str) -> Vec<Segment> {
    let bidi = unicode_bidi::BidiInfo::new(text, None);
    let mut out = Vec::new();
    for paragraph in &bidi.paragraphs {
        let (levels, runs) = bidi.visual_runs(paragraph, paragraph.range.clone());
        for run in runs {
            let right_to_left = levels[run.start].is_rtl();
            let mut pieces: Vec<Segment> = Vec::new();
            for (i, c) in text[run.clone()].char_indices() {
                let at = run.start + i;
                let end = at + c.len_utf8();
                // Spaces, digits and marks belong to whatever surrounds them.
                let script = match c.script() {
                    Script::Common | Script::Inherited | Script::Unknown => None,
                    s => Some(s),
                };
                match pieces.last_mut() {
                    Some(last)
                        if script.is_none() || last.script.is_none() || last.script == script =>
                    {
                        last.range.end = end;
                        last.script = last.script.or(script);
                    }
                    _ => pieces.push(Segment {
                        range: at..end,
                        right_to_left,
                        script,
                    }),
                }
            }
            if right_to_left {
                pieces.reverse();
            }
            out.append(&mut pieces);
        }
    }
    out
}

pub(crate) struct Face<'a> {
    face: rustybuzz::Face<'a>,
}

impl<'a> Face<'a> {
    pub fn parse(font: &'a FontFace) -> Option<Self> {
        Some(Self {
            face: rustybuzz::Face::from_slice(&font.data, font.index)?,
        })
    }

    /// The font's license forbids embedding it in documents.
    pub fn embedding_forbidden(&self) -> bool {
        matches!(
            self.face.permissions(),
            Some(ttf_parser::Permissions::Restricted)
        )
    }

    pub fn units(&self) -> f32 {
        self.face.units_per_em() as f32
    }

    pub fn shape(&self, run: &TextRun) -> Shaped {
        // Spaced-out letters shouldn't be joined into ligatures.
        let features: &[rustybuzz::Feature] = &if run.letter_spacing != 0.0 {
            vec![
                rustybuzz::Feature::new(ttf_parser::Tag::from_bytes(b"liga"), 0, ..),
                rustybuzz::Feature::new(ttf_parser::Tag::from_bytes(b"clig"), 0, ..),
            ]
        } else {
            Vec::new()
        };
        let scale = run.size / self.units();
        let mut glyphs: Vec<Glyph> = Vec::new();
        let mut missing = Vec::new();

        for segment in segments(&run.text) {
            let part = &run.text[segment.range.clone()];
            let mut buffer = rustybuzz::UnicodeBuffer::new();
            buffer.push_str(part);
            buffer.set_direction(if segment.right_to_left {
                rustybuzz::Direction::RightToLeft
            } else {
                rustybuzz::Direction::LeftToRight
            });
            if let Some(script) = segment.script.and_then(|s| {
                rustybuzz::Script::from_iso15924_tag(ttf_parser::Tag::from_bytes_lossy(
                    s.short_name().as_bytes(),
                ))
            }) {
                buffer.set_script(script);
            }
            buffer.guess_segment_properties();
            let output = rustybuzz::shape(&self.face, features, buffer);
            let infos = output.glyph_infos();

            let mut starts: Vec<usize> = infos.iter().map(|i| i.cluster as usize).collect();
            starts.sort_unstable();
            starts.dedup();

            for (info, pos) in infos.iter().zip(output.glyph_positions()) {
                let start = info.cluster as usize;
                let next = starts.partition_point(|s| *s <= start);
                let end = starts.get(next).copied().unwrap_or(part.len());
                if info.glyph_id == 0 {
                    for c in part[start..end].chars() {
                        if !missing.contains(&c) {
                            missing.push(c);
                        }
                    }
                }
                glyphs.push(Glyph {
                    id: info.glyph_id as u16,
                    cluster: segment.range.start + start..segment.range.start + end,
                    x_advance: pos.x_advance as f32 * scale,
                    x_offset: pos.x_offset as f32 * scale,
                    y_offset: pos.y_offset as f32 * scale,
                });
            }
        }

        // Space after each character (not each glyph), none after the last.
        for i in 0..glyphs.len().saturating_sub(1) {
            if glyphs[i].cluster != glyphs[i + 1].cluster {
                glyphs[i].x_advance += run.letter_spacing;
            }
        }
        let width = glyphs.iter().map(|g| g.x_advance).sum();
        Shaped {
            glyphs,
            width,
            missing,
        }
    }

    /// Glyph outlines as one path, for text converted to shapes.
    pub fn outline(&self, shaped: &Shaped, size: f32, x: f32, baseline: f32) -> Vec<PathCmd> {
        let mut sink = Sink {
            cmds: Vec::new(),
            scale: size / self.units(),
            x,
            y: baseline,
        };
        let mut pen = x;
        for g in &shaped.glyphs {
            sink.x = pen + g.x_offset;
            sink.y = baseline - g.y_offset;
            self.face.outline_glyph(GlyphId(g.id), &mut sink);
            pen += g.x_advance;
        }
        sink.cmds
    }

    /// Underline and strikethrough as rectangles `(y_top, thickness)`.
    pub fn decorations(&self, run: &TextRun) -> Vec<(f32, f32)> {
        let scale = run.size / self.units();
        let mut out = Vec::new();
        let mut push = |wanted: bool, line: Option<ttf_parser::LineMetrics>, fallback: f32| {
            if wanted {
                let (position, thickness) = match line {
                    Some(m) => (
                        f32::from(m.position) * scale,
                        f32::from(m.thickness) * scale,
                    ),
                    None => (fallback * run.size, run.size / 16.0),
                };
                out.push((run.y - position, thickness.max(0.5)));
            }
        };
        push(run.underline, self.face.underline_metrics(), -0.12);
        push(run.strikethrough, self.face.strikeout_metrics(), 0.28);
        out
    }
}

struct Sink {
    cmds: Vec<PathCmd>,
    scale: f32,
    x: f32,
    y: f32,
}

impl Sink {
    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale, self.y - y * self.scale)
    }
}

impl OutlineBuilder for Sink {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.point(x, y);
        self.cmds.push(PathCmd::MoveTo(p.0, p.1));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.point(x, y);
        self.cmds.push(PathCmd::LineTo(p.0, p.1));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b) = (self.point(x1, y1), self.point(x, y));
        self.cmds.push(PathCmd::QuadTo(a.0, a.1, b.0, b.1));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c) = (self.point(x1, y1), self.point(x2, y2), self.point(x, y));
        self.cmds
            .push(PathCmd::CubicTo(a.0, a.1, b.0, b.1, c.0, c.1));
    }

    fn close(&mut self) {
        self.cmds.push(PathCmd::Close);
    }
}

/// Note characters a font can't draw.
pub(crate) fn report_missing(notes: &mut Notes, layer: &str, font: &FontFace, missing: &[char]) {
    let visible: String = missing.iter().filter(|c| !c.is_control()).take(8).collect();
    if !visible.is_empty() {
        notes.lost(
            NoteKind::Glyphs,
            Some(layer),
            trf!(
                "{family} has no glyph for \"{characters}\"; those characters show as boxes or blanks",
                family = font.family,
                characters = visible
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::segments;

    fn pieces(text: &str) -> Vec<(&str, bool)> {
        segments(text)
            .into_iter()
            .map(|s| (&text[s.range], s.right_to_left))
            .collect()
    }

    #[test]
    fn mixed_direction_lines_are_split_in_visual_order() {
        assert_eq!(pieces("Sale 50% off"), [("Sale 50% off", false)]);
        assert_eq!(pieces("Hi שלום"), [("Hi ", false), ("שלום", true)]);
        // A right-to-left line starts from the right.
        assert_eq!(pieces("שלום Hi"), [("Hi", false), ("שלום ", true)]);
        assert_eq!(pieces(""), []);
    }

    #[test]
    fn scripts_are_shaped_separately() {
        assert_eq!(pieces("abc Ωμ"), [("abc ", false), ("Ωμ", false)]);
    }
}
