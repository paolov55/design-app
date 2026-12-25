//! Bulleted and numbered lists: every line of the words that has something in
//! it gets a marker, and the lines it wraps to hang under its first letter.
//! The markers are drawn but are no part of the text.

use std::sync::Arc;

use cosmic_text::LayoutGlyph;

use super::{Run, TextEngine};
use crate::props::{ListStyle, Props, TextAlign};
use crate::runs::{self, StyleRun};

/// The marker of the `n`th item, counted from 1.
fn marker_of(style: ListStyle, n: usize) -> String {
    match style {
        ListStyle::Off => String::new(),
        ListStyle::Bullets => "•".into(),
        ListStyle::Dashes => "–".into(),
        ListStyle::Numbers => format!("{n}."),
        ListStyle::Letters => {
            // a to z, then aa, ab and so on.
            let mut letters = Vec::new();
            let mut left = n.max(1);
            while left > 0 {
                left -= 1;
                letters.push(char::from(b'a' + (left % 26) as u8));
                left /= 26;
            }
            letters.reverse();
            format!("{}.", letters.into_iter().collect::<String>())
        }
    }
}

/// The number of items before byte `at` of the text.
pub(super) fn items_before(text: &str, at: usize) -> usize {
    text[..at]
        .split('\n')
        .filter(|p| !p.trim().is_empty())
        .count()
}

/// The room a list leaves beside its words for the markers.
pub(super) struct Indent {
    pub width: f32,
    gap: f32,
}

impl TextEngine {
    /// The marker of item `n` in the style of the character at `start`, its
    /// left end at zero, and how wide it is.
    fn marker(
        &mut self,
        props: &Props,
        size: f32,
        start: usize,
        n: usize,
    ) -> (Arc<str>, Vec<LayoutGlyph>, f32) {
        let marker = marker_of(props.list, n);
        let mut part = props.clone();
        part.list = ListStyle::Off;
        part.area = Default::default();
        part.align = TextAlign::Left;
        part.runs = runs::slice(&props.runs, start, 1)
            .into_iter()
            .map(|run| StyleRun {
                start: 0,
                end: marker.chars().count() as u32,
                // A number is not underlined with the word after it.
                underline: Some(false),
                strikethrough: Some(false),
                ..run
            })
            .collect();
        part.text = marker.clone();
        let buffer = self.layout(&part, size, 1_000_000.0);
        let (glyphs, width) = buffer
            .layout_runs()
            .next()
            .map_or((Vec::new(), 0.0), |line| {
                (line.glyphs.to_vec(), line.line_w)
            });
        (marker.into(), glyphs, width)
    }

    /// The room for the markers of `props`, which are all as wide as the
    /// widest of them needs. No room if it is not a list.
    pub(super) fn indent(&mut self, props: &Props, size: f32) -> Indent {
        let gap = size * 0.45;
        if props.list == ListStyle::Off {
            return Indent { width: 0.0, gap };
        }
        let items = items_before(&props.text, props.text.len()).clamp(1, 200);
        // Bullets are all alike; numbers and letters are not.
        let alike = matches!(props.list, ListStyle::Bullets | ListStyle::Dashes);
        let widest = (1..=if alike { 1 } else { items })
            .map(|n| self.marker(props, size, 0, n).2)
            .fold(0.0, f32::max);
        Indent {
            width: widest + gap,
            gap,
        }
    }

    /// Puts the marker of item `n` beside `line`, the first of its paragraph.
    /// `start` is where the paragraph starts, in characters.
    pub(super) fn marker_beside(
        &mut self,
        props: &Props,
        size: f32,
        indent: &Indent,
        line: &Run,
        (start, n): (usize, usize),
    ) -> Run {
        let (text, mut glyphs, width) = self.marker(props, size, start, n);
        // Right-to-left words are read from the right, so theirs goes there.
        let rtl = line.glyphs.first().is_some_and(|g| g.level.is_rtl());
        let x = if rtl {
            let right = line.glyphs.iter().map(|g| g.x + g.w);
            right.fold(0.0, f32::max) + indent.gap
        } else {
            let left = line.glyphs.iter().map(|g| g.x);
            left.fold(f32::INFINITY, f32::min) - indent.gap - width
        };
        for glyph in &mut glyphs {
            glyph.x += x;
        }
        Run {
            glyphs,
            text,
            marker: true,
            ..line.empty()
        }
    }

