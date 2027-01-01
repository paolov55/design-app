//! Ruler guides and the layout grid.
//!
//! A guide is held by its distance to an edge or to the middle, in design
//! units, so one guide means the same thing in formats of different shapes: a
//! margin stays a margin from that side everywhere.

use serde::{Deserialize, Serialize};

use crate::adapt::unit;
use crate::model::{Document, FormatId, Scope};

pub type GuideId = u64;

/// What a guide keeps its distance to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Anchor {
    /// The left or top edge.
    Start,
    Center,
    /// The right or bottom edge.
    End,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Guide {
    pub id: GuideId,
    /// A vertical guide has a position along x.
    pub vertical: bool,
    pub anchor: Anchor,
    /// From the anchor, in design units; positive is right or down.
    pub offset: f32,
    /// The only format that shows it, or every format when not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<FormatId>,
}

impl Guide {
    /// Where the guide falls in a format of `size`, in its pixels.
    pub fn position(&self, size: (f32, f32)) -> f32 {
        let length = if self.vertical { size.0 } else { size.1 };
        let from = match self.anchor {
            Anchor::Start => 0.0,
            Anchor::Center => length / 2.0,
            Anchor::End => length,
        };
        (from + self.offset * unit(size)).round()
    }

    /// Anchors the guide to whatever `at` is closest to in a format of `size`.
    pub(crate) fn place(&mut self, at: f32, size: (f32, f32)) {
        let length = if self.vertical { size.0 } else { size.1 };
        let (anchor, from) = if at < length / 3.0 {
            (Anchor::Start, 0.0)
        } else if at > length * 2.0 / 3.0 {
            (Anchor::End, length)
        } else {
            (Anchor::Center, length / 2.0)
        };
        self.anchor = anchor;
        self.offset = (at - from) / unit(size);
    }
}

/// Columns and rows inside a margin, in design units, shared by all formats.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Grid {
    pub columns: u32,
    pub rows: u32,
    /// Space between tracks, in design units (pixels of a 1080 wide format).
    pub gutter: f32,
    /// Space to the edges, in design units.
    pub margin: f32,
}

impl Default for Grid {
    fn default() -> Self {
        Grid {
            columns: 6,
            rows: 0,
            gutter: 24.0,
            margin: 64.0,
        }
    }
}

/// The most columns or rows a grid can have.
pub const GRID_LIMIT: u32 = 48;

/// Where each column, or each row, starts and ends.
pub type Tracks = Vec<(f32, f32)>;

impl Grid {
    /// The columns and the rows in a format of `size`. One is empty when the
    /// margins and gutters leave no room for it.
    pub fn tracks(&self, size: (f32, f32)) -> (Tracks, Tracks) {
        let k = unit(size);
        let (gutter, margin) = (self.gutter * k, self.margin * k);
        let split = |length: f32, count: u32| -> Tracks {
            let count = count.min(GRID_LIMIT);
            if count == 0 {
                return Vec::new();
            }
            let track = (length - 2.0 * margin - gutter * (count - 1) as f32) / count as f32;
            if track.is_nan() || track < 1.0 {
                return Vec::new();
            }
            (0..count)
                .map(|i| {
                    let start = margin + i as f32 * (track + gutter);
                    (start.round(), (start + track).round())
                })
                .collect()
        };
        (split(size.0, self.columns), split(size.1, self.rows))
    }
}

impl Document {
    /// The guides a format shows.
    pub fn guides_in(&self, format: FormatId) -> impl Iterator<Item = &Guide> {
        self.guides
            .iter()
            .filter(move |g| g.format.is_none_or(|f| f == format))
    }

    pub fn guide(&self, id: GuideId) -> Option<&Guide> {
        self.guides.iter().find(|g| g.id == id)
    }

