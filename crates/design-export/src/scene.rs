//! The vector description of one artboard, used for PDF and SVG.
//!
//! Coordinates are pixels, origin top left, y down. Nodes are listed bottom to
//! top. A node's geometry is in its own space; `transform` maps it to its parent.

use std::sync::Arc;

use crate::raster::Raster;

/// sRGB with straight alpha.
pub type Color = [u8; 4];

/// Affine matrix in SVG order `[a, b, c, d, e, f]`:
/// `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform(pub [f32; 6]);

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub fn translate(x: f32, y: f32) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, x, y])
    }

    /// Clockwise on screen, around `(cx, cy)`.
    pub fn rotate_about(degrees: f32, cx: f32, cy: f32) -> Self {
        let (s, c) = degrees.to_radians().sin_cos();
        Self([c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy])
    }

    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    /// 0 to 1.
    pub offset: f32,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Solid(Color),
    Linear {
        from: (f32, f32),
        to: (f32, f32),
        stops: Vec<Stop>,
    },
    Radial {
        center: (f32, f32),
        radius: f32,
        stops: Vec<Stop>,
    },
}

impl From<Color> for Paint {
    fn from(c: Color) -> Self {
        Self::Solid(c)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// Centered on the outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub paint: Paint,
    pub width: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f32,
    /// Alternating dash and gap lengths; empty for a solid line.
    pub dash: Vec<f32>,
    pub dash_offset: f32,
}

impl Stroke {
    pub fn new(paint: impl Into<Paint>, width: f32) -> Self {
        Self {
            paint: paint.into(),
            width,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.0,
            dash: Vec::new(),
            dash_offset: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
    },
    Ellipse {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    Path(Vec<PathCmd>),
}

impl Shape {
    /// The outline as path commands, curves as cubics.
    pub fn to_path(&self) -> Vec<PathCmd> {
        use PathCmd::*;
        // Distance of a cubic's control points that best matches a quarter circle.
        const K: f32 = 0.552_284_8;
        match *self {
            Self::Rect { x, y, w, h, radius } => {
                let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
                if r == 0.0 {
                    return vec![
                        MoveTo(x, y),
                        LineTo(x + w, y),
                        LineTo(x + w, y + h),
                        LineTo(x, y + h),
                        Close,
                    ];
                }
                let c = r * (1.0 - K);
                vec![
                    MoveTo(x + r, y),
                    LineTo(x + w - r, y),
                    CubicTo(x + w - c, y, x + w, y + c, x + w, y + r),
                    LineTo(x + w, y + h - r),
                    CubicTo(x + w, y + h - c, x + w - c, y + h, x + w - r, y + h),
                    LineTo(x + r, y + h),
                    CubicTo(x + c, y + h, x, y + h - c, x, y + h - r),
                    LineTo(x, y + r),
                    CubicTo(x, y + c, x + c, y, x + r, y),
                    Close,
                ]
            }
            Self::Ellipse { cx, cy, rx, ry } => {
                let (kx, ky) = (rx * K, ry * K);
                vec![
                    MoveTo(cx + rx, cy),
                    CubicTo(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry),
                    CubicTo(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy),
                    CubicTo(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry),
                    CubicTo(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy),
                    Close,
                ]
            }
            Self::Line { x1, y1, x2, y2 } => vec![MoveTo(x1, y1), LineTo(x2, y2)],
            Self::Path(ref cmds) => cmds.clone(),
        }
    }
}

/// A font file used by text in the scene.
#[derive(Clone)]
pub struct FontFace {
    /// Family name as other apps know it, e.g. "Inter".
    pub family: String,
    /// 100 to 900.
    pub weight: u16,
    pub italic: bool,
    /// The TTF, OTF or TTC file.
    pub data: Arc<Vec<u8>>,
    /// Face number inside a TTC, otherwise 0.
    pub index: u32,
}

impl std::fmt::Debug for FontFace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "FontFace({} {}{})",
            self.family,
            self.weight,
            if self.italic { " italic" } else { "" }
        )
    }
}

