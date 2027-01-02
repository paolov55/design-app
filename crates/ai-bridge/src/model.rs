//! What the AI sees of a design. These mirror the document model in tandem-core;
//! the app converts its own types into these.

use std::borrow::Cow;
use std::collections::BTreeMap;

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

/// Where the lines sit in a text box that is taller than they are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextValign {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    #[default]
    Normal,
    Dissolve,
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    DarkerColor,
    Lighten,
    Screen,
    ColorDodge,
    LinearDodge,
    LighterColor,
    Overlay,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    Difference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

/// The shared style of a layer. `font_size`, `stroke_width` and `corner_radius` are
/// multiplied by each placement's `scale`.
///
/// Most layers have the usual value of most settings, and a large design has
/// hundreds of layers, so those are left out of what is sent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub fill: Paint,
    #[serde(skip_serializing_if = "is_no_paint")]
    pub stroke: Paint,
    #[serde(skip_serializing_if = "is_zero")]
    pub stroke_width: f32,
    #[serde(skip_serializing_if = "is_zero")]
    pub corner_radius: f32,
    /// 0 to 1.
    #[serde(skip_serializing_if = "is_one")]
    pub opacity: f32,
    #[serde(skip_serializing_if = "is_normal")]
    pub blend: BlendMode,
    pub font_family: String,
    pub font_size: f32,
    #[serde(skip_serializing_if = "is_false")]
    pub bold: bool,
    /// From 100 to 900; 0 goes by `bold`.
    #[serde(skip_serializing_if = "is_no_weight")]
    pub weight: u16,
    /// How wide the letters are against their own shape; 1 is as designed.
    #[serde(skip_serializing_if = "is_one")]
    pub width: f32,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub strikethrough: bool,
    #[serde(skip_serializing_if = "is_left")]
    pub align: TextAlign,
    #[serde(skip_serializing_if = "is_top")]
    pub valign: TextValign,
    #[serde(skip_serializing_if = "is_usual_leading")]
    pub line_height: f32,
}

fn is_no_paint(paint: &Paint) -> bool {
    *paint == Paint::None
}

fn is_zero(n: &f32) -> bool {
    *n == 0.0
}

fn is_one(n: &f32) -> bool {
    *n == 1.0
}

