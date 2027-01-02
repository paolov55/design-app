//! Describes a format as shapes, text and images for PDF, SVG and PowerPoint,
//! following what `tandem_core::render` draws on the canvas.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use tandem_i18n::{tr, trf};

use design_export::Raster;
use design_export::scene::{
    Align, Blend as SceneBlend, Content, FontFace, ImageBox, ImageData, LineCap, LineJoin, Node,
    Paint, PathCmd, Scene, Shape, Stop, Stroke, Text, TextRun, Transform,
};
use tandem_core::appearance::{self, Painted};
use tandem_core::raster_tools::Effect;
use tandem_core::render::{
    Part, freeform_picture, layer_rect, lines_rect, pattern_tiles, render_format, render_layer,
};
use tandem_core::text::{ColourLetter, FAKE_ITALIC_DEGREES, FontId, TextPiece};
use tandem_core::textpath::{colour_letters_on_path, coloured_on_path, glyphs_on_path};
use tandem_core::vector_tools::{BezPath, Path as VectorPath, PathEl, boolean};
use tandem_core::{
    Asset, Blend, Brush, Cap, Document, FillStyle, Format, Freeform, Gradient, GradientKind,
    GroupBlend, GroupId, GroupLook, Join, Layer, LayerKind, LineProfile, LineStyle, PatternFill,
    Props, Rect, Rgba, StrokeAlign, TextAlign, TextEngine, outline, photo, turn,
};

/// Builds scenes, sharing fonts and images between formats.
#[derive(Default)]
pub(super) struct SceneBuilder {
    fonts: HashMap<FontId, Option<FontFace>>,
    images: HashMap<u64, ImageData>,
    /// What had to be drawn differently to look as on screen, by layer.
    pub changed: Vec<String>,
    /// For PowerPoint, which has no blending and clips nothing but pictures.
    powerpoint: bool,
    /// How many notes there were before the scene being made.
    noted: usize,
}

/// The scene being built, as far as drawing a layer adds to it.
struct Drawing<'a> {
    scene: &'a mut Scene,
    /// Which entry of `scene.fonts` each font has.
    used: &'a mut HashMap<FontId, usize>,
}

/// What paints the inside of a layer.
enum Fill {
    /// In page coordinates.
    Page(Paint),
    /// A radial gradient on a box that is not square. It is round only in the
    /// box's own space, where the box is 1 by 1.
    Unit(Paint),
}

/// What a clipping mask lets through.
enum Mask {
    Nothing,
    /// Everything inside one outline, equally.
    Shape {
        outline: Vec<PathCmd>,
        opacity: f32,
    },
    /// Soft edges, see-through parts or a line, which the files can only take
    /// as pixels.
    Pixels,
}

/// How many times the format's size the pixels of a masked layer are kept at.
const PICTURE_SCALE: f32 = 2.0;

fn shows(layer: &Layer, format: &Format) -> bool {
    let props = layer.props(format.id);
    layer.placements.contains_key(&format.id) && props.visible && props.opacity > 0.0
}

/// The alpha of a fill that is the same everywhere, if it is.
fn even_alpha(props: &Props) -> Option<u8> {
    match &props.fill_style {
        // The canvas paints a conic gradient as the plain colour.
        FillStyle::Gradient(g) if !matches!(g.kind, GradientKind::Conic { .. }) => {
            (!g.stops.is_empty() && g.stops.iter().all(|s| s.color.0[3] == 255)).then_some(255)
        }
        FillStyle::Freeform(f) if !f.points.is_empty() => {
            (f.points.iter().all(|p| p.color.0[3] == 255)).then_some(255)
        }
        // The picture may be see-through in places.
        FillStyle::Pattern(_) => None,
        _ => Some(props.fill[3]),
    }
}

/// The pattern that fills the layer, when its picture is in the design.
fn pattern_of<'a>(doc: &Document, props: &'a Props) -> Option<&'a PatternFill> {
    match &props.fill_style {
        FillStyle::Pattern(tile) if doc.asset(tile.asset).is_some() => Some(tile),
        _ => None,
    }
}

/// The freeform gradient that fills the layer, if it has one.
fn freeform_of(props: &Props) -> Option<&Freeform> {
    match &props.fill_style {
        FillStyle::Freeform(f) if !f.points.is_empty() => Some(f),
        _ => None,
    }
}

/// Whether a pattern or freeform fill can't be said as a picture clipped to a
/// plain shape: text, and paths with holes.
fn pattern_needs_picture(kind: LayerKind, props: &Props, rect: Rect) -> bool {
    match kind {
        LayerKind::Text => true,
        LayerKind::Path => (props.outline.as_ref())
            .is_some_and(|unit| outline::even_odd(&outline::place(unit, rect))),
        _ => false,
    }
}

/// Whether letters are drawn otherwise than the files would set them as text:
/// stretched, or a variable font away from the weight it comes in.
pub(super) fn reshaped(props: &Props, text: &mut TextEngine) -> bool {
    props.stretch != 1.0
        || (props.bold || props.weight != 0) && text.weight_axis(&props.font_family).is_some()
}

/// The shape and strength of the mask `layer` makes for those clipped to it.
fn mask_of(doc: &Document, format: &Format, layer: &Layer, text: &mut TextEngine) -> Mask {
    let Some(placement) = layer.placements.get(&format.id) else {
        return Mask::Nothing;
    };
    let props = layer.props(format.id);
    let (rect, scale) = (placement.rect, placement.scale);
    let (kind, props) = match outline::bent(layer.kind, &props, rect, scale) {
        Some(bent) => (LayerKind::Path, bent),
        None => (layer.kind, props),
    };
    if props.stroke_width * scale > 0.0 && props.stroke[3] > 0 || !props.appearance.is_empty() {
        return Mask::Pixels;
    }
    // Words of another colour may be seen through by another amount.
    if kind == LayerKind::Text && props.runs.iter().any(|r| r.fill.is_some()) {
        return Mask::Pixels;
    }
    // Emoji have no outline to cut with.
    if kind == LayerKind::Text && text.has_pictures(&props) {
        return Mask::Pixels;
    }
    let asset = props.asset.and_then(|id| doc.asset(id));
    let alpha = match (kind, asset) {
        (LayerKind::Image, Some(asset)) => asset.opaque.then_some(255),
        _ => even_alpha(&props),
    };
    let Some(alpha) = alpha else {
        return Mask::Pixels;
    };
    if alpha == 0 {
        return Mask::Nothing;
    }
    let size = props.font_size * scale;
    let radius = props.corner_radius * scale;
    let mut commands = match kind {
        LayerKind::Text if props.is_on_path() => {
            let Some(path) = glyphs_on_path(text, &props, size, rect) else {
                return Mask::Nothing;
            };
            path_commands(&path, 0.0, 0.0)
        }
        LayerKind::Text => {
            let Some(path) = text.path(&props, size, rect.w) else {
                return Mask::Nothing;
            };
            let lines = text.seated(&props, size, rect);
            path_commands(&path, lines.x, lines.y)
        }
        LayerKind::Path => {
            let Some(unit) = &props.outline else {
                return Mask::Nothing;
            };
            let placed = outline::place(unit, rect);
            if outline::even_odd(&placed) {
                return Mask::Pixels;
            }
            vector_commands(&placed)
        }
        // Nothing is ever clipped to one.
        LayerKind::Adjustment => return Mask::Nothing,
        LayerKind::Rect | LayerKind::Ellipse | LayerKind::Image => {
            if rect.w <= 0.0 || rect.h <= 0.0 {
                return Mask::Nothing;
            }
            vector_commands(&outline::shape_in(kind, rect, radius))
        }
    };
    if placement.rotation != 0.0
        && let Some(upright) = layer_rect(text, layer, format.id)
    {
        turn_commands(&mut commands, upright.center(), placement.rotation);
    }
    Mask::Shape {
        outline: commands,
        opacity: f32::from(alpha) / 255.0 * props.opacity.clamp(0.0, 1.0),
    }
}

fn turn_commands(commands: &mut [PathCmd], center: (f32, f32), degrees: f32) {
    let turned = |x: &mut f32, y: &mut f32| (*x, *y) = turn((*x, *y), center, degrees);
    for command in commands {
        match command {
            PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => turned(x, y),
            PathCmd::QuadTo(a, b, x, y) => {
                turned(a, b);
                turned(x, y);
            }
            PathCmd::CubicTo(a, b, c, d, x, y) => {
                turned(a, b);
                turned(c, d);
                turned(x, y);
            }
            PathCmd::Close => {}
        }
    }
}

/// A gradient over `area`, laid as the canvas lays it. `None` where the canvas
/// shows the plain colour instead.
fn gradient(gradient: &Gradient, area: Rect, opacity: f32) -> Option<Fill> {
    let mut reached = 0.0_f32;
    let stops: Vec<Stop> = gradient
        .stops
        .iter()
        .map(|s| {
            reached = (s.offset as f32).clamp(reached, 1.0);
            Stop {
                offset: reached,
                color: with_opacity(s.color.0, opacity),
            }
        })
        .collect();
    let last = stops.last()?.color;
    let (w, h) = (area.w.max(0.001), area.h.max(0.001));
    let on_page = |x: f64, y: f64| (area.x + x as f32 * w, area.y + y as f32 * h);
    Some(match gradient.kind {
        GradientKind::Linear { from, to } => {
            let (dx, dy) = ((to.x - from.x) as f32, (to.y - from.y) as f32);
            let length = dx * dx + dy * dy;
            if length <= 1e-8 {
                return Some(Fill::Page(Paint::Solid(last)));
            }
            // The lines of one colour are square to the gradient in the box's
            // own space, so on the page the end point moves with the shape of
            // the box.
            let (nx, ny) = (dx / (length * w), dy / (length * h));
            let from = on_page(from.x, from.y);
            let n = nx * nx + ny * ny;
            Fill::Page(Paint::Linear {
                from,
                to: (from.0 + nx / n, from.1 + ny / n),
                stops,
            })
        }
        GradientKind::Radial { center, radius } => {
            if radius <= 0.0 {
                Fill::Page(Paint::Solid(last))
            } else if (w - h).abs() < 0.5 {
                Fill::Page(Paint::Radial {
                    center: on_page(center.x, center.y),
                    radius: radius as f32 * w,
                    stops,
                })
            } else {
                Fill::Unit(Paint::Radial {
                    center: (center.x as f32, center.y as f32),
                    radius: radius as f32,
                    stops,
                })
            }
        }
        GradientKind::Conic { .. } => return None,
    })
}

