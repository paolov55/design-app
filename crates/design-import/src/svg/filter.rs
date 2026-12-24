//! Filters that amount to a layer effect: the drop and inner shadows that
//! Figma, other design tools and CSS write.

use roxmltree::Node;
use simplecss::StyleSheet;

use super::style;
use crate::types::{BlendMode, Color, Effect, LayerStyle, Shadow, Transform};

/// The shadows of a filter, in the units of the element that uses it.
#[derive(Default)]
pub(super) struct Reading {
    shadows: Vec<Found>,
    /// A blur of the drawing itself, as a standard deviation.
    blur: f64,
    /// Whether the shadows and the blur are all the filter does.
    pub complete: bool,
}

#[derive(Default)]
struct Found {
    dx: f64,
    dy: f64,
    sigma: f64,
    spread: f64,
    color: Option<[u8; 3]>,
    alpha: Option<f32>,
    blend: BlendMode,
    inner: bool,
    /// Set once something has moved, grown or blurred the layer.
    started: bool,
    /// Whether that was the layer's outline, and not the drawing.
    outline: bool,
}

impl Reading {
    /// Keeps what one chain of primitives made, if it is a shadow. A drawing
    /// that is only moved or blurred is not one.
    fn finish(&mut self, found: Found) {
        if found.started {
            if found.outline || found.color.is_some() {
                self.shadows.push(found);
            } else {
                self.complete = false;
            }
        }
    }

    /// The blur of the element itself, in document pixels. Only a filter that
    /// does nothing else has one that can be kept.
    pub fn blur(&self, t: &Transform) -> f64 {
        if !self.shadows.is_empty() {
            return 0.0;
        }
        self.blur.max(0.0) * (t.a * t.d - t.b * t.c).abs().sqrt()
    }

    /// The effects, with lengths in document pixels. `t` takes the element's
    /// units to the document.
    pub fn style(&self, t: &Transform) -> Option<LayerStyle> {
        let effects: Vec<_> = self.shadows.iter().map(|s| effect(s, t)).collect();
        (!effects.is_empty()).then_some(LayerStyle {
            fill_opacity: 1.0,
            effects,
        })
    }
}

