//! Layer properties that are shared by every format unless a format overrides them.

use crate::runs::StyleRun;
use raster_tools::{BlendMode, EditStack, Effect, Framing, MaskSpec};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use vector_tools::Path;
use vector_tools::effects::Warp;
pub use vector_tools::paint::{Color, Gradient, GradientKind, Stop};
use vector_tools::stroke::render_outline;
pub use vector_tools::stroke::{Align as StrokeAlign, ArrowKind, Cap, Join};
use vector_tools::stroke::{Arrowhead, StrokeStyle, WidthPoint};

/// sRGB color with straight alpha.
pub type Rgba = [u8; 4];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Where the lines of a text stand between the top and the bottom of its box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum TextValign {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// What marks each line of the words of a text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ListStyle {
    #[default]
    Off,
    Bullets,
    Dashes,
    Numbers,
    Letters,
}

/// Choices a font offers beyond its plain letters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TypeFeatures {
    /// Small letters are drawn as small capitals, the font's own if it has
    /// them.
    pub small_caps: bool,
    /// The font's alternate letter shapes, where it has any.
    pub alternates: bool,
    /// Keeps letters such as "fi" from joining into one shape.
    pub no_ligatures: bool,
}

impl TypeFeatures {
    /// One number for the three switches.
    pub(crate) fn bits(self) -> u8 {
        u8::from(self.small_caps)
            | u8::from(self.alternates) << 1
            | u8::from(self.no_ligatures) << 2
    }

    pub(crate) fn from_bits(bits: u8) -> Self {
        TypeFeatures {
            small_caps: bits & 1 != 0,
            alternates: bits & 2 != 0,
            no_ligatures: bits & 4 != 0,
        }
    }
}

macro_rules! blend_modes {
    ($($mode:ident),+ $(,)?) => {
        /// How a layer mixes with what is under it: Photoshop's modes, in its order.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        pub enum Blend {
            #[default]
            Normal,
            $($mode,)+
        }

        impl Blend {
            pub const ALL: &'static [Blend] = &[Blend::Normal, $(Blend::$mode,)+];

            /// The same mode as the photo tools know it.
            pub fn raster(self) -> BlendMode {
                match self {
                    Blend::Normal => BlendMode::Normal,
                    $(Blend::$mode => BlendMode::$mode,)+
                }
            }

            pub fn label(self) -> &'static str {
                self.raster().label()
            }
        }
    };
}

blend_modes!(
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
);

/// How the width of a line changes from its start to its end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum LineProfile {
    #[default]
    Uniform,
    /// Starts at a point and grows to the full width.
    TaperStart,
    /// Starts at the full width and ends in a point.
    TaperEnd,
    /// A point at both ends and the full width in the middle.
    TaperBoth,
    /// Narrow in the middle.
    Pinch,
    /// Widths set by hand with the Width tool: `[position, width]` pairs, the
    /// position from 0 at the start of the line to 1 at its end and the width
    /// as a multiple of the line's width, such as
    /// `{"Custom": [[0, 1], [0.5, 3], [1, 0]]}`.
    Custom(Widths),
}

/// The most places a hand-set width can be given at.
pub const WIDTH_POINTS: usize = 16;

const AT_STEPS: f64 = 10_000.0;
const WIDTH_STEPS: f64 = 1_000.0;
const MAX_WIDTH: f64 = 50.0;

/// Widths along a line, changing evenly from each place to the next. Held as
/// whole numbers so that a line style stays `Copy` and `Eq`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<(f64, f64)>", into = "Vec<(f64, f64)>")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Widths {
    len: u8,
    /// Position and width; unused places are zero.
    places: [(u16, u16); WIDTH_POINTS],
}

impl From<Vec<(f64, f64)>> for Widths {
    /// Sorts by position and keeps numbers in range. Of more places than fit,
    /// evenly spread ones stay, the first and last among them.
    fn from(mut points: Vec<(f64, f64)>) -> Self {
        points.retain(|p| p.0.is_finite() && p.1.is_finite());
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        let len = points.len().min(WIDTH_POINTS);
        let mut widths = Widths {
            len: len as u8,
            ..Widths::default()
        };
        for (i, place) in widths.places.iter_mut().take(len).enumerate() {
            let (at, width) = points[i * (points.len() - 1) / (len - 1).max(1)];
            *place = (
                (at.clamp(0.0, 1.0) * AT_STEPS).round() as u16,
                (width.clamp(0.0, MAX_WIDTH) * WIDTH_STEPS).round() as u16,
            );
        }
        widths
    }
}

