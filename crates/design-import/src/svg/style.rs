//! The CSS cascade: presentation attributes, `<style>` sheets and `style=""`.

use super::units::{Axis, Viewport, length};
use crate::types::{BlendMode, Color, FillRule, LineCap, LineJoin};
use roxmltree::Node;
use std::collections::HashMap;

/// Values written on (or matched by) one element.
pub(super) type Props<'a> = HashMap<&'a str, &'a str>;

struct Element<'a, 'input>(Node<'a, 'input>);

impl simplecss::Element for Element<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.0.parent_element().map(Element)
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.0.prev_sibling_element().map(Element)
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.0.tag_name().name() == name
    }

    fn attribute_matches(&self, local_name: &str, op: simplecss::AttributeOperator<'_>) -> bool {
        self.0.attribute(local_name).is_some_and(|v| op.matches(v))
    }

    fn pseudo_class_matches(&self, class: simplecss::PseudoClass<'_>) -> bool {
        matches!(class, simplecss::PseudoClass::FirstChild)
            && self.0.prev_sibling_element().is_none()
    }
}

/// Beyond this many rules × elements, matching would take unreasonably long.
const MAX_RULES: usize = 5000;

pub(super) fn parse_sheet(css: &str) -> (simplecss::StyleSheet<'_>, bool) {
    let mut sheet = simplecss::StyleSheet::parse(css);
    let truncated = sheet.rules.len() > MAX_RULES;
    sheet.rules.truncate(MAX_RULES);
    (sheet, truncated)
}

/// All properties that apply to `node`, strongest last.
pub(super) fn props<'a>(node: Node<'a, 'a>, sheet: &simplecss::StyleSheet<'a>) -> Props<'a> {
    let mut props = Props::new();
    for attr in node.attributes() {
        // `xml:space` is the one namespaced attribute that affects styling.
        if attr.namespace().is_none() || attr.name() == "space" {
            props.insert(attr.name(), attr.value().trim());
        }
    }
    let mut important: Vec<(&'a str, &'a str)> = Vec::new();
    // simplecss keeps rules sorted by specificity, so later ones win.
    for rule in &sheet.rules {
        if rule.selector.matches(&Element(node)) {
            for d in &rule.declarations {
                props.insert(d.name, d.value.trim());
                if d.important {
                    important.push((d.name, d.value.trim()));
                }
            }
        }
    }
    if let Some(style) = node.attribute("style") {
        for d in simplecss::DeclarationTokenizer::from(style) {
            props.insert(d.name, d.value.trim());
            if d.important {
                important.retain(|(n, _)| *n != d.name);
            }
        }
    }
    props.extend(important);
    props
}

/// Paint as written, resolved only when a shape or text uses it.
#[derive(Clone, PartialEq)]
pub(super) enum PaintRef {
    None,
    Color(Color),
    CurrentColor,
    Url(String, Option<Fallback>),
}

/// What to paint when a `url(#…)` reference cannot be used.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Fallback {
    Color(Color),
    CurrentColor,
}

/// Inherited properties.
#[derive(Clone)]
pub(super) struct Style {
    pub fill: PaintRef,
    pub fill_opacity: f32,
    pub fill_rule: FillRule,
    pub clip_rule: FillRule,
    pub stroke: PaintRef,
    pub stroke_opacity: f32,
    pub stroke_width: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f64,
    pub dash: Vec<f64>,
    pub dash_offset: f64,
    pub color: Color,
    pub font_family: String,
    pub font_size: f64,
    pub font_weight: u16,
    pub italic: bool,
    pub letter_spacing: f64,
    pub anchor: crate::types::TextAlign,
    pub underline: bool,
    pub strikethrough: bool,
    pub visible: bool,
    pub preserve_space: bool,
    pub preserve_newlines: bool,
    /// Ids of the start, middle and end markers.
    pub markers: [Option<String>; 3],
    /// Inside a marker, the fill and stroke of the line it is on.
    pub context: Option<Box<(PaintRef, PaintRef)>>,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            fill: PaintRef::Color(Color::BLACK),
            fill_opacity: 1.0,
            fill_rule: FillRule::NonZero,
            clip_rule: FillRule::NonZero,
            stroke: PaintRef::None,
            stroke_opacity: 1.0,
            stroke_width: 1.0,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.0,
            dash: Vec::new(),
            dash_offset: 0.0,
            color: Color::BLACK,
            font_family: "sans-serif".into(),
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            letter_spacing: 0.0,
            anchor: crate::types::TextAlign::Left,
            underline: false,
            strikethrough: false,
            visible: true,
            preserve_space: false,
            preserve_newlines: false,
            markers: [None, None, None],
            context: None,
        }
    }
}