fn effect(found: &Found, t: &Transform) -> Effect {
    let scale = (t.a * t.d - t.b * t.c).abs().sqrt();
    let x = t.a * found.dx + t.c * found.dy;
    let y = t.b * found.dx + t.d * found.dy;
    let distance = x.hypot(y);
    // The angle points at the light, away from where the shadow falls.
    let angle = if distance > 1e-6 {
        y.atan2(-x).to_degrees()
    } else {
        90.0
    };
    let spread = found.spread.max(0.0) * scale;
    let size = 2.0 * found.sigma.max(0.0) * scale + spread;
    let [r, g, b] = found.color.unwrap_or([0, 0, 0]);
    let shadow = Shadow {
        color: Color {
            r,
            g,
            b,
            a: (found.alpha.unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8,
        },
        blend: found.blend,
        angle: angle as f32,
        distance: distance as f32,
        spread: if size > 0.0 {
            (spread / size * 100.0) as f32
        } else {
            0.0
        },
        size: size as f32,
    };
    if found.inner {
        Effect::InnerShadow(shadow)
    } else {
        Effect::DropShadow(shadow)
    }
}

fn numbers(value: &str) -> Vec<f64> {
    value
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|v| !v.is_empty())
        .filter_map(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .take(20)
        .collect()
}

fn attr(node: Node<'_, '_>, name: &str, default: f64) -> f64 {
    node.attribute(name)
        .and_then(|v| numbers(v).first().copied())
        .unwrap_or(default)
}

/// Reads a `<filter>` element.
pub(super) fn element(filter: Node<'_, '_>, sheet: &StyleSheet<'_>) -> Reading {
    let mut reading = Reading {
        shadows: Vec::new(),
        blur: 0.0,
        complete: true,
    };
    if filter.attribute("primitiveUnits") == Some("objectBoundingBox") {
        reading.complete = false;
        return reading;
    }
    let flood = |node, found: &mut Found| {
        let props = style::props(node, sheet);
        let opacity = props
            .get("flood-opacity")
            .and_then(|v| style::opacity(v))
            .unwrap_or(1.0);
        // Exporters clear the background with a see-through flood.
        if opacity > 0.0 {
            let color = props.get("flood-color").and_then(|v| style::color(v));
            let color = color.unwrap_or(Color::BLACK);
            found.color = Some([color.r, color.g, color.b]);
            found.alpha = Some(opacity * f32::from(color.a) / 255.0);
        }
    };
    let mut found = Found::default();
    for node in filter.children().filter(Node::is_element).take(100) {
        found.outline |= node.attribute("in") == Some("SourceAlpha");
        match node.tag_name().name() {
            "feDropShadow" => {
                let sigma = node.attribute("stdDeviation").map(numbers);
                let mut shadow = Found {
                    dx: attr(node, "dx", 2.0),
                    dy: attr(node, "dy", 2.0),
                    sigma: sigma.and_then(|s| s.first().copied()).unwrap_or(2.0),
                    ..Found::default()
                };
                flood(node, &mut shadow);
                reading.shadows.push(shadow);
            }
            "feFlood" => flood(node, &mut found),
            "feMorphology" => {
                found.spread = attr(node, "radius", 0.0);
                found.started = true;
            }
            "feOffset" => {
                found.dx = attr(node, "dx", 0.0);
                found.dy = attr(node, "dy", 0.0);
                found.started = true;
            }
            "feGaussianBlur" => {
                let input = node.attribute("in");
                // A blur of the drawing itself is not a shadow.
                // Exporters name the drawing on a cleared background "shape".
                if matches!(input, Some("SourceGraphic" | "shape"))
                    || (input.is_none() && !found.started)
                {
                    if reading.blur > 0.0 {
                        reading.complete = false;
                    }
                    reading.blur = attr(node, "stdDeviation", 0.0);
                } else {
                    found.sigma = attr(node, "stdDeviation", 0.0);
                    found.started = true;
                }
            }
            "feColorMatrix" => {
                let v = node.attribute("values").map(numbers).unwrap_or_default();
                let kind = node.attribute("type").unwrap_or("matrix");
                if kind != "matrix" || v.len() != 20 || v[15..18] != [0.0; 3] {
                    reading.complete = false;
                } else if v[18] > 1.0 {
                    // Hardens the outline, to cut the shadow out from under it.
                } else if [0, 1, 2, 5, 6, 7, 10, 11, 12].iter().all(|i| v[*i] == 0.0) {
                    let byte = |c: f64| (c * 255.0).round().clamp(0.0, 255.0) as u8;
                    found.color = Some([byte(v[4]), byte(v[9]), byte(v[14])]);
                    found.alpha = Some(v[18] as f32);
                } else {
                    reading.complete = false;
                }
            }
            "feComposite" => {
                found.inner |=
                    node.attribute("operator") == Some("arithmetic") && attr(node, "k2", 0.0) < 0.0;
            }
            tag @ ("feBlend" | "feMerge") => {
                if tag == "feBlend"
                    && let Some(mode) = node.attribute("mode").and_then(style::blend_mode)
                {
                    found.blend = mode;
                }
                reading.finish(std::mem::take(&mut found));
            }
            "title" | "desc" => {}
            _ => reading.complete = false,
        }
    }
    reading.finish(found);
    // Only one of the two can be kept.
    reading.complete &= reading.blur <= 0.0 || reading.shadows.is_empty();
    reading
}

/// Reads the CSS form, `drop-shadow(2px 4px 6px black)`, once or repeated.
pub(super) fn css(value: &str) -> Reading {
    let mut reading = Reading {
        shadows: Vec::new(),
        blur: 0.0,
        complete: true,
    };
    let mut rest = value.trim();
    if let Some(inside) = rest.strip_prefix("blur(") {
        // The style sheet reader can drop the final parenthesis.
        let inside = inside.strip_suffix(')').unwrap_or(inside).trim();
        let length = inside.strip_suffix("px").unwrap_or(inside);
        match length.parse::<f64>() {
            Ok(v) if v.is_finite() => reading.blur = v,
            _ => reading.complete = false,
        }
        return reading;
    }
    while let Some(after) = rest.strip_prefix("drop-shadow(") {
        // The color may have parentheses of its own.
        let mut depth = 0;
        let end = after.find(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth < 0
        });
        // The style sheet reader can drop the final parenthesis.
        let (inside, tail) = match end {
            Some(end) => (&after[..end], &after[end + 1..]),
            None => (after, ""),
        };
        let mut lengths = Vec::new();
        let mut color = String::new();
        let mut depth = 0;
        for word in inside.split_inclusive(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0 && c == ' '
        }) {
            let word = word.trim();
            match word.strip_suffix("px").unwrap_or(word).parse::<f64>() {
                Ok(v) if v.is_finite() => lengths.push(v),
                _ => color.push_str(word),
            }
        }
        if let [dx, dy, ref more @ ..] = lengths[..] {
            let color = style::color(&color).unwrap_or(Color::BLACK);
            reading.shadows.push(Found {
                dx,
                dy,
                sigma: more.first().copied().unwrap_or(0.0),
                color: Some([color.r, color.g, color.b]),
                alpha: Some(f32::from(color.a) / 255.0),
                ..Found::default()
            });
        } else {
            reading.complete = false;
        }
        rest = tail.trim_start();
    }
    reading.complete &= rest.is_empty();
    reading
}
