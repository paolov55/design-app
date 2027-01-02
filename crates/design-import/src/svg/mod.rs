//! SVG, written to keep what design tools put in the file: groups as layers,
//! their names, live text and editable shapes.

mod filter;
pub(crate) mod geometry;
mod image;
mod marker;
mod paint;
mod pattern;
mod style;
mod text;
mod units;

use crate::ImportOptions;
use crate::error::{ImportError, Result};
use crate::report::{At, Report};
use crate::types::*;
use roxmltree::Node;
use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Read;
use style::{PaintRef, Style};
use tandem_i18n::{noop, tr, trf};
use units::{Axis, Viewport, length};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const INKSCAPE_NS: &str = "http://www.inkscape.org/namespaces/inkscape";
const SODIPODI_NS: &str = "http://sodipodi.sourceforge.net/DTD/sodipodi-0.0.dtd";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

/// Deepest nesting of groups and `<use>` references.
const MAX_DEPTH: usize = 100;
/// Deepest element nesting the XML may have before it is parsed at all.
const MAX_XML_DEPTH: usize = 256;

pub(crate) fn looks_like_svg(data: &[u8]) -> bool {
    let head = &data[..data.len().min(64 * 1024)];
    let text = decode_text(head);
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    trimmed.starts_with('<') && (trimmed.contains("<svg") || trimmed.contains("<svg:svg"))
}

/// UTF-8, or UTF-16 when there is a byte-order mark.
fn decode_text(data: &[u8]) -> Cow<'_, str> {
    let utf16 = |le: bool| {
        let units: Vec<u16> = data[2..]
            .chunks_exact(2)
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        Cow::Owned(String::from_utf16_lossy(&units))
    };
    match data {
        [0xFF, 0xFE, ..] => utf16(true),
        [0xFE, 0xFF, ..] => utf16(false),
        _ => String::from_utf8_lossy(data),
    }
}

/// Rough upper bound on element nesting. The XML parser recurses once per
/// level, so a hostile file could otherwise overflow the stack.
pub(crate) fn xml_depth(text: &str) -> usize {
    let b = text.as_bytes();
    let (mut depth, mut max, mut i) = (0usize, 0usize, 0usize);
    let find =
        |from: usize, needle: &str| text[from..].find(needle).map(|p| from + p + needle.len());
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &b[i..];
        if rest.starts_with(b"<!--") {
            i = find(i + 4, "-->").unwrap_or(b.len());
        } else if rest.starts_with(b"<![CDATA[") {
            i = find(i + 9, "]]>").unwrap_or(b.len());
        } else if rest.starts_with(b"<?") {
            i = find(i + 2, "?>").unwrap_or(b.len());
        } else if rest.starts_with(b"<!") {
            i += 2;
        } else if rest.starts_with(b"</") {
            depth = depth.saturating_sub(1);
            i += 2;
        } else {
            // A start tag: find its end, skipping quoted attribute values.
            let mut j = i + 1;
            let mut quote = 0u8;
            while j < b.len() {
                match b[j] {
                    c if quote != 0 => {
                        if c == quote {
                            quote = 0;
                        }
                    }
                    c @ (b'"' | b'\'') => quote = c,
                    b'>' => break,
                    _ => {}
                }
                j += 1;
            }
            if j < b.len() && b[j - 1] != b'/' {
                depth += 1;
                max = max.max(depth);
            }
            i = j + 1;
        }
    }
    max
}

pub(super) fn href<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    // `attribute("href")` would also match `xlink:href`, and plain `href` wins.
    node.attributes()
        .find(|a| a.name() == "href" && a.namespace().is_none())
        .map(|a| a.value())
        .or_else(|| node.attribute((XLINK_NS, "href")))
}

pub(super) fn parse_transform(value: &str) -> Option<Transform> {
    let t: svgtypes::Transform = value.parse().ok()?;
    let t = Transform {
        a: t.a,
        b: t.b,
        c: t.c,
        d: t.d,
        e: t.e,
        f: t.f,
    };
    t.is_finite().then_some(t)
}

/// Maps `view_box` into `port` following `preserveAspectRatio`.
pub(super) fn viewbox_transform(view_box: Rect, aspect: Option<&str>, port: Rect) -> Transform {
    let aspect = aspect.unwrap_or("xMidYMid meet").trim();
    let aspect = aspect.strip_prefix("defer ").unwrap_or(aspect);
    let mut sx = port.width / view_box.width;
    let mut sy = port.height / view_box.height;
    let (mut ax, mut ay) = (0.0, 0.0);
    if !aspect.starts_with("none") {
        let s = if aspect.ends_with("slice") {
            sx.max(sy)
        } else {
            sx.min(sy)
        };
        (sx, sy) = (s, s);
        let factor = |min: &str, max: &str| {
            if aspect.contains(min) {
                0.0
            } else if aspect.contains(max) {
                1.0
            } else {
                0.5
            }
        };
        ax = factor("xMin", "xMax") * (port.width - view_box.width * s);
        ay = factor("YMin", "YMax") * (port.height - view_box.height * s);
    }
    Transform {
        a: sx,
        b: 0.0,
        c: 0.0,
        d: sy,
        e: port.x + ax - view_box.x * sx,
        f: port.y + ay - view_box.y * sy,
    }
}

/// The point named by `transform-origin`, which may use keywords.
fn transform_origin(value: &str, viewport: Viewport, font_size: f64) -> (f64, f64) {
    let mut parts: Vec<&str> = value.split_whitespace().take(2).collect();
    // "top left" means the same as "left top".
    if parts
        .first()
        .is_some_and(|p| matches!(*p, "top" | "bottom"))
        || parts.get(1).is_some_and(|p| matches!(*p, "left" | "right"))
    {
        parts.reverse();
        if parts.len() == 1 {
            parts.insert(0, "center");
        }
    } else if parts.len() == 1 {
        parts.push("center");
    }
    let one = |i: usize, axis| {
        let v = parts.get(i).copied().unwrap_or("0");
        let v = match v {
            "left" | "top" => "0",
            "center" => "50%",
            "right" | "bottom" => "100%",
            other => other,
        };
        length(v, axis, viewport, font_size).unwrap_or(0.0)
    };
    (one(0, Axis::X), one(1, Axis::Y))
}

fn view_box(node: Node<'_, '_>) -> Option<Rect> {
    let v: svgtypes::ViewBox = node.attribute("viewBox")?.parse().ok()?;
    (v.w > 0.0 && v.h > 0.0).then(|| Rect::new(v.x, v.y, v.w, v.h))
}

