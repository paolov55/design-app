//! Gradients.

use super::style::{Fallback, PaintRef, Style, color, opacity};
use super::units::{Axis, length};
use super::{Ctx, Importer, href};
use crate::report::At;
use crate::types::*;
use roxmltree::Node;

/// Longest chain of gradients inheriting from each other.
const MAX_HREF_CHAIN: usize = 16;
const MAX_STOPS: usize = 256;

impl<'a> Importer<'a> {
    /// Turns a `fill` or `stroke` value into a paint. `bbox` is the local box
    /// of the shape being painted.
    pub(super) fn resolve_paint(
        &mut self,
        paint: &PaintRef,
        alpha: f32,
        style: &Style,
        bbox: Option<Rect>,
        ctx: &Ctx,
        at: At<'_>,
    ) -> Option<Paint> {
        match paint {
            PaintRef::None => None,
            PaintRef::Color(c) => Some(Paint::Solid(c.with_opacity(alpha))),
            PaintRef::CurrentColor => Some(Paint::Solid(style.color.with_opacity(alpha))),
            PaintRef::Url(id, fallback) => {
                let fallback = fallback.map(|f| {
                    let color = match f {
                        Fallback::Color(c) => c,
                        Fallback::CurrentColor => style.color,
                    };
                    Paint::Solid(color.with_opacity(alpha))
                });
                let Some(node) = self.ids.get(id.as_str()).copied() else {
                    return fallback;
                };
                match node.tag_name().name() {
                    "linearGradient" | "radialGradient" => {
                        self.gradient(node, alpha, style, bbox, ctx).or(fallback)
                    }
                    other => {
                        let what = if other == "pattern" {
                            "Pattern fills"
                        } else {
                            "This paint"
                        };
                        self.report.dropped(
                            "svg.pattern",
                            Some(at),
                            format!("{what} cannot be imported; a plain color is used instead."),
                        );
                        fallback.or(Some(Paint::Solid(
                            Color::rgb(128, 128, 128).with_opacity(alpha),
                        )))
                    }
                }
            }
        }
    }

    /// The gradient and everything it inherits from, nearest first.
    fn gradient_chain(&self, node: Node<'a, 'a>) -> Vec<Node<'a, 'a>> {
        let mut chain = vec![node];
        while chain.len() < MAX_HREF_CHAIN {
            let next = href(chain[chain.len() - 1])
                .and_then(|h| h.strip_prefix('#'))
                .and_then(|id| self.ids.get(id))
                .filter(|n| n.tag_name().name().ends_with("Gradient"));
            match next {
                Some(n) if !chain.contains(n) => chain.push(*n),
                _ => break,
            }
        }
        chain
    }

    /// The `color` property in effect on `node`.
    fn inherited_color(&self, node: Node<'a, 'a>) -> Color {
        node.ancestors()
            .filter(Node::is_element)
            .take(32)
            .find_map(|n| {
                super::style::props(n, &self.sheet)
                    .get("color")
                    .and_then(|v| color(v))
            })
            .unwrap_or(Color::BLACK)
    }

    /// The gradient that `paint` names, for text: its box is not known here,
    /// so one measured against it comes back in fractions of it.
    pub(super) fn text_gradient(
        &mut self,
        paint: &PaintRef,
        opacity: f32,
        style: &Style,
        ctx: &Ctx,
    ) -> Option<TextGradient> {
        let PaintRef::Url(id, _) = paint else {
            return None;
        };
        let node = self.ids.get(id.as_str()).copied()?;
        if !matches!(node.tag_name().name(), "linearGradient" | "radialGradient") {
            return None;
        }
        let boxed = self
            .gradient_chain(node)
            .iter()
            .find_map(|n| n.attribute("gradientUnits"))
            != Some("userSpaceOnUse");
        let unit = Rect::new(0.0, 0.0, 1.0, 1.0);
        match self.gradient(node, opacity, style, Some(unit), ctx)? {
            Paint::Solid(_) => None,
            paint => Some(TextGradient { paint, boxed }),
        }
    }