/// One line, or one styled piece of a line, already laid out by the caller.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub text: String,
    /// Left edge of the run.
    pub x: f32,
    /// Baseline.
    pub y: f32,
    /// Advance width in the caller's layout, when known. Keeps centered and
    /// right-aligned text anchored if another app measures it differently.
    pub width: Option<f32>,
    /// Index into [`Scene::fonts`].
    pub font: usize,
    pub size: f32,
    pub fill: Paint,
    pub stroke: Option<Stroke>,
    /// Extra space after each character, in pixels.
    pub letter_spacing: f32,
    pub underline: bool,
    pub strikethrough: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub align: Align,
    pub runs: Vec<TextRun>,
}

#[derive(Clone)]
pub enum ImageData {
    Pixels(Arc<Raster>),
    /// An original PNG file, embedded as it is.
    Png(Arc<Vec<u8>>),
    /// An original JPG file, embedded as it is. It must be upright: an EXIF
    /// rotation is not applied in PDF. Pass rotated photos as `Pixels`.
    Jpeg(Arc<Vec<u8>>),
}

impl std::fmt::Debug for ImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pixels(r) => write!(f, "{r:?}"),
            Self::Png(d) => write!(f, "PNG, {} bytes", d.len()),
            Self::Jpeg(d) => write!(f, "JPG, {} bytes", d.len()),
        }
    }
}

/// An image stretched over the rectangle. Crop with [`Node::clip`].
#[derive(Clone, Debug)]
pub struct ImageBox {
    pub data: ImageData,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    /// `blur` is the Gaussian standard deviation in pixels.
    DropShadow {
        dx: f32,
        dy: f32,
        blur: f32,
        color: Color,
    },
    Blur {
        radius: f32,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

/// What a [`Fallback`] picture holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FallbackMode {
    /// Only the effect (the shadow without the layer). It goes behind the
    /// layer, which stays editable. Use this for drop shadows.
    #[default]
    Behind,
    /// The whole layer with its effects, replacing it. Use this for blurs.
    Replace,
}

/// Pixels the app drew for a node's effects, for file types that can't express
/// them (PDF). Placed in the parent's space; `transform`, opacity and clip are
/// already part of the pixels. The blend mode is not.
#[derive(Clone, Debug)]
pub struct Fallback {
    pub mode: FallbackMode,
    pub image: Arc<Raster>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug)]
pub enum Content {
    Group(Vec<Node>),
    Shape {
        shape: Shape,
        fill: Option<Paint>,
        even_odd: bool,
        stroke: Option<Stroke>,
    },
    Text(Text),
    Image(ImageBox),
}

#[derive(Clone, Debug)]
pub struct Node {
    /// Layer name.
    pub name: String,
    pub transform: Transform,
    pub opacity: f32,
    pub blend: Blend,
    pub effects: Vec<Effect>,
    /// Only what is inside this shape shows.
    pub clip: Option<Shape>,
    pub fallback: Option<Fallback>,
    pub content: Content,
}

impl Node {
    pub fn new(name: impl Into<String>, content: Content) -> Self {
        Self {
            name: name.into(),
            transform: Transform::IDENTITY,
            opacity: 1.0,
            blend: Blend::Normal,
            effects: Vec::new(),
            clip: None,
            fallback: None,
            content,
        }
    }

    /// A filled shape.
    pub fn shape(name: impl Into<String>, shape: Shape, fill: impl Into<Paint>) -> Self {
        Self::new(
            name,
            Content::Shape {
                shape,
                fill: Some(fill.into()),
                even_odd: false,
                stroke: None,
            },
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    /// `None` leaves the artboard transparent.
    pub background: Option<Color>,
    pub fonts: Vec<FontFace>,
    pub nodes: Vec<Node>,
}