/// Turns Illustrator's and Figma's `_x20_` / `_x5F_` escapes back into text.
fn decode_id(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    let mut rest = id;
    while let Some(start) = rest.find("_x") {
        let after = &rest[start + 2..];
        let decoded = after
            .find('_')
            .filter(|n| (2..=6).contains(n))
            .and_then(|n| {
                let code = u32::from_str_radix(&after[..n], 16).ok()?;
                Some((char::from_u32(code)?, n))
            });
        match decoded {
            Some((c, n)) => {
                out.push_str(&rest[..start]);
                out.push(c);
                rest = &after[n + 1..];
            }
            None => {
                out.push_str(&rest[..start + 2]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The name the designer gave the element, or an empty string.
fn given_name(node: Node<'_, '_>) -> String {
    node.attribute((INKSCAPE_NS, "label"))
        .or_else(|| node.attribute("data-name"))
        .or_else(|| node.attribute((SODIPODI_NS, "label")))
        .map(str::to_string)
        .or_else(|| node.attribute("id").map(decode_id))
        .or_else(|| {
            node.children()
                .find(|c| c.tag_name().name() == "title")
                .and_then(|t| t.text())
                .map(|t| t.trim().chars().take(100).collect())
        })
        .unwrap_or_default()
}

pub(super) fn blank_layer(id: u32, name: String) -> Layer {
    Layer {
        id,
        name,
        visible: true,
        opacity: 1.0,
        blend_mode: BlendMode::Normal,
        locked: false,
        clipped: false,
        transform: Transform::IDENTITY,
        bounds: None,
        mask: None,
        soft_mask: None,
        blur: 0.0,
        clip: None,
        preview: None,
        style: None,
        kind: LayerKind::Group(Group {
            children: Vec::new(),
            artboard: None,
            pass_through: false,
            solid: false,
        }),
    }
}

/// What an element receives from its ancestors.
#[derive(Clone)]
struct Ctx {
    style: Style,
    /// From the element's user space to the document.
    transform: Transform,
    viewport: Viewport,
    depth: usize,
}

struct Importer<'a> {
    sheet: simplecss::StyleSheet<'a>,
    ids: HashMap<&'a str, Node<'a, 'a>>,
    options: &'a ImportOptions,
    report: Report,
    pixels: u64,
    next_id: u32,
    /// Elements processed, including `<use>` expansions.
    visits: usize,
    /// Names of the enclosing groups, for warning messages.
    path: Vec<String>,
    /// Elements currently being expanded through `<use>`.
    use_stack: Vec<roxmltree::NodeId>,
    canvas: Rect,
}

/// The XML parser and the conversion both recurse once per nesting level, more
/// than the 1 MB main thread of a Windows program can be trusted with.
const STACK_SIZE: usize = 16 << 20;

pub(crate) fn import(data: &[u8], options: &ImportOptions) -> Result<ImportedDocument> {
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("svg-import".into())
            .stack_size(STACK_SIZE)
            .spawn_scoped(scope, || import_here(data, options))?;
        worker
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

fn import_here(data: &[u8], options: &ImportOptions) -> Result<ImportedDocument> {
    let unpacked;
    let data = if data.starts_with(&[0x1F, 0x8B]) {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(data)
            .take(options.max_file_bytes + 1)
            .read_to_end(&mut out)
            .map_err(|e| ImportError::Malformed(trf!("compressed data: {error}", error = e)))?;
        if out.len() as u64 > options.max_file_bytes {
            return Err(ImportError::TooLarge(tr("the decompressed SVG").into()));
        }
        unpacked = out;
        &unpacked[..]
    } else {
        data
    };
    let text = decode_text(data);
    let text = text.trim_start_matches('\u{feff}');
    if xml_depth(text) > MAX_XML_DEPTH {
        return Err(ImportError::Malformed(
            tr("elements are nested too deeply").into(),
        ));
    }
    let xml_options = roxmltree::ParsingOptions {
        // Illustrator writes a DOCTYPE with entities.
        allow_dtd: true,
        nodes_limit: 2_000_000,
        ..Default::default()
    };
    let xml = roxmltree::Document::parse_with_options(text, xml_options)
        .map_err(|e| ImportError::Malformed(e.to_string()))?;
    let root = xml.root_element();
    if root.tag_name().name() != "svg" {
        return Err(ImportError::UnsupportedFormat);
    }

    let css: String = xml
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "style")
        .filter(|n| {
            n.attribute("type")
                .is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("text/css"))
        })
        .flat_map(|n| n.children().filter(Node::is_text).filter_map(|c| c.text()))
        .collect::<Vec<_>>()
        .join("\n");
    let (sheet, truncated) = style::parse_sheet(&css);

    let mut ids = HashMap::new();
    for node in xml.descendants().filter(Node::is_element) {
        if let Some(id) = node.attribute("id") {
            ids.entry(id).or_insert(node);
        }
    }

    let mut importer = Importer {
        sheet,
        ids,
        options,
        report: Report::default(),
        pixels: 0,
        next_id: 1,
        visits: 0,
        path: Vec::new(),
        use_stack: Vec::new(),
        canvas: Rect::default(),
    };
    if truncated {
        importer.report.approximated(
            "svg.css-rules",
            None,
            tr("Only the first style rules were applied."),
        );
    }
    if css.contains("@media") || css.contains("@import") || css.contains("@font-face") {
        importer.report.approximated(
            "svg.css-at-rules",
            None,
            tr("Embedded fonts, imported style sheets and media queries were not loaded."),
        );
    }

    let (width, height, root_transform, viewport) = importer.canvas_of(root);
    if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
        return Err(ImportError::Malformed(tr("the canvas has no size").into()));
    }
    if width * height > options.max_pixels as f64 {
        return Err(ImportError::TooLarge(trf!(
            "{width} × {height} canvas",
            width,
            height
        )));
    }
    importer.canvas = Rect::new(0.0, 0.0, width, height);

    let ctx = Ctx {
        style: Style::default(),
        transform: root_transform,
        viewport,
        depth: 0,
    };
    let props = style::props(root, &importer.sheet);
    let mut ctx = Ctx {
        style: ctx.style.inherit(&props, viewport),
        ..ctx
    };
    if let Some(t) = props.get("transform").and_then(|v| parse_transform(v)) {
        ctx.transform = t.then_inner(&ctx.transform);
        importer.report.approximated(
            "svg.root-transform",
            None,
            tr("A transform on the whole page may be placed differently."),
        );
    }
    let mut layers = importer.children(root, &ctx)?;
    if props.contains_key("background-color") || props.contains_key("background") {
        importer.report.dropped(
            "svg.background",
            None,
            tr("The page background color was not imported."),
        );
    }

    // Opacity, visibility or a clip on the root applies to everything.
    let mut wrapper = blank_layer(importer.new_id(), tr("Artwork").into());
    wrapper.opacity = props
        .get("opacity")
        .and_then(|v| style::opacity(v))
        .unwrap_or(1.0);
    wrapper.visible = props.get("display") != Some(&"none");
    if let Some(value) = props.get("clip-path").filter(|v| **v != "none") {
        let at = At {
            id: wrapper.id,
            path: tr("Artwork"),
        };
        wrapper.clip = importer.clip(value, root, &ctx, at);
    }
    if wrapper.opacity < 1.0 || !wrapper.visible || wrapper.clip.is_some() {
        wrapper.bounds = union_bounds(&layers);
        wrapper.kind = LayerKind::Group(Group {
            children: layers,
            artboard: None,
            pass_through: false,
            solid: false,
        });
        layers = vec![wrapper];
    }

    Ok(ImportedDocument {
        format: SourceFormat::Svg,
        width,
        height,
        dpi: None,
        layers,
        composite: None,
        guides: Vec::new(),
        warnings: importer.report.finish(),
    })
}

/// How a mask is carried over.
enum Masking {
    /// Outlines to clip to; `None` when they hide nothing.
    Clip(Option<Clip>),
    /// The element's stroke, seen only on one side of its outline.
    Stroke(StrokeAlign),
}

impl<'a> Importer<'a> {
    fn new_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn attr_len(&self, node: Node<'_, '_>, name: &str, axis: Axis, ctx: &Ctx) -> Option<f64> {
        length(
            node.attribute(name)?,
            axis,
            ctx.viewport,
            ctx.style.font_size,
        )
    }

    /// Canvas size, the transform from root user space and the viewport that
    /// percentages refer to.
    fn canvas_of(&mut self, root: Node<'a, 'a>) -> (f64, f64, Transform, Viewport) {
        let vb = view_box(root);
        let fallback = vb.map_or((300.0, 150.0), |v| (v.width, v.height));
        let size = |name: &str, default: f64| {
            root.attribute(name)
                .filter(|v| !v.trim().ends_with('%'))
                .and_then(|v| {
                    length(
                        v,
                        Axis::Other,
                        Viewport {
                            width: 0.0,
                            height: 0.0,
                        },
                        16.0,
                    )
                })
                .unwrap_or(default)
        };
        let has = |name: &str| {
            root.attribute(name)
                .is_some_and(|v| !v.trim().ends_with('%'))
        };
        let (mut width, mut height) = (size("width", fallback.0), size("height", fallback.1));
        // With a viewBox and only one size, the other keeps the proportions.
        if let Some(v) = vb {
            if has("width") && !has("height") {
                height = width * v.height / v.width;
            } else if has("height") && !has("width") {
                width = height * v.width / v.height;
            }
        }
        if vb.is_none() && !(has("width") && has("height")) {
            self.report.approximated(
                "svg.no-size",
                None,
                tr("The file does not state a canvas size; a default was used."),
            );
        }
        let transform = match vb {
            Some(v) => viewbox_transform(
                v,
                root.attribute("preserveAspectRatio"),
                Rect::new(0.0, 0.0, width, height),
            ),
            None => Transform::IDENTITY,
        };
        let viewport = vb.map_or(Viewport { width, height }, |v| Viewport {
            width: v.width,
            height: v.height,
        });
        (width, height, transform, viewport)
    }

    fn children(&mut self, node: Node<'a, 'a>, ctx: &Ctx) -> Result<Vec<Layer>> {
        let mut layers = Vec::new();
        for child in node.children().filter(Node::is_element) {
            self.element(child, ctx, &mut layers)?;
        }
        Ok(layers)
    }

    /// Converts one element and appends what it produces to `out`.
    fn element(&mut self, node: Node<'a, 'a>, ctx: &Ctx, out: &mut Vec<Layer>) -> Result<()> {
        // Editors keep their own data in other namespaces.
        if node.tag_name().namespace().is_some_and(|ns| ns != SVG_NS) {
            return Ok(());
        }
        let tag = node.tag_name().name();
        match tag {
            "defs" | "style" | "title" | "desc" | "metadata" | "clipPath" | "mask" | "pattern"
            | "linearGradient" | "radialGradient" | "symbol" | "marker" | "filter" | "font"
            | "color-profile" | "cursor" | "view" => return Ok(()),
            "script" | "animate" | "animateTransform" | "animateMotion" | "set" => {
                self.report.dropped(
                    "svg.animation",
                    None,
                    tr("Animations and scripts are not imported."),
                );
                return Ok(());
            }
            "g" | "a" | "svg" | "switch" | "use" | "rect" | "circle" | "ellipse" | "line"
            | "polyline" | "polygon" | "path" | "text" | "image" => {}
            other => {
                let other: String = other.chars().take(40).collect();
                self.report.dropped(
                    &format!("svg.element.{other}"),
                    None,
                    trf!("<{element}> elements cannot be imported.", element = other),
                );
                return Ok(());
            }
        }

        self.visits += 1;
        if self.visits > self.options.max_layers.saturating_mul(2) {
            return Err(ImportError::TooLarge(tr("too many elements").into()));
        }
        if ctx.depth >= MAX_DEPTH {
            self.report.dropped(
                "svg.nesting",
                None,
                tr("Very deeply nested content was not imported."),
            );
            return Ok(());
        }

        let props = style::props(node, &self.sheet);
        let style = ctx.style.inherit(&props, ctx.viewport);
        let mut transform = ctx.transform;
        if let Some(value) = props.get("transform") {
            let Some(mut t) = parse_transform(value) else {
                // An invalid transform hides the element in browsers.
                self.report.dropped(
                    "svg.transform",
                    None,
                    tr("An element with an invalid transform was skipped."),
                );
                return Ok(());
            };
            if let Some(origin) = props.get("transform-origin") {
                let (x, y) = transform_origin(origin, ctx.viewport, style.font_size);
                t = Transform::translate(x, y)
                    .then_inner(&t)
                    .then_inner(&Transform::translate(-x, -y));
            }
            transform = transform.then_inner(&t);
        }
        let ctx = Ctx {
            style,
            transform,
            viewport: ctx.viewport,
            depth: ctx.depth + 1,
        };

        if self.next_id as usize > self.options.max_layers {
            return Err(ImportError::TooLarge(tr("too many layers").into()));
        }
        let mut name = given_name(node);
        let explicit_name = !name.is_empty();
        if name.is_empty() && tag != "text" {
            name = tr(match tag {
                "rect" => noop("Rectangle"),
                "circle" | "ellipse" => noop("Ellipse"),
                "line" => noop("Line"),
                "polyline" | "polygon" => noop("Polygon"),
                "path" => noop("Path"),
                "image" => noop("Image"),
                _ => noop("Group##layer"),
            })
            .to_string();
        }
        let mut layer = blank_layer(self.new_id(), name);
        layer.transform = ctx.transform;
        let display_none = props.get("display") == Some(&"none");
        let is_container = matches!(tag, "g" | "a" | "svg" | "use" | "switch");
        layer.visible = !display_none && (is_container || ctx.style.visible);
        layer.opacity = props
            .get("opacity")
            .and_then(|v| style::opacity(v))
            .unwrap_or(1.0);
        layer.locked = node.attribute((SODIPODI_NS, "insensitive")) == Some("true");
        if tag == "use" {
            // A reused <symbol> or <svg> is not converted as an element of its
            // own, so its opacity is applied here.
            let target = href(node)
                .and_then(|h| h.strip_prefix('#'))
                .and_then(|id| self.ids.get(id));
            if let Some(target) = target.filter(|t| matches!(t.tag_name().name(), "symbol" | "svg"))
            {
                let p = style::props(*target, &self.sheet);
                layer.opacity *= p
                    .get("opacity")
                    .and_then(|v| style::opacity(v))
                    .unwrap_or(1.0);
            }
        }
        if let Some(mode) = props.get("mix-blend-mode") {
            match style::blend_mode(mode) {
                Some(m) => layer.blend_mode = m,
                None => self.report.approximated(
                    "svg.blend-mode",
                    None,
                    tr("An unknown blend mode became Normal."),
                ),
            }
        }

        let path = self.layer_path(&layer.name);
        let at = At {
            id: layer.id,
            path: &path,
        };
        self.unsupported_effects(&props, ctx.style.context.is_some(), at);
        (layer.style, layer.blur) = self.filter(&props, &ctx.transform, at);
        if let Some(value) = props.get("clip-path").filter(|v| **v != "none") {
            layer.clip = self.clip(value, node, &ctx, at);
        }
        let mut stroke_side = None;
        if let Some(value) = props.get("mask").filter(|v| **v != "none") {
            match self.mask(value, node, &ctx, at) {
                Some(Masking::Stroke(side)) => stroke_side = Some(side),
                Some(Masking::Clip(clip)) if layer.clip.is_none() => layer.clip = clip,
                // Outlines of a clip and a mask cannot be intersected.
                Some(Masking::Clip(None)) => {}
                _ => match self.soft_mask(value, node, &ctx)? {
                    Some(mask) => layer.soft_mask = Some(Box::new(mask)),
                    None => self.report.approximated(
                        "svg.mask",
                        Some(at),
                        tr("A mask was not imported, so hidden parts are visible."),
                    ),
                },
            }
        }

        match tag {
            "g" | "a" | "svg" | "use" | "switch" => {
                self.path.push(layer.name.clone());
                let children = match tag {
                    "use" => self.use_children(node, &ctx, at),
                    "svg" => self.nested_svg(node, &ctx),
                    "switch" => self.switch_child(node, &ctx),
                    _ => self.children(node, &ctx),
                };
                self.path.pop();
                let children = children?;
                // Wrappers that carry nothing of their own are only noise.
                let plain = !explicit_name
                    && layer.visible
                    && layer.opacity >= 1.0
                    && layer.blend_mode == BlendMode::Normal
                    && layer.clip.is_none()
                    && layer.soft_mask.is_none()
                    && !layer.locked;
                let mut children = children;
                if plain && (children.len() <= 1 || matches!(tag, "use" | "a" | "switch")) {
                    // A shadow can move to the only thing inside.
                    match (&layer.style, &mut children[..]) {
                        (None, _) => {}
                        (Some(_), [only]) if only.style.is_none() => {
                            only.style = layer.style.take()
                        }
                        (Some(_), _) => {}
                    }
                    // So can a blur, which comes before a clip or mask.
                    match &mut children[..] {
                        [only]
                            if only.blur <= 0.0 && only.clip.is_none() && only.mask.is_none() =>
                        {
                            only.blur = std::mem::take(&mut layer.blur)
                        }
                        _ => {}
                    }
                    if layer.style.is_none() && layer.blur <= 0.0 {
                        out.extend(children);
                        return Ok(());
                    }
                }
                if children.is_empty() && !explicit_name {
                    return Ok(());
                }
                layer.bounds = union_bounds(&children);
                layer.kind = LayerKind::Group(Group {
                    children,
                    artboard: None,
                    pass_through: false,
                    solid: false,
                });
                out.push(layer);
            }
            "text" => {
                if let Some(layer) = self.text_layers(node, &ctx, layer, &path) {
                    out.push(layer);
                }
            }
            "image" => {
                if let Some(layer) = self.image_layer(node, &ctx, layer, &path)? {
                    out.push(layer);
                }
            }
            _ => self.shape(node, &ctx, layer, &path, out)?,
        }
        // The mask only kept one side of the outline, drawn twice as wide.
        if let Some(side) = stroke_side
            && let Some(layer) = out.last_mut()
            && let LayerKind::Shape(shape) = &mut layer.kind
            && let Some(stroke) = &mut shape.stroke
        {
            stroke.align = side;
            stroke.width /= 2.0;
        }
        Ok(())
    }

    fn layer_path(&self, name: &str) -> String {
        let mut path = self.path.join(" / ");
        if !path.is_empty() {
            path.push_str(" / ");
        }
        path.push_str(if name.is_empty() { tr("Text") } else { name });
        path
    }

    /// The shadows of an element's filter, as layer effects, and its blur.
    fn filter(
        &mut self,
        props: &style::Props<'_>,
        transform: &Transform,
        at: At<'_>,
    ) -> (Option<LayerStyle>, f64) {
        let Some(value) = props.get("filter").filter(|v| **v != "none") else {
            return (None, 0.0);
        };
        let reading = match value
            .strip_prefix("url(")
            .and_then(|v| v.strip_suffix(')'))
            .map(|v| v.trim().trim_matches(['"', '\'']))
            .and_then(|v| v.strip_prefix('#'))
        {
            Some(id) => self
                .ids
                .get(id)
                .filter(|n| n.tag_name().name() == "filter")
                .map(|n| filter::element(*n, &self.sheet))
                .unwrap_or_default(),
            None => filter::css(value),
        };
        let style = reading.style(transform);
        let blur = reading.blur(transform);
        if style.is_none() && blur <= 0.0 {
            self.report.approximated(
                "svg.filter",
                Some(at),
                tr("A filter effect (blur or other) was not imported."),
            );
        } else if !reading.complete {
            self.report.approximated(
                "svg.filter",
                Some(at),
                tr("Only part of a filter effect was imported."),
            );
        }
        (style, blur)
    }

    fn unsupported_effects(&mut self, props: &style::Props<'_>, in_marker: bool, at: At<'_>) {
        let set = |name: &str| props.get(name).is_some_and(|v| *v != "none");
        if props
            .get("paint-order")
            .is_some_and(|v| v.trim_start().starts_with("stroke"))
        {
            self.report.approximated(
                "svg.paint-order",
                Some(at),
                tr("The outline is drawn over the fill instead of behind it."),
            );
        }
        if props.contains_key("pathLength") && set("stroke-dasharray") {
            self.report.approximated(
                "svg.path-length",
                Some(at),
                tr("Dash spacing may differ from the original."),
            );
        }
        if !in_marker
            && ["fill", "stroke"]
                .iter()
                .any(|n| props.get(n).is_some_and(|v| v.starts_with("context-")))
        {
            self.report.approximated(
                "svg.context-paint",
                Some(at),
                tr("A color inherited from a copy was not applied."),
            );
        }
        if props.get("vector-effect") == Some(&"non-scaling-stroke") {
            self.report.approximated(
                "svg.non-scaling-stroke",
                Some(at),
                tr("A fixed-width outline now scales with its shape."),
            );
        }
    }

    /// `switch` shows its first usable child; Illustrator uses it to wrap
    /// private data next to the real artwork.
    fn switch_child(&mut self, node: Node<'a, 'a>, ctx: &Ctx) -> Result<Vec<Layer>> {
        let chosen = node.children().filter(Node::is_element).find(|c| {
            c.tag_name().name() != "foreignObject"
                && !c.has_attribute("requiredExtensions")
                && c.attribute("systemLanguage").is_none_or(|languages| {
                    languages
                        .split(',')
                        .any(|l| l.trim().split('-').next() == Some("en"))
                })
        });
        let mut layers = Vec::new();
        if let Some(chosen) = chosen {
            self.element(chosen, ctx, &mut layers)?;
        }
        Ok(layers)
    }

    fn nested_svg(&mut self, node: Node<'a, 'a>, ctx: &Ctx) -> Result<Vec<Layer>> {
        let x = self.attr_len(node, "x", Axis::X, ctx).unwrap_or(0.0);
        let y = self.attr_len(node, "y", Axis::Y, ctx).unwrap_or(0.0);
        let w = self
            .attr_len(node, "width", Axis::X, ctx)
            .unwrap_or(ctx.viewport.width);
        let h = self
            .attr_len(node, "height", Axis::Y, ctx)
            .unwrap_or(ctx.viewport.height);
        self.viewport_children(node, ctx, Rect::new(x, y, w, h))
    }

    /// Children of an `<svg>` or `<symbol>` shown inside `port`.
    fn viewport_children(
        &mut self,
        node: Node<'a, 'a>,
        ctx: &Ctx,
        port: Rect,
    ) -> Result<Vec<Layer>> {
        if port.width <= 0.0 || port.height <= 0.0 {
            return Ok(Vec::new());
        }
        let (transform, viewport) = match view_box(node) {
            Some(v) => (
                viewbox_transform(v, node.attribute("preserveAspectRatio"), port),
                Viewport {
                    width: v.width,
                    height: v.height,
                },
            ),
            None => (
                Transform::translate(port.x, port.y),
                Viewport {
                    width: port.width,
                    height: port.height,
                },
            ),
        };
        let inner = Ctx {
            transform: ctx.transform.then_inner(&transform),
            viewport,
            ..ctx.clone()
        };
        let children = self.children(node, &inner)?;
        // Content outside the viewport is cut off unless overflow says otherwise.
        let overflow = style::props(node, &self.sheet).get("overflow").copied();
        let limit = port.transformed(&ctx.transform);
        let fits = union_bounds(&children).is_some_and(|b| {
            b.x >= limit.x - 0.5
                && b.y >= limit.y - 0.5
                && b.x + b.width <= limit.x + limit.width + 0.5
                && b.y + b.height <= limit.y + limit.height + 0.5
        });
        if fits || children.is_empty() || matches!(overflow, Some("visible" | "auto")) {
            return Ok(children);
        }
        let mut group = blank_layer(self.new_id(), tr("Frame").into());
        group.bounds = Some(limit);
        group.clip = Some(Clip {
            shapes: vec![ClipShape {
                geometry: Geometry::Rect {
                    rect: port,
                    rx: 0.0,
                    ry: 0.0,
                },
                transform: ctx.transform,
                fill_rule: FillRule::NonZero,
            }],
        });
        group.kind = LayerKind::Group(Group {
            children,
            artboard: None,
            pass_through: false,
            solid: false,
        });
        Ok(vec![group])
    }

    fn use_children(&mut self, node: Node<'a, 'a>, ctx: &Ctx, at: At<'_>) -> Result<Vec<Layer>> {
        let target = href(node)
            .and_then(|h| h.strip_prefix('#'))
            .and_then(|id| self.ids.get(id).copied());
        let Some(target) = target else {
            self.report.dropped(
                "svg.use",
                Some(at),
                tr("A copy of another object could not be resolved."),
            );
            return Ok(Vec::new());
        };
        if self.use_stack.contains(&target.id()) || node.ancestors().any(|a| a == target) {
            self.report.dropped(
                "svg.use",
                Some(at),
                tr("An object that contains a copy of itself was skipped."),
            );
            return Ok(Vec::new());
        }
        let x = self.attr_len(node, "x", Axis::X, ctx).unwrap_or(0.0);
        let y = self.attr_len(node, "y", Axis::Y, ctx).unwrap_or(0.0);
        let inner = Ctx {
            transform: ctx.transform.then_inner(&Transform::translate(x, y)),
            ..ctx.clone()
        };
        self.use_stack.push(target.id());
        let result = if matches!(target.tag_name().name(), "symbol" | "svg") {
            let size = |this: &Self, name: &str, axis, full: f64| {
                this.attr_len(node, name, axis, ctx)
                    .or_else(|| this.attr_len(target, name, axis, ctx))
                    .unwrap_or(full)
            };
            let w = size(self, "width", Axis::X, ctx.viewport.width);
            let h = size(self, "height", Axis::Y, ctx.viewport.height);
            let p = style::props(target, &self.sheet);
            let inner = Ctx {
                style: inner.style.inherit(&p, inner.viewport),
                depth: inner.depth + 1,
                ..inner
            };
            let tx = self.attr_len(target, "x", Axis::X, ctx).unwrap_or(0.0);
            let ty = self.attr_len(target, "y", Axis::Y, ctx).unwrap_or(0.0);
            self.viewport_children(target, &inner, Rect::new(tx, ty, w, h))
        } else {
            let mut layers = Vec::new();
            self.element(target, &inner, &mut layers).map(|()| layers)
        };
        self.use_stack.pop();
        result
    }

    /// The outlines of a `clip-path`, or `None` when it has no visible effect.
    fn clip(&mut self, value: &str, node: Node<'a, 'a>, ctx: &Ctx, at: At<'_>) -> Option<Clip> {
        let target = value
            .strip_prefix("url(")
            .and_then(|v| v.strip_suffix(')'))
            .map(|v| v.trim().trim_matches(['"', '\'']))
            .and_then(|v| v.strip_prefix('#'))
            .and_then(|id| self.ids.get(id).copied())
            .filter(|n| n.tag_name().name() == "clipPath");
        let Some(target) = target else {
            self.report.approximated(
                "svg.clip-path",
                Some(at),
                tr("A clipping path could not be imported."),
            );
            return None;
        };
        let mut base = ctx.transform;
        if let Some(t) = target.attribute("transform").and_then(parse_transform) {
            base = base.then_inner(&t);
        }
        if target.attribute("clipPathUnits") == Some("objectBoundingBox") {
            let Some(b) = self.element_bounds(node) else {
                self.report.approximated(
                    "svg.clip-path",
                    Some(at),
                    tr("A clipping path could not be imported."),
                );
                return None;
            };
            base = base.then_inner(&Transform {
                a: b.width,
                b: 0.0,
                c: 0.0,
                d: b.height,
                e: b.x,
                f: b.y,
            });
        }
        let nested =
            |n: Node<'_, '_>| n.has_attribute("clip-path") || n.has_attribute("transform-origin");
        if nested(target) || target.children().any(nested) {
            self.report.approximated(
                "svg.clip-path",
                Some(at),
                tr("A clipping path that is itself clipped or re-centered is only partly applied."),
            );
        }
        let parent_style = {
            let p = style::props(target, &self.sheet);
            Style::default().inherit(&p, ctx.viewport)
        };
        let mut shapes = Vec::new();
        let mut unsupported = false;
        for child in target.children().filter(Node::is_element).take(1000) {
            let mut shape_node = child;
            let mut t = base;
            if let Some(own) = child.attribute("transform").and_then(parse_transform) {
                t = t.then_inner(&own);
            }
            if child.tag_name().name() == "use" {
                let used = href(child)
                    .and_then(|h| h.strip_prefix('#'))
                    .and_then(|id| self.ids.get(id));
                let Some(used) = used else { continue };
                let x = self.attr_len(child, "x", Axis::X, ctx).unwrap_or(0.0);
                let y = self.attr_len(child, "y", Axis::Y, ctx).unwrap_or(0.0);
                t = t.then_inner(&Transform::translate(x, y));
                shape_node = *used;
                if let Some(own) = used.attribute("transform").and_then(parse_transform) {
                    t = t.then_inner(&own);
                }
            }
            let p = style::props(shape_node, &self.sheet);
            let style = parent_style.inherit(&p, ctx.viewport);
            if p.get("display") == Some(&"none") || !style.visible {
                continue;
            }
            match self.geometry(shape_node, &style, ctx.viewport, at) {
                Some(geometry) => shapes.push(ClipShape {
                    geometry,
                    transform: t,
                    fill_rule: style.clip_rule,
                }),
                None if matches!(shape_node.tag_name().name(), "text" | "use" | "g") => {
                    unsupported = true;
                    self.report.approximated(
                        "svg.clip-path",
                        Some(at),
                        tr("Part of a clipping path (such as text) was not imported."),
                    );
                }
                None => {}
            }
        }
        // Figma wraps each frame in a clip the size of the canvas.
        if self.covers_canvas(&shapes) {
            return None;
        }
        // An empty clipping path hides everything, but one we could not read
        // must not.
        (!shapes.is_empty() || !unsupported).then_some(Clip { shapes })
    }

    /// What a `mask` does, for masks made of solid shapes: those are outlines
    /// to clip to, or how design tools draw inside and outside strokes. `None`
    /// for any other mask.
    fn mask(&mut self, value: &str, node: Node<'a, 'a>, ctx: &Ctx, at: At<'_>) -> Option<Masking> {
        let target = self.mask_element(value)?;
        if target.attribute("maskContentUnits") == Some("objectBoundingBox") {
            return None;
        }
        let own = style::props(target, &self.sheet);
        // Otherwise white shows, black hides and grays are in between.
        let by_alpha = own.get("mask-type") == Some(&"alpha");
        let parent = Style::default().inherit(&own, ctx.viewport);
        // Each shape, whether it shows or hides, and whether it is moved.
        let mut shapes = Vec::new();
        for child in target.children().filter(Node::is_element).take(1000) {
            let p = style::props(child, &self.sheet);
            let style = parent.inherit(&p, ctx.viewport);
            if p.get("display") == Some(&"none") || !style.visible {
                continue;
            }
            let effect = |name: &str| p.get(name).is_some_and(|v| *v != "none");
            let faded = p.get("opacity").and_then(|v| style::opacity(v)) < Some(1.0)
                && p.contains_key("opacity");
            if faded
                || style.fill_opacity < 1.0
                || style.stroke != PaintRef::None
                || effect("mask")
                || effect("clip-path")
                || effect("filter")
            {
                return None;
            }
            let shows = match style.fill {
                PaintRef::None => continue,
                PaintRef::Color(c) if c.a == 255 && by_alpha => true,
                PaintRef::Color(c) if c == Color::WHITE => true,
                PaintRef::Color(c) if c == Color::BLACK => false,
                _ => return None,
            };
            let moved = child.attribute("transform").and_then(parse_transform);
            let geometry = self.geometry(child, &style, ctx.viewport, at)?;
            shapes.push((geometry, style.clip_rule, moved, shows));
        }

        // The element's own outline, when it is a shape with a stroke.
        let element = (ctx.style.stroke != PaintRef::None)
            .then(|| self.geometry(node, &ctx.style, ctx.viewport, at))
            .flatten();
        if let Some(element) = &element {
            let same = |(geometry, _, moved, _): &(Geometry, _, Option<_>, _)| {
                moved.is_none() && geometry == element
            };
            match shapes.as_slice() {
                [shape @ (.., true)] if same(shape) => {
                    return Some(Masking::Stroke(StrokeAlign::Inside));
                }
                // Everything around the shape shows, and the shape does not.
                [(.., true), shape @ (.., false)]
                    if same(shape) && ctx.style.fill == PaintRef::None =>
                {
                    return Some(Masking::Stroke(StrokeAlign::Outside));
                }
                _ => {}
            }
        }
        if shapes.iter().any(|(.., shows)| !shows) {
            return None;
        }
        let shapes: Vec<_> = shapes
            .into_iter()
            .map(|(geometry, fill_rule, moved, _)| ClipShape {
                geometry,
                transform: moved.map_or(ctx.transform, |m| ctx.transform.then_inner(&m)),
                fill_rule,
            })
            .collect();
        let whole = self.covers_canvas(&shapes);
        Some(Masking::Clip((!whole).then_some(Clip { shapes })))
    }

    /// Any other mask, as the layers that draw it. `None` when they cannot be
    /// read.
    fn soft_mask(
        &mut self,
        value: &str,
        node: Node<'a, 'a>,
        ctx: &Ctx,
    ) -> Result<Option<SoftMask>> {
        let Some(target) = self.mask_element(value) else {
            return Ok(None);
        };
        // A mask that uses itself would never end.
        if self.use_stack.contains(&target.id()) || self.use_stack.len() >= 4 {
            return Ok(None);
        }
        if target.attribute("maskContentUnits") == Some("objectBoundingBox") {
            return Ok(None);
        }
        // In the element's own units, or as shares of its box.
        let shares = target.attribute("maskUnits") != Some("userSpaceOnUse");
        let side = |name: &str, default: f64, axis| match target.attribute(name) {
            Some(v) if shares => match v.strip_suffix('%') {
                Some(p) => p.trim().parse::<f64>().ok().map(|p| p / 100.0),
                None => v.trim().parse().ok(),
            },
            Some(v) => units::length(v, axis, ctx.viewport, ctx.style.font_size),
            None => Some(default),
        };
        let given = |name: &str| target.attribute(name).is_some();
        let area = if shares || ["x", "y", "width", "height"].iter().all(|n| given(n)) {
            let (Some(x), Some(y), Some(width), Some(height)) = (
                side("x", -0.1, Axis::X),
                side("y", -0.1, Axis::Y),
                side("width", 1.2, Axis::X),
                side("height", 1.2, Axis::Y),
            ) else {
                return Ok(None);
            };
            if shares {
                let Some(b) = self.element_bounds(node) else {
                    return Ok(None);
                };
                Rect::new(
                    b.x + x * b.width,
                    b.y + y * b.height,
                    width * b.width,
                    height * b.height,
                )
                .transformed(&ctx.transform)
            } else {
                Rect::new(x, y, width, height).transformed(&ctx.transform)
            }
        } else {
            self.canvas
        };

        let own = style::props(target, &self.sheet);
        let mut inside = ctx.clone();
        inside.style = Style::default().inherit(&own, ctx.viewport);
        inside.depth += 1;
        let losses = self.report.losses();
        self.use_stack.push(target.id());
        let layers = self.children(target, &inside);
        self.use_stack.pop();
        let layers = layers?;
        // A mask missing some of its parts could hide what it should not.
        let whole = !layers.is_empty() && self.report.losses() == losses;
        Ok(whole.then(|| SoftMask {
            layers,
            alpha: own.get("mask-type") == Some(&"alpha"),
            region: area,
        }))
    }

    fn mask_element(&self, value: &str) -> Option<Node<'a, 'a>> {
        value
            .strip_prefix("url(")
            .and_then(|v| v.strip_suffix(')'))
            .map(|v| v.trim().trim_matches(['"', '\'']))
            .and_then(|v| v.strip_prefix('#'))
            .and_then(|id| self.ids.get(id).copied())
            .filter(|n| n.tag_name().name() == "mask")
    }

    /// Whether clipping to these would change nothing on the page.
    fn covers_canvas(&self, shapes: &[ClipShape]) -> bool {
        let [
            ClipShape {
                geometry: Geometry::Rect { rect, rx, ry },
                transform: t,
                ..
            },
        ] = shapes
        else {
            return false;
        };
        let r = rect.transformed(t);
        let c = self.canvas;
        t.b == 0.0
            && t.c == 0.0
            && *rx == 0.0
            && *ry == 0.0
            && r.x <= 0.5
            && r.y <= 0.5
            && r.x + r.width >= c.width - 0.5
            && r.y + r.height >= c.height - 0.5
    }

    /// Local bounding box of an element, for `objectBoundingBox` units.
    fn element_bounds(&mut self, node: Node<'a, 'a>) -> Option<Rect> {
        let viewport = Viewport {
            width: self.canvas.width,
            height: self.canvas.height,
        };
        let p = style::props(node, &self.sheet);
        let style = Style::default().inherit(&p, viewport);
        let path = String::new();
        let geometry = self.geometry(node, &style, viewport, At { id: 0, path: &path })?;
        geometry.bounds()
    }

    /// The outline of a shape element. `None` when it draws nothing.
    fn geometry(
        &mut self,
        node: Node<'a, 'a>,
        style: &Style,
        viewport: Viewport,
        at: At<'_>,
    ) -> Option<Geometry> {
        let len = |name: &str, axis| {
            node.attribute(name)
                .and_then(|v| length(v, axis, viewport, style.font_size))
        };
        let or0 = |name: &str, axis| len(name, axis).unwrap_or(0.0);
        Some(match node.tag_name().name() {
            "rect" => {
                let width = or0("width", Axis::X);
                let height = or0("height", Axis::Y);
                if width <= 0.0 || height <= 0.0 {
                    return None;
                }
                let rx = len("rx", Axis::X).filter(|v| *v >= 0.0);
                let ry = len("ry", Axis::Y).filter(|v| *v >= 0.0);
                Geometry::Rect {
                    rect: Rect::new(or0("x", Axis::X), or0("y", Axis::Y), width, height),
                    rx: rx.or(ry).unwrap_or(0.0).min(width / 2.0),
                    ry: ry.or(rx).unwrap_or(0.0).min(height / 2.0),
                }
            }
            "circle" | "ellipse" => {
                let (rx, ry) = if node.tag_name().name() == "circle" {
                    let r = or0("r", Axis::Other);
                    (r, r)
                } else {
                    // A missing or negative radius copies the other one.
                    let rx = len("rx", Axis::X).filter(|v| *v >= 0.0);
                    let ry = len("ry", Axis::Y).filter(|v| *v >= 0.0);
                    (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0))
                };
                if rx <= 0.0 || ry <= 0.0 {
                    return None;
                }
                Geometry::Ellipse {
                    center: Point {
                        x: or0("cx", Axis::X),
                        y: or0("cy", Axis::Y),
                    },
                    rx,
                    ry,
                }
            }
            "line" => Geometry::Path(vec![
                PathSegment::MoveTo(Point {
                    x: or0("x1", Axis::X),
                    y: or0("y1", Axis::Y),
                }),
                PathSegment::LineTo(Point {
                    x: or0("x2", Axis::X),
                    y: or0("y2", Axis::Y),
                }),
            ]),
            tag @ ("polyline" | "polygon") => {
                let segments = geometry::polygon(node.attribute("points")?, tag == "polygon");
                if segments.len() < 2 {
                    return None;
                }
                Geometry::Path(segments)
            }
            "path" => {
                let (segments, ok) = geometry::path(node.attribute("d")?);
                if !ok {
                    self.report.approximated(
                        "svg.path-data",
                        Some(at),
                        tr("A damaged path was cut off at the error."),
                    );
                }
                if segments.len() < 2 {
                    return None;
                }
                Geometry::Path(segments)
            }
            _ => return None,
        })
    }

    fn shape(
        &mut self,
        node: Node<'a, 'a>,
        ctx: &Ctx,
        mut layer: Layer,
        path: &str,
        out: &mut Vec<Layer>,
    ) -> Result<()> {
        let at = At { id: layer.id, path };
        let style = ctx.style.clone();
        let Some(geometry) = self.geometry(node, &style, ctx.viewport, at) else {
            return Ok(());
        };
        let local = geometry.bounds();
        layer.bounds = local.map(|b| b.transformed(&ctx.transform));

        // Figma and others place photos as a pattern that fills a shape.
        let image_fill = match &style.fill {
            PaintRef::Url(id, _) => self.pattern_image(id),
            _ => None,
        };
        let stroke_paint =
            self.resolve_paint(&style.stroke, style.stroke_opacity, &style, local, ctx, at);
        let stroke = stroke_paint
            .filter(|_| style.stroke_width > 0.0)
            .map(|paint| Stroke {
                paint,
                width: style.stroke_width,
                cap: style.cap,
                join: style.join,
                miter_limit: style.miter_limit,
                dash: style.dash.clone(),
                dash_offset: style.dash_offset,
                align: StrokeAlign::Center,
            });

        if let (Some((pattern, image)), Some(bbox)) = (image_fill, local)
            && let Some(raster) = self.load_image(image, at)?
        {
            let place = self.pattern_placement(pattern, image, bbox, &raster, ctx);
            let mut picture = blank_layer(layer.id, layer.name.clone());
            picture.transform = ctx.transform.then_inner(&place);
            let mut covered =
                Rect::new(0.0, 0.0, f64::from(raster.width), f64::from(raster.height))
                    .transformed(&place);
            // Rounding in exported matrices leaves sub-pixel gaps.
            covered = Rect::new(
                covered.x - 0.5,
                covered.y - 0.5,
                covered.width + 1.0,
                covered.height + 1.0,
            );
            if covered.x > bbox.x
                || covered.y > bbox.y
                || covered.x + covered.width < bbox.x + bbox.width
                || covered.y + covered.height < bbox.y + bbox.height
            {
                self.report.approximated(
                    "svg.pattern-tiling",
                    Some(at),
                    tr("A repeated image fill was imported as a single copy."),
                );
            }
            picture.kind = LayerKind::Image(raster);
            picture.visible = layer.visible;
            picture.blend_mode = layer.blend_mode;
            picture.opacity = style.fill_opacity * layer.opacity;
            picture.soft_mask = layer.soft_mask.clone();
            picture.clip = Some(Clip {
                shapes: vec![ClipShape {
                    geometry: geometry.clone(),
                    transform: ctx.transform,
                    fill_rule: style.fill_rule,
                }],
            });
            picture.bounds = layer.bounds;
            // An existing clip-path cannot be merged with the fill outline.
            if layer.clip.is_some() {
                self.report.approximated(
                    "svg.clip-path",
                    Some(at),
                    tr("A second clipping path on an image was ignored."),
                );
            }
            out.push(picture);
            if stroke.is_some() {
                layer.id = self.new_id();
                layer.name.push_str(" outline");
                layer.kind = LayerKind::Shape(Shape {
                    geometry,
                    fill: None,
                    fill_rule: style.fill_rule,
                    stroke,
                });
                out.push(layer);
            }
            return Ok(());
        }

        let fill = match self.tiled(&style, local, ctx)? {
            Some(tiled) => Some(tiled),
            None => self.resolve_paint(&style.fill, style.fill_opacity, &style, local, ctx, at),
        };
        // SVG gives markers to lines, not to rectangles and ellipses.
        let marks = match node.tag_name().name() {
            "path" | "line" | "polyline" | "polygon" if style.visible => {
                self.markers(&geometry, &style, ctx)?
            }
            _ => Vec::new(),
        };
        layer.kind = LayerKind::Shape(Shape {
            geometry,
            fill,
            fill_rule: style.fill_rule,
            stroke,
        });
        if !marks.is_empty() {
            // The line and its markers move together.
            let mut line = blank_layer(self.new_id(), layer.name.clone());
            line.transform = layer.transform;
            line.bounds = layer.bounds;
            line.kind = layer.kind;
            let mut children = vec![line];
            children.extend(marks);
            layer.bounds = union_bounds(&children);
            layer.kind = LayerKind::Group(Group {
                children,
                artboard: None,
                pass_through: false,
                solid: false,
            });
        }
        out.push(layer);
        Ok(())
    }

    /// The pattern named `id` and the single image it draws, if that is all
    /// it does.
    fn pattern_image(&self, id: &str) -> Option<(Node<'a, 'a>, Node<'a, 'a>)> {
        let pattern = *self
            .ids
            .get(id)
            .filter(|n| n.tag_name().name() == "pattern")?;
        // Attributes and content may be inherited from another pattern.
        let mut content = pattern;
        for _ in 0..8 {
            if content.children().any(|c| c.is_element()) {
                break;
            }
            content = *self.ids.get(href(content)?.strip_prefix('#')?)?;
        }
        let mut elements = content.children().filter(Node::is_element);
        let only = elements.next()?;
        if elements.next().is_some() {
            return None;
        }
        match only.tag_name().name() {
            "image" => Some((pattern, only)),
            "use" => {
                let target = *self.ids.get(href(only)?.strip_prefix('#')?)?;
                (target.tag_name().name() == "image").then_some((pattern, target))
            }
            _ => None,
        }
    }

    /// Maps image pixels into the local space of the shape being filled.
    fn pattern_placement(
        &self,
        pattern: Node<'a, 'a>,
        image: Node<'a, 'a>,
        bbox: Rect,
        raster: &Raster,
        ctx: &Ctx,
    ) -> Transform {
        let frac = |name: &str| {
            pattern.attribute(name).and_then(|v| {
                length(
                    v,
                    Axis::Other,
                    Viewport {
                        width: 1.0,
                        height: 1.0,
                    },
                    16.0,
                )
            })
        };
        let box_units = pattern.attribute("patternUnits") != Some("userSpaceOnUse");
        let (mut tx, mut ty) = (frac("x").unwrap_or(0.0), frac("y").unwrap_or(0.0));
        let (mut tw, mut th) = (frac("width").unwrap_or(0.0), frac("height").unwrap_or(0.0));
        if box_units {
            (tx, ty) = (bbox.x + tx * bbox.width, bbox.y + ty * bbox.height);
            (tw, th) = (tw * bbox.width, th * bbox.height);
        }
        let mut t = pattern
            .attribute("patternTransform")
            .and_then(parse_transform)
            .unwrap_or_default();
        t = t.then_inner(&Transform::translate(tx, ty));
        if let Some(v) = view_box(pattern) {
            t = t.then_inner(&viewbox_transform(
                v,
                pattern.attribute("preserveAspectRatio"),
                Rect::new(0.0, 0.0, tw, th),
            ));
        } else if pattern.attribute("patternContentUnits") == Some("objectBoundingBox") {
            t = t.then_inner(&Transform::scale(bbox.width, bbox.height));
        }
        // A `<use>` between the pattern and the image may move and scale it.
        let user = pattern.children().find(|c| c.tag_name().name() == "use");
        if let Some(user) = user {
            if let Some(own) = user.attribute("transform").and_then(parse_transform) {
                t = t.then_inner(&own);
            }
            let x = self.attr_len(user, "x", Axis::X, ctx).unwrap_or(0.0);
            let y = self.attr_len(user, "y", Axis::Y, ctx).unwrap_or(0.0);
            t = t.then_inner(&Transform::translate(x, y));
        }
        if let Some(own) = image.attribute("transform").and_then(parse_transform) {
            t = t.then_inner(&own);
        }
        let (pw, ph) = (f64::from(raster.width), f64::from(raster.height));
        let num = |name: &str, default: f64| {
            image
                .attribute(name)
                .and_then(|v| v.trim().trim_end_matches("px").parse::<f64>().ok())
                .unwrap_or(default)
        };
        let port = Rect::new(
            num("x", 0.0),
            num("y", 0.0),
            num("width", pw),
            num("height", ph),
        );
        t.then_inner(&viewbox_transform(
            Rect::new(0.0, 0.0, pw, ph),
            image.attribute("preserveAspectRatio"),
            port,
        ))
    }
}

fn union_bounds(layers: &[Layer]) -> Option<Rect> {
    let mut all: Option<Rect> = None;
    for layer in layers {
        let b = layer.bounds?;
        all = Some(all.map_or(b, |a| a.union(b)));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_editor_escapes_in_ids() {
        assert_eq!(decode_id("Story_x20_card"), "Story card");
        assert_eq!(decode_id("a_x5F_b"), "a_b");
        assert_eq!(decode_id("max_xy_value"), "max_xy_value");
    }

    #[test]
    fn counts_nesting_without_being_fooled_by_attributes() {
        assert_eq!(xml_depth("<a><!-- <b> --><c x='/>'><d/></c></a>"), 2);
    }
}