    fn gradient(
        &mut self,
        node: Node<'a, 'a>,
        alpha: f32,
        style: &Style,
        bbox: Option<Rect>,
        ctx: &Ctx,
    ) -> Option<Paint> {
        let chain = self.gradient_chain(node);
        // Geometry is only inherited from the same kind of gradient.
        let kind = node.tag_name().name();
        let attr = |name: &str| {
            let shared = matches!(name, "gradientUnits" | "gradientTransform" | "spreadMethod");
            chain
                .iter()
                .filter(|n| shared || n.tag_name().name() == kind)
                .find_map(|n| n.attribute(name))
        };

        let stop_parent = chain
            .iter()
            .find(|n| n.children().any(|c| c.has_tag_name_local("stop")))?;
        let mut stops = Vec::new();
        let mut last = 0.0f32;
        for stop in stop_parent
            .children()
            .filter(|c| c.has_tag_name_local("stop"))
            .take(MAX_STOPS)
        {
            let p = super::style::props(stop, &self.sheet);
            let base = match p.get("stop-color").copied() {
                // `currentColor` is the gradient's color, not the shape's.
                Some("currentColor" | "inherit") => self.inherited_color(stop),
                Some(v) => color(v).unwrap_or(Color::BLACK),
                None => Color::BLACK,
            };
            let a = p
                .get("stop-opacity")
                .and_then(|v| opacity(v))
                .unwrap_or(1.0);
            // Offsets may not go backwards.
            last = p
                .get("offset")
                .and_then(|v| opacity(v))
                .unwrap_or(0.0)
                .max(last);
            stops.push(GradientStop {
                offset: last,
                color: base.with_opacity(a * alpha),
            });
        }
        if stops.len() == 1 {
            return Some(Paint::Solid(stops[0].color));
        }

        if chain.iter().any(|n| n.has_attribute("transform-origin")) {
            self.report.approximated(
                "svg.gradient-origin",
                None,
                "A gradient's rotation center was ignored.",
            );
        }
        let user_space = attr("gradientUnits") == Some("userSpaceOnUse");
        let mut transform = Transform::IDENTITY;
        if !user_space {
            let b = bbox.filter(|b| b.width > 0.0 && b.height > 0.0)?;
            transform = Transform {
                a: b.width,
                b: 0.0,
                c: 0.0,
                d: b.height,
                e: b.x,
                f: b.y,
            };
        }
        if let Some(t) = attr("gradientTransform").and_then(super::parse_transform) {
            transform = transform.then_inner(&t);
        }
        let viewport = if user_space {
            ctx.viewport
        } else {
            super::units::Viewport {
                width: 1.0,
                height: 1.0,
            }
        };
        let coord = |name: &str, default: &str, axis: Axis| {
            length(
                attr(name).unwrap_or(default),
                axis,
                viewport,
                style.font_size,
            )
            .unwrap_or(0.0)
        };
        let spread = match attr("spreadMethod") {
            Some("reflect") => Spread::Reflect,
            Some("repeat") => Spread::Repeat,
            _ => Spread::Pad,
        };

        if attr("color-interpolation") == Some("linearRGB") {
            self.report.approximated(
                "svg.gradient-linear-rgb",
                None,
                "A gradient blends in a different color space.",
            );
        }

        Some(if kind == "linearGradient" {
            Paint::LinearGradient {
                start: Point {
                    x: coord("x1", "0%", Axis::X),
                    y: coord("y1", "0%", Axis::Y),
                },
                end: Point {
                    x: coord("x2", "100%", Axis::X),
                    y: coord("y2", "0%", Axis::Y),
                },
                stops,
                spread,
                transform,
            }
        } else {
            if coord("r", "50%", Axis::Other) <= 0.0 {
                return stops.last().map(|s| Paint::Solid(s.color));
            }
            if attr("fr").is_some() {
                self.report.approximated(
                    "svg.gradient-fr",
                    None,
                    "A radial gradient's inner radius was ignored.",
                );
            }
            let center = Point {
                x: coord("cx", "50%", Axis::X),
                y: coord("cy", "50%", Axis::Y),
            };
            let focal = Point {
                x: attr("fx").map_or(center.x, |_| coord("fx", "50%", Axis::X)),
                y: attr("fy").map_or(center.y, |_| coord("fy", "50%", Axis::Y)),
            };
            Paint::RadialGradient {
                center,
                focal,
                radius: coord("r", "50%", Axis::Other),
                stops,
                spread,
                transform,
            }
        })
    }
}

trait LocalName {
    fn has_tag_name_local(&self, name: &str) -> bool;
}

impl LocalName for Node<'_, '_> {
    fn has_tag_name_local(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }
}
