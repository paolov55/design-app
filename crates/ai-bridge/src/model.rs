//! What the AI sees of a design. These mirror the document model in tandem-core;
//! the app converts its own types into these.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

pub type FormatId = u64;
pub type LayerId = u64;

/// sRGB with alpha, written as `#RRGGBB` or `#RRGGBBAA`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#')?;
        if !(hex.len() == 6 || hex.len() == 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut rgba = [0, 0, 0, 255];
        for (i, channel) in rgba.iter_mut().take(hex.len() / 2).enumerate() {
            *channel = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(Self(rgba))
    }

    pub fn hex(self) -> String {
        let [r, g, b, a] = self.0;
        if a == 255 {
            format!("#{r:02X}{g:02X}{b:02X}")
        } else {
            format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
        }
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text)
            .ok_or_else(|| D::Error::custom(format!("expected #RRGGBB or #RRGGBBAA, got {text:?}")))
    }
}

impl JsonSchema for Color {
    fn schema_name() -> Cow<'static, str> {
        "Color".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "description": "#RRGGBB or #RRGGBBAA" })
    }
}

/// A fill or stroke: a color, or nothing (`"none"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    None,
    Solid(Color),
}

impl Serialize for Paint {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Paint::None => serializer.serialize_str("none"),
            Paint::Solid(color) => color.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Paint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        if text == "none" {
            return Ok(Paint::None);
        }
        Color::parse(&text).map(Paint::Solid).ok_or_else(|| {
            D::Error::custom(format!(
                "expected \"none\", #RRGGBB or #RRGGBBAA, got {text:?}"
            ))
        })
    }
}

impl JsonSchema for Paint {
    fn schema_name() -> Cow<'static, str> {
        "Paint".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "description": "#RRGGBB, #RRGGBBAA or \"none\"" })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    SoftLight,
    Difference,
}

/// The shared style of a layer. `font_size`, `stroke_width` and `corner_radius` are
/// multiplied by each placement's `scale`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub fill: Paint,
    pub stroke: Paint,
    pub stroke_width: f32,
    pub corner_radius: f32,
    /// 0 to 1.
    pub opacity: f32,
    pub blend: BlendMode,
    pub font_family: String,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub align: TextAlign,
    pub line_height: f32,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fill: Paint::Solid(Color([0, 0, 0, 255])),
            stroke: Paint::None,
            stroke_width: 0.0,
            corner_radius: 0.0,
            opacity: 1.0,
            blend: BlendMode::Normal,
            font_family: "Inter".into(),
            font_size: 48.0,
            bold: false,
            italic: false,
            align: TextAlign::Left,
            line_height: 1.2,
        }
    }
}

/// A partial style: only the fields present are changed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StylePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<Paint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Paint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_radius: Option<f32>,
    /// 0 (invisible) to 1 (opaque).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<BlendMode>,
    /// Bundled with the app: "Inter", "Poppins", "Anton", "DM Serif Display". Fonts installed
    /// on the person's computer also work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<TextAlign>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
}

macro_rules! each_style_field {
    ($apply:ident) => {
        $apply!(
            fill,
            stroke,
            stroke_width,
            corner_radius,
            opacity,
            blend,
            font_family,
            font_size,
            bold,
            italic,
            align,
            line_height
        )
    };
}

impl StylePatch {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Writes the present fields into `style`.
    pub fn apply_to(&self, style: &mut Style) {
        macro_rules! apply {
            ($($field:ident),*) => { $( if let Some(v) = &self.$field { style.$field = v.clone(); } )* };
        }
        each_style_field!(apply);
    }

    /// Adds the present fields of `newer` on top of `self`.
    pub fn merge(&mut self, newer: &StylePatch) {
        macro_rules! apply {
            ($($field:ident),*) => { $( if newer.$field.is_some() { self.$field = newer.$field.clone(); } )* };
        }
        each_style_field!(apply);
    }

    /// Removes the fields that `other` sets.
    pub fn clear_fields_of(&mut self, other: &StylePatch) {
        macro_rules! apply {
            ($($field:ident),*) => { $( if other.$field.is_some() { self.$field = None; } )* };
        }
        each_style_field!(apply);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayerKind {
    Rect,
    Ellipse,
    Text {
        text: String,
    },
    Image,
    /// Anything the AI bridge has no editing support for yet (paths, adjustments).
    Other {
        description: String,
    },
}

/// Where and how a layer appears in one format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacementInfo {
    /// Degrees clockwise about the centre of the box; change it with the app
    /// command `set_rotation`.
    #[serde(default)]
    pub rotation: f32,
    pub format: FormatId,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Multiplies the style's lengths to give pixels of this format.
    pub scale: f32,
    pub visible: bool,
    /// Position or size was set for this format alone, so all-format edits leave it.
    pub custom_geometry: bool,
    /// Style values that differ from the shared style in this format.
    #[serde(default, skip_serializing_if = "StylePatch::is_empty")]
    pub style_overrides: StylePatch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_override: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerInfo {
    pub id: LayerId,
    pub name: String,
    pub kind: LayerKind,
    pub locked: bool,
    pub style: Style,
    /// The group the layer is in: an id from `groups`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u64>,
    /// One entry per format the layer exists in.
    pub placements: Vec<PlacementInfo>,
    /// The picture shown by an image layer: an id from `pictures`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PictureSource {
    /// Already stored in the design.
    Design,
    /// A file the person chose to share with the AI.
    SharedByPerson,
}

/// A picture the AI may place. It never names files itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureInfo {
    pub id: u64,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub source: PictureSource,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FormatInfo {
    pub id: FormatId,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub background: Color,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupInfo {
    pub id: u64,
    pub name: String,
    /// The group this one is inside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
}

/// A ruler guide and where it falls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuideInfo {
    pub id: u64,
    /// A vertical guide has a position along x, a horizontal one along y.
    pub vertical: bool,
    /// One entry per format that shows the guide.
    pub positions: Vec<GuidePosition>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuidePosition {
    pub format: FormatId,
    /// Pixels of the format.
    pub at: f32,
}

/// The layout grid, in design units (pixels of a 1080 px wide format).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridInfo {
    pub columns: u32,
    pub rows: u32,
    pub gutter: f32,
    pub margin: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Goes up with every change to the document.
    pub revision: u64,
    pub formats: Vec<FormatInfo>,
    /// Bottom to top; the order is the same in every format.
    pub layers: Vec<LayerInfo>,
    /// What the person has active and selected, so "this" and "these" can be resolved.
    pub active_format: Option<FormatId>,
    pub selected_layers: Vec<LayerId>,
    /// Label of the step that undo would revert.
    pub undo_label: Option<String>,
    pub redo_label: Option<String>,
    #[serde(default)]
    pub pictures: Vec<PictureInfo>,
    /// Layer groups; a layer names its group.
    #[serde(default)]
    pub groups: Vec<GroupInfo>,
    #[serde(default)]
    pub guides: Vec<GuideInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<GridInfo>,
}

impl Snapshot {
    pub fn format(&self, id: FormatId) -> Option<&FormatInfo> {
        self.formats.iter().find(|f| f.id == id)
    }

    pub fn layer(&self, id: LayerId) -> Option<&LayerInfo> {
        self.layers.iter().find(|l| l.id == id)
    }
}