impl From<Widths> for Vec<(f64, f64)> {
    fn from(widths: Widths) -> Self {
        widths.places[..usize::from(widths.len).min(WIDTH_POINTS)]
            .iter()
            .map(|&(at, width)| (f64::from(at) / AT_STEPS, f64::from(width) / WIDTH_STEPS))
            .collect()
    }
}

impl LineProfile {
    /// The same shape as places to edit by hand: `(position, width)`.
    pub fn points(self) -> Vec<(f64, f64)> {
        let even = vec![(0.0, 1.0), (1.0, 1.0)];
        match self {
            LineProfile::Uniform => even,
            LineProfile::TaperStart => vec![(0.0, 0.0), (1.0, 1.0)],
            LineProfile::TaperEnd => vec![(0.0, 1.0), (1.0, 0.0)],
            LineProfile::Custom(widths) => {
                let points = Vec::from(widths);
                if points.is_empty() { even } else { points }
            }
            // Curved tapers, at fewer places so that there is room to add.
            LineProfile::TaperBoth | LineProfile::Pinch => self
                .widths()
                .into_iter()
                .step_by(2)
                .map(|p| (p.at, p.width))
                .collect(),
        }
    }

    /// The width along the line, as multiples of the line's width. Empty for
    /// a uniform line.
    fn widths(self) -> Vec<WidthPoint> {
        if let LineProfile::Custom(widths) = self {
            return Vec::from(widths)
                .into_iter()
                .map(|(at, width)| WidthPoint { at, width })
                .collect();
        }
        const STEPS: u32 = 16;
        let width = |at: f64| {
            let bulge = (at * std::f64::consts::PI).sin().max(0.0);
            match self {
                LineProfile::Uniform | LineProfile::Custom(_) => 1.0,
                LineProfile::TaperStart => at,
                LineProfile::TaperEnd => 1.0 - at,
                LineProfile::TaperBoth => bulge.powf(0.7),
                LineProfile::Pinch => 1.0 - 0.75 * bulge,
            }
        };
        if self == LineProfile::Uniform {
            return Vec::new();
        }
        (0..=STEPS)
            .map(|i| {
                let at = f64::from(i) / f64::from(STEPS);
                WidthPoint {
                    at,
                    width: width(at),
                }
            })
            .collect()
    }
}

/// How the line of a shape or path is drawn. Lengths are design units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LineStyle {
    pub cap: Cap,
    pub join: Join,
    /// Inside or outside apply to closed shapes only.
    pub align: StrokeAlign,
    /// Dash length; 0 draws a solid line.
    pub dash: f32,
    pub gap: f32,
    pub start_arrow: Option<ArrowKind>,
    pub end_arrow: Option<ArrowKind>,
    /// A line that tapers is drawn solid, without dashes.
    pub profile: LineProfile,
    /// A brush that follows the line. It takes the place of the settings above
    /// and takes its size from the line's width.
    pub brush: Brush,
}

