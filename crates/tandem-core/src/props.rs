//! Layer properties that are shared by every format unless a format overrides them.

use raster_tools::{EditStack, Framing};
use serde::{Deserialize, Serialize};
use vector_tools::Path;
use vector_tools::effects::Warp;
pub use vector_tools::paint::{Color, Gradient, GradientKind, Stop};
pub use vector_tools::stroke::{Align as StrokeAlign, ArrowKind, Cap, Join};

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Blend {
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

impl Blend {
    pub const ALL: [Blend; 8] = [
        Blend::Normal,
        Blend::Multiply,
        Blend::Screen,
        Blend::Overlay,
        Blend::Darken,
        Blend::Lighten,
        Blend::SoftLight,
        Blend::Difference,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Blend::Normal => "Normal",
            Blend::Multiply => "Multiply",
            Blend::Screen => "Screen",
            Blend::Overlay => "Overlay",
            Blend::Darken => "Darken",
            Blend::Lighten => "Lighten",
            Blend::SoftLight => "Soft light",
            Blend::Difference => "Difference",
        }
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
}

impl LineStyle {
    /// Whether an ordinary centred stroke draws it.
    pub fn is_plain(&self) -> bool {
        self.align == StrokeAlign::Center
            && self.dash <= 0.0
            && self.start_arrow.is_none()
            && self.end_arrow.is_none()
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

/// Declares the shared properties once and derives the matching override set.
macro_rules! properties {
    ($( $(#[$schema:meta])* $variant:ident => $field:ident : $ty:ty ),+ $(,)?) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[serde(default)]
        pub struct Props {
            $( $(#[$schema])* pub $field: $ty, )+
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
                Props { $( $field: o.$field.clone().unwrap_or_else(|| self.$field.clone()), )+ }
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

// Lengths (stroke width, corner radius, font size) are design units. A format
// multiplies them by its placement scale to get pixels.
properties! {
    Visible => visible: bool,
    Text => text: String,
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
    Italic => italic: bool,
    Align => align: TextAlign,
    LineHeight => line_height: f32,
    Outline => outline: Option<Path>,
    // Image layers only. The picture itself is never changed: these say how it is
    // edited, which part shows and where it sits in a box of another shape.
    // The photo crate has no schema of its own; AI clients see plain JSON.
    #[cfg_attr(feature = "schema", schemars(with = "serde_json::Value"))]
    Edits => edits: EditStack,
    #[cfg_attr(feature = "schema", schemars(with = "serde_json::Value"))]
    Framing => framing: Framing,
    Focus => focus: [f32; 2],
    Line => line: LineStyle,
    FillStyle => fill_style: FillStyle,
    OnPath => on_path: OnPath,
    Warp => warp: WarpStyle,
}

impl Props {
    /// Whether this is text running along a path.
    pub fn is_on_path(&self) -> bool {
        !self.on_path.path.is_empty()
    }

    /// Whether this is bent text. Text on a path follows its line instead.
    pub fn is_warped(&self) -> bool {
        self.warp.bend != 0.0 && self.warp.bend.is_finite() && !self.is_on_path()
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
            italic: false,
            align: TextAlign::Left,
            line_height: 1.2,
            outline: None,
            edits: EditStack::default(),
            framing: Framing::default(),
            focus: [0.5, 0.5],
            line: LineStyle::default(),
            fill_style: FillStyle::Solid,
            on_path: OnPath::default(),
            warp: WarpStyle::default(),
        }
    }
}
