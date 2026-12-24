//! Shape layers: a vector mask (`vmsk`) over a solid color (`SoCo`), with a
//! line (`vstk`) where the shape has one.

use crate::psd_text::{Item, descriptor};
use crate::scene::{LineCap, LineJoin};

/// Fractions of the canvas are stored with this many bits after the point.
const FIXED: f64 = (1 << 24) as f64;
/// A subpath counts its points in 16 bits.
const MAX_KNOTS: usize = u16::MAX as usize;

/// The outline and paint of a shape layer, in pixels of the image.
#[derive(Clone, Debug, PartialEq)]
pub struct PsdShape {
    pub subpaths: Vec<PsdSubpath>,
    /// Whether where subpaths overlap is left out, or filled by the direction
    /// they run in.
    pub even_odd: bool,
    pub fill: Option<[u8; 3]>,
    pub line: Option<PsdLine>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PsdSubpath {
    pub closed: bool,
    /// The handle coming in, the point, and the handle going out. A handle of
    /// a corner is at the point.
    pub knots: Vec<[(f32, f32); 3]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PsdLineAlign {
    Inside,
    #[default]
    Center,
    Outside,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PsdLine {
    pub color: [u8; 3],
    /// 0 to 1.
    pub opacity: f32,
    pub width: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub align: PsdLineAlign,
    /// Dash and gap lengths in pixels; `None` for a solid line.
    pub dash: Option<(f32, f32)>,
}

fn record(out: &mut Vec<u8>, kind: u16, body: &[u8]) {
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(body);
    out.resize(out.len() + 24 - body.len(), 0);
}

fn vector_mask(shape: &PsdShape, width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(&3u32.to_be_bytes()); // version
    data.extend_from_slice(&0u32.to_be_bytes()); // not inverted, linked, on
    record(&mut data, 6, &[]); // path fill rule
    record(&mut data, 8, &[0, 0]); // starts with nothing filled
    let fixed = |v: f32, side: u32| {
        let share = f64::from(v) / f64::from(side.max(1));
        ((share.clamp(-127.0, 127.0) * FIXED).round() as i32).to_be_bytes()
    };
    let rule: i16 = if shape.even_odd { 1 } else { 2 };
    for (i, subpath) in shape.subpaths.iter().enumerate() {
        let knots = &subpath.knots[..subpath.knots.len().min(MAX_KNOTS)];
        let mut head = Vec::new();
        head.extend_from_slice(&(knots.len() as u16).to_be_bytes());
        // The first joins the shape; the rest are parts of the same one.
        let operation: i16 = if i == 0 { 1 } else { -1 };
        head.extend_from_slice(&operation.to_be_bytes());
        head.extend_from_slice(&rule.to_be_bytes());
        record(&mut data, if subpath.closed { 0 } else { 3 }, &head);
        for knot in knots {
            // Unlinked: moving one handle in Photoshop leaves the other.
            let kind = if subpath.closed { 2 } else { 5 };
            let mut points = Vec::with_capacity(24);
            for &(x, y) in knot {
                points.extend_from_slice(&fixed(y, height));
                points.extend_from_slice(&fixed(x, width));
            }
            record(&mut data, kind, &points);
        }
    }
    data
}

fn rgb([r, g, b]: [u8; 3]) -> Item<'static> {
    Item::Object(
        "RGBC",
        vec![
            ("Rd  ", Item::Double(r.into())),
            ("Grn ", Item::Double(g.into())),
            ("Bl  ", Item::Double(b.into())),
        ],
    )
}

fn solid(color: [u8; 3]) -> Vec<u8> {
    let mut data = Vec::new();
    descriptor(&mut data, "null", &[("Clr ", rgb(color))]);
    data
}

fn line_style(
    line: Option<&PsdLine>,
    filled: bool,
    color: &impl Fn([u8; 3]) -> [u8; 3],
) -> Vec<u8> {
    let choice = |kind: &'static str, value: &'static str| Item::Enum(kind, value);
    let none = PsdLine {
        color: [0; 3],
        opacity: 1.0,
        width: 1.0,
        cap: LineCap::Butt,
        join: LineJoin::Miter,
        align: PsdLineAlign::Center,
        dash: None,
    };
    let enabled = line.is_some();
    let line = line.unwrap_or(&none);
    let cap = match line.cap {
        LineCap::Butt => "strokeStyleButtCap",
        LineCap::Round => "strokeStyleRoundCap",
        LineCap::Square => "strokeStyleSquareCap",
    };
    let join = match line.join {
        LineJoin::Miter => "strokeStyleMiterJoin",
        LineJoin::Round => "strokeStyleRoundJoin",
        LineJoin::Bevel => "strokeStyleBevelJoin",
    };
    let align = match line.align {
        PsdLineAlign::Inside => "strokeStyleAlignInside",
        PsdLineAlign::Center => "strokeStyleAlignCenter",
        PsdLineAlign::Outside => "strokeStyleAlignOutside",
    };
    // Dashes are counted in line widths.
    let widths = |v: f32| Item::Unit(b"#Nne", f64::from(v / line.width.max(0.01)));
    let dashes = line
        .dash
        .map_or_else(Vec::new, |(dash, gap)| vec![widths(dash), widths(gap)]);
    let mut data = Vec::new();
    descriptor(
        &mut data,
        "strokeStyle",
        &[
            ("strokeStyleVersion", Item::Long(2)),
            ("strokeEnabled", Item::Bool(enabled)),
            ("fillEnabled", Item::Bool(filled)),
            (
                "strokeStyleLineWidth",
                Item::Unit(b"#Pxl", line.width.into()),
            ),
            ("strokeStyleLineDashOffset", Item::Unit(b"#Pnt", 0.0)),
            ("strokeStyleMiterLimit", Item::Double(4.0)),
            (
                "strokeStyleLineCapType",
                choice("strokeStyleLineCapType", cap),
            ),
            (
                "strokeStyleLineJoinType",
                choice("strokeStyleLineJoinType", join),
            ),
            (
                "strokeStyleLineAlignment",
                choice("strokeStyleLineAlignment", align),
            ),
            ("strokeStyleScaleLock", Item::Bool(false)),
            ("strokeStyleStrokeAdjust", Item::Bool(false)),
            ("strokeStyleLineDashSet", Item::List(dashes)),
            ("strokeStyleBlendMode", choice("BlnM", "Nrml")),
            (
                "strokeStyleOpacity",
                Item::Unit(b"#Prc", f64::from(line.opacity.clamp(0.0, 1.0)) * 100.0),
            ),
            (
                "strokeStyleContent",
                Item::Object("solidColorLayer", vec![("Clr ", rgb(color(line.color)))]),
            ),
            ("strokeStyleResolution", Item::Double(72.0)),
        ],
    );
    data
}

/// The blocks that make a layer a shape on an image of `width` by `height`.
/// `color` puts a color in the file's profile.
pub(crate) fn blocks(
    shape: &PsdShape,
    width: u32,
    height: u32,
    color: impl Fn([u8; 3]) -> [u8; 3],
) -> Vec<([u8; 4], Vec<u8>)> {
    let fill = color(shape.fill.unwrap_or_default());
    let mut blocks = vec![(*b"vmsk", vector_mask(shape, width, height))];
    match (&shape.line, shape.fill) {
        // A filled shape without a line is a plain color layer.
        (None, Some(_)) => blocks.push((*b"SoCo", solid(fill))),
        (line, filled) => {
            // With a line, the color is behind the key that says its kind.
            let mut content = b"SoCo".to_vec();
            content.extend(solid(fill));
            blocks.push((*b"vscg", content));
            let style = line_style(line.as_ref(), filled.is_some(), &color);
            blocks.push((*b"vstk", style));
        }
    }
    blocks
}
