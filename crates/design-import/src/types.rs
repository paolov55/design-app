//! Plain output types. They do not depend on any UI or document model, so the
//! host application converts them into whatever it uses internally.
//!
//! Conventions used by every importer:
//! * Units are pixels, origin at the top-left of the canvas, y grows downwards.
//! * `Vec<Layer>` is ordered **bottom to top** (painting order). A layers panel
//!   that lists the top layer first should iterate in reverse.
//! * `Layer::transform` maps the layer's local coordinates straight to document
//!   coordinates. It is absolute: parents' transforms are already included, so
//!   a group's transform must not be applied to its children again.
//! * `Layer::opacity` and `Layer::visible` are the layer's own values and are
//!   **not** pre-multiplied into children.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

macro_rules! data {
    ($(#[$m:meta])* pub struct $name:ident { $($body:tt)* }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq)]
        #[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
        pub struct $name { $($body)* }
    };
    ($(#[$m:meta])* pub enum $name:ident { $($body:tt)* }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq)]
        #[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
        // Values are moved rarely; boxing would only burden the caller.
        #[allow(clippy::large_enum_variant)]
        pub enum $name { $($body)* }
    };
}

data! {
    #[derive(Copy, Eq)]
    pub enum SourceFormat { Svg, Psd, Pdf, Ai, Pptx, Png, Jpeg, Gif, WebP, Tiff, Bmp }
}

data! {
    /// A ruler guide across the whole canvas.
    pub struct Guide {
        /// A vertical guide has a position along x.
        pub vertical: bool,
        pub position: f64,
    }
}

data! {
    /// Everything read from one file.
    pub struct ImportedDocument {
        pub format: SourceFormat,
        /// Canvas size in pixels.
        pub width: f64,
        pub height: f64,
        /// Resolution stored in the file, when it has one.
        pub dpi: Option<f64>,
        /// Bottom to top.
        pub layers: Vec<Layer>,
        /// Flattened rendering saved by the source application (PSD only).
        /// Useful as a thumbnail or to compare against.
        pub composite: Option<Raster>,
        /// Ruler guides, in canvas pixels (PSD only).
        pub guides: Vec<Guide>,
        /// Everything that could not be carried over exactly.
        pub warnings: Vec<Warning>,
    }
}

data! {
    pub struct Layer {
        /// Unique inside one document. `Warning::layer_id` refers to it.
        pub id: u32,
        pub name: String,
        pub visible: bool,
        /// 0.0 to 1.0.
        pub opacity: f32,
        pub blend_mode: BlendMode,
        pub locked: bool,
        /// Clipping mask: only shows where the nearest non-clipped layer below
        /// it (in the same list) has pixels.
        pub clipped: bool,
        /// Maps local coordinates to document coordinates.
        pub transform: Transform,
        /// Axis-aligned box in document coordinates. `None` when it cannot be
        /// known without laying out text.
        pub bounds: Option<Rect>,
        pub mask: Option<Mask>,
        /// A mask that has to be painted before it can be used.
        pub soft_mask: Option<Box<SoftMask>>,
        /// Vector clip: the layer (a group with all its children) only shows
        /// inside these outlines.
        pub clip: Option<Clip>,
        /// Pixels the source application rendered for a text, shape or smart
        /// object layer. Show these when the editable version cannot be
        /// reproduced (for example, a missing font).
        pub preview: Option<PlacedRaster>,
        /// Shadows, glows and the other layer styles. `opacity` fades them
        /// along with the layer. Without them it is `None`.
        pub style: Option<LayerStyle>,
        /// A blur of the layer itself, as a standard deviation in document
        /// pixels; 0 for none.
        pub blur: f64,
        pub kind: LayerKind,
    }
}

data! {
    /// A mask drawn by layers of its own, such as a gradient fade in SVG.
    pub struct SoftMask {
        pub layers: Vec<Layer>,
        /// Only how opaque they are counts; otherwise their brightness too.
        pub alpha: bool,
        /// Where the mask reaches, in document coordinates. Hidden outside.
        pub region: Rect,
    }
}

data! {
    pub struct LayerStyle {
        /// Fades the layer's own pixels and not its effects, 0.0 to 1.0.
        pub fill_opacity: f32,
        pub effects: Vec<Effect>,
    }
}

data! {
    /// One layer effect. Lengths are document pixels, angles say where the
    /// light comes from in degrees anticlockwise from the right, and the alpha
    /// of a color is the effect's opacity.
    pub enum Effect {
        DropShadow(Shadow),
        InnerShadow(Shadow),
        OuterGlow(Glow),
        InnerGlow(Glow),
        Stroke(EffectStroke),
        ColorOverlay(ColorOverlay),
        GradientOverlay(GradientOverlay),
        Bevel(Bevel),
    }
}

data! {
    pub struct Shadow {
        pub color: Color,
        pub blend: BlendMode,
        pub angle: f32,
        pub distance: f32,
        /// Percent of `size` that stays solid.
        pub spread: f32,
        pub size: f32,
    }
}

data! {
    pub struct Glow {
        pub color: Color,
        pub blend: BlendMode,
        /// Percent of `size` that stays solid.
        pub spread: f32,
        pub size: f32,
        /// Percent; lower values make the glow stronger.
        pub range: f32,
        /// An inner glow can spread from the middle instead of the edge.
        pub from_center: bool,
    }
}

data! {
    pub struct EffectStroke {
        pub color: Color,
        pub blend: BlendMode,
        pub width: f32,
        pub position: StrokeAlign,
    }
}

data! {
    pub struct ColorOverlay {
        pub color: Color,
        pub blend: BlendMode,
    }
}

data! {
    pub struct GradientOverlay {
        pub stops: Vec<GradientStop>,
        pub opacity: f32,
        pub blend: BlendMode,
        pub angle: f32,
        /// Percent of the layer's size.
        pub scale: f32,
        pub radial: bool,
        pub reverse: bool,
    }
}

data! {
    #[derive(Copy, Default, Eq)]
    pub enum BevelStyle {
        #[default]
        Inner,
        Outer,
        Emboss,
    }
}

data! {
    pub struct Bevel {
        pub style: BevelStyle,
        pub down: bool,
        /// Percent.
        pub depth: f32,
        pub size: f32,
        pub soften: f32,
        pub angle: f32,
        /// Height of the light, 0 to 90 degrees.
        pub altitude: f32,
        pub highlight: Color,
        pub highlight_blend: BlendMode,
        pub shadow: Color,
        pub shadow_blend: BlendMode,
    }
}

data! {
    pub struct Clip {
        /// The visible area is the union of these.
        pub shapes: Vec<ClipShape>,
    }
}

data! {
    pub struct ClipShape {
        pub geometry: Geometry,
        /// Maps the geometry to document coordinates.
        pub transform: Transform,
        pub fill_rule: FillRule,
    }
}

data! {
    pub enum LayerKind {
        /// Changes the colors of what is under it (or, when clipped, of its
        /// base layer), using the layer's opacity, blend mode and mask.
        Adjustment(raster_tools::Adjustment),
        Group(Group),
        /// Local coordinates are image pixels.
        Image(Raster),
        Text(Text),
        Shape(Shape),
    }
}

data! {
    pub struct Group {
        /// Bottom to top.
        pub children: Vec<Layer>,
        /// Set for Photoshop artboards. Each one is a separate format (for
        /// example "Feed" and "Story") living in the same file.
        pub artboard: Option<Artboard>,
        /// When true the group is blended as its children would be without it
        /// (Photoshop "pass through").
        pub pass_through: bool,
        /// One object drawn in parts, such as a PowerPoint chart.
        pub solid: bool,
    }
}

data! {
    pub struct Artboard {
        /// Position and size of the artboard on the document canvas.
        pub rect: Rect,
        pub background: Option<Color>,
    }
}

data! {
    #[derive(Copy)]
    pub struct Color { pub r: u8, pub g: u8, pub b: u8, pub a: u8 }
}

impl Color {
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b, a: 255 }
    }
    /// Multiplies the alpha channel by `opacity`.
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.a = (f32::from(self.a) * opacity.clamp(0.0, 1.0)).round() as u8;
        self
    }
}