/// What follows a line, as Illustrator's brushes do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Brush {
    /// An ordinary line.
    #[default]
    None,
    /// A flat or oval pen held at an angle, in degrees. `roundness` is its
    /// thickness as a share of its width: 1 is round.
    Calligraphic { angle: f32, roundness: f32 },
    /// One shape stretched from the start of the line to its end.
    Art { shape: ArtShape },
    /// Small shapes along the line. `spacing` is the distance between them as
    /// a multiple of the line's width, and `jitter` from 0 to 1 is how much
    /// their place, size and turn vary.
    Scatter { tip: Tip, spacing: f32, jitter: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum ArtShape {
    DryBrush,
    Ribbon,
    Arrow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Tip {
    Dot,
    Square,
    Star,
    Heart,
    Leaf,
}

impl LineStyle {
    /// The area a line `width` pixels wide covers along `path`, when it is
    /// more than an ordinary stroke. None if the geometry cannot be built.
    pub fn area(
        &self,
        path: &vector_tools::Path,
        width: f32,
        scale: f32,
    ) -> Option<vector_tools::kurbo::BezPath> {
        if self.brush != Brush::None {
            return Some(crate::brush::area(path, self.brush, width));
        }
        render_outline(path, &self.stroke_style(width, scale)).ok()
    }

    /// Whether an ordinary centred stroke draws it.
    pub fn is_plain(&self) -> bool {
        self.align == StrokeAlign::Center
            && self.dash <= 0.0
            && self.start_arrow.is_none()
            && self.end_arrow.is_none()
            && self.profile == LineProfile::Uniform
            && self.brush == Brush::None
    }

    /// The settings to draw a line `width` pixels wide with, where `scale` is
    /// the pixels in a design unit.
    pub fn stroke_style(&self, width: f32, scale: f32) -> StrokeStyle {
        let dash = f64::from(self.dash * scale);
        let gap = f64::from(self.gap * scale);
        let arrow = |kind| Arrowhead { kind, scale: 1.0 };
        StrokeStyle {
            cap: self.cap,
            join: self.join,
            align: self.align,
            dashes: if dash > 0.0 {
                vec![dash, if gap > 0.0 { gap } else { dash }]
            } else {
                Vec::new()
            },
            start_arrow: self.start_arrow.map(arrow),
            end_arrow: self.end_arrow.map(arrow),
            profile: self.profile.widths(),
            ..StrokeStyle::new(f64::from(width))
        }
    }
}

/// What paints the inside of a shape, path or text.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum FillStyle {
    /// The colour in `fill`.
    #[default]
    Solid,
    /// Drawn instead of `fill`; its geometry is relative to the layer's box.
    Gradient(Gradient),
    /// A picture of the design repeated over the inside, instead of `fill`.
    Pattern(PatternFill),
    /// Colours set at points of the box that blend into one another, instead
    /// of `fill`.
    Freeform(Freeform),
}

impl FillStyle {
    /// The picture the fill is made of, when it is one.
    pub fn asset(&self) -> Option<u64> {
        match self {
            FillStyle::Pattern(p) => Some(p.asset),
            _ => None,
        }
    }
}

/// A freeform gradient, as in Illustrator: each point gives its colour to what
/// is near it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Freeform {
    /// 1 to 16 points.
    #[serde(deserialize_with = "usable_points")]
    pub points: Vec<ColorPoint>,
}

/// One colour of a freeform gradient.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ColorPoint {
    /// Across the layer's box: 0 is its left edge and 1 its right.
    pub x: f32,
    /// Down the layer's box: 0 is its top and 1 its bottom.
    pub y: f32,
    pub color: Color,
}

impl Freeform {
    /// The most points one fill holds.
    pub const POINTS: usize = 16;

    /// Four points to start from, going from one colour to another.
    pub fn between(start: Color, end: Color) -> Self {
        let mix = |t: u16| {
            let (a, b) = (start.0, end.0);
            Color(std::array::from_fn(|i| {
                ((u16::from(a[i]) * (100 - t) + u16::from(b[i]) * t + 50) / 100) as u8
            }))
        };
        let point = |x, y, color| ColorPoint { x, y, color };
        Freeform {
            points: vec![
                point(0.15, 0.2, start),
                point(0.85, 0.15, mix(35)),
                point(0.2, 0.85, mix(65)),
                point(0.8, 0.8, end),
            ],
        }
    }
}

/// Drops what no file or assistant should be able to put in a fill: points that
/// are nowhere, and more of them than can be drawn quickly.
fn usable_points<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<ColorPoint>, D::Error> {
    let mut points = Vec::<ColorPoint>::deserialize(d)?;
    points.retain(|p| p.x.is_finite() && p.y.is_finite());
    points.truncate(Freeform::POINTS);
    for p in &mut points {
        (p.x, p.y) = (p.x.clamp(-1.0, 2.0), p.y.clamp(-1.0, 2.0));
    }
    Ok(points)
}

/// How a picture tiles over a shape. The tiles start at the top left corner of
/// the layer's box.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PatternFill {
    /// A picture already in the design.
    pub asset: u64,
    /// The size of one tile: 1 draws a picture pixel as one design unit.
    #[serde(default = "full_size")]
    pub scale: f32,
    /// Turns the tiles, in degrees clockwise.
    #[serde(default)]
    pub angle: f32,
}

fn full_size() -> f32 {
    1.0
}

impl PatternFill {
    pub const SCALES: std::ops::RangeInclusive<f32> = 0.01..=100.0;

    pub fn new(asset: u64) -> Self {
        PatternFill {
            asset,
            scale: full_size(),
            angle: 0.0,
        }
    }
}

/// The line a text layer runs along instead of wrapping in its box.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OnPath {
    /// In the unit box, like `Props::outline`. Empty for ordinary text.
    pub path: Path,
    /// Moves the text along the line, as a fraction of its length.
    pub offset: f32,
    /// Runs the other way, on the other side of the line.
    pub flip: bool,
}

