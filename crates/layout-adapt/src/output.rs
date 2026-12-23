//! Result types.

use crate::geom::Rect;

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Placement {
    /// Same as the source element id.
    pub id: String,
    /// Final rect in target pixels, manual overrides included.
    pub rect: Rect,
    pub rotation: f32,
    /// Text elements only.
    pub font_size: Option<f32>,
    /// Text elements only: the line count the engine planned for.
    pub lines: Option<u32>,
    /// Cover images only: the part of the picture to show, as fractions (0..1)
    /// of its width and height.
    pub crop: Option<Rect>,
    /// Uniform factor applied to source sizes. Use it for stroke widths, corner
    /// radii, shadows and padding.
    pub scale: f32,
    pub visible: bool,
    /// What the engine chose before manual overrides.
    pub auto_rect: Rect,
    pub auto_font_size: Option<f32>,
    /// True when a manual override changed this element in this format.
    pub overridden: bool,
}

/// How the flowing content was arranged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Arrangement {
    /// The target is the source format.
    Original,
    /// One column, top to bottom.
    Stack,
    /// Pictures in one column and everything else in the other.
    Split,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Warning {
    /// The content could not be made to fit, even at the smallest scale.
    DoesNotFit,
    /// Text would have to be smaller than its minimum size.
    TextAtMinimumSize { id: String },
    /// Text or logo reaches into the format's safe-area insets.
    OutsideSafeArea { id: String },
    /// Two elements overlap here but not in the source.
    NewOverlap { a: String, b: String },
    /// The source element changed after it was manually adjusted in this format.
    SourceChangedSinceOverride { id: String },
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Adaptation {
    pub format_id: String,
    pub arrangement: Arrangement,
    /// One per source element, in the same order.
    pub placements: Vec<Placement>,
    pub warnings: Vec<Warning>,
}

impl Adaptation {
    pub fn placement(&self, id: &str) -> Option<&Placement> {
        self.placements.iter().find(|p| p.id == id)
    }
}
