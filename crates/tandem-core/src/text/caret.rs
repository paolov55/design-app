//! Where the caret can stand in a text box, for typing on the canvas.

use std::collections::BTreeMap;

use unicode_segmentation::UnicodeSegmentation;

use super::TextEngine;
use crate::props::{Props, TextAlign};

/// One line as it is shown, after wrapping.
#[derive(Clone, Debug)]
pub struct CaretLine {
    /// From the top of the text box.
    pub top: f32,
    pub height: f32,
    /// Byte offsets into the text where the caret can stand on this line, each
    /// with its distance from the left of the box. In text order, never empty.
    pub stops: Vec<(usize, f32)>,
}

impl CaretLine {
    pub fn start(&self) -> usize {
        self.stops.first().map_or(0, |s| s.0)
    }

    pub fn end(&self) -> usize {
        self.stops.last().map_or(0, |s| s.0)
    }

    /// The caret's distance from the left when it is at `offset`.
    pub fn x(&self, offset: usize) -> f32 {
        self.stops
            .iter()
            .rev()
            .find(|s| s.0 <= offset)
            .or(self.stops.first())
            .map_or(0.0, |s| s.1)
    }

    /// The offset closest to `x`.
    pub fn offset_at(&self, x: f32) -> usize {
        self.stops
            .iter()
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
            .map_or(0, |s| s.0)
    }
}

/// The line that shows `offset`: where a line wraps, the lower one.
pub fn line_of(lines: &[CaretLine], offset: usize) -> usize {
    lines.iter().rposition(|l| l.start() <= offset).unwrap_or(0)
}

/// The offset closest to a point of the text box.
pub fn offset_at(lines: &[CaretLine], x: f32, y: f32) -> usize {
    let line = lines.iter().find(|l| y < l.top + l.height).or(lines.last());
    line.map_or(0, |l| l.offset_at(x))
}

impl TextEngine {
    /// The lines of a text box, wrapped as they are drawn. `size` is the font
    /// size in pixels and `width` the width of the box.
    pub fn caret_lines(&mut self, props: &Props, size: f32, width: f32) -> Vec<CaretLine> {
        let runs = self.lines(props, size, width);
        let empty_x = match props.align {
            TextAlign::Left => 0.0,
            TextAlign::Center => width / 2.0,
            TextAlign::Right => width,
        };
        let mut lines: Vec<CaretLine> = Vec::new();
        for run in runs.iter().filter(|run| !run.marker) {
            let base = run.base;
            let mut stops = BTreeMap::new();
            for glyph in &run.glyphs {
                let Some(cluster) = run.text.get(glyph.start..glyph.end) else {
                    continue;
                };
                // A ligature holds several characters: share its width.
                let count = cluster.graphemes(true).count().max(1);
                let step = glyph.w / count as f32;
                let rtl = glyph.level.is_rtl();
                let x = |i: usize| {
                    let along = step * i as f32;
                    glyph.x + if rtl { glyph.w - along } else { along }
                };
                for (i, (at, _)) in cluster.grapheme_indices(true).enumerate() {
                    stops.insert(base + glyph.start + at, x(i));
                }
                stops.entry(base + glyph.end).or_insert_with(|| x(count));
            }
            if stops.is_empty() {
                let x = match props.align {
                    TextAlign::Left => run.indent,
                    TextAlign::Center => empty_x + run.indent / 2.0,
                    TextAlign::Right => empty_x,
                };
                stops.insert(base, x);
            }
            lines.push(CaretLine {
                top: run.line_top,
                height: run.line_height,
                stops: stops.into_iter().collect(),
            });
        }
        // A line break at the very end starts a line with nothing on it yet.
        let height = (size * props.line_height.clamp(0.5, 4.0)).max(1.0);
        let last = lines.last().map(CaretLine::end);
        let trailing = props.text.ends_with('\n') && !props.is_in_area();
        if lines.is_empty() || (trailing && last < Some(props.text.len())) {
            let top = lines.last().map_or(0.0, |l| l.top + l.height);
            lines.push(CaretLine {
                top,
                height,
                stops: vec![(props.text.len(), empty_x)],
            });
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str, width: f32, align: TextAlign) -> Vec<CaretLine> {
        let props = Props {
            text: text.to_string(),
            align,
            ..Props::default()
        };
        TextEngine::bundled_only().caret_lines(&props, 100.0, width)
    }

    #[test]
    fn every_character_has_a_place_on_one_line() {
        let got = lines("Ação", 2000.0, TextAlign::Left);
        assert_eq!(got.len(), 1);
        let offsets: Vec<usize> = got[0].stops.iter().map(|s| s.0).collect();
        // "ç" and "ã" take two bytes each.
        assert_eq!(offsets, [0, 1, 3, 5, 6]);
        assert!(got[0].stops.windows(2).all(|p| p[0].1 < p[1].1));
        assert_eq!(got[0].offset_at(-50.0), 0);
        assert_eq!(got[0].offset_at(5000.0), 6);
    }

    #[test]
    fn line_breaks_start_new_lines_even_when_empty() {
        for text in ["one\ntwo", "one\n\ntwo", "one\n", "\n", ""] {
            let got = lines(text, 2000.0, TextAlign::Left);
            let breaks = text.matches('\n').count();
            assert_eq!(got.len(), breaks + 1, "{text:?}");
            assert_eq!(got.last().unwrap().end(), text.len(), "{text:?}");
            assert!(got.windows(2).all(|p| p[0].top < p[1].top), "{text:?}");
        }
    }

    #[test]
    fn wrapped_text_keeps_offsets_in_order() {
        let got = lines("uma frase que não cabe", 300.0, TextAlign::Center);
        assert!(got.len() > 1);
        assert!(got.windows(2).all(|p| p[0].start() < p[1].start()));
        let second = got[1].start();
        assert_eq!(line_of(&got, second), 1);
        assert_eq!(line_of(&got, 0), 0);
    }

    #[test]
    fn an_empty_line_follows_the_alignment() {
        for (align, x) in [
            (TextAlign::Left, 0.0),
            (TextAlign::Center, 200.0),
            (TextAlign::Right, 400.0),
        ] {
            assert_eq!(lines("", 400.0, align)[0].stops, [(0, x)]);
        }
    }
}