pub(super) fn color(value: &str) -> Option<Color> {
    let c: svgtypes::Color = value.parse().ok()?;
    Some(Color {
        r: c.red,
        g: c.green,
        b: c.blue,
        a: c.alpha,
    })
}

fn paint(value: &str) -> Option<PaintRef> {
    use svgtypes::{Paint, PaintFallback};
    Some(match Paint::from_str(value).ok()? {
        Paint::None => PaintRef::None,
        Paint::Inherit | Paint::ContextFill | Paint::ContextStroke => return None,
        Paint::CurrentColor => PaintRef::CurrentColor,
        Paint::Color(c) => PaintRef::Color(Color {
            r: c.red,
            g: c.green,
            b: c.blue,
            a: c.alpha,
        }),
        Paint::FuncIRI(id, fallback) => PaintRef::Url(
            id.to_string(),
            match fallback {
                Some(PaintFallback::Color(c)) => Some(Fallback::Color(Color {
                    r: c.red,
                    g: c.green,
                    b: c.blue,
                    a: c.alpha,
                })),
                Some(PaintFallback::CurrentColor) => Some(Fallback::CurrentColor),
                _ => None,
            },
        ),
    })
}

/// A number or percentage clamped to 0..=1.
pub(super) fn opacity(value: &str) -> Option<f32> {
    let v = match value.strip_suffix('%') {
        Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
        None => value.parse::<f32>().ok()?,
    };
    v.is_finite().then(|| v.clamp(0.0, 1.0))
}

pub(super) fn blend_mode(value: &str) -> Option<BlendMode> {
    Some(match value {
        "normal" => BlendMode::Normal,
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color-dodge" => BlendMode::ColorDodge,
        "color-burn" => BlendMode::ColorBurn,
        "hard-light" => BlendMode::HardLight,
        "soft-light" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        "plus-lighter" => BlendMode::LinearDodge,
        _ => return None,
    })
}

/// First family of a CSS font list, without quotes.
fn first_family(value: &str) -> Option<String> {
    let first = value
        .split(',')
        .next()?
        .trim()
        .trim_matches(['"', '\''])
        .trim();
    (!first.is_empty()).then(|| first.to_string())
}