/// Text that flows inside a shape, its lines as long as the shape is wide.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AreaText {
    /// In the unit box, like `Props::outline`. Empty for ordinary text.
    pub path: Path,
    /// Space kept from the edges of the shape, in design units.
    pub inset: f32,
    /// Starts at the top instead of standing in the middle.
    pub top: bool,
    /// The height of the box over its width, which the layer's box gives.
    #[serde(skip)]
    pub(crate) ratio: f32,
}

/// The ratio is read from the layer's box, so it is no part of the setting.
impl PartialEq for AreaText {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path && self.inset == other.inset && self.top == other.top
    }
}

impl AreaText {
    pub(crate) fn ratio(&self) -> f32 {
        if self.ratio > 0.0 && self.ratio.is_finite() {
            self.ratio
        } else {
            1.0
        }
    }
}

/// Text bent into a shape while its words stay editable.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WarpStyle {
    pub shape: Warp,
    /// From -1 to 1; 0 leaves the text straight.
    pub bend: f32,
}

impl Default for WarpStyle {
    fn default() -> Self {
        WarpStyle {
            shape: Warp::Arc,
            bend: 0.0,
        }
    }
}

/// Whether the words of texts keep clear of an object.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TextWrap {
    pub on: bool,
    /// Room left between the object and the words, in design units.
    pub gap: f32,
}

impl Default for TextWrap {
    fn default() -> Self {
        TextWrap {
            on: false,
            gap: 16.0,
        }
    }
}

/// A text or shape given depth and turned in space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ThreeD {
    /// How deep it is, in design units, up to 1000.
    #[serde(deserialize_with = "usable_depth")]
    pub depth: f32,
    /// Degrees turned to the right about its upright axis, -75 to 75.
    #[serde(deserialize_with = "usable_turn")]
    pub turn: f32,
    /// Degrees tipped back about its level axis, -75 to 75.
    #[serde(deserialize_with = "usable_turn")]
    pub tilt: f32,
    /// The colour of its sides. Left out, the face's own colour in shadow.
    pub side: Option<Color>,
}

impl ThreeD {
    /// What a layer gets when it is first made 3D.
    pub const START: ThreeD = ThreeD {
        depth: 60.0,
        turn: -24.0,
        tilt: 14.0,
        side: None,
    };

    /// The deepest a layer goes.
    pub const DEEPEST: f32 = 1000.0;

    pub fn is_on(&self) -> bool {
        self.depth > 0.0 || self.turn != 0.0 || self.tilt != 0.0
    }
}

fn usable<'de, D: serde::Deserializer<'de>>(d: D, least: f32, most: f32) -> Result<f32, D::Error> {
    let value = f32::deserialize(d)?;
    Ok(if value.is_finite() {
        value.clamp(least, most)
    } else {
        0.0
    })
}

fn usable_depth<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    usable(d, 0.0, ThreeD::DEEPEST)
}

fn usable_turn<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    let most = crate::threed::MOST_TURN;
    usable(d, -most, most)
}

