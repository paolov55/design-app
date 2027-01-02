//! Theme colors, fills, lines and shadows.

use std::collections::HashMap;

use super::EMU_PER_PX;
use super::xml::{self, Node};
use crate::types::*;

#[derive(Clone, Default)]
pub(super) struct Theme {
    colors: HashMap<String, Color>,
    pub major_font: String,
    pub minor_font: String,
    /// Line widths of the theme's three line styles, in EMU.
    lines: Vec<f64>,
    /// The shadow of each of the theme's three effect styles.
    pub shadows: Vec<Option<LayerStyle>>,
}

/// The theme with the colors and fonts a part brings of its own, as charts
/// do.
pub(super) fn overridden(base: &Theme, root: Node<'_>) -> Theme {
    let own = theme_from(root);
    let mut theme = base.clone();
    theme.colors.extend(own.colors);
    if xml::child(root, "fontScheme").is_some() {
        theme.major_font = own.major_font;
        theme.minor_font = own.minor_font;
    }
    theme
}

/// Which theme color each of a slide's color names stands for.
pub(super) type ColorMap = HashMap<String, String>;

pub(super) fn theme(root: Node<'_>) -> Theme {
    xml::child(root, "themeElements").map_or_else(Theme::default, theme_from)
}

/// The schemes written among the children of `elements`.
fn theme_from(elements: Node<'_>) -> Theme {
    let mut theme = Theme::default();
    let bare = Palette {
        theme: &Theme::default(),
        map: &ColorMap::new(),
        placeholder: None,
    };
    if let Some(scheme) = xml::child(elements, "clrScheme") {
        for entry in xml::elements(scheme) {
            if let Some(color) = bare.color(entry) {
                theme.colors.insert(entry.tag_name().name().into(), color);
            }
        }
    }
    if let Some(list) = xml::path(elements, &["fmtScheme", "effectStyleLst"]) {
        let bare = Palette {
            theme: &Theme::default(),
            map: &ColorMap::new(),
            placeholder: None,
        };
        theme.shadows = xml::elements(list).map(|s| bare.shadow(s)).collect();
    }
    let font = |which: &str| {
        xml::path(elements, &["fontScheme", which, "latin"])
            .and_then(|n| xml::attr(n, "typeface"))
            .filter(|f| !f.is_empty())
            .unwrap_or("Calibri")
            .to_string()
    };
    theme.major_font = font("majorFont");
    theme.minor_font = font("minorFont");
    if let Some(list) = xml::path(elements, &["fmtScheme", "lnStyleLst"]) {
        theme.lines = xml::elements(list)
            .map(|line| xml::number(line, "w").unwrap_or(9525.0))
            .collect();
    }
    theme
}

/// How a shape is filled.
#[derive(Clone, Copy)]
pub(super) enum Fill<'a> {
    Empty,
    Solid(Color),
    Gradient(Node<'a>),
    Picture(Node<'a>),
    /// Whatever the group around it is filled with.
    Group,
}

#[derive(Clone, Copy)]
pub(super) struct Palette<'a> {
    pub theme: &'a Theme,
    pub map: &'a ColorMap,
    /// The color a theme style is asked for in.
    pub placeholder: Option<Color>,
}