impl Style {
    /// The style of an element with properties `p` whose parent has `self`.
    pub(super) fn inherit(&self, p: &Props<'_>, viewport: Viewport) -> Style {
        let mut s = self.clone();
        let get = |name: &str| p.get(name).copied().filter(|v| *v != "inherit");
        // Font size first: other lengths may be written in `em`.
        if let Some(v) = get("font-size") {
            let keyword = match v {
                "xx-small" => Some(9.0),
                "x-small" => Some(10.0),
                "small" => Some(13.0),
                "medium" => Some(16.0),
                "large" => Some(18.0),
                "x-large" => Some(24.0),
                "xx-large" => Some(32.0),
                _ => None,
            };
            let parsed = keyword.or_else(|| {
                let l: svgtypes::Length = v.parse().ok()?;
                Some(match l.unit {
                    svgtypes::LengthUnit::Percent => self.font_size * l.number / 100.0,
                    _ => length(v, Axis::Other, viewport, self.font_size)?,
                })
            });
            if let Some(size) = parsed.filter(|s| s.is_finite() && *s >= 0.0) {
                s.font_size = size;
            }
        }
        let len = |v: &str, axis| length(v, axis, viewport, s.font_size);
        if let Some(v) = get("color").and_then(color) {
            s.color = v;
        }
        let contextual = |v: &str| match (v, self.context.as_deref()) {
            ("context-fill", Some(c)) => Some(c.0.clone()),
            ("context-stroke", Some(c)) => Some(c.1.clone()),
            _ => paint(v),
        };
        if let Some(v) = get("fill").and_then(contextual) {
            s.fill = v;
        }
        if let Some(v) = get("stroke").and_then(contextual) {
            s.stroke = v;
        }
        let marker = |v: &str| {
            let id = v.strip_prefix("url(")?.strip_suffix(')')?;
            let id = id.trim().trim_matches(['"', '\'']);
            id.strip_prefix('#').map(str::to_string)
        };
        if let Some(v) = get("marker") {
            s.markers = [marker(v), marker(v), marker(v)];
        }
        for (i, name) in ["marker-start", "marker-mid", "marker-end"]
            .into_iter()
            .enumerate()
        {
            if let Some(v) = get(name) {
                s.markers[i] = marker(v);
            }
        }
        if let Some(v) = get("fill-opacity").and_then(opacity) {
            s.fill_opacity = v;
        }
        if let Some(v) = get("stroke-opacity").and_then(opacity) {
            s.stroke_opacity = v;
        }
        if let Some(v) = get("fill-rule") {
            s.fill_rule = if v == "evenodd" {
                FillRule::EvenOdd
            } else {
                FillRule::NonZero
            };
        }
        if let Some(v) = get("clip-rule") {
            s.clip_rule = if v == "evenodd" {
                FillRule::EvenOdd
            } else {
                FillRule::NonZero
            };
        }
        if let Some(v) = get("stroke-width").and_then(|v| len(v, Axis::Other)) {
            s.stroke_width = v.max(0.0);
        }
        if let Some(v) = get("stroke-linecap") {
            s.cap = match v {
                "round" => LineCap::Round,
                "square" => LineCap::Square,
                _ => LineCap::Butt,
            };
        }
        if let Some(v) = get("stroke-linejoin") {
            s.join = match v {
                "round" => LineJoin::Round,
                "bevel" => LineJoin::Bevel,
                _ => LineJoin::Miter,
            };
        }
        if let Some(v) = get("stroke-miterlimit").and_then(|v| v.parse::<f64>().ok()) {
            s.miter_limit = v.max(1.0);
        }
        if let Some(v) = get("stroke-dasharray") {
            s.dash = v
                .split([',', ' ', '\t', '\n', '\r'])
                .filter(|v| !v.is_empty())
                .take(64)
                .map_while(|v| len(v, Axis::Other))
                .collect();
            if s.dash.iter().any(|d| *d < 0.0) || s.dash.iter().all(|d| *d == 0.0) {
                s.dash.clear();
            }
            // An odd list is read twice to give on/off pairs.
            if s.dash.len() % 2 == 1 {
                s.dash.extend_from_within(..);
            }
        }
        if let Some(v) = get("stroke-dashoffset").and_then(|v| len(v, Axis::Other)) {
            s.dash_offset = v;
        }
        if let Some(v) = get("font-family").and_then(first_family) {
            s.font_family = v;
        }
        if let Some(v) = get("font-weight") {
            s.font_weight = match v {
                "normal" => 400,
                "bold" => 700,
                "bolder" => (self.font_weight + 300).min(900),
                "lighter" => self.font_weight.saturating_sub(300).max(100),
                _ => v
                    .parse::<u16>()
                    .map(|w| w.clamp(1, 1000))
                    .unwrap_or(s.font_weight),
            };
        }
        if let Some(v) = get("font-style") {
            s.italic = v.starts_with("italic") || v.starts_with("oblique");
        }
        if let Some(v) = get("letter-spacing") {
            s.letter_spacing = if v == "normal" {
                0.0
            } else {
                len(v, Axis::X).unwrap_or(0.0)
            };
        }
        if let Some(v) = get("text-anchor") {
            s.anchor = match v {
                "middle" => crate::types::TextAlign::Center,
                "end" => crate::types::TextAlign::Right,
                _ => crate::types::TextAlign::Left,
            };
        }
        if let Some(v) = get("text-decoration").or_else(|| get("text-decoration-line")) {
            s.underline = v.contains("underline");
            s.strikethrough = v.contains("line-through");
        }
        if let Some(v) = get("visibility") {
            s.visible = v != "hidden" && v != "collapse";
        }
        if let Some(v) = p.get("space") {
            s.preserve_space = *v == "preserve";
        }
        if let Some(v) = get("white-space") {
            s.preserve_space = v.starts_with("pre") || v == "break-spaces";
            s.preserve_newlines = s.preserve_space;
        }
        s
    }
}