/// Declares the shared properties once and derives the matching override set.
macro_rules! properties {
    ($( $(#[$schema:meta])* $variant:ident => $field:ident : $ty:ty ),+ $(,)?) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[serde(default)]
        pub struct Props {
            $( $(#[$schema])* pub $field: $ty, )+
            /// What a text keeps clear of, worked out from the design.
            #[serde(skip)]
            pub around: crate::textwrap::Around,
        }

        #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct Overrides {
            $( #[serde(skip_serializing_if = "Option::is_none")] pub $field: Option<$ty>, )+
        }

        /// Names one property.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[serde(rename_all = "snake_case")]
        pub enum Prop {
            $( $variant, )+
        }

        impl Prop {
            pub const ALL: &'static [Prop] = &[ $( Prop::$variant, )+ ];
        }

        /// A new value for one property, such as `{"fill": [255, 0, 0, 255]}`.
        /// Lengths are design units.
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[serde(rename_all = "snake_case")]
        pub enum Value {
            $( $variant($(#[$schema])* $ty), )+
        }

        impl Value {
            pub fn prop(&self) -> Prop {
                match self { $( Value::$variant(_) => Prop::$variant, )+ }
            }
        }

        impl Props {
            pub fn set(&mut self, value: Value) {
                match value { $( Value::$variant(v) => self.$field = v, )+ }
            }

            pub fn get(&self, prop: Prop) -> Value {
                match prop { $( Prop::$variant => Value::$variant(self.$field.clone()), )+ }
            }

            /// The properties as one format sees them.
            pub fn with(&self, o: &Overrides) -> Props {
                Props {
                    $( $field: o.$field.clone().unwrap_or_else(|| self.$field.clone()), )+
                    around: self.around.clone(),
                }
            }
        }

        impl Overrides {
            pub fn set(&mut self, value: Value) {
                match value { $( Value::$variant(v) => self.$field = Some(v), )+ }
            }

            pub fn has(&self, prop: Prop) -> bool {
                match prop { $( Prop::$variant => self.$field.is_some(), )+ }
            }

            pub fn clear(&mut self, prop: Prop) {
                match prop { $( Prop::$variant => self.$field = None, )+ }
            }

            pub fn is_empty(&self) -> bool {
                Prop::ALL.iter().all(|p| !self.has(*p))
            }
        }
    };
}

/// What an extra paint covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PaintKind {
    /// A line round the shape or the letters.
    #[default]
    Line,
    /// The inside of the shape or the letters.
    Fill,
}

/// One more fill or line on a layer, as in Illustrator's Appearance panel.
/// Lengths are design units.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct ExtraPaint {
    pub kind: PaintKind,
    pub color: Rgba,
    /// Width of a line. On text it is the width that shows outside the letters.
    pub width: f32,
    /// How far right and down of the layer it is drawn.
    pub offset: [f32; 2],
    /// Under the layer's own fill and line rather than over them.
    pub behind: bool,
}

impl Default for ExtraPaint {
    fn default() -> Self {
        ExtraPaint {
            kind: PaintKind::Line,
            color: [0, 0, 0, 255],
            width: 8.0,
            offset: [0.0, 0.0],
            behind: true,
        }
    }
}

// Lengths (stroke width, corner radius, font size) are design units. A format
// multiplies them by its placement scale to get pixels. Tracking, the space
// added between letters, is in thousandths of the font size.
properties! {
    Visible => visible: bool,
    Text => text: String,
    /// The link or words of a QR code; empty on every other layer. Setting it
    /// draws the code again.
    Qr => qr: String,
    Asset => asset: Option<u64>,
    Fill => fill: Rgba,
    Stroke => stroke: Rgba,
    StrokeWidth => stroke_width: f32,
    CornerRadius => corner_radius: f32,
    Opacity => opacity: f32,
    BlendMode => blend: Blend,
    FontFamily => font_family: String,
    FontSize => font_size: f32,
    Bold => bold: bool,
    /// How heavy the letters are, from 100 (thin) to 900 (black); 0 goes by
    /// `bold`. A variable font takes any weight, others their nearest face.
    Weight => weight: u16,
    /// How wide the letters are against their own shape, from 0.5 to 2. Text
    /// in a shape, or flowing round one, keeps its own.
    Stretch => stretch: f32,
    Italic => italic: bool,
    /// A line under each line of the text. Not drawn on text along a path.
    Underline => underline: bool,
    /// A line through each line of the text, as on an old price. Not drawn on
    /// text along a path.
    Strikethrough => strikethrough: bool,
    /// The saved text style the text follows, by its id; 0 is none. Set it
    /// with `apply_text_style`, which also gives the text the style's look.
    TextStyle => text_style: u64,
    Align => align: TextAlign,
    /// Where a text's lines stand in the height of its box: Top, Middle or
    /// Bottom. With Top the box is as tall as the lines; the others keep the
    /// height the box was given, as for the words in a button or a badge. Not
    /// for text on a path, in a shape or flowing round objects.
    Valign => valign: TextValign,
    LineHeight => line_height: f32,
    Tracking => tracking: f32,
    Outline => outline: Option<Path>,
    // Image layers only. The picture itself is never changed: these say how it is
    // edited, which part shows and where it sits in a box of another shape.
    // The photo crate has no schema of its own; AI clients see plain JSON.
    #[cfg_attr(feature = "schema", schemars(with = "serde_json::Value"))]
    Edits => edits: EditStack,
    #[cfg_attr(feature = "schema", schemars(with = "serde_json::Value"))]
    Framing => framing: Framing,
    Focus => focus: [f32; 2],
    // A layer mask over the picture, in the picture's own pixels.
    #[cfg_attr(feature = "schema", schemars(with = "serde_json::Value"))]
    Mask => mask: Option<Arc<MaskSpec>>,
    Line => line: LineStyle,
    FillStyle => fill_style: FillStyle,
    OnPath => on_path: OnPath,
    AreaText => area: AreaText,
    /// Bullets or numbers before every line of the words that has something in
    /// it (lines are split with "\n"). The markers are not part of the text.
    List => list: ListStyle,
    /// Small capitals, alternate letters and ligatures of a text.
    Features => features: TypeFeatures,
    /// Makes the lines of every text this object lies over flow round it. Not
    /// for texts or adjustment layers.
    Wrap => wrap: TextWrap,
    /// Depth and a turn in space for text and shapes, all zero for neither.
    ThreeD => three_d: ThreeD,
    Warp => warp: WarpStyle,
    /// Bold, italic, underline, strikethrough or colour for some characters of a text, such as one word
    /// in a headline: `[{"start": 0, "end": 4, "bold": true}]`. `start` and
    /// `end` count characters. Setting one of these on the layer takes
    /// that setting out of every run.
    Runs => runs: Vec<StyleRun>,
    /// Drop shadow, glow and other layer styles, drawn from the layer's shape.
    /// Sizes are design units; an empty list draws none. Each one is an object
    /// with `type`, such as
    /// `{"type": "drop_shadow", "distance": 12, "size": 16, "opacity": 0.5}`
    /// or `{"type": "outer_glow", "color": [255, 255, 255], "size": 24}`.
    #[cfg_attr(feature = "schema", schemars(with = "serde_json::Value"))]
    Effects => effects: Vec<Effect>,
    /// More fills and lines than the layer's own, drawn in the order listed,
    /// such as a second outline around a headline:
    /// `[{"kind": "line", "color": [255, 255, 255, 255], "width": 24}]`.
    Appearance => appearance: Vec<ExtraPaint>,
}

impl Props {
    /// Whether this is text running along a path.
    pub fn is_on_path(&self) -> bool {
        !self.on_path.path.is_empty()
    }

    pub fn is_in_area(&self) -> bool {
        !self.area.path.is_empty() && !self.is_on_path()
    }

    /// Whether this is bent text. Text on a path follows its line instead.
    pub fn is_warped(&self) -> bool {
        let straight = !self.is_on_path() && !self.is_in_area();
        self.warp.bend != 0.0 && self.warp.bend.is_finite() && straight
    }

    /// Whether the text has a box of its own to sit in, which text on a path,
    /// inside a shape or around other layers does not.
    pub fn is_boxed(&self) -> bool {
        !self.is_on_path() && !self.is_in_area() && self.around.is_empty()
    }

    /// How much of the room a box has left over goes above the lines of this
    /// text: none, half or all of it.
    pub fn seat(&self) -> f32 {
        match self.valign {
            TextValign::Middle if self.is_boxed() => 0.5,
            TextValign::Bottom if self.is_boxed() => 1.0,
            _ => 0.0,
        }
    }

    /// Whether the inside is painted at all.
    pub fn has_fill(&self) -> bool {
        self.fill[3] > 0 || self.fill_style != FillStyle::Solid
    }
}

impl Default for Props {
    fn default() -> Self {
        Props {
            visible: true,
            text: String::new(),
            qr: String::new(),
            asset: None,
            fill: [217, 217, 217, 255],
            stroke: [20, 20, 20, 255],
            stroke_width: 0.0,
            corner_radius: 0.0,
            opacity: 1.0,
            blend: Blend::Normal,
            font_family: crate::text::DEFAULT_FAMILY.to_string(),
            font_size: 64.0,
            bold: false,
            weight: 0,
            stretch: 1.0,
            italic: false,
            underline: false,
            strikethrough: false,
            text_style: 0,
            align: TextAlign::Left,
            valign: TextValign::Top,
            line_height: 1.2,
            tracking: 0.0,
            outline: None,
            edits: EditStack::default(),
            framing: Framing::default(),
            focus: [0.5, 0.5],
            mask: None,
            effects: Vec::new(),
            appearance: Vec::new(),
            line: LineStyle::default(),
            fill_style: FillStyle::Solid,
            runs: Vec::new(),
            on_path: OnPath::default(),
            area: AreaText::default(),
            list: ListStyle::Off,
            features: TypeFeatures::default(),
            warp: WarpStyle::default(),
            wrap: TextWrap::default(),
            three_d: ThreeD::default(),
            around: Default::default(),
        }
    }
}