/// The fill of a layer whose box is `area`.
fn fill_of(props: &Props, area: Rect) -> Option<Fill> {
    let graded = match &props.fill_style {
        FillStyle::Gradient(g) => gradient(g, area, props.opacity),
        FillStyle::Solid | FillStyle::Pattern(_) | FillStyle::Freeform(_) => None,
    };
    graded.or_else(|| {
        (props.fill[3] > 0).then(|| Fill::Page(with_opacity(props.fill, props.opacity).into()))
    })
}

/// Whether the fill is a radial gradient that the shape of its box makes oval.
fn oval_gradient(props: &Props, area: Rect) -> bool {
    matches!(fill_of(props, area), Some(Fill::Unit(Paint::Radial { .. })))
}

/// A linear gradient as seen from inside fake italic text, which is slanted
/// around its baseline after it is painted.
fn unslant(paint: Paint, slant: f32, baseline: f32) -> Paint {
    let Paint::Linear { from, to, stops } = paint else {
        return paint;
    };
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx * dx + dy * dy;
    let (nx, ny) = (dx / length, dy / length);
    let offset = nx * slant * baseline - (nx * from.0 + ny * from.1);
    let (mx, my) = (nx, ny - slant * nx);
    let m = mx * mx + my * my;
    let from = (-offset * mx / m, -offset * my / m);
    Paint::Linear {
        from,
        to: (from.0 + mx / m, from.1 + my / m),
        stops,
    }
}

fn vector_commands(path: &VectorPath) -> Vec<PathCmd> {
    let f = |v: f64| v as f32;
    path.to_bez()
        .elements()
        .iter()
        .map(|el| match *el {
            PathEl::MoveTo(p) => PathCmd::MoveTo(f(p.x), f(p.y)),
            PathEl::LineTo(p) => PathCmd::LineTo(f(p.x), f(p.y)),
            PathEl::QuadTo(c, p) => PathCmd::QuadTo(f(c.x), f(c.y), f(p.x), f(p.y)),
            PathEl::CurveTo(c, d, p) => {
                PathCmd::CubicTo(f(c.x), f(c.y), f(d.x), f(d.y), f(p.x), f(p.y))
            }
            PathEl::ClosePath => PathCmd::Close,
        })
        .collect()
}