data! {
    #[derive(Copy, Default)]
    pub struct Point { pub x: f64, pub y: f64 }
}

data! {
    #[derive(Copy, Default)]
    pub struct Rect { pub x: f64, pub y: f64, pub width: f64, pub height: f64 }
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    pub fn union(self, other: Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = (self.x + self.width).max(other.x + other.width);
        let bottom = (self.y + self.height).max(other.y + other.height);
        Rect::new(x, y, right - x, bottom - y)
    }

    /// Axis-aligned box of this rectangle after `t`.
    pub fn transformed(self, t: &Transform) -> Rect {
        let corners = [
            t.apply(self.x, self.y),
            t.apply(self.x + self.width, self.y),
            t.apply(self.x, self.y + self.height),
            t.apply(self.x + self.width, self.y + self.height),
        ];
        let mut min = corners[0];
        let mut max = corners[0];
        for p in &corners[1..] {
            min = Point {
                x: min.x.min(p.x),
                y: min.y.min(p.y),
            };
            max = Point {
                x: max.x.max(p.x),
                y: max.y.max(p.y),
            };
        }
        Rect::new(min.x, min.y, max.x - min.x, max.y - min.y)
    }
}

data! {
    /// 2D affine matrix in SVG order:
    /// `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
    #[derive(Copy)]
    pub struct Transform {
        pub a: f64, pub b: f64, pub c: f64, pub d: f64, pub e: f64, pub f: f64,
    }
}