impl Palette<'_> {
    /// The theme color a name such as "tx1" stands for here.
    pub fn theme_color(&self, name: &str) -> Option<Color> {
        let name = self.map.get(name).map_or(name, String::as_str);
        // Without a map, text is dark and backgrounds are light.
        let name = match name {
            "tx1" => "dk1",
            "tx2" => "dk2",
            "bg1" => "lt1",
            "bg2" => "lt2",
            other => other,
        };
        self.theme.colors.get(name).copied()
    }

    /// The color written inside `node`, with its changes applied.
    pub fn color(&self, node: Node<'_>) -> Option<Color> {
        xml::elements(node).find_map(|n| self.one(n))
    }

    /// The color `node` is, if it is one itself.
    pub fn one(&self, node: Node<'_>) -> Option<Color> {
        let value = xml::attr(node, "val");
        let hex = |text: &str| {
            let n = u32::from_str_radix(text, 16).ok()?;
            (text.len() == 6).then(|| Color::rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
        };
        let base = match node.tag_name().name() {
            "srgbClr" => hex(value?)?,
            "sysClr" => {
                xml::attr(node, "lastClr")
                    .and_then(hex)
                    .unwrap_or(if value == Some("window") {
                        Color::WHITE
                    } else {
                        Color::BLACK
                    })
            }
            "scrgbClr" => {
                let part = |name| (xml::share(node, name).unwrap_or(0.0) * 255.0) as u8;
                Color::rgb(part("r"), part("g"), part("b"))
            }
            "hslClr" => from_hsl(
                xml::number(node, "hue").unwrap_or(0.0) / 60_000.0 / 360.0,
                xml::share(node, "sat").unwrap_or(0.0),
                xml::share(node, "lum").unwrap_or(0.0),
            ),
            "prstClr" => match value? {
                "black" => Color::BLACK,
                "white" => Color::WHITE,
                "red" => Color::rgb(255, 0, 0),
                "green" => Color::rgb(0, 128, 0),
                "blue" => Color::rgb(0, 0, 255),
                "yellow" => Color::rgb(255, 255, 0),
                "gray" | "grey" => Color::rgb(128, 128, 128),
                _ => Color::BLACK,
            },
            "schemeClr" => {
                let name = value?;
                if name == "phClr" {
                    self.placeholder?
                } else {
                    self.theme_color(name)?
                }
            }
            _ => return None,
        };
        Some(changed(base, node))
    }

    /// The fill written among the children of `node`, if it says any.
    pub fn fill<'a>(&self, node: Node<'a>) -> Option<Fill<'a>> {
        xml::elements(node).find_map(|n| self.as_fill(n))
    }

    /// What `node` says, if it is a fill itself.
    pub fn as_fill<'a>(&self, node: Node<'a>) -> Option<Fill<'a>> {
        Some(match node.tag_name().name() {
            "noFill" => Fill::Empty,
            "solidFill" => Fill::Solid(self.color(node)?),
            "gradFill" => Fill::Gradient(node),
            "blipFill" => Fill::Picture(node),
            "grpFill" => Fill::Group,
            "pattFill" => Fill::Solid(self.pattern(node)?),
            _ => return None,
        })
    }

    /// One color that looks like a pattern from a distance: its two colors
    /// mixed by how much of it the front one covers.
    fn pattern(&self, node: Node<'_>) -> Option<Color> {
        let front = xml::child(node, "fgClr").and_then(|c| self.color(c))?;
        let Some(back) = xml::child(node, "bgClr").and_then(|c| self.color(c)) else {
            return Some(front);
        };
        // "pct5" to "pct90" say it; lines and grids cover about a third.
        let share = xml::attr(node, "prst")
            .and_then(|p| p.strip_prefix("pct")?.parse::<u8>().ok())
            .map_or(0.35, |p| f32::from(p.min(100)) / 100.0);
        let mix = |a: u8, b: u8| (f32::from(a) * share + f32::from(b) * (1.0 - share)) as u8;
        Some(Color {
            r: mix(front.r, back.r),
            g: mix(front.g, back.g),
            b: mix(front.b, back.b),
            a: mix(front.a, back.a),
        })
    }

    /// A gradient across a box of the given size.
    pub fn gradient(&self, node: Node<'_>, width: f64, height: f64) -> Option<Paint> {
        let mut stops: Vec<GradientStop> = xml::elements(xml::child(node, "gsLst")?)
            .take(64)
            .filter_map(|stop| {
                Some(GradientStop {
                    offset: xml::share(stop, "pos")?.clamp(0.0, 1.0) as f32,
                    color: self.color(stop)?,
                })
            })
            .collect();
        stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
        if stops.is_empty() {
            return None;
        }
        let center = Point {
            x: width / 2.0,
            y: height / 2.0,
        };
        if xml::child(node, "path").is_some() {
            return Some(Paint::RadialGradient {
                center,
                focal: center,
                radius: width.hypot(height) / 2.0,
                stops,
                spread: Spread::Pad,
                transform: Transform::IDENTITY,
            });
        }
        let angle = xml::child(node, "lin")
            .and_then(|n| xml::number(n, "ang"))
            .map_or(90.0, |a| a / 60_000.0)
            .to_radians();
        let (sin, cos) = angle.sin_cos();
        let half = (width * cos.abs() + height * sin.abs()) / 2.0;
        Some(Paint::LinearGradient {
            start: Point {
                x: center.x - cos * half,
                y: center.y - sin * half,
            },
            end: Point {
                x: center.x + cos * half,
                y: center.y + sin * half,
            },
            stops,
            spread: Spread::Pad,
            transform: Transform::IDENTITY,
        })
    }

    /// The outline `line` (an `a:ln`) asks for. `style` is the color and
    /// number of the theme line style the shape is based on, if any.
    pub fn stroke(&self, line: Option<Node<'_>>, style: Option<(Color, usize)>) -> Option<Stroke> {
        let themed = style.and_then(|(color, index)| {
            let width = *self.theme.lines.get(index.checked_sub(1)?)?;
            Some((color, width))
        });
        let fill = line.and_then(|l| self.fill(l));
        let color = match fill {
            Some(Fill::Empty) => return None,
            Some(Fill::Solid(color)) => color,
            Some(Fill::Gradient(g)) => self.color(xml::path(g, &["gsLst", "gs"])?)?,
            _ => themed?.0,
        };
        let width = line
            .and_then(|l| xml::number(l, "w"))
            .or(themed.map(|t| t.1))
            .unwrap_or(9525.0)
            / EMU_PER_PX;
        if width <= 0.0 {
            return None;
        }
        let kind = |name: &str| line.and_then(|l| xml::child(l, name));
        let dashes: &[f64] = match kind("prstDash").and_then(|d| xml::attr(d, "val")) {
            Some("dot" | "sysDot") => &[1.0, 2.0],
            Some("dash" | "sysDash") => &[4.0, 3.0],
            Some("lgDash") => &[8.0, 3.0],
            Some("dashDot" | "sysDashDot") => &[4.0, 3.0, 1.0, 3.0],
            Some("lgDashDot" | "lgDashDotDot" | "sysDashDotDot") => &[8.0, 3.0, 1.0, 3.0],
            _ => &[],
        };
        // Or a pattern of its own, in shares of the line's width.
        let own: Vec<f64> = kind("custDash")
            .into_iter()
            .flat_map(xml::elements)
            .take(32)
            .flat_map(|ds| {
                ["d", "sp"].map(|name| xml::share(ds, name).unwrap_or(1.0).clamp(0.0, 1000.0))
            })
            .collect();
        let dashes = if own.iter().sum::<f64>() > 0.0 {
            &own[..]
        } else {
            dashes
        };
        Some(Stroke {
            paint: Paint::Solid(color),
            width,
            cap: match line.and_then(|l| xml::attr(l, "cap")) {
                Some("rnd") => LineCap::Round,
                Some("sq") => LineCap::Square,
                _ => LineCap::Butt,
            },
            join: if kind("round").is_some() {
                LineJoin::Round
            } else if kind("bevel").is_some() {
                LineJoin::Bevel
            } else {
                LineJoin::Miter
            },
            miter_limit: 8.0,
            dash: dashes.iter().map(|d| d * width).collect(),
            dash_offset: 0.0,
            align: StrokeAlign::Center,
        })
    }

    /// The drop shadow among the effects of `node`.
    pub fn shadow(&self, node: Node<'_>) -> Option<LayerStyle> {
        let shadow = xml::path(node, &["effectLst", "outerShdw"])?;
        let px = |name| xml::number(shadow, name).unwrap_or(0.0) / EMU_PER_PX;
        // Theirs says where the shadow falls, clockwise; ours where the light
        // is, anticlockwise.
        let falls = xml::number(shadow, "dir").unwrap_or(0.0) / 60_000.0;
        Some(LayerStyle {
            fill_opacity: 1.0,
            effects: vec![Effect::DropShadow(Shadow {
                color: self.color(shadow)?,
                blend: BlendMode::Normal,
                angle: (180.0 - falls).rem_euclid(360.0) as f32,
                distance: px("dist") as f32,
                spread: 0.0,
                size: px("blurRad") as f32,
            })],
        })
    }
}