    /// The lines of a list in a text box.
    pub(super) fn listed(&mut self, props: &Props, size: f32, width: f32) -> Vec<Run> {
        let indent = self.indent(props, size);
        let room = (width - indent.width).max(1.0);
        let mut runs = Vec::new();
        let (mut at, mut chars, mut y, mut n) = (0, 0, 0.0, 0);
        for whole in props.text.split('\n') {
            let paragraph = whole.trim_end_matches('\r');
            let mut part = props.clone();
            part.list = ListStyle::Off;
            part.runs = runs::slice(&props.runs, chars, paragraph.chars().count());
            part.text = paragraph.to_string();
            let buffer = self.layout(&part, size, room);
            let rtl = buffer
                .layout_runs()
                .next()
                .is_some_and(|l| l.glyphs.first().is_some_and(|g| g.level.is_rtl()));
            // Words read from the right leave their room on that side.
            let shift = if rtl { 0.0 } else { indent.width };
            let text: Arc<str> = paragraph.into();
            let item = !paragraph.trim().is_empty();
            n += usize::from(item);
            let mut bottom = 0.0;
            for (i, line) in buffer.layout_runs().enumerate() {
                let mut glyphs = line.glyphs.to_vec();
                for glyph in &mut glyphs {
                    glyph.x += shift;
                }
                let run = Run {
                    glyphs,
                    text: text.clone(),
                    base: at,
                    line_top: y + line.line_top,
                    line_y: y + line.line_y,
                    line_height: line.line_height,
                    indent: indent.width,
                    marker: false,
                };
                bottom = line.line_top + line.line_height;
                if i == 0 && item {
                    let marker = self.marker_beside(props, size, &indent, &run, (chars, n));
                    runs.push(marker);
                }
                runs.push(run);
            }
            y += bottom;
            at += whole.len() + 1;
            chars += whole.chars().count() + 1;
        }
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORDS: &str = "Fresh bread\n\nCoffee roasted here, cup after cup after cup\nJam";

    fn listed(style: ListStyle, text: &str, align: TextAlign) -> Props {
        Props {
            text: text.into(),
            list: style,
            align,
            ..Props::default()
        }
    }

    #[test]
    fn right_to_left_markers_stay_inside_a_shape() {
        let mut engine = TextEngine::bundled_only();
        let mut props = listed(ListStyle::Bullets, "שלום עולם", TextAlign::Left);
        let mut shape = vector_tools::kurbo::BezPath::new();
        shape.move_to((0.0, 0.0));
        shape.line_to((1.0, 0.0));
        shape.line_to((1.0, 1.0));
        shape.line_to((0.0, 1.0));
        shape.close_path();
        props.area.path = vector_tools::Path::from_bez(&shape);
        props.area.top = true;
        let lines = engine.lines(&props, 40.0, 500.0);
        assert!(lines.iter().any(|l| l.marker));
        let glyphs = lines.iter().flat_map(|l| &l.glyphs);
        let right = glyphs.map(|g| g.x + g.w).fold(0.0, f32::max);
        assert!(right <= 500.5, "{right}");
    }

    #[test]
    fn markers_hang_beside_the_first_line_of_each_item() {
        let mut engine = TextEngine::bundled_only();
        let props = listed(ListStyle::Numbers, WORDS, TextAlign::Left);
        let lines = engine.lines(&props, 40.0, 500.0);
        let markers: Vec<&Run> = lines.iter().filter(|l| l.marker).collect();
        // The empty line has none and is not counted.
        let texts: Vec<&str> = markers.iter().map(|m| &*m.text).collect();
        assert_eq!(texts, ["1.", "2.", "3."]);
        let words: Vec<&Run> = lines.iter().filter(|l| !l.marker).collect();
        assert!(words.len() > markers.len() + 1, "the long item wraps");
        let left = |run: &Run| run.glyphs.first().map(|g| g.x);
        let indent = words[0].indent;
        for line in words.iter().filter(|l| !l.glyphs.is_empty()) {
            assert!((left(line).unwrap() - indent).abs() < 1.0);
        }
        for marker in &markers {
            let right = marker.glyphs.iter().map(|g| g.x + g.w).fold(0.0, f32::max);
            assert!(left(marker).unwrap() >= -0.5 && right < indent);
        }
    }

    #[test]
    fn the_caret_and_the_height_ignore_the_markers() {
        let mut engine = TextEngine::bundled_only();
        let props = listed(ListStyle::Bullets, "One\nTwo\n", TextAlign::Left);
        let carets = engine.caret_lines(&props, 40.0, 500.0);
        let starts: Vec<usize> = carets.iter().map(|l| l.start()).collect();
        assert_eq!(starts, [0, 4, 8]);
        assert!(carets[0].stops[0].1 > 10.0);
        assert!((engine.height(&props, 40.0, 500.0) - 3.0 * 48.0).abs() < 1.0);
        let pieces = engine.pieces(&props, 40.0, 500.0);
        let texts: Vec<&str> = pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["•", "One", "•", "Two"]);
    }

    #[test]
    fn markers_stand_to_the_right_of_words_read_from_the_right() {
        let mut engine = TextEngine::bundled_only();
        let props = listed(ListStyle::Bullets, "שלום", TextAlign::Right);
        let lines = engine.lines(&props, 40.0, 500.0);
        let (marker, words) = (&lines[0], &lines[1]);
        assert!(marker.marker);
        let right = words.glyphs.iter().map(|g| g.x + g.w).fold(0.0, f32::max);
        assert!(marker.glyphs[0].x > right);
        assert!(marker.glyphs[0].x + marker.glyphs[0].w <= 501.0);
    }

    #[test]
    fn letters_carry_on_after_z() {
        let got: Vec<String> = [1, 26, 27, 52, 53]
            .into_iter()
            .map(|n| marker_of(ListStyle::Letters, n))
            .collect();
        assert_eq!(got, ["a.", "z.", "aa.", "az.", "ba."]);
    }
}
