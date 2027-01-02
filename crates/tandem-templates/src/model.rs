//! What a template is, independent of the app's file format.
//!
//! Templates are authored once, on a 1080 x 1350 (4:5) canvas. `adapt.rs` lays
//! them out in the other formats and `document.rs` turns the result into a
//! `tandem_core::Document`, so a change to the app's model only touches that file.
//!
//! The app's layers have no rotation and its images no focal point, so layers are
//! upright and `focal` is applied by cropping the photo before it is embedded.

use layout_adapt::Role;

pub const W: f32 = 1080.0;
pub const H: f32 = 1350.0;

pub type Rgba = [u8; 4];

pub const fn rgb(hex: u32) -> Rgba {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255]
}

pub const fn rgba(hex: u32, a: u8) -> Rgba {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, a]
}

pub const CLEAR: Rgba = [0, 0, 0, 0];
pub const WHITE: Rgba = rgb(0xFFFFFF);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Font {
    /// Poppins: body copy and labels. Has bold and italic.
    Sans,
    /// Anton: tall condensed headlines.
    Display,
    /// DM Serif Display: editorial headlines. Has italic.
    Serif,
    /// A bundled family with the letters of a language.
    Other(&'static str),
}

impl Font {
    pub const fn family(self) -> &'static str {
        match self {
            Font::Sans => "Poppins",
            Font::Display => "Anton",
            Font::Serif => "DM Serif Display",
            Font::Other(family) => family,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Rect,
    Ellipse,
    Text(String),
    /// Name of a photo in `assets/photos`, and the point of interest in it.
    Image {
        asset: &'static str,
        focal: (f32, f32),
    },
}

#[derive(Clone, Debug)]
pub struct Style {
    pub fill: Rgba,
    pub stroke: Rgba,
    pub stroke_width: f32,
    pub corner_radius: f32,
    pub opacity: f32,
    pub font: Font,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub align: Align,
    pub line_height: f32,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            fill: CLEAR,
            stroke: CLEAR,
            stroke_width: 0.0,
            corner_radius: 0.0,
            opacity: 1.0,
            font: Font::Sans,
            font_size: 32.0,
            bold: false,
            italic: false,
            align: Align::Left,
            line_height: 1.3,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Layer {
    pub name: String,
    pub kind: Kind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    /// For text this is filled in from the measured line count.
    pub h: f32,
    pub style: Style,
    pub role: Role,
    pub group: Option<String>,
}

impl Layer {
    fn new(name: &str, kind: Kind, x: f32, y: f32, w: f32, h: f32) -> Self {
        Layer {
            name: name.into(),
            kind,
            x,
            y,
            w,
            h,
            style: Style::default(),
            role: Role::Auto,
            group: None,
        }
    }
    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }
    pub fn group(mut self, g: &str) -> Self {
        self.group = Some(g.into());
        self
    }
    pub fn radius(mut self, r: f32) -> Self {
        self.style.corner_radius = r;
        self
    }
    pub fn opacity(mut self, o: f32) -> Self {
        self.style.opacity = o;
        self
    }
    pub fn stroke(mut self, c: Rgba, w: f32) -> Self {
        self.style.stroke = c;
        self.style.stroke_width = w;
        self
    }
    pub fn bold(mut self) -> Self {
        self.style.bold = true;
        self
    }
    pub fn italic(mut self) -> Self {
        self.style.italic = true;
        self
    }
    pub fn center(mut self) -> Self {
        self.style.align = Align::Center;
        self
    }
    pub fn right(mut self) -> Self {
        self.style.align = Align::Right;
        self
    }
    pub fn leading(mut self, lh: f32) -> Self {
        self.style.line_height = lh;
        self
    }
}

pub fn rect(name: &str, x: f32, y: f32, w: f32, h: f32, fill: Rgba) -> Layer {
    let mut l = Layer::new(name, Kind::Rect, x, y, w, h);
    l.style.fill = fill;
    l
}

pub fn ellipse(name: &str, x: f32, y: f32, w: f32, h: f32, fill: Rgba) -> Layer {
    let mut l = Layer::new(name, Kind::Ellipse, x, y, w, h);
    l.style.fill = fill;
    l
}

#[allow(clippy::too_many_arguments)]
pub fn text(
    name: &str,
    content: &str,
    x: f32,
    y: f32,
    w: f32,
    font: Font,
    size: f32,
    fill: Rgba,
) -> Layer {
    let mut l = Layer::new(name, Kind::Text(content.into()), x, y, w, 0.0);
    l.style.font = font;
    l.style.font_size = size;
    l.style.fill = fill;
    if font != Font::Sans {
        l.style.line_height = 1.1;
    }
    l
}

pub fn photo(
    name: &str,
    asset: &'static str,
    focal: (f32, f32),
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> Layer {
    Layer::new(name, Kind::Image { asset, focal }, x, y, w, h)
}

/// A hand correction for one layer in one format, for the places where the
/// automatic layout is not good enough.
#[derive(Clone, Debug)]
pub struct Tweak {
    pub format: &'static str,
    pub layer: String,
    /// Text takes its height from its lines, so `h` is ignored for text.
    pub rect: (f32, f32, f32, f32),
    /// In pixels of that format.
    pub font_size: Option<f32>,
}

impl Tweak {
    pub fn size(mut self, font_size: f32) -> Self {
        self.font_size = Some(font_size);
        self
    }
}

pub fn at(format: &'static str, layer: &str, x: f32, y: f32, w: f32, h: f32) -> Tweak {
    Tweak {
        format,
        layer: layer.into(),
        rect: (x, y, w, h),
        font_size: None,
    }
}

pub struct Template {
    pub slug: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub background: Rgba,
    /// More than one makes a carousel, authored with each slide to the right
    /// of the one before it.
    pub slides: u32,
    /// Back to front.
    pub layers: Vec<Layer>,
    pub tweaks: Vec<Tweak>,
}