fn one() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_normal(blend: &BlendMode) -> bool {
    *blend == BlendMode::Normal
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_no_weight(weight: &u16) -> bool {
    *weight == 0
}

fn is_left(align: &TextAlign) -> bool {
    *align == TextAlign::Left
}

fn is_top(valign: &TextValign) -> bool {
    *valign == TextValign::Top
}

fn is_usual_leading(n: &f32) -> bool {
    *n == Style::default().line_height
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
            weight: 0,
            width: 1.0,
            italic: false,
            underline: false,
            strikethrough: false,
            align: TextAlign::Left,
            valign: TextValign::Top,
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
    /// From 100 (thin) to 900 (black); 0 goes by `bold`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    /// How wide the letters are against their own shape, from 0.5 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    /// A line through the text, as on an old price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<TextAlign>,
    /// Where the lines sit in the text's box: "top", "middle" or "bottom". For a label on a
    /// button or badge, give the text box the button's position and size and use "middle".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valign: Option<TextValign>,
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
            weight,
            width,
            italic,
            underline,
            strikethrough,
            align,
            valign,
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

/// Changes to how a photo looks and which part of it shows. Only what is given
/// changes. Numbers are the values of the app's sliders: 0 takes an adjustment away.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PhotoPatch {
    /// First remove every adjustment, filter and crop.
    pub reset: bool,
    /// A name from get_design's `looks`: colour, light and texture as one. It takes
    /// the place of the adjustments the picture's earlier look was made of, and the
    /// other values given here are then set on top of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    /// -100 to 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brightness: Option<f32>,
    /// -100 to 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f32>,
    /// In stops, -5 to 5.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure: Option<f32>,
    /// -100 to 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f32>,
    /// Like saturation, but mostly for dull colours. -100 to 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vibrance: Option<f32>,
    /// Cooler below 0, warmer above. -100 to 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Greener below 0, more magenta above. -100 to 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tint: Option<f32>,
    /// Turns every colour around the colour wheel, -180 to 180.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hue: Option<f32>,
    /// 0 to 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sharpen: Option<f32>,
    /// Gaussian blur radius in pixels of the picture, 0 to 250.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur: Option<f32>,
    /// Darker corners below 0, lighter above. -100 to 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vignette: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub black_and_white: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invert: Option<bool>,
    /// Levels a tilted horizon: degrees clockwise, -45 to 45.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub straighten: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flip_horizontal: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flip_vertical: Option<bool>,
    /// [left, top, width, height] as fractions (0 to 1) of the picture as
    /// view_picture shows it. A layer of another shape shows as much of this as fits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f32; 4]>,
    /// The point, as fractions across and down, that stays in view when a
    /// format's box cannot show the whole picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<[f32; 2]>,
    /// Put `focus` on what looks like the subject.
    pub focus_on_subject: bool,
    /// Any other adjustment or filter of the app, by the id the list_app_commands index
    /// shows under `photo_filters`, such as {"pixelate": {"size": 12}}; ask it for that
    /// id to see the settings. null removes one.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub filters: BTreeMap<String, Option<serde_json::Map<String, serde_json::Value>>>,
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
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f32,
    pub format: FormatId,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Multiplies the style's lengths to give pixels of this format.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub scale: f32,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub visible: bool,
    /// Position or size was set for this format alone, so all-format edits leave it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub custom_geometry: bool,
    /// Style values that differ from the shared style in this format.
    #[serde(default, skip_serializing_if = "StylePatch::is_empty")]
    pub style_overrides: StylePatch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_override: Option<String>,
    /// What is wrong with the text here, such as running outside the format or
    /// overlapping other text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupInfo {
    pub id: u64,
    pub name: String,
    /// For a chart, its numbers and settings, in the form `edit_chart` takes.
    /// Given on the first layer of the chart only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<serde_json::Value>,
    /// For a table, its words and settings, in the form `edit_table` takes.
    /// Given on the first layer of the table only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<serde_json::Value>,
    /// How the group stacks its members, if it has auto layout: they then move and
    /// space themselves, so change the settings with `set_auto_layout` instead of
    /// placing members. Given on one layer of the group only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_layout: Option<serde_json::Value>,
    /// The group's opacity and blend mode as one object, if it has any, with
    /// what single formats change; set with `set_group_look`. Given on one
    /// layer of the group only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerInfo {
    pub id: LayerId,
    pub name: String,
    pub kind: LayerKind,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    /// The colour the layer is marked with in the list, such as "red". It is
    /// no part of the design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub style: Style,
    /// One entry per format the layer exists in.
    pub placements: Vec<PlacementInfo>,
    /// The groups the layer is in, outermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<GroupInfo>,
    /// The picture shown by an image layer: an id from `pictures`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<u64>,
    /// What a QR code says; set the `qr` property to change it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qr: Option<String>,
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
    /// For a carousel, how many slides 1080 wide it is cut into, left to right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slides: Option<u32>,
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

/// A colour saved by name in the design. Use it where the person asks for it
/// by name; `set_swatch` changes it everywhere.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SwatchInfo {
    pub id: u64,
    pub name: String,
    pub color: Color,
}

/// A colour or text style the person keeps for designs of this brand, which this
/// design may not use yet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrandKit {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<KeptColor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_styles: Vec<KeptStyle>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptColor {
    pub name: String,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptStyle {
    pub name: String,
    pub font_family: String,
    /// Design units (pixels of a 1080 px wide format).
    pub font_size: f32,
    pub bold: bool,
    pub color: Color,
}

/// A comment someone pinned to a point of a format, in the format's units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommentInfo {
    pub id: u64,
    pub format: FormatId,
    pub x: f32,
    pub y: f32,
    pub text: String,
    #[serde(default)]
    pub done: bool,
    /// The layers under the pin, topmost first: what the comment is most likely about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on: Vec<LayerId>,
}

/// A text style saved in the design. `apply_text_style` gives it to text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextStyleInfo {
    pub id: u64,
    pub name: String,
    pub font_family: String,
    /// Design units (pixels of a 1080 px wide format).
    pub font_size: f32,
    pub bold: bool,
    pub color: Color,
}

/// A symbol: an element used in several places. `update_symbol` with a layer of
/// one instance makes the others show what it shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolInfo {
    pub id: u64,
    pub name: String,
    /// The layers of each place it is used.
    pub instances: Vec<Vec<LayerId>>,
    /// Looks that `show_variant` can give an instance, besides the default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<String>,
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
    /// Ready-made and saved looks that adjust_photo can give a picture.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looks: Vec<String>,
    #[serde(default)]
    pub guides: Vec<GuideInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<GridInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub swatches: Vec<SwatchInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_styles: Vec<TextStyleInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbols: Vec<SymbolInfo>,
    /// What the person wants this design work to keep to, in their words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand_notes: Option<String>,
    /// The colours and text styles the person keeps for this brand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand_kit: Option<BrandKit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<CommentInfo>,
}

impl Snapshot {
    pub fn format(&self, id: FormatId) -> Option<&FormatInfo> {
        self.formats.iter().find(|f| f.id == id)
    }

    pub fn layer(&self, id: LayerId) -> Option<&LayerInfo> {
        self.layers.iter().find(|l| l.id == id)
    }
}