impl Default for Transform {
    fn default() -> Self {
        Transform::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub const fn translate(x: f64, y: f64) -> Self {
        Transform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: x,
            f: y,
        }
    }

    pub const fn scale(x: f64, y: f64) -> Self {
        Transform {
            a: x,
            b: 0.0,
            c: 0.0,
            d: y,
            e: 0.0,
            f: 0.0,
        }
    }

    /// `self ∘ inner`: apply `inner` first, then `self`.
    pub fn then_inner(&self, inner: &Transform) -> Transform {
        Transform {
            a: self.a * inner.a + self.c * inner.b,
            b: self.b * inner.a + self.d * inner.b,
            c: self.a * inner.c + self.c * inner.d,
            d: self.b * inner.c + self.d * inner.d,
            e: self.a * inner.e + self.c * inner.f + self.e,
            f: self.b * inner.e + self.d * inner.f + self.f,
        }
    }

    pub fn apply(&self, x: f64, y: f64) -> Point {
        Point {
            x: self.a * x + self.c * y + self.e,
            y: self.b * x + self.d * y + self.f,
        }
    }

    pub fn is_finite(&self) -> bool {
        [self.a, self.b, self.c, self.d, self.e, self.f]
            .iter()
            .all(|v| v.is_finite())
    }
}

data! {
    #[derive(Copy, Default, Eq)]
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
}

data! {
    /// Non-premultiplied 8-bit RGBA pixels, row by row from the top.
    pub struct Raster {
        pub width: u32,
        pub height: u32,
        pub rgba: Vec<u8>,
    }
}

data! {
    /// Pixels placed with their top-left corner at (`x`, `y`) in document
    /// coordinates, one image pixel per document pixel.
    pub struct PlacedRaster {
        pub x: i32,
        pub y: i32,
        pub image: Raster,
    }
}

data! {
    /// Grayscale layer mask in document coordinates. 255 shows the layer, 0
    /// hides it. Outside the rectangle the mask has `default_value`.
    pub struct Mask {
        pub x: i32,
        pub y: i32,
        pub width: u32,
        pub height: u32,
        pub data: Vec<u8>,
        pub default_value: u8,
        pub enabled: bool,
    }
}

data! {
    pub struct Shape {
        pub geometry: Geometry,
        pub fill: Option<Paint>,
        pub fill_rule: FillRule,
        pub stroke: Option<Stroke>,
    }
}

data! {
    /// Shape outline in local coordinates.
    pub enum Geometry {
        Rect { rect: Rect, rx: f64, ry: f64 },
        Ellipse { center: Point, rx: f64, ry: f64 },
        Path(Vec<PathSegment>),
    }
}