    /// Adds a guide at `at` pixels of `format`: for every format, or in
    /// `Scope::Format` for that one only.
    pub fn add_guide(
        &mut self,
        format: FormatId,
        scope: Scope,
        vertical: bool,
        at: f32,
    ) -> Option<GuideId> {
        let size = self.format(format)?.size();
        let mut guide = Guide {
            id: self.take_id(),
            vertical,
            anchor: Anchor::Start,
            offset: 0.0,
            format: (scope == Scope::Format).then_some(format),
        };
        guide.place(at, size);
        let id = guide.id;
        self.guides.push(guide);
        Some(id)
    }

    /// Moves a guide to `at` pixels of `format`. A shared guide stays shared,
    /// so it moves in every format.
    pub fn move_guide(&mut self, id: GuideId, format: FormatId, at: f32) {
        let Some(size) = self.format(format).map(|f| f.size()) else {
            return;
        };
        if let Some(guide) = self
            .guides
            .iter_mut()
            .find(|g| g.id == id && g.format.is_none_or(|f| f == format))
        {
            guide.place(at, size);
        }
    }

    pub fn remove_guide(&mut self, id: GuideId) {
        self.guides.retain(|g| g.id != id);
    }

    /// Gives `to` its own copies of the guides that only `from` has.
    pub(crate) fn copy_guides(&mut self, from: FormatId, to: FormatId) {
        let own: Vec<Guide> = self
            .guides
            .iter()
            .filter(|g| g.format == Some(from))
            .cloned()
            .collect();
        for mut guide in own {
            guide.id = self.take_id();
            guide.format = Some(to);
            self.guides.push(guide);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};

    #[test]
    fn a_margin_guide_keeps_its_side_in_every_format() {
        let mut doc = Document::new_social();
        let wide = doc.add_format("Wide", 1920, 1080);
        let feed = doc.formats[0].id;
        let right = doc.add_guide(feed, Scope::All, true, 1016.0).unwrap();
        let low = doc.add_guide(feed, Scope::All, false, 1286.0).unwrap();
        let size = doc.format(wide).unwrap().size();
        assert_eq!(doc.guide(right).unwrap().position(size), 1856.0);
        assert_eq!(doc.guide(low).unwrap().position(size), 1016.0);
        doc.move_guide(right, wide, 960.0);
        assert_eq!(doc.guide(right).unwrap().position((1080.0, 1350.0)), 540.0);
    }

    #[test]
    fn a_guide_drawn_in_one_format_stays_there() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let target = Target {
            format: story,
            scope: Scope::Format,
        };
        let add = Command::AddGuide {
            vertical: false,
            at: 270.0,
        };
        let id = add.apply(&mut doc, target).unwrap()[0];
        assert_eq!(doc.guides_in(feed).count(), 0);
        assert_eq!(doc.guides_in(story).count(), 1);
        let copy = doc.duplicate_format(story).unwrap();
        assert_eq!(doc.guides_in(copy).count(), 1);
        doc.remove_format(story);
        assert!(doc.guide(id).is_none());
        assert_eq!(doc.guides.len(), 1);
    }

    #[test]
    fn grid_tracks_fill_the_space_inside_the_margin() {
        let grid = Grid {
            columns: 3,
            rows: 0,
            gutter: 30.0,
            margin: 60.0,
        };
        let (columns, rows) = grid.tracks((1080.0, 1920.0));
        assert_eq!(
            columns,
            vec![(60.0, 360.0), (390.0, 690.0), (720.0, 1020.0)]
        );
        assert!(rows.is_empty());
        let tight = Grid {
            margin: 600.0,
            ..grid
        };
        assert!(tight.tracks((1080.0, 1920.0)).0.is_empty());
    }

    #[test]
    fn a_file_without_guides_opens_and_stays_without_them() {
        let doc = Document::new_social();
        let json = crate::io::to_json(&doc).unwrap();
        assert!(!json.contains("guides") && !json.contains("grid"));
        assert!(crate::io::from_json(&json).unwrap().guides.is_empty());
    }
}
