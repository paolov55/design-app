//! Input types. They are deliberately small so a host application can build them
//! from its own document model.

use crate::geom::{Insets, Rect};

/// An output size, such as an Instagram story.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Format {
    /// Stable key. Manual overrides are stored under it.
    pub id: String,
    pub name: String,
    pub width: f32,
    pub height: f32,
    /// Area covered by platform UI, or cropped on some devices. Text and logos
    /// are kept out of it. Backgrounds still fill it.
    #[cfg_attr(feature = "serde", serde(default))]
    pub safe: Insets,
}

impl Format {
    pub fn new(id: impl Into<String>, name: impl Into<String>, width: f32, height: f32) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            width,
            height,
            safe: Insets::ZERO,
        }
    }
    pub fn with_safe(mut self, safe: Insets) -> Self {
        self.safe = safe;
        self
    }
    pub fn canvas(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width, self.height)
    }
    pub fn safe_rect(&self) -> Rect {
        Rect::new(
            self.safe.left,
            self.safe.top,
            self.width - self.safe.left - self.safe.right,
            self.height - self.safe.top - self.safe.bottom,
        )
    }
}

/// The design as authored in its source format.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Design {
    pub format: Format,
    /// Back to front. The output keeps this order.
    pub elements: Vec<Element>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Element {
    pub id: String,
    pub rect: Rect,
    /// Degrees, clockwise, around the rect center.
    #[cfg_attr(feature = "serde", serde(default))]
    pub rotation: f32,
    pub kind: ElementKind,
    /// `Role::Auto` lets the engine guess from geometry. Set it to force a behaviour.
    #[cfg_attr(feature = "serde", serde(default))]
    pub role: Role,
    #[cfg_attr(feature = "serde", serde(default))]
    pub constraints: Constraints,
    /// Elements with the same group move and scale as one unit.
    #[cfg_attr(feature = "serde", serde(default))]
    pub group: Option<String>,
}

impl Element {
    pub fn new(id: impl Into<String>, rect: Rect, kind: ElementKind) -> Self {
        Self {
            id: id.into(),
            rect,
            rotation: 0.0,
            kind,
            role: Role::Auto,
            constraints: Constraints::default(),
            group: None,
        }
    }
    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }
    pub fn constraints(mut self, h: HConstraint, v: VConstraint) -> Self {
        self.constraints = Constraints { h, v };
        self
    }
    pub fn group(mut self, group: impl Into<String>) -> Self {
        self.group = Some(group.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ElementKind {
    Text(TextSpec),
    Image(ImageSpec),
    /// Keeps its aspect ratio and is never cropped.
    Logo,
    /// Words drawn as outlines (text turned into paths on export): kept whole
    /// like a logo, and placed as text is.
    Lettering,
    Shape,
}

impl ElementKind {
    /// Whether this is something to read.
    pub fn is_words(&self) -> bool {
        matches!(self, ElementKind::Text(_) | ElementKind::Lettering)
    }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TextSpec {
    pub content: String,
    /// In source-format pixels.
    pub font_size: f32,
    /// Multiple of the font size.
    pub line_height: f32,
    #[cfg_attr(feature = "serde", serde(default))]
    pub align: TextAlign,
    /// Extra space between characters, in em.
    #[cfg_attr(feature = "serde", serde(default))]
    pub letter_spacing: f32,
    /// Opaque key (font family and weight) for the host's [`crate::TextMeasurer`].
    #[cfg_attr(feature = "serde", serde(default))]
    pub style_key: String,
    /// Smallest size the engine may shrink to, in target pixels.
    #[cfg_attr(feature = "serde", serde(default))]
    pub min_font_size: Option<f32>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub max_lines: Option<u32>,
}

impl TextSpec {
    pub fn new(content: impl Into<String>, font_size: f32) -> Self {
        Self {
            content: content.into(),
            font_size,
            line_height: 1.2,
            align: TextAlign::Left,
            letter_spacing: 0.0,
            style_key: String::new(),
            min_font_size: None,
            max_lines: None,
        }
    }
}

/// Alignment of the lines inside a text box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ImageFit {
    /// Fills the frame and crops what does not fit. The frame may change shape.
    Cover,
    /// Shows the whole picture. The frame keeps its shape.
    Contain,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ImageSpec {
    pub fit: ImageFit,
    /// Point of interest as fractions of the picture, (0.5, 0.5) being the middle.
    /// Cropping keeps it as close to the middle of the frame as possible.
    pub focal: (f32, f32),
    /// Pixel size of the picture file, if known.
    #[cfg_attr(feature = "serde", serde(default))]
    pub natural_size: Option<(f32, f32)>,
}

impl Default for ImageSpec {
    fn default() -> Self {
        Self {
            fit: ImageFit::Cover,
            focal: (0.5, 0.5),
            natural_size: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Role {
    #[default]
    Auto,
    /// Fills the whole canvas.
    Background,
    /// Takes part in the automatic flow: restacked, split into columns, scaled.
    Content,
    /// Stays in its corner or edge (logos, badges, legal lines).
    Pinned,
    /// Ornament that may bleed off the canvas. Scaled in place, never reflowed.
    Decoration,
}

/// Figma-style constraints. An element with any constraint other than `Auto` is
/// placed by it and left out of the automatic flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Constraints {
    pub h: HConstraint,
    pub v: VConstraint,
}

impl Constraints {
    pub fn is_auto(&self) -> bool {
        self.h == HConstraint::Auto && self.v == VConstraint::Auto
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum HConstraint {
    #[default]
    Auto,
    Left,
    Right,
    Center,
    /// Keeps both side margins and changes width.
    Stretch,
    /// Position and width stay the same fraction of the canvas.
    Scale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum VConstraint {
    #[default]
    Auto,
    Top,
    Bottom,
    Center,
    Stretch,
    Scale,
}

/// One of the ways to arrange a design in a format. Each is what the engine
/// does on its own with one choice made differently, so some come out the same
/// for a given design and format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Variant {
    #[default]
    Automatic,
    /// Pictures, photo panels and text columns change sides.
    Swapped,
    /// One column, where the engine would set two side by side.
    OneColumn,
    /// Pictures above the rest of a column.
    PictureFirst,
    /// Pictures below the rest of a column.
    PictureLast,
    /// The main picture fills the format, with everything else on top. Keeping
    /// the words readable, with a shade or light type, is the host's part.
    PictureBehind,
    /// Type and everything else a size up.
    Larger,
    /// Everything a size down, with more room around it.
    Airy,
}

impl Variant {
    pub const ALL: [Variant; 8] = [
        Variant::Automatic,
        Variant::Swapped,
        Variant::OneColumn,
        Variant::PictureFirst,
        Variant::PictureLast,
        Variant::PictureBehind,
        Variant::Larger,
        Variant::Airy,
    ];
}