impl Geometry {
    /// Bounding box in local coordinates, without the stroke. `None` for a
    /// path that draws nothing.
    pub fn bounds(&self) -> Option<Rect> {
        match self {
            Geometry::Rect { rect, .. } => Some(*rect),
            Geometry::Ellipse { center, rx, ry } => {
                Some(Rect::new(center.x - rx, center.y - ry, rx * 2.0, ry * 2.0))
            }
            Geometry::Path(segments) => crate::svg::geometry::path_bounds(segments),
        }
    }
}

data! {
    #[derive(Copy)]
    pub enum PathSegment {
        MoveTo(Point),
        LineTo(Point),
        QuadTo(Point, Point),
        CubicTo(Point, Point, Point),
        Close,
    }
}

data! {
    #[derive(Copy, Default, Eq)]
    pub enum FillRule {
        #[default]
        NonZero,
        EvenOdd,
    }
}

data! {
    /// Gradient points are in the shape's local coordinates, after applying
    /// the gradient's own `transform`.
    pub enum Paint {
        Solid(Color),
        LinearGradient {
            start: Point,
            end: Point,
            stops: Vec<GradientStop>,
            spread: Spread,
            transform: Transform,
        },
        RadialGradient {
            center: Point,
            focal: Point,
            radius: f64,
            stops: Vec<GradientStop>,
            spread: Spread,
            transform: Transform,
        },
        /// A tile of layers repeated over the whole plane.
        Pattern {
            /// The tile's content, in its own units, from (0, 0) to its size.
            layers: Vec<Layer>,
            width: f64,
            height: f64,
            /// Maps the tile to the space a gradient's points are in.
            transform: Transform,
        },
    }
}

data! {
    #[derive(Copy)]
    pub struct GradientStop { pub offset: f32, pub color: Color }
}

data! {
    #[derive(Copy, Default, Eq)]
    pub enum Spread {
        #[default]
        Pad,
        Reflect,
        Repeat,
    }
}

data! {
    pub struct Stroke {
        pub paint: Paint,
        /// In local units; `Layer::transform` scales it with the shape.
        pub width: f64,
        pub cap: LineCap,
        pub join: LineJoin,
        pub miter_limit: f64,
        pub dash: Vec<f64>,
        pub dash_offset: f64,
        /// Where the width sits across the outline.
        #[cfg_attr(feature = "serde", serde(default))]
        pub align: StrokeAlign,
    }
}

data! {
    #[derive(Copy, Default, Eq)]
    pub enum StrokeAlign {
        #[default]
        Center,
        Inside,
        Outside,
    }
}

data! {
    #[derive(Copy, Default, Eq)]
    pub enum LineCap {
        #[default]
        Butt,
        Round,
        Square,
    }
}

data! {
    #[derive(Copy, Default, Eq)]
    pub enum LineJoin {
        #[default]
        Miter,
        Round,
        Bevel,
    }
}

data! {
    /// Editable text.
    ///
    /// Local coordinates depend on `frame`: for `TextFrame::Point` the origin
    /// is the anchor on the first baseline (left, middle or right end of the
    /// line according to `align`); for `TextFrame::Area` it is the top-left
    /// corner of the box.
    pub struct Text {
        /// Full text. Lines are separated by `\n`.
        pub content: String,
        /// Consecutive runs that together cover `content` exactly.
        pub runs: Vec<TextRun>,
        pub align: TextAlign,
        pub frame: TextFrame,
        /// Where the lines stand in an `Area` frame.
        pub anchor: TextAnchor,
        /// Distance between baselines in local units. `None` means automatic.
        pub line_height: Option<f64>,
        /// Letters bent as a whole, such as along an arch.
        pub warp: Option<Warp>,
        /// A gradient that fills all the letters. The runs' colour is then
        /// its first stop, for when the gradient cannot be drawn.
        pub gradient: Option<TextGradient>,
        /// A line the text runs along, in one line of its own.
        pub path: Option<TextOnPath>,
    }
}

