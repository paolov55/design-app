//! Right-to-left text, such as Arabic and Urdu (added for this app; upstream
//! egui lays all text out from left to right).
//!
//! Runs are split where the direction changes and shaped in their own
//! direction, then each row is put in reading order as in rule L2 of the
//! Unicode bidirectional algorithm. Text without right-to-left letters takes
//! none of these paths.
//!
//! Not handled: text cursors and selections still count from the left.

use super::{ByteIndex, ByteRangeExt as _, text_layout_types::PlacedRow};
use crate::text::text_layout::PointScale;

/// The direction of a glyph.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize, serde::Serialize))]
pub(crate) struct Place {
    /// Embedding level; odd reads from the right.
    pub level: u8,
    /// The level of the paragraph.
    pub base: u8,
    /// Part of the same cluster as the glyph before it, so it moves with it.
    pub joins_previous: bool,
    /// From where the pen was to where the glyph was put, in points.
    pub pen_offset: f32,
}

impl Place {
    pub fn direction(self) -> harfrust::Direction {
        if self.level % 2 == 1 {
            harfrust::Direction::RightToLeft
        } else {
            harfrust::Direction::LeftToRight
        }
    }
}

/// The level of every byte of a line.
pub(crate) struct Levels {
    base: u8,
    of_byte: Vec<u8>,
}

impl Levels {
    pub fn place(&self, byte: usize) -> Place {
        Place {
            level: self.of_byte.get(byte).copied().unwrap_or(self.base),
            base: self.base,
            joins_previous: false,
            pen_offset: 0.0,
        }
    }
}

fn may_be_right_to_left(c: char) -> bool {
    matches!(
        c,
        '\u{0590}'..='\u{08FF}'
            | '\u{200F}'
            | '\u{202B}'
            | '\u{202E}'
            | '\u{2067}'
            | '\u{FB1D}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFF}'
            | '\u{10800}'..='\u{10FFF}'
            | '\u{1E800}'..='\u{1EFFF}'
    )
}

/// `None` for a line that reads from the left all the way.
pub(crate) fn levels(line: &str) -> Option<Levels> {
    if !line.chars().any(may_be_right_to_left) {
        return None;
    }
    let info = unicode_bidi::BidiInfo::new(line, None);
    let base = info.paragraphs.first().map_or(0, |p| p.level.number());
    Some(Levels {
        base,
        of_byte: info.levels.iter().map(|l| l.number()).collect(),
    })
}

/// Splits the runs where the direction changes.
pub(super) fn split_runs(levels: &Levels, runs: &mut Vec<super::text_layout::TextRun>) {
    let mut split = Vec::with_capacity(runs.len());
    for mut run in runs.drain(..) {
        let range = run.byte_range.as_usize();
        if run.raster.is_none() {
            for byte in range.start + 1..range.end {
                if levels.of_byte.get(byte) != levels.of_byte.get(byte - 1) {
                    split.push(run.split_off_front(ByteIndex(byte)));
                }
            }
        }
        split.push(run);
    }
    *runs = split;
}

/// The order in which to take the shaped glyphs of a right-to-left run so that
/// they follow the text: clusters from last to first, each as it was.
pub(super) fn text_order(infos: &[harfrust::GlyphInfo], place: Place) -> Option<Vec<usize>> {
    if place.level % 2 == 0 {
        return None;
    }
    let mut order = Vec::with_capacity(infos.len());
    let mut end = infos.len();
    while end > 0 {
        let cluster = infos[end - 1].cluster;
        let start = infos[..end]
            .iter()
            .rposition(|i| i.cluster != cluster)
            .map_or(0, |before| before + 1);
        order.extend(start..end);
        end = start;
    }
    Some(order)
}

/// Moves the glyphs of a row from where they are in the text to where they are read.
pub(super) fn reorder_row(point_scale: PointScale, placed_row: &mut PlacedRow) {
    if placed_row.row.glyphs.iter().all(|g| g.bidi.level == 0) {
        return;
    }
    let row = std::sync::Arc::make_mut(&mut placed_row.row);
    let glyphs = &mut row.glyphs;

    // Spaces at the end of a row stay where they are, out of sight.
    let end = glyphs
        .iter()
        .rposition(|g| !g.chr.is_whitespace())
        .map_or(0, |at| at + 1);

    // Clusters: first glyph, level and the pen position it was laid at.
    let mut units: Vec<(usize, u8, f32)> = Vec::new();
    for (at, glyph) in glyphs[..end].iter().enumerate() {
        if at == 0 || !glyph.bidi.joins_previous {
            units.push((at, glyph.bidi.level, glyph.pos.x - glyph.bidi.pen_offset));
        }
    }
    let Some(&(_, _, start_x)) = units.first() else {
        return;
    };
    let end_x = match glyphs.get(end) {
        Some(space) => space.pos.x - space.bidi.pen_offset,
        None => glyphs[units[units.len() - 1].0..end]
            .iter()
            .fold(units[units.len() - 1].2, |x, g| x + g.advance_width),
    };
    let width = |i: usize| units.get(i + 1).map_or(end_x, |next| next.2) - units[i].2;

    let mut visual: Vec<usize> = (0..units.len()).collect();
    let highest = units.iter().map(|u| u.1).max().unwrap_or(0);
    for level in (1..=highest).rev() {
        for stretch in visual.split_mut(|&i| units[i].1 < level) {
            stretch.reverse();
        }
    }

    let mut moves = vec![0.0; units.len()];
    let mut x = start_x;
    for &i in &visual {
        moves[i] = point_scale.round_to_pixel(x - units[i].2);
        x += width(i);
    }
    for (i, unit) in units.iter().enumerate() {
        let next = units.get(i + 1).map_or(end, |next| next.0);
        for glyph in &mut glyphs[unit.0..next] {
            glyph.pos.x += moves[i];
        }
    }
}