/// `color` with the changes listed inside its element.
fn changed(mut color: Color, node: Node<'_>) -> Color {
    for change in xml::elements(node) {
        let Some(v) = xml::share(change, "val") else {
            continue;
        };
        match change.tag_name().name() {
            "alpha" => color.a = (v.clamp(0.0, 1.0) * 255.0).round() as u8,
            "alphaMod" => color = color.with_opacity(v as f32),
            "tint" => color = mixed(color, 255.0, v),
            "shade" => color = mixed(color, 0.0, v),
            name @ ("lumMod" | "lumOff" | "satMod") => {
                let (h, mut s, mut l) = to_hsl(color);
                match name {
                    "lumMod" => l *= v,
                    "lumOff" => l += v,
                    _ => s *= v,
                }
                let alpha = color.a;
                color = from_hsl(h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
                color.a = alpha;
            }
            _ => {}
        }
    }
    color
}

/// `keep` of the color and the rest of `other`, mixed in linear light, as
/// Office does its tints and shades.
fn mixed(color: Color, other: f64, keep: f64) -> Color {
    let linear = |v: f64| {
        let v = v / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let mix = |v: u8| {
        let v = linear(f64::from(v)) * keep + linear(other) * (1.0 - keep);
        let v = v.clamp(0.0, 1.0);
        let v = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (v * 255.0).round() as u8
    };
    Color {
        r: mix(color.r),
        g: mix(color.g),
        b: mix(color.b),
        a: color.a,
    }
}

fn to_hsl(c: Color) -> (f64, f64, f64) {
    let [r, g, b] = [c.r, c.g, c.b].map(|v| f64::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h = h.rem_euclid(1.0) * 6.0;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let byte = |v: f64| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::rgb(byte(r), byte(g), byte(b))
}