data! {
    pub struct TextOnPath {
        /// The line under the letters, which `transform` puts in local units.
        pub geometry: Geometry,
        pub transform: Transform,
        /// Where along the line the text is anchored, as `Text::align` says.
        pub offset: f64,
        /// `offset` is a fraction of the line's length, not local units.
        pub relative: bool,
        /// The letters stand on the other side and run the other way.
        pub flip: bool,
    }
}

data! {
    pub struct TextGradient {
        pub paint: Paint,
        /// Its coordinates are fractions of the box around the letters,
        /// rather than the text's local units.
        pub boxed: bool,
    }
}

data! {
    pub struct Warp {
        pub shape: WarpShape,
        /// From -1 to 1.
        pub bend: f64,
    }
}

data! {
    #[derive(Copy, Eq)]
    pub enum WarpShape {
        Arc,
        ArcLower,
        ArcUpper,
        Bulge,
        Flag,
        Wave,
        Rise,
        Squeeze,
    }
}

data! {
    pub struct TextRun {
        /// Byte range into `Text::content`.
        pub start: usize,
        pub end: usize,
        pub style: TextStyle,
    }
}

data! {
    pub struct TextStyle {
        /// Family name, or the PostScript name when that is all the file has.
        pub font_family: String,
        /// Exact font face, e.g. "Montserrat-SemiBold", when known.
        pub postscript_name: Option<String>,
        /// Font size in local units.
        pub size: f64,
        /// 100 to 900.
        pub weight: u16,
        pub italic: bool,
        /// `None` when the text has no fill.
        pub color: Option<Color>,
        pub stroke: Option<TextStroke>,
        /// Extra space after each character, in local units.
        pub letter_spacing: f64,
        pub underline: bool,
        pub strikethrough: bool,
        /// How far above the line's baseline the characters sit, in local
        /// units; negative is below it.
        pub rise: f64,
        /// Small letters drawn as small capitals.
        pub small_caps: bool,
        /// Letters such as "fi" are kept apart.
        pub no_ligatures: bool,
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            font_family: "sans-serif".into(),
            postscript_name: None,
            size: 16.0,
            weight: 400,
            italic: false,
            color: Some(Color::BLACK),
            stroke: None,
            letter_spacing: 0.0,
            underline: false,
            strikethrough: false,
            rise: 0.0,
            small_caps: false,
            no_ligatures: false,
        }
    }
}

data! {
    #[derive(Copy)]
    pub struct TextStroke { pub color: Color, pub width: f64 }
}

data! {
    #[derive(Copy, Default, Eq)]
    pub enum TextAlign {
        #[default]
        Left,
        Center,
        Right,
        Justify,
    }
}

data! {
    #[derive(Copy, Default, Eq)]
    pub enum TextAnchor {
        #[default]
        Top,
        Middle,
        Bottom,
    }
}

data! {
    #[derive(Copy)]
    pub enum TextFrame {
        /// Text that grows from an anchor point and never wraps.
        Point,
        /// Text wrapped inside a box.
        Area { width: f64, height: f64 },
    }
}

data! {
    /// What happened to something that did not come across exactly.
    #[derive(Copy, Eq)]
    pub enum Severity {
        /// Gone: nothing in the output represents it.
        Dropped,
        /// Looks the same but is no longer editable (became pixels).
        Rasterized,
        /// Present and editable, but may not look identical.
        Approximated,
    }
}

data! {
    pub struct Warning {
        pub severity: Severity,
        /// Stable identifier such as `"psd.layer-effects"`, for grouping or
        /// translating messages.
        pub code: String,
        /// `None` for problems that concern the whole file.
        pub layer_id: Option<u32>,
        /// "Group / Layer" path, for showing to a person.
        pub layer_path: Option<String>,
        pub message: String,
    }
}

impl ImportedDocument {
    /// Visits every layer, parents before children, bottom to top.
    pub fn walk(&self, f: &mut impl FnMut(&Layer, usize)) {
        fn go(layers: &[Layer], depth: usize, f: &mut impl FnMut(&Layer, usize)) {
            for layer in layers {
                f(layer, depth);
                if let LayerKind::Group(g) = &layer.kind {
                    go(&g.children, depth + 1, f);
                }
            }
        }
        go(&self.layers, 0, f);
    }
}