/// Geometry in page coordinates moved into the space where `area` is 1 by 1.
fn into_unit(shape: &Shape, area: Rect) -> Shape {
    let x = |v: f32| (v - area.x) / area.w;
    let y = |v: f32| (v - area.y) / area.h;
    match shape {
        Shape::Ellipse { cx, cy, rx, ry } => Shape::Ellipse {
            cx: x(*cx),
            cy: y(*cy),
            rx: rx / area.w,
            ry: ry / area.h,
        },
        Shape::Path(commands) => Shape::Path(
            commands
                .iter()
                .map(|c| match *c {
                    PathCmd::MoveTo(a, b) => PathCmd::MoveTo(x(a), y(b)),
                    PathCmd::LineTo(a, b) => PathCmd::LineTo(x(a), y(b)),
                    PathCmd::QuadTo(a, b, c, d) => PathCmd::QuadTo(x(a), y(b), x(c), y(d)),
                    PathCmd::CubicTo(a, b, c, d, e, f) => {
                        PathCmd::CubicTo(x(a), y(b), x(c), y(d), x(e), y(f))
                    }
                    PathCmd::Close => PathCmd::Close,
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

fn filled(name: &str, shape: Shape, even_odd: bool, fill: Fill, area: Rect) -> Node {
    let (shape, paint, transform) = match fill {
        Fill::Page(paint) => (shape, paint, Transform::IDENTITY),
        Fill::Unit(paint) => {
            // A rounded corner is not round any more in the 1 by 1 space.
            let shape = match shape {
                Shape::Rect { x, y, w, h, radius } if radius > 0.0 => {
                    let rect = Rect::new(x, y, w, h);
                    let outline = outline::shape_in(LayerKind::Rect, rect, radius);
                    Shape::Path(vector_commands(&outline))
                }
                Shape::Rect { x, y, w, h, .. } => Shape::Path(vec![
                    PathCmd::MoveTo(x, y),
                    PathCmd::LineTo(x + w, y),
                    PathCmd::LineTo(x + w, y + h),
                    PathCmd::LineTo(x, y + h),
                    PathCmd::Close,
                ]),
                other => other,
            };
            let area = Transform([area.w, 0.0, 0.0, area.h, area.x, area.y]);
            (shape, paint, area)
        }
    };
    let shape = if transform.is_identity() {
        shape
    } else {
        into_unit(&shape, area)
    };
    let mut node = Node::new(
        name,
        Content::Shape {
            shape,
            fill: Some(paint),
            even_odd,
            stroke: None,
        },
    );
    node.transform = transform;
    node
}

/// `node` with the layer's extra fills and lines under and over it.
fn with_extras(name: &str, node: Option<Node>, extras: Vec<Painted>, opacity: f32) -> Option<Node> {
    if extras.is_empty() {
        return node;
    }
    let shape = |extra: &Painted| {
        Node::new(
            trf!("{name} paint", name),
            Content::Shape {
                shape: Shape::Path(vector_commands(&extra.path)),
                fill: Some(Paint::Solid(with_opacity(extra.color, opacity))),
                even_odd: extra.even_odd,
                stroke: None,
            },
        )
    };
    let mut parts: Vec<Node> = extras.iter().filter(|e| e.behind).map(shape).collect();
    parts.extend(node);
    parts.extend(extras.iter().filter(|e| !e.behind).map(shape));
    Some(Node::new(name.to_owned(), Content::Group(parts)))
}

fn with_opacity(c: Rgba, opacity: f32) -> Rgba {
    let a = (f32::from(c[3]) * opacity.clamp(0.0, 1.0)).round() as u8;
    [c[0], c[1], c[2], a]
}

/// `None` for the modes that PDF and SVG do not have.
pub(super) fn blend(blend: Blend) -> Option<SceneBlend> {
    Some(match blend {
        Blend::Normal => SceneBlend::Normal,
        Blend::Multiply => SceneBlend::Multiply,
        Blend::Screen => SceneBlend::Screen,
        Blend::Overlay => SceneBlend::Overlay,
        Blend::Darken => SceneBlend::Darken,
        Blend::Lighten => SceneBlend::Lighten,
        Blend::ColorDodge => SceneBlend::ColorDodge,
        Blend::ColorBurn => SceneBlend::ColorBurn,
        Blend::HardLight => SceneBlend::HardLight,
        Blend::SoftLight => SceneBlend::SoftLight,
        Blend::Difference => SceneBlend::Difference,
        Blend::Exclusion => SceneBlend::Exclusion,
        Blend::Hue => SceneBlend::Hue,
        Blend::Saturation => SceneBlend::Saturation,
        Blend::Color => SceneBlend::Color,
        Blend::Luminosity => SceneBlend::Luminosity,
        _ => return None,
    })
}

fn image_data(asset: &Asset) -> Option<ImageData> {
    // The file as it is, but without where and with what the photo was taken.
    let original = asset
        .original_is_faithful()
        .then(|| design_export::without_metadata(&asset.data))
        .flatten();
    if let Some(data) = original {
        let png = data.starts_with(b"\x89PNG");
        let data = Arc::new(data);
        Some(if png {
            ImageData::Png(data)
        } else {
            ImageData::Jpeg(data)
        })
    } else {
        let pixels = asset.full();
        let raster = Raster::from_premultiplied_rgba8(
            pixels.width(),
            pixels.height(),
            pixels.data().to_vec(),
        )
        .ok()?;
        Some(ImageData::Pixels(Arc::new(raster)))
    }
}

/// A cropped or edited picture, as it fills a `w` by `h` box, with as many pixels
/// as the source can give it.
fn edited_data(asset: &Arc<Asset>, props: &Props, w: f32, h: f32) -> Option<ImageData> {
    let k = (asset.width() as f32 / w)
        .max(asset.height() as f32 / h)
        .max(1.0);
    let pixels = photo::picture(asset, props, w * k, h * k)?;
    let raster =
        Raster::from_premultiplied_rgba8(pixels.width(), pixels.height(), pixels.data().to_vec())
            .ok()?;
    Some(ImageData::Pixels(Arc::new(raster)))
}

fn path_commands(path: &tiny_skia::Path, dx: f32, dy: f32) -> Vec<PathCmd> {
    use tiny_skia::PathSegment as S;
    path.segments()
        .map(|segment| match segment {
            S::MoveTo(p) => PathCmd::MoveTo(p.x + dx, p.y + dy),
            S::LineTo(p) => PathCmd::LineTo(p.x + dx, p.y + dy),
            S::QuadTo(c, p) => PathCmd::QuadTo(c.x + dx, c.y + dy, p.x + dx, p.y + dy),
            S::CubicTo(a, b, p) => {
                PathCmd::CubicTo(a.x + dx, a.y + dy, b.x + dx, b.y + dy, p.x + dx, p.y + dy)
            }
            S::Close => PathCmd::Close,
        })
        .collect()
}

/// Whether a node is a picture as its layer holds it, upright and cut to
/// nothing but its own square box.
fn plain_picture(node: &Node) -> bool {
    matches!(node.content, Content::Image(_))
        && node.transform.is_identity()
        && node.blend == SceneBlend::Normal
        && matches!(node.clip, None | Some(Shape::Rect { radius: 0.0, .. }))
}

/// PowerPoint leaves a hole where the pieces of one outline overlap, so they
/// are joined into one.
fn unite_shapes(nodes: &mut [Node]) {
    for node in nodes {
        match &mut node.content {
            Content::Group(children) => unite_shapes(children),
            Content::Shape {
                shape: Shape::Path(commands),
                even_odd: false,
                ..
            } => {
                if let Some(joined) = united(commands) {
                    *commands = joined;
                }
            }
            _ => {}
        }
    }
}

/// An outline of several pieces as one without overlaps.
fn united(commands: &[PathCmd]) -> Option<Vec<PathCmd>> {
    let pieces = commands
        .iter()
        .filter(|c| matches!(c, PathCmd::MoveTo(..)))
        .count();
    if pieces < 2 {
        return None;
    }
    let point = |x: f32, y: f32| (f64::from(x), f64::from(y));
    let mut path = BezPath::new();
    for command in commands {
        match *command {
            PathCmd::MoveTo(x, y) => path.move_to(point(x, y)),
            PathCmd::LineTo(x, y) => path.line_to(point(x, y)),
            PathCmd::QuadTo(a, b, x, y) => path.quad_to(point(a, b), point(x, y)),
            PathCmd::CubicTo(a, b, c, d, x, y) => {
                path.curve_to(point(a, b), point(c, d), point(x, y));
            }
            PathCmd::Close => path.close_path(),
        }
    }
    let joined = boolean::unite(&[VectorPath::from_bez(&path)]).ok()?;
    Some(vector_commands(&joined))
}

/// The layers clipped to one mask. Layers that blend keep their own group, so
/// that they still blend with what is under the mask.
fn clipped(name: String, inside: Vec<Node>, clip: Shape, opacity: f32) -> Vec<Node> {
    let wrap = |name: String, nodes: Vec<Node>, blend: SceneBlend| {
        let mut group = Node::new(name, Content::Group(nodes));
        group.clip = Some(clip.clone());
        group.opacity = opacity;
        group.blend = blend;
        group
    };
    if inside.is_empty() {
        Vec::new()
    } else if inside.iter().all(|n| n.blend == SceneBlend::Normal) {
        vec![wrap(name, inside, SceneBlend::Normal)]
    } else {
        inside
            .into_iter()
            .map(|mut node| {
                let (name, blend) = (node.name.clone(), node.blend);
                node.blend = SceneBlend::Normal;
                wrap(name, vec![node], blend)
            })
            .collect()
    }
}

/// The first `count` layers of the format, background and all, as one picture.
fn flattened(
    doc: &Document,
    format: &Format,
    count: usize,
    name: &str,
    text: &mut TextEngine,
) -> Option<Node> {
    let mut below = doc.clone();
    below.layers.truncate(count);
    let pixels = render_format(&below, format.id, text, PICTURE_SCALE)?;
    picture_node(name, &pixels)
}

/// The painted part of `pixels`, which are `PICTURE_SCALE` times the format's
/// size, as a picture in its place.
/// Emoji and other picture letters, placed from `(x, y)`.
fn picture_letters(
    name: &str,
    letters: Vec<ColourLetter>,
    (x, y): (f32, f32),
    opacity: f32,
) -> impl Iterator<Item = Node> {
    letters.into_iter().filter_map(move |letter| {
        let (w, h) = (letter.pixels.width(), letter.pixels.height());
        let data = letter.pixels.data().to_vec();
        let raster = Raster::from_premultiplied_rgba8(w, h, data).ok()?;
        let mut node = Node::new(
            name,
            Content::Image(ImageBox {
                data: ImageData::Pixels(Arc::new(raster)),
                x: 0.0,
                y: 0.0,
                w: w as f32,
                h: h as f32,
            }),
        );
        let t = letter.place;
        node.transform = Transform([t.sx, t.ky, t.kx, t.sy, t.tx + x, t.ty + y]);
        node.opacity = opacity.clamp(0.0, 1.0);
        Some(node)
    })
}

fn picture_node(name: &str, pixels: &tiny_skia::Pixmap) -> Option<Node> {
    let (w, h) = (pixels.width(), pixels.height());
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    for (i, pixel) in pixels.data().chunks_exact(4).enumerate() {
        if pixel[3] > 0 {
            let (x, y) = (i as u32 % w, i as u32 / w);
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
        }
    }
    if right <= left || bottom <= top {
        return None;
    }
    let mut cropped = Vec::with_capacity(((right - left) * (bottom - top) * 4) as usize);
    for y in top..bottom {
        let row = (y * w) as usize * 4;
        cropped
            .extend_from_slice(&pixels.data()[row + left as usize * 4..row + right as usize * 4]);
    }
    let raster = Raster::from_premultiplied_rgba8(right - left, bottom - top, cropped).ok()?;
    let node = Node::new(
        name,
        Content::Image(ImageBox {
            data: ImageData::Pixels(Arc::new(raster)),
            x: left as f32 / PICTURE_SCALE,
            y: top as f32 / PICTURE_SCALE,
            w: (right - left) as f32 / PICTURE_SCALE,
            h: (bottom - top) as f32 / PICTURE_SCALE,
        }),
    );
    Some(node)
}

/// Gives `node` a blend mode. A mode the file does not have never gets here:
/// what uses it is in a picture with what is under it.
fn set_blend(node: &mut Node, mode: Blend) {
    node.blend = blend(mode).unwrap_or(SceneBlend::Normal);
}

/// The blend mode of a shadow or outer glow.
fn effect_blend(effect: &Effect) -> Option<Blend> {
    let mode = match effect {
        Effect::DropShadow(s) if s.enabled => s.blend,
        Effect::OuterGlow(g) if g.enabled => g.blend,
        _ => return None,
    };
    Blend::ALL.iter().copied().find(|b| b.raster() == mode)
}

/// Whether a shadow or glow would look different laid over the page as it is.
fn mixes_behind(effect: &Effect) -> bool {
    match effect_blend(effect) {
        None | Some(Blend::Normal) => false,
        // Black multiplied is black laid over.
        Some(Blend::Multiply) => !matches!(effect, Effect::DropShadow(s) if s.color == [0; 3]),
        Some(_) => true,
    }
}

/// Whether PDF, SVG or PowerPoint can only show `layer` as on screen by putting
/// it into one picture with everything under it. An adjustment changes what is
/// already there, and so does a way of blending the file does not have.
fn needs_picture(layer: &Layer, format: &Format, powerpoint: bool) -> bool {
    if layer.kind == LayerKind::Adjustment {
        return true;
    }
    let props = layer.props(format.id);
    if powerpoint {
        return props.blend != Blend::Normal;
    }
    let missing = |mode: Blend| blend(mode).is_none();
    missing(props.blend) || (props.effects.iter()).any(|e| effect_blend(e).is_some_and(missing))
}

/// The same for a group that shows `members` and looks like `look`.
fn group_needs_picture(
    format: &Format,
    look: GroupLook,
    members: &[&Layer],
    powerpoint: bool,
) -> bool {
    let mode = match look.blend {
        GroupBlend::Mode(mode) => mode,
        GroupBlend::PassThrough => Blend::Normal,
    };
    // A faded group that lets its layers blend with what is under it is what
    // no file has: theirs blend among themselves only.
    let through = look.blend == GroupBlend::PassThrough
        && look.opacity < 1.0
        && (members.iter()).any(|l| l.props(format.id).blend != Blend::Normal);
    if powerpoint {
        // It draws any other group as a picture of its own.
        return mode != Blend::Normal
            || through
            || members.iter().any(|l| l.kind == LayerKind::Adjustment);
    }
    through || blend(mode).is_none() || members.iter().any(|l| needs_picture(l, format, false))
}

/// The topmost layer or group of `format` that becomes one picture with
/// everything under it in PDF and SVG, or in PowerPoint.
pub(super) fn made_a_picture<'a>(
    doc: &'a Document,
    format: &Format,
    powerpoint: bool,
) -> Option<&'a str> {
    // By how high up each one reaches; a group counts above its top layer.
    let mut highest: Option<(usize, bool, &str)> = None;
    let mut found = |at: usize, group: bool, name: &'a str| {
        if highest.is_none_or(|(above, whole, _)| (at, group) > (above, whole)) {
            highest = Some((at, group, name));
        }
    };
    for (at, layer) in doc.layers.iter().enumerate() {
        if shows(layer, format) && needs_picture(layer, format, powerpoint) {
            found(at, false, &layer.name);
        }
    }
    for group in &doc.groups {
        let look = group.look_in(format.id);
        if look.is_plain() || look.opacity <= 0.0 {
            continue;
        }
        let ids = doc.group_members(group.id);
        let members: Vec<&Layer> = (doc.layers.iter())
            .filter(|l| ids.contains(&l.id) && shows(l, format))
            .collect();
        if !members.is_empty()
            && group_needs_picture(format, look, &members, powerpoint)
            && let Some(top) = doc.layers.iter().rposition(|l| ids.contains(&l.id))
        {
            found(top, true, &group.name);
        }
    }
    highest.map(|(_, _, name)| name)
}

/// A picture of one part of a layer as it looks with only `effects`.
fn effects_picture(
    doc: &Document,
    format: &Format,
    layer: &Layer,
    effects: Vec<Effect>,
    part: Part,
    text: &mut TextEngine,
) -> Option<Node> {
    let mut layer = layer.clone();
    layer.shared.effects = effects;
    if let Some(placement) = layer.placements.get_mut(&format.id) {
        placement.overrides.effects = None;
    }
    let (width, height) = format.size();
    let (w, h) = (
        (width * PICTURE_SCALE).round() as u32,
        (height * PICTURE_SCALE).round() as u32,
    );
    let view = tiny_skia::Transform::from_scale(PICTURE_SCALE, PICTURE_SCALE);
    let mut pixels = tiny_skia::Pixmap::new(w, h)?;
    render_layer(
        doc,
        &layer,
        format.id,
        part,
        text,
        &mut pixels.as_mut(),
        view,
    );
    picture_node(&layer.name, &pixels)
}

impl SceneBuilder {
    pub fn for_powerpoint() -> Self {
        SceneBuilder {
            powerpoint: true,
            ..SceneBuilder::default()
        }
    }

    pub fn scene(&mut self, doc: &Document, format: &Format, text: &mut TextEngine) -> Scene {
        let (width, height) = format.size();
        let mut scene = Scene {
            width,
            height,
            background: Some(doc.background_of(format.id)),
            fonts: Vec::new(),
            nodes: Vec::new(),
        };
        self.noted = self.changed.len();
        // Which entry of `scene.fonts` each font has.
        let mut used: HashMap<FontId, usize> = HashMap::new();
        let looked = doc.groups.iter().any(|g| !g.look_in(format.id).is_plain());
        let all = 0..doc.layers.len();
        let mut drawing = Drawing {
            scene: &mut scene,
            used: &mut used,
        };
        let nodes = self.range(doc, format, all, looked.then_some(0), text, &mut drawing);
        scene.nodes = nodes;
        if self.powerpoint {
            unite_shapes(&mut scene.nodes);
        }
        scene
    }

    /// The objects that the layers of `range` become. `depth` is how many
    /// groups around them have their object already; `None` when no group
    /// looks any different.
    fn range(
        &mut self,
        doc: &Document,
        format: &Format,
        range: Range<usize>,
        depth: Option<usize>,
        text: &mut TextEngine,
        drawing: &mut Drawing<'_>,
    ) -> Vec<Node> {
        let mut nodes = Vec::new();
        // Layers that show on their own, and the runs clipped to the one below.
        let mut index = range.start;
        while index < range.end {
            if let Some(depth) = depth
                && let Some((at, group)) = doc.looked_group(index, depth, format.id)
            {
                let end = doc.group_end(group, index).min(range.end);
                self.group(
                    doc,
                    format,
                    group,
                    index..end,
                    at,
                    text,
                    drawing,
                    &mut nodes,
                );
                index = end;
                continue;
            }
            let end = (index + 1 + doc.clipped_above(index)).min(range.end);
            let base = &doc.layers[index];
            let run = &doc.layers[index + 1..end];
            index = end;
            // A hidden mask hides what it clips.
            if !shows(base, format) {
                continue;
            }
            // From here down the file may hold one picture of it all.
            let powerpoint = self.powerpoint;
            let adjusts = |l: &Layer| shows(l, format) && needs_picture(l, format, powerpoint);
            if adjusts(base) || run.iter().any(adjusts) {
                self.flatten(doc, format, index, &base.name, text, drawing, &mut nodes);
                continue;
            }
            let node = self.layer_node(
                doc,
                format,
                base,
                text,
                &mut drawing.scene.fonts,
                drawing.used,
            );
            nodes.extend(node);
            let run: Vec<&Layer> = run.iter().filter(|l| shows(l, format)).collect();
            if run.is_empty() {
                continue;
            }
            match mask_of(doc, format, base, text) {
                Mask::Nothing => {}
                // PowerPoint cuts one picture to a shape, and nothing else.
                Mask::Shape { outline, opacity } if self.powerpoint => {
                    let only = match run[..] {
                        [layer] => self
                            .layer_node(
                                doc,
                                format,
                                layer,
                                text,
                                &mut drawing.scene.fonts,
                                drawing.used,
                            )
                            .filter(plain_picture),
                        _ => None,
                    };
                    match only {
                        Some(mut node) => {
                            node.clip = Some(Shape::Path(outline));
                            node.opacity *= opacity;
                            nodes.push(node);
                        }
                        None => {
                            for layer in run {
                                let node = self.masked_picture(doc, format, base, layer, text);
                                nodes.extend(node);
                            }
                        }
                    }
                }
                Mask::Shape { outline, opacity } => {
                    let inside: Vec<Node> = run
                        .iter()
                        .filter_map(|l| {
                            self.layer_node(
                                doc,
                                format,
                                l,
                                text,
                                &mut drawing.scene.fonts,
                                drawing.used,
                            )
                        })
                        .collect();
                    // The canvas fades the clipped layers together.
                    if opacity < 1.0
                        && inside.len() > 1
                        && inside.iter().any(|n| n.blend != SceneBlend::Normal)
                    {
                        self.note(
                            &base.name,
                            tr("what is clipped to it may look a little different in PDF, SVG and PowerPoint"),
                        );
                    }
                    let name = trf!("Clipped to {name}", name = base.name);
                    let clip = Shape::Path(outline);
                    nodes.extend(clipped(name, inside, clip, opacity));
                }
                Mask::Pixels => {
                    for layer in run {
                        let node = self.masked_picture(doc, format, base, layer, text);
                        nodes.extend(node);
                    }
                }
            }
        }
        nodes
    }

    /// A group that looks different as a whole, from `members`.
    #[allow(clippy::too_many_arguments)]
    fn group(
        &mut self,
        doc: &Document,
        format: &Format,
        id: GroupId,
        members: Range<usize>,
        depth: usize,
        text: &mut TextEngine,
        drawing: &mut Drawing<'_>,
        nodes: &mut Vec<Node>,
    ) {
        let Some(group) = doc.group(id) else { return };
        let look = group.look_in(format.id);
        if look.opacity <= 0.0 {
            return;
        }
        let shown: Vec<&Layer> = (doc.layers[members.clone()].iter())
            .filter(|l| shows(l, format))
            .collect();
        let mode = match look.blend {
            GroupBlend::Mode(mode) => mode,
            GroupBlend::PassThrough => Blend::Normal,
        };
        // What changes the layers under the group needs them in its picture.
        if group_needs_picture(format, look, &shown, self.powerpoint) {
            self.flatten(doc, format, members.end, &group.name, text, drawing, nodes);
            return;
        }
        // PowerPoint cannot fade objects together: they become one picture.
        if self.powerpoint {
            let mut alone = doc.clone();
            alone.layers = doc.layers[members].to_vec();
            alone.background[3] = 0;
            for other in &mut alone.formats {
                other.background = None;
            }
            let picture = render_format(&alone, format.id, text, PICTURE_SCALE)
                .and_then(|pixels| picture_node(&group.name, &pixels));
            self.note(
                &group.name,
                tr("the group became one picture in PowerPoint"),
            );
            nodes.extend(picture);
            return;
        }
        let inside = self.range(doc, format, members, Some(depth + 1), text, drawing);
        if inside.is_empty() {
            return;
        }
        let mut node = Node::new(group.name.clone(), Content::Group(inside));
        node.opacity = look.opacity;
        set_blend(&mut node, mode);
        nodes.push(node);
    }

    /// Puts everything up to `count` layers into one picture, in place of what
    /// is drawn so far.
    #[allow(clippy::too_many_arguments)]
    fn flatten(
        &mut self,
        doc: &Document,
        format: &Format,
        count: usize,
        name: &str,
        text: &mut TextEngine,
        drawing: &mut Drawing<'_>,
        nodes: &mut Vec<Node>,
    ) {
        if let Some(picture) = flattened(doc, format, count, name, text) {
            drawing.scene.background = None;
            *nodes = vec![picture];
            // Nothing said of what is now in the picture still holds.
            self.changed.truncate(self.noted);
            self.note(
                name,
                tr("everything under it became one picture in PDF, SVG and PowerPoint"),
            );
        }
    }

    /// One layer as an object of the scene.
    fn layer_node(
        &mut self,
        doc: &Document,
        format: &Format,
        layer: &Layer,
        text: &mut TextEngine,
        fonts: &mut Vec<FontFace>,
        used: &mut HashMap<FontId, usize>,
    ) -> Option<Node> {
        let placement = layer.placements.get(&format.id)?;
        let props = layer.props(format.id);
        let shown = outline::bent(layer.kind, &props, placement.rect, placement.scale);
        let (kind, props) = match shown {
            Some(bent) => (LayerKind::Path, bent),
            None => (layer.kind, props),
        };
        let filled_by_picture = pattern_of(doc, &props).is_some() || freeform_of(&props).is_some();
        if tandem_core::threed::shows(props.three_d, kind)
            || filled_by_picture && pattern_needs_picture(kind, &props, placement.rect)
            || kind == LayerKind::Text && reshaped(&props, text)
        {
            return self.pattern_picture(doc, format, layer, &props, text);
        }
        let node = if kind != LayerKind::Text {
            self.shape_node(
                doc,
                &layer.name,
                kind,
                &props,
                placement.rect,
                placement.scale,
            )
        } else if props.is_on_path() {
            self.path_text_node(&layer.name, &props, placement.rect, placement.scale, text)
        } else {
            // A gradient covers the box the words fill, which the layer's own
            // box may be taller or shorter than.
            let drawn = lines_rect(text, layer, format.id)?;
            let scale = placement.scale;
            if !self.powerpoint && oval_gradient(&props, drawn) {
                self.oval_text_node(&layer.name, &props, drawn, scale, text)
            } else {
                let pieces = text.pieces(&props, props.font_size * scale, drawn.w);
                self.text_node(&layer.name, &props, drawn, scale, pieces, text, fonts, used)
            }
        };
        let extras = appearance::extras(kind, &props, placement.rect, placement.scale, text);
        let mut node = with_extras(&layer.name, node, extras, props.opacity)?;
        // The canvas turns a layer about the middle of the box it fills.
        if placement.rotation != 0.0
            && let Some(rect) = layer_rect(text, layer, format.id)
        {
            let (cx, cy) = rect.center();
            let turn = Transform::rotate_about(placement.rotation, cx, cy);
            // Fills that are already transformed keep theirs inside.
            if !node.transform.is_identity() {
                node = Node::new(layer.name.clone(), Content::Group(vec![node]));
            }
            node.transform = turn;
        }
        set_blend(&mut node, props.blend);
        if !props.effects.is_empty() {
            node = self.with_effects(doc, format, layer, &props, Some(node), text)?;
        }
        Some(node)
    }

    /// A layer whose pattern fill the files can only take as pixels.
    fn pattern_picture(
        &mut self,
        doc: &Document,
        format: &Format,
        layer: &Layer,
        props: &Props,
        text: &mut TextEngine,
    ) -> Option<Node> {
        let (width, height) = format.size();
        let (w, h) = (
            (width * PICTURE_SCALE).round() as u32,
            (height * PICTURE_SCALE).round() as u32,
        );
        let view = tiny_skia::Transform::from_scale(PICTURE_SCALE, PICTURE_SCALE);
        let mut pixels = tiny_skia::Pixmap::new(w, h)?;
        render_layer(
            doc,
            layer,
            format.id,
            Part::Shape,
            text,
            &mut pixels.as_mut(),
            view,
        );
        let mut node = picture_node(&layer.name, &pixels);
        let why = if layer.kind == LayerKind::Text && reshaped(props, text) {
            tr("its letter width or weight made it a picture in PDF, SVG and PowerPoint")
        } else if tandem_core::threed::shows(props.three_d, layer.kind) {
            tr("its 3D made it a picture in PDF, SVG and PowerPoint")
        } else if freeform_of(props).is_some() {
            tr("its freeform gradient made it a picture in PDF, SVG and PowerPoint")
        } else {
            tr("its pattern fill made it a picture in PDF, SVG and PowerPoint")
        };
        self.note(&layer.name, why);
        if !props.effects.is_empty() {
            node = self.with_effects(doc, format, layer, props, node, text);
        }
        let mut node = node?;
        set_blend(&mut node, props.blend);
        Some(node)
    }

    /// Text along a path, as the shapes of its letters.
    fn path_text_node(
        &mut self,
        name: &str,
        props: &Props,
        rect: Rect,
        scale: f32,
        text: &mut TextEngine,
    ) -> Option<Node> {
        let size = props.font_size * scale;
        let groups = coloured_on_path(text, props, size, rect);
        let letters = colour_letters_on_path(text, props, size, rect, PICTURE_SCALE);
        if groups.is_empty() && letters.is_empty() {
            return None;
        }
        self.note(
            name,
            tr("its text on a path became shapes in PDF, SVG and PowerPoint"),
        );
        self.letter_shapes(name, props, rect, scale, groups, letters)
    }

    /// Text whose radial gradient is oval, as the shapes of its letters: a
    /// circle is all that PDF and SVG can be told to lay over text.
    fn oval_text_node(
        &mut self,
        name: &str,
        props: &Props,
        drawn: Rect,
        scale: f32,
        text: &mut TextEngine,
    ) -> Option<Node> {
        let size = props.font_size * scale;
        let place = tiny_skia::Transform::from_translate(drawn.x, drawn.y);
        let groups: Vec<_> = (text.coloured_paths(props, size, drawn.w).into_iter())
            .filter_map(|(colour, path)| Some((colour, path.transform(place)?)))
            .collect();
        let mut letters = text.colour_letters(props, size, drawn.w, PICTURE_SCALE);
        for letter in &mut letters {
            letter.place = letter.place.post_concat(place);
        }
        if groups.is_empty() && letters.is_empty() {
            return None;
        }
        self.note(
            name,
            tr("its radial gradient made its text shapes in PDF and SVG"),
        );
        self.letter_shapes(name, props, drawn, scale, groups, letters)
    }

    /// Letters given as shapes and pictures, in page coordinates, painted as
    /// the text of a layer is. `area` is what its gradient covers.
    fn letter_shapes(
        &mut self,
        name: &str,
        props: &Props,
        area: Rect,
        scale: f32,
        groups: Vec<(Option<Rgba>, tiny_skia::Path)>,
        letters: Vec<ColourLetter>,
    ) -> Option<Node> {
        let mut nodes = Vec::new();
        // The outline goes behind the fill, twice as wide, as for other text.
        let width = props.stroke_width * scale;
        let shapes: Vec<_> = groups
            .iter()
            .map(|(colour, path)| (*colour, Shape::Path(path_commands(path, 0.0, 0.0))))
            .collect();
        if width > 0.0 && props.stroke[3] > 0 {
            for (_, shape) in &shapes {
                let mut stroke =
                    Stroke::new(with_opacity(props.stroke, props.opacity), width * 2.0);
                stroke.join = LineJoin::Round;
                nodes.push(Node::new(
                    trf!("{name} outline", name),
                    Content::Shape {
                        shape: shape.clone(),
                        fill: None,
                        even_odd: false,
                        stroke: Some(stroke),
                    },
                ));
            }
        }
        for (colour, shape) in shapes {
            let fill = match colour {
                Some(c) => Some(Fill::Page(Paint::Solid(with_opacity(c, props.opacity)))),
                None => fill_of(props, area),
            };
            if let Some(fill) = fill {
                nodes.push(filled(name, shape, false, fill, area));
            }
        }
        nodes.extend(picture_letters(name, letters, (0.0, 0.0), props.opacity));
        match nodes.len() {
            0 => None,
            1 => nodes.pop().map(|mut node| {
                node.name = name.to_string();
                node
            }),
            _ => Some(Node::new(name, Content::Group(nodes))),
        }
    }

    /// A clipped layer as the pixels its mask lets through.
    fn masked_picture(
        &mut self,
        doc: &Document,
        format: &Format,
        base: &Layer,
        layer: &Layer,
        text: &mut TextEngine,
    ) -> Option<Node> {
        let (width, height) = format.size();
        let (w, h) = (
            (width * PICTURE_SCALE).round() as u32,
            (height * PICTURE_SCALE).round() as u32,
        );
        let view = tiny_skia::Transform::from_scale(PICTURE_SCALE, PICTURE_SCALE);
        let mut mask = tiny_skia::Pixmap::new(w, h)?;
        render_layer(
            doc,
            base,
            format.id,
            Part::Shape,
            text,
            &mut mask.as_mut(),
            view,
        );
        let mut picture = tiny_skia::Pixmap::new(w, h)?;
        let part = Part::Styled;
        render_layer(
            doc,
            layer,
            format.id,
            part,
            text,
            &mut picture.as_mut(),
            view,
        );

        // Keep what the mask lets through.
        let pixels = picture.data_mut().chunks_exact_mut(4);
        for (pixel, m) in pixels.zip(mask.data().chunks_exact(4)) {
            for channel in pixel.iter_mut() {
                *channel = ((u32::from(*channel) * u32::from(m[3]) + 127) / 255) as u8;
            }
        }
        let mut node = picture_node(&layer.name, &picture)?;
        self.note(
            &layer.name,
            tr("became a picture in PDF, SVG and PowerPoint, to clip it as on screen"),
        );
        set_blend(&mut node, layer.props(format.id).blend);
        Some(node)
    }

    /// Adds a layer's effects to `node`, which draws the layer itself. Shadows
    /// and outer glows lie behind, so the layer stays as it is over a picture of
    /// them; other effects are drawn on the layer, which then becomes a picture.
    /// A shadow or glow with a blend mode of its own gets a picture of its own,
    /// which blends with what is under it as on screen.
    fn with_effects(
        &mut self,
        doc: &Document,
        format: &Format,
        layer: &Layer,
        props: &Props,
        node: Option<Node>,
        text: &mut TextEngine,
    ) -> Option<Node> {
        let behind = |e: &Effect| matches!(e, Effect::DropShadow(_) | Effect::OuterGlow(_));
        // A layer that blends mixes with what is under it and not with its own
        // shadow, which has a mode of its own. PowerPoint has no blending, so
        // there is nothing to keep apart for it.
        let apart = !self.powerpoint
            && (props.effects.iter().any(mixes_behind)
                || props.blend != Blend::Normal && props.effects.iter().any(behind));
        let (under, on): (Vec<Effect>, Vec<Effect>) = if apart {
            props.effects.iter().cloned().partition(behind)
        } else if props.effects.iter().all(behind) {
            (props.effects.clone(), Vec::new())
        } else {
            (Vec::new(), props.effects.clone())
        };

        let mut pictures = Vec::new();
        let groups: Vec<Vec<Effect>> = if apart {
            under.into_iter().map(|e| vec![e]).collect()
        } else if under.is_empty() {
            Vec::new()
        } else {
            vec![under]
        };
        for effects in groups {
            let mode = effects.first().filter(|_| apart).and_then(effect_blend);
            let part = Part::effects(props.opacity, props.blend != Blend::Normal);
            let Some(mut picture) = effects_picture(doc, format, layer, effects, part, text) else {
                continue;
            };
            if let Some(mode) = mode {
                set_blend(&mut picture, mode);
            }
            pictures.push(picture);
        }

        let main = if on.is_empty() {
            if !pictures.is_empty() {
                self.note(
                    &layer.name,
                    tr("its shadow or glow is a picture in PDF, SVG and PowerPoint"),
                );
            }
            node
        } else {
            let Some(mut picture) = effects_picture(doc, format, layer, on, Part::Styled, text)
            else {
                return node;
            };
            set_blend(&mut picture, props.blend);
            self.note(
                &layer.name,
                tr("its effects made it a picture in PDF, SVG and PowerPoint"),
            );
            Some(picture)
        };
        if pictures.is_empty() {
            return main;
        }
        pictures.extend(main);
        if pictures.len() == 1 && pictures[0].blend == SceneBlend::Normal {
            return pictures.pop();
        }
        Some(Node::new(layer.name.clone(), Content::Group(pictures)))
    }

    fn note(&mut self, layer: &str, what: &str) {
        let note = trf!("{layer}: {what}", layer, what);
        if !self.changed.contains(&note) {
            self.changed.push(note);
        }
    }

    /// The line around a layer, on its own.
    fn line_node(
        &mut self,
        name: &str,
        props: &Props,
        scale: f32,
        shape: &Shape,
        path: Option<&VectorPath>,
    ) -> Option<Node> {
        let width = props.stroke_width * scale;
        if width <= 0.0 || props.stroke[3] == 0 {
            return None;
        }
        let color = with_opacity(props.stroke, props.opacity);
        let mut stroke = Stroke::new(color, width);
        let mut geometry = shape.clone();
        // `path` is there when the canvas draws the line from a path.
        if let Some(path) = path {
            let line: LineStyle = props.line;
            let dash = line.dash * scale;
            let gap = line.gap * scale;
            stroke.cap = match line.cap {
                Cap::Butt => LineCap::Butt,
                Cap::Round => LineCap::Round,
                Cap::Square => LineCap::Square,
            };
            stroke.join = match line.join {
                Join::Miter => LineJoin::Miter,
                Join::Round => LineJoin::Round,
                Join::Bevel => LineJoin::Bevel,
            };
            geometry = Shape::Path(vector_commands(path));
            // Dashes on a centred line are kept as dashes. Arrows and lines
            // inside or outside a shape have no such setting in the files.
            let plain_enough = line.align == StrokeAlign::Center
                && line.start_arrow.is_none()
                && line.end_arrow.is_none()
                && line.profile == LineProfile::Uniform
                && line.brush == Brush::None;
            if plain_enough {
                if dash > 0.0 {
                    stroke.dash = vec![dash, if gap > 0.0 { gap } else { dash }];
                }
            } else {
                if let Some(expanded) = line.area(path, width, scale) {
                    self.note(
                        name,
                        tr("its line became a shape in PDF, SVG and PowerPoint"),
                    );
                    let expanded = VectorPath::from_bez(&expanded);
                    return Some(Node::new(
                        trf!("{name} line", name),
                        Content::Shape {
                            shape: Shape::Path(vector_commands(&expanded)),
                            fill: Some(color.into()),
                            even_odd: false,
                            stroke: None,
                        },
                    ));
                }
            }
        }
        Some(Node::new(
            trf!("{name} outline", name),
            Content::Shape {
                shape: geometry,
                fill: None,
                even_odd: false,
                stroke: Some(stroke),
            },
        ))
    }

    fn shape_node(
        &mut self,
        doc: &Document,
        name: &str,
        kind: LayerKind,
        props: &Props,
        rect: Rect,
        scale: f32,
    ) -> Option<Node> {
        let Rect { x, y, w, h } = rect;
        let radius = props.corner_radius * scale;
        let mut even_odd = false;
        let mut line_path = None;
        let shape = match kind {
            LayerKind::Path => {
                let placed = outline::place(props.outline.as_ref()?, rect);
                even_odd = outline::even_odd(&placed);
                let shape = Shape::Path(vector_commands(&placed));
                line_path = Some(placed);
                shape
            }
            // `scene` draws these as part of the picture they make.
            LayerKind::Adjustment => return None,
            _ if w <= 0.0 || h <= 0.0 => return None,
            LayerKind::Ellipse => Shape::Ellipse {
                cx: x + w / 2.0,
                cy: y + h / 2.0,
                rx: w / 2.0,
                ry: h / 2.0,
            },
            LayerKind::Rect | LayerKind::Image | LayerKind::Text => {
                Shape::Rect { x, y, w, h, radius }
            }
        };
        if kind != LayerKind::Path && props.line != LineStyle::default() {
            line_path = Some(outline::shape_in(kind, rect, radius));
        }
        let line = self.line_node(name, props, scale, &shape, line_path.as_ref());

        let asset = props.asset.and_then(|id| doc.asset(id));
        let inside = if let (LayerKind::Image, Some(asset)) = (kind, asset) {
            let (data, at) = if photo::is_plain(props) {
                let data = match self.images.get(&asset.id) {
                    Some(data) => data.clone(),
                    None => {
                        let data = image_data(asset)?;
                        self.images.insert(asset.id, data.clone());
                        data
                    }
                };
                // Cover the box, cropping what does not fit.
                let (iw, ih) = (asset.width() as f32, asset.height() as f32);
                let cover = (w / iw).max(h / ih);
                let (cw, ch) = (iw * cover, ih * cover);
                (
                    data,
                    Rect::new(x + (w - cw) / 2.0, y + (h - ch) / 2.0, cw, ch),
                )
            } else {
                // The processed picture fills the box exactly.
                (edited_data(asset, props, w, h)?, rect)
            };
            let mut image = Node::new(
                name,
                Content::Image(ImageBox {
                    data,
                    x: at.x,
                    y: at.y,
                    w: at.w,
                    h: at.h,
                }),
            );
            image.clip = Some(shape.clone());
            image.opacity = props.opacity;
            Some(image)
        } else if let Some(tile) = pattern_of(doc, props) {
            // The tiles as one picture, cut to the shape, which stays a shape.
            let factor = PICTURE_SCALE.min(4096.0 / w.max(h));
            let tiles = pattern_tiles(doc, tile, rect, scale, factor)?;
            let (tw, th) = (tiles.width(), tiles.height());
            let raster = Raster::from_premultiplied_rgba8(tw, th, tiles.take()).ok()?;
            let data = ImageData::Pixels(Arc::new(raster));
            let mut image = Node::new(name, Content::Image(ImageBox { data, x, y, w, h }));
            image.clip = Some(shape.clone());
            image.opacity = props.opacity;
            Some(image)
        } else if let Some(fill) = freeform_of(props) {
            let factor = PICTURE_SCALE.min(4096.0 / w.max(h));
            let colours = freeform_picture(fill, rect, factor)?;
            let (cw, ch) = (colours.width(), colours.height());
            let raster = Raster::from_premultiplied_rgba8(cw, ch, colours.take()).ok()?;
            let data = ImageData::Pixels(Arc::new(raster));
            let mut image = Node::new(name, Content::Image(ImageBox { data, x, y, w, h }));
            image.clip = Some(shape.clone());
            image.opacity = props.opacity;
            Some(image)
        } else {
            fill_of(props, rect).map(|fill| filled(name, shape.clone(), even_odd, fill, rect))
        };

        match (inside, line) {
            (None, None) => None,
            (Some(mut node), None) | (None, Some(mut node)) => {
                node.name = name.to_string();
                Some(node)
            }
            (Some(mut inside), Some(line)) => {
                // One object with a fill and a line, where the file can say so.
                if inside.transform.is_identity()
                    && let Content::Shape {
                        shape: filled_shape,
                        stroke,
                        ..
                    } = &mut inside.content
                    && let Content::Shape {
                        shape: line_shape,
                        stroke: Some(line_stroke),
                        ..
                    } = &line.content
                    && filled_shape == line_shape
                {
                    *stroke = Some(line_stroke.clone());
                    return Some(inside);
                }
                Some(Node::new(name, Content::Group(vec![inside, line])))
            }
        }
    }

    fn font(
        &mut self,
        id: FontId,
        text: &TextEngine,
        fonts: &mut Vec<FontFace>,
        used: &mut HashMap<FontId, usize>,
    ) -> Option<usize> {
        if let Some(index) = used.get(&id) {
            return Some(*index);
        }
        let face = self
            .fonts
            .entry(id)
            .or_insert_with(|| {
                text.font_file(id).map(|f| FontFace {
                    family: f.family,
                    weight: f.weight,
                    italic: f.italic,
                    data: Arc::new(f.data),
                    index: f.index,
                })
            })
            .clone()?;
        fonts.push(face);
        used.insert(id, fonts.len() - 1);
        Some(fonts.len() - 1)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_node(
        &mut self,
        name: &str,
        props: &Props,
        rect: Rect,
        scale: f32,
        pieces: Vec<TextPiece>,
        text: &mut TextEngine,
        fonts: &mut Vec<FontFace>,
        used: &mut HashMap<FontId, usize>,
    ) -> Option<Node> {
        let fill = match fill_of(props, rect) {
            Some(Fill::Page(paint)) => paint,
            // Text can't be stretched into the box's space, so the circle is
            // sized to the box as a whole.
            Some(Fill::Unit(Paint::Radial {
                center,
                radius,
                stops,
            })) => {
                self.note(name, tr("its radial gradient is round in PowerPoint"));
                Paint::Radial {
                    center: (rect.x + center.0 * rect.w, rect.y + center.1 * rect.h),
                    radius: radius * (rect.w * rect.h).sqrt(),
                    stops,
                }
            }
            _ => Paint::Solid([0, 0, 0, 0]),
        };
        let outline_width = props.stroke_width * scale;
        let align = match props.align {
            TextAlign::Left => Align::Left,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::Right,
        };
        // The canvas draws the outline first, twice as wide, then the fill
        // over it, so each is its own object here too.
        let mut passes = Vec::new();
        if outline_width > 0.0 && props.stroke[3] > 0 {
            let mut stroke = Stroke::new(
                with_opacity(props.stroke, props.opacity),
                outline_width * 2.0,
            );
            stroke.join = LineJoin::Round;
            let clear = Paint::Solid([0, 0, 0, 0]);
            passes.push((trf!("{name} outline", name), clear, Some(stroke)));
        }
        passes.push((name.to_string(), fill, None));

        let mut nodes = Vec::new();
        for (label, pass, stroke) in passes {
            let mut runs = Vec::new();
            // PowerPoint shows emoji with its own font. PDF and SVG would
            // need the whole of it, so they are given pictures.
            let keep_emoji = self.powerpoint;
            for piece in pieces.iter().filter(|p| !p.picture || keep_emoji) {
                // A word with a colour of its own keeps it, except in the
                // outline pass, which has no fill.
                let paint = match piece.color {
                    Some(c) if stroke.is_none() => Paint::Solid(with_opacity(c, props.opacity)),
                    _ => pass.clone(),
                };
                // PowerPoint is given whole lines and orders them itself.
                let shapes = piece.outline.as_ref();
                if let Some(path) = shapes.filter(|_| !(piece.turned && self.powerpoint)) {
                    let why = if props.is_warped() {
                        tr("its warped text became shapes in PDF, SVG and PowerPoint")
                    } else if piece.turned {
                        tr("its right-to-left punctuation became shapes in PDF and SVG")
                    } else {
                        tr("its variable font became shapes in PDF, SVG and PowerPoint")
                    };
                    self.note(name, why);
                    nodes.push(Node::new(
                        label.clone(),
                        Content::Shape {
                            shape: Shape::Path(path_commands(path, rect.x, rect.y)),
                            fill: Some(paint.clone()),
                            even_odd: false,
                            stroke: stroke.clone(),
                        },
                    ));
                    continue;
                }
                let Some(font) = self.font(piece.font, text, fonts, used) else {
                    continue;
                };
                let baseline = rect.y + piece.baseline;
                let run = TextRun {
                    text: piece.text.clone(),
                    x: rect.x + piece.x,
                    y: baseline,
                    width: Some(piece.width),
                    font,
                    size: piece.size,
                    fill: paint.clone(),
                    stroke: stroke.clone(),
                    letter_spacing: props.tracking / 1000.0 * piece.size,
                    underline: piece.underline,
                    strikethrough: piece.strikethrough,
                };
                if piece.fake_italic {
                    let slant = FAKE_ITALIC_DEGREES.to_radians().tan();
                    let run = TextRun {
                        fill: unslant(run.fill.clone(), slant, baseline),
                        ..run
                    };
                    let mut node = Node::new(
                        label.clone(),
                        Content::Text(Text {
                            align,
                            runs: vec![run],
                        }),
                    );
                    node.transform = Transform([1.0, 0.0, -slant, 1.0, slant * baseline, 0.0]);
                    nodes.push(node);
                } else {
                    runs.push(run);
                }
            }
            if !runs.is_empty() {
                nodes.push(Node::new(label, Content::Text(Text { align, runs })));
            }
        }
        // Emoji left out above follow as pictures, as do those of text that
        // went out whole as shapes.
        let lined = pieces.iter().any(|p| p.underline || p.strikethrough);
        let whole = props.is_warped() || lined && pieces.iter().all(|p| p.outline.is_some());
        if whole || !self.powerpoint && pieces.iter().any(|p| p.picture) {
            let size = props.font_size * scale;
            let letters = text.colour_letters(props, size, rect.w, PICTURE_SCALE);
            nodes.extend(picture_letters(
                name,
                letters,
                (rect.x, rect.y),
                props.opacity,
            ));
        }
        match nodes.len() {
            0 => None,
            1 => nodes.pop().map(|mut node| {
                node.name = name.to_string();
                node
            }),
            _ => Some(Node::new(name, Content::Group(nodes))),
        }
    }
}

#[cfg(test)]
mod tests {
    use design_export::{PdfSettings, Severity, SvgSettings, to_pdf, to_svg};

    use super::*;
    use crate::sample;
    use tandem_core::Scope;

    #[test]
    fn the_sample_design_loses_nothing_in_pdf_or_svg() {
        let doc = sample::document();
        let mut text = TextEngine::bundled_only();
        let mut builder = SceneBuilder::default();
        for format in &doc.formats {
            let scene = builder.scene(&doc, format, &mut text);
            assert!(!scene.nodes.is_empty());
            let pdf = to_pdf(&[&scene], "Sample", &PdfSettings::default()).unwrap();
            let svg = to_svg(&scene, &SvgSettings::default()).unwrap();
            for note in pdf.notes.iter().chain(&svg.notes) {
                assert!(note.severity != Severity::Lost, "{}", note.message);
            }
        }
    }

    #[test]
    fn a_glow_keeps_the_way_it_blends_with_what_is_under_it() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let glow = Effect::OuterGlow(Default::default());
        let shadow = Effect::DropShadow(Default::default());
        let stroke = Effect::Stroke(Default::default());
        let mut text = TextEngine::bundled_only();
        let blends = |doc: &Document, text: &mut TextEngine| {
            let format = doc.formats[0].clone();
            let scene = SceneBuilder::default().scene(doc, &format, text);
            match &scene.nodes[0].content {
                Content::Group(parts) => parts.iter().map(|n| n.blend).collect(),
                _ => vec![scene.nodes[0].blend],
            }
        };
        let props = Props {
            effects: vec![shadow.clone()],
            ..Props::default()
        };
        let id = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(100.0, 100.0, 300.0, 200.0),
            props,
        );
        // A black shadow looks the same either way: one picture under the shape.
        use SceneBlend::{Multiply, Normal, Screen};
        assert_eq!(blends(&doc, &mut text), [Normal, Normal]);
        doc.layer_mut(id).unwrap().shared.effects = vec![shadow.clone(), glow.clone()];
        assert_eq!(blends(&doc, &mut text), [Multiply, Screen, Normal]);
        // With a line around it, the shape is a picture and the glow stays apart.
        doc.layer_mut(id).unwrap().shared.effects = vec![glow, stroke];
        assert_eq!(blends(&doc, &mut text), [Screen, Normal]);
    }

    #[test]
    fn a_layer_that_blends_leaves_its_shadow_to_blend_on_its_own() {
        let mut doc = Document::new_social();
        let home = doc.formats[0].clone();
        let mut text = TextEngine::bundled_only();
        let shaped = Props {
            blend: Blend::Difference,
            effects: vec![Effect::DropShadow(Default::default())],
            ..Props::default()
        };
        let area = Rect::new(100.0, 100.0, 300.0, 200.0);
        doc.add_layer(LayerKind::Rect, home.id, area, shaped);
        let scene = SceneBuilder::default().scene(&doc, &home, &mut text);
        let Content::Group(parts) = &scene.nodes[0].content else {
            panic!("the shadow and the shape are two objects");
        };
        // The two are not blended together as one object.
        assert_eq!(scene.nodes[0].blend, SceneBlend::Normal);
        let blends: Vec<SceneBlend> = parts.iter().map(|n| n.blend).collect();
        assert_eq!(blends, [SceneBlend::Multiply, SceneBlend::Difference]);
    }

    #[test]
    fn a_photo_goes_into_the_files_without_what_it_says() {
        let picture = tiny_skia::Pixmap::new(40, 20).unwrap();
        let raster = Raster::from_premultiplied_rgba8(40, 20, picture.data().to_vec()).unwrap();
        let as_jpeg = design_export::ImageSettings {
            format: design_export::ImageFormat::Jpeg,
            ..Default::default()
        };
        let mut photo = design_export::encode_image(&raster, &as_jpeg)
            .unwrap()
            .bytes;
        // An EXIF segment, where phones write where a photo was taken.
        photo.splice(2..2, *b"\xFF\xE1\x00\x0EExif\0\0secret");
        let mut editor =
            crate::editor::Editor::new(Document::new_social(), TextEngine::bundled_only());
        editor.add_image("photo.jpg", photo, None).unwrap();
        let format = &editor.doc.formats[0].clone();
        let scene = SceneBuilder::default().scene(&editor.doc, format, &mut editor.text);
        let Content::Image(image) = &scene.nodes[0].content else {
            panic!("expected a picture");
        };
        let ImageData::Jpeg(data) = &image.data else {
            panic!("expected the file itself");
        };
        assert!(!data.windows(6).any(|w| w == b"secret"));
    }

    #[test]
    fn a_cropped_picture_reaches_the_files_as_it_looks() {
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 40, 20);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[90u8; 40 * 20 * 4])
                .unwrap();
        }
        let mut editor =
            crate::editor::Editor::new(Document::new_social(), TextEngine::bundled_only());
        let id = editor.add_image("photo.png", png, None).unwrap();
        editor.image_op(crate::image_edits::ImageOp::Invert);
        let format = &editor.doc.formats[0].clone();
        let scene = SceneBuilder::default().scene(&editor.doc, format, &mut editor.text);
        let placed = editor.doc.layer(id).unwrap().placements[&format.id].rect;
        let Content::Image(image) = &scene.nodes[0].content else {
            panic!("expected a picture");
        };
        assert!(matches!(image.data, ImageData::Pixels(_)));
        assert_eq!((image.w, image.h), (placed.w, placed.h));
    }

    #[test]
    fn a_pattern_fill_keeps_a_shape_a_shape_and_makes_text_a_picture() {
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 4, 4);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[200u8; 4 * 4 * 4]).unwrap();
        }
        let mut doc = Document::new_social();
        let format = doc.formats[0].clone();
        let asset = doc.add_asset(Asset::decode("tile.png", png).unwrap());
        let props = Props {
            fill_style: FillStyle::Pattern(PatternFill::new(asset)),
            text: "Sale".into(),
            ..Props::default()
        };
        let area = Rect::new(100.0, 100.0, 400.0, 200.0);
        doc.add_layer(LayerKind::Ellipse, format.id, area, props.clone());
        doc.add_layer(LayerKind::Text, format.id, area, props);
        let mut text = TextEngine::bundled_only();
        let scene = SceneBuilder::default().scene(&doc, &format, &mut text);
        for node in &scene.nodes {
            assert!(matches!(node.content, Content::Image(_)), "{}", node.name);
        }
        assert!(matches!(scene.nodes[0].clip, Some(Shape::Ellipse { .. })));
        assert!(scene.nodes[1].clip.is_none());
        assert!(to_svg(&scene, &SvgSettings::default()).is_ok());
        assert!(to_pdf(&[&scene], "Test", &PdfSettings::default()).is_ok());
    }

    #[test]
    fn a_freeform_gradient_is_a_picture_cut_to_its_shape() {
        let mut doc = Document::new_social();
        let format = doc.formats[0].clone();
        let colour = tandem_core::Color;
        let fill = Freeform::between(colour([255, 0, 0, 255]), colour([0, 0, 255, 255]));
        let props = Props {
            fill_style: FillStyle::Freeform(fill),
            text: "Sale".into(),
            ..Props::default()
        };
        let area = Rect::new(100.0, 100.0, 400.0, 200.0);
        doc.add_layer(LayerKind::Ellipse, format.id, area, props.clone());
        doc.add_layer(LayerKind::Text, format.id, area, props);
        let mut text = TextEngine::bundled_only();
        let scene = SceneBuilder::default().scene(&doc, &format, &mut text);
        for node in &scene.nodes {
            assert!(matches!(node.content, Content::Image(_)), "{}", node.name);
        }
        assert!(matches!(scene.nodes[0].clip, Some(Shape::Ellipse { .. })));
        assert!(to_svg(&scene, &SvgSettings::default()).is_ok());
        assert!(to_pdf(&[&scene], "Test", &PdfSettings::default()).is_ok());
    }

    #[test]
    fn shadows_go_behind_and_other_effects_become_pictures() {
        let mut doc = sample::document();
        let mut text = TextEngine::bundled_only();
        let format = doc.formats[0].clone();
        let at = doc
            .layers
            .iter()
            .position(|l| l.kind == LayerKind::Text)
            .unwrap();
        let name = doc.layers[at].name.clone();
        let node = |doc: &Document, text: &mut TextEngine| {
            let scene = SceneBuilder::default().scene(doc, &format, text);
            let found = scene.nodes.iter().find(|n| n.name == name).unwrap().clone();
            assert!(to_svg(&scene, &SvgSettings::default()).is_ok());
            assert!(to_pdf(&[&scene], "Test", &PdfSettings::default()).is_ok());
            found
        };

        doc.layers[at].shared.effects = vec![Effect::DropShadow(Default::default())];
        let Content::Group(parts) = node(&doc, &mut text).content else {
            panic!("expected a shadow and the words");
        };
        assert!(matches!(parts[0].content, Content::Image(_)));
        assert!(!matches!(parts[1].content, Content::Image(_)));

        doc.layers[at].shared.effects = vec![Effect::InnerShadow(Default::default())];
        assert!(matches!(node(&doc, &mut text).content, Content::Image(_)));
    }

    #[test]
    fn gradients_paths_and_line_styles_reach_the_files() {
        let mut doc = sample::document();
        let mut text = TextEngine::bundled_only();
        let ramp = |kind| {
            FillStyle::Gradient(Gradient {
                kind,
                stops: vec![
                    tandem_core::Stop {
                        offset: 0.0,
                        color: tandem_core::Color([255, 0, 0, 255]),
                    },
                    tandem_core::Stop {
                        offset: 1.0,
                        color: tandem_core::Color([0, 0, 255, 255]),
                    },
                ],
                spread: Default::default(),
            })
        };
        let point = tandem_core::vector_tools::Point::new;
        for layer in &mut doc.layers {
            match layer.name.as_str() {
                // A round glow, and a wide ellipse and rounded box whose
                // circles the canvas stretches.
                "Glow" | "Coffee" | "Cup" => {
                    layer.shared.fill_style = ramp(GradientKind::Radial {
                        center: point(0.5, 0.5),
                        radius: 0.6,
                    });
                }
                "Button" | "Headline" => {
                    layer.shared.fill_style = ramp(GradientKind::Linear {
                        from: point(0.0, 0.0),
                        to: point(1.0, 1.0),
                    });
                }
                "Handle" => {
                    layer.shared.stroke = [255, 255, 255, 255];
                    layer.shared.stroke_width = 12.0;
                    layer.shared.line.align = StrokeAlign::Outside;
                }
                "Cup rim" => {
                    layer.shared.stroke = [255, 255, 0, 255];
                    layer.shared.stroke_width = 6.0;
                    layer.shared.line.dash = 14.0;
                }
                "Steam left" => {
                    layer.kind = LayerKind::Path;
                    let star = tandem_core::vector_tools::shapes::Shape::Star {
                        center: point(0.5, 0.5),
                        outer: 0.5,
                        inner: 0.22,
                        points: 5,
                        rotation_deg: 0.0,
                        corner_radius: 0.0,
                    };
                    layer.shared.outline = Some(star.to_path());
                }
                _ => {}
            }
        }
        for layer in &mut doc.layers {
            let angle = match layer.name.as_str() {
                "Headline" => -8.0,
                "Button" | "Button label" => 12.0,
                "Coffee" => 25.0,
                "Steam left" => 45.0,
                _ => continue,
            };
            for placement in layer.placements.values_mut() {
                placement.rotation = angle;
            }
        }
        let mut builder = SceneBuilder::default();
        for format in &doc.formats {
            let scene = builder.scene(&doc, format, &mut text);
            assert!(scene.nodes.iter().any(|n| n.name == "Steam left"));
            let pdf = to_pdf(&[&scene], "Sample", &PdfSettings::default()).unwrap();
            let svg = to_svg(&scene, &SvgSettings::default()).unwrap();
            for note in pdf.notes.iter().chain(&svg.notes) {
                assert!(note.severity != Severity::Lost, "{}", note.message);
            }
            let svg = svg.text;
            assert!(svg.contains("linearGradient") && svg.contains("radialGradient"));
            assert!(svg.contains("stroke-dasharray"));
        }
        assert_eq!(
            builder.changed,
            ["Handle: its line became a shape in PDF, SVG and PowerPoint"]
        );
    }

    #[test]
    fn clipping_masks_and_text_on_a_path_reach_the_files() {
        let mut doc = sample::document();
        let mut text = TextEngine::bundled_only();
        let id =
            |doc: &Document, name: &str| doc.layers.iter().find(|l| l.name == name).unwrap().id;
        for layer in &mut doc.layers {
            match layer.name.as_str() {
                // Two layers inside the cup, one of them blending with it.
                "Cup rim" | "Coffee" => layer.clipped = true,
                // A line on the mask, which only pixels can follow.
                "Button" => {
                    layer.shared.stroke = [255, 255, 255, 255];
                    layer.shared.stroke_width = 6.0;
                }
                "Button label" => {
                    layer.clipped = true;
                    layer.shared.font_size = 90.0;
                }
                _ => {}
            }
            if layer.name == "Coffee" {
                layer.shared.blend = Blend::Multiply;
            }
        }
        let headline = id(&doc, "Headline");
        let circle = tandem_core::vector_tools::shapes::Shape::Ellipse {
            rect: tandem_core::vector_tools::kurbo::Rect::new(0.0, 0.0, 1.0, 1.0),
        };
        for layer in &mut doc.layers {
            if layer.id == headline {
                layer.shared.on_path.path = circle.to_path();
                layer.shared.font_size = 64.0;
                for placement in layer.placements.values_mut() {
                    placement.rect = Rect::new(240.0, 120.0, 600.0, 420.0);
                }
            }
        }
        let mut builder = SceneBuilder::default();
        for format in &doc.formats {
            let scene = builder.scene(&doc, format, &mut text);
            let clip = scene.nodes.iter().filter(|n| n.clip.is_some()).count();
            assert_eq!(clip, 2, "the rim and the blending coffee");
            let pdf = to_pdf(&[&scene], "Sample", &PdfSettings::default()).unwrap();
            let svg = to_svg(&scene, &SvgSettings::default()).unwrap();
            for note in pdf.notes.iter().chain(&svg.notes) {
                assert!(note.severity != Severity::Lost, "{}", note.message);
            }
        }
        assert_eq!(
            builder.changed,
            [
                "Headline: its text on a path became shapes in PDF, SVG and PowerPoint",
                "Button label: became a picture in PDF, SVG and PowerPoint, to clip it as on screen",
            ]
        );
    }

    #[test]
    fn an_oval_gradient_on_text_goes_out_as_shapes_but_not_to_powerpoint() {
        use tandem_core::vector_tools::paint::{Color, Stop};

        let mut doc = Document::new_social();
        let home = doc.formats[0].clone();
        let stop = |offset, red| Stop {
            offset,
            color: Color([red, 0, 0, 255]),
        };
        let words = Props {
            text: "Oval".into(),
            font_size: 100.0,
            fill_style: FillStyle::Gradient(Gradient {
                kind: GradientKind::Radial {
                    center: tandem_core::vector_tools::Point::new(0.5, 0.5),
                    radius: 0.5,
                },
                stops: vec![stop(0.0, 255), stop(1.0, 0)],
                spread: Default::default(),
            }),
            ..Props::default()
        };
        // A square box of one line of words: the words' box is what counts.
        let area = Rect::new(0.0, 0.0, 600.0, 600.0);
        doc.add_layer(LayerKind::Text, home.id, area, words);
        let mut text = TextEngine::bundled_only();
        let has_text = |builder: &mut SceneBuilder, text: &mut TextEngine| {
            fn any(nodes: &[Node]) -> bool {
                nodes.iter().any(|node| match &node.content {
                    Content::Text(_) => true,
                    Content::Group(inside) => any(inside),
                    _ => false,
                })
            }
            any(&builder.scene(&doc, &home, text).nodes)
        };
        assert!(!has_text(&mut SceneBuilder::default(), &mut text));
        assert!(has_text(&mut SceneBuilder::for_powerpoint(), &mut text));
    }

    #[test]
    fn a_blend_mode_the_files_lack_makes_a_picture_and_says_only_that() {
        let mut doc = Document::new_social();
        let home = doc.formats[0].clone();
        let mut text = TextEngine::bundled_only();
        let area = Rect::new(100.0, 100.0, 300.0, 200.0);
        let boxed = Props {
            effects: vec![Effect::Stroke(Default::default())],
            ..Props::default()
        };
        doc.add_layer(LayerKind::Rect, home.id, area, boxed);
        let over = doc.add_layer(LayerKind::Rect, home.id, area, Props::default());
        doc.add_layer(LayerKind::Rect, home.id, area, Props::default());
        assert_eq!(made_a_picture(&doc, &home, false), None);

        // Multiply is a mode PDF has; Linear Burn is one it lacks.
        doc.layer_mut(over).unwrap().shared.blend = Blend::Multiply;
        assert_eq!(made_a_picture(&doc, &home, false), None);
        let name = doc.layer_mut(over).unwrap().name.clone();
        assert_eq!(made_a_picture(&doc, &home, true), Some(name.as_str()));
        doc.layer_mut(over).unwrap().shared.blend = Blend::LinearBurn;
        assert_eq!(made_a_picture(&doc, &home, false), Some(name.as_str()));

        let mut builder = SceneBuilder::default();
        let scene = builder.scene(&doc, &home, &mut text);
        // One picture up to it, and the layer over it as it was.
        assert_eq!(scene.nodes.len(), 2);
        assert!(matches!(scene.nodes[0].content, Content::Image(_)));
        // The line under it made a picture too, which no longer matters.
        assert_eq!(
            builder.changed,
            [format!(
                "{name}: everything under it became one picture in PDF, SVG and PowerPoint"
            )]
        );
    }

    #[test]
    fn a_faded_group_that_lets_blending_through_makes_a_picture() {
        let mut doc = Document::new_social();
        let home = doc.formats[0].clone();
        let mut text = TextEngine::bundled_only();
        let area = Rect::new(100.0, 100.0, 300.0, 200.0);
        let multiply = Props {
            blend: Blend::Multiply,
            ..Props::default()
        };
        let a = doc.add_layer(LayerKind::Rect, home.id, area, multiply);
        let b = doc.add_layer(LayerKind::Rect, home.id, area, Props::default());
        let group = doc.group_layers(&[a, b]).unwrap();
        let mut look = |doc: &mut Document, mode| {
            doc.set_group_look(group, home.id, Scope::All, Some(0.5), Some(mode))
                .unwrap();
            let name = made_a_picture(doc, &home, false).map(str::to_string);
            let scene = SceneBuilder::default().scene(doc, &home, &mut text);
            (
                name.is_some(),
                matches!(scene.nodes[0].content, Content::Image(_)),
            )
        };
        assert_eq!(look(&mut doc, GroupBlend::PassThrough), (true, true));
        // A group that blends as one keeps its layers to itself, as files do.
        let normal = GroupBlend::Mode(Blend::Normal);
        assert_eq!(look(&mut doc, normal), (false, false));
        let lacked = GroupBlend::Mode(Blend::LinearBurn);
        assert_eq!(look(&mut doc, lacked), (true, true));
    }
}
