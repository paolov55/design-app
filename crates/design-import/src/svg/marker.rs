//! Arrowheads and other markers, drawn as shapes of their own at the points of
//! a line.

use super::style::{Style, props};
use super::units::{Axis, Viewport, length};
use super::{Ctx, Importer, viewbox_transform};
use crate::Result;
use crate::types::*;
use roxmltree::Node;

/// A line with more points than this keeps only the markers up to here.
const MAX_MARKS: usize = 500;

/// A point of a path with the directions the line arrives and leaves in.
struct Vertex {
    at: Point,
    into: Option<(f64, f64)>,
    out: Option<(f64, f64)>,
}

/// The direction from `a` to the first of `to` that is elsewhere.
fn toward(a: Point, to: &[Point]) -> Option<(f64, f64)> {
    to.iter().find_map(|b| {
        let (x, y) = (b.x - a.x, b.y - a.y);
        let length = x.hypot(y);
        (length > 1e-9 && length.is_finite()).then(|| (x / length, y / length))
    })
}

fn vertices(segments: &[PathSegment]) -> Vec<Vertex> {
    let mut out: Vec<Vertex> = Vec::new();
    // Where the current stretch of line began.
    let mut first = 0;
    for segment in segments {
        let from = out.last().map_or(Point { x: 0.0, y: 0.0 }, |v| v.at);
        let (leaving, arriving, to) = match *segment {
            PathSegment::MoveTo(p) => {
                first = out.len();
                out.push(Vertex {
                    at: p,
                    into: None,
                    out: None,
                });
                continue;
            }
            PathSegment::LineTo(p) => (toward(from, &[p]), toward(from, &[p]), p),
            PathSegment::QuadTo(c, p) => (
                toward(from, &[c, p]),
                toward(c, &[p]).or_else(|| toward(from, &[p])),
                p,
            ),
            PathSegment::CubicTo(c, d, p) => (
                toward(from, &[c, d, p]),
                toward(d, &[p])
                    .or_else(|| toward(c, &[p]))
                    .or_else(|| toward(from, &[p])),
                p,
            ),
            PathSegment::Close => {
                let Some(start) = out.get(first).map(|v| (v.at, v.out)) else {
                    continue;
                };
                let back = toward(from, &[start.0]);
                if let Some(last) = out.last_mut() {
                    last.out = back;
                }
                out[first].into = back;
                out.push(Vertex {
                    at: start.0,
                    into: back,
                    out: start.1,
                });
                continue;
            }
        };
        if let Some(last) = out.last_mut() {
            last.out = leaving;
        }
        out.push(Vertex {
            at: to,
            into: arriving,
            out: None,
        });
    }
    out
}

/// The angle a marker points in: halfway between the two directions.
fn heading(v: &Vertex) -> f64 {
    let (x, y) = match (v.into, v.out) {
        (Some(a), Some(b)) => {
            let sum = (a.0 + b.0, a.1 + b.1);
            // The line doubles back: point across it.
            if sum.0.hypot(sum.1) < 1e-6 {
                (-a.1, a.0)
            } else {
                sum
            }
        }
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => (1.0, 0.0),
    };
    y.atan2(x)
}

impl<'a> Importer<'a> {
    /// The markers that `style` puts on a line, as layers in drawing order.
    pub(super) fn markers(
        &mut self,
        geometry: &Geometry,
        style: &Style,
        ctx: &Ctx,
    ) -> Result<Vec<Layer>> {
        let mut layers = Vec::new();
        let Geometry::Path(segments) = geometry else {
            return Ok(layers);
        };
        if style.markers.iter().all(Option::is_none) {
            return Ok(layers);
        }
        let points = vertices(segments);
        let last = points.len().saturating_sub(1);
        for (i, point) in points.iter().enumerate().take(MAX_MARKS) {
            // A lone point has both a start and an end.
            let kinds = [
                (i == 0).then_some(0),
                (i > 0 && i < last).then_some(1),
                (i == last).then_some(2),
            ];
            for kind in kinds.into_iter().flatten() {
                let Some(marker) = style.markers[kind]
                    .as_deref()
                    .and_then(|id| self.ids.get(id).copied())
                    .filter(|n| n.tag_name().name() == "marker")
                else {
                    continue;
                };
                layers.extend(self.marker(marker, point, kind == 0, style, ctx)?);
            }
        }
        Ok(layers)
    }

    fn marker(
        &mut self,
        marker: Node<'a, 'a>,
        point: &Vertex,
        start: bool,
        line: &Style,
        ctx: &Ctx,
    ) -> Result<Vec<Layer>> {
        if self.use_stack.contains(&marker.id()) {
            return Ok(Vec::new());
        }
        let size = |name: &str, axis, default: f64| {
            marker
                .attribute(name)
                .and_then(|v| length(v, axis, ctx.viewport, line.font_size))
                .unwrap_or(default)
        };
        let (width, height) = (
            size("markerWidth", Axis::X, 3.0),
            size("markerHeight", Axis::Y, 3.0),
        );
        let scale = if marker.attribute("markerUnits") == Some("userSpaceOnUse") {
            1.0
        } else {
            line.stroke_width
        };
        if !(width > 0.0 && height > 0.0 && scale > 0.0) {
            return Ok(Vec::new());
        }
        let view = marker
            .attribute("viewBox")
            .and_then(|v| v.parse::<svgtypes::ViewBox>().ok())
            .map(|v| Rect::new(v.x, v.y, v.w, v.h))
            .filter(|v| v.width > 0.0 && v.height > 0.0);
        let fit = view.map_or(Transform::IDENTITY, |v| {
            let port = Rect::new(0.0, 0.0, width, height);
            viewbox_transform(v, marker.attribute("preserveAspectRatio"), port)
        });
        // The point of the marker that goes on the line's.
        let inside = view.unwrap_or(Rect::new(0.0, 0.0, width, height));
        let reference = |name: &str, axis, low: f64, span: f64| match marker.attribute(name) {
            Some("left" | "top") => low,
            Some("center") => low + span / 2.0,
            Some("right" | "bottom") => low + span,
            _ => size(name, axis, 0.0),
        };
        let at = fit.apply(
            reference("refX", Axis::X, inside.x, inside.width),
            reference("refY", Axis::Y, inside.y, inside.height),
        );
        let angle = match marker.attribute("orient").map(str::trim) {
            Some("auto") => heading(point),
            Some("auto-start-reverse") if start => heading(point) + std::f64::consts::PI,
            Some("auto-start-reverse") => heading(point),
            Some(v) => v
                .parse::<svgtypes::Angle>()
                .ok()
                .map_or(0.0, |a| match a.unit {
                    svgtypes::AngleUnit::Degrees => a.number.to_radians(),
                    svgtypes::AngleUnit::Gradians => a.number * std::f64::consts::PI / 200.0,
                    svgtypes::AngleUnit::Radians => a.number,
                    svgtypes::AngleUnit::Turns => a.number * std::f64::consts::TAU,
                }),
            None => 0.0,
        };
        let (sin, cos) = angle.sin_cos();
        let turn = Transform {
            a: cos * scale,
            b: sin * scale,
            c: -sin * scale,
            d: cos * scale,
            e: point.at.x,
            f: point.at.y,
        };
        let place = ctx
            .transform
            .then_inner(&turn)
            .then_inner(&Transform::translate(-at.x, -at.y))
            .then_inner(&fit);

        // A marker takes its style from where it is defined, and may ask for
        // the line's paint.
        let viewport = Viewport {
            width: inside.width,
            height: inside.height,
        };
        let mut inherited = Style {
            context: Some(Box::new((line.fill.clone(), line.stroke.clone()))),
            ..Style::default()
        };
        let mut ancestors: Vec<_> = marker.ancestors().filter(Node::is_element).collect();
        ancestors.reverse();
        for node in ancestors {
            inherited = inherited.inherit(&props(node, &self.sheet), ctx.viewport);
        }
        let inner = Ctx {
            style: inherited,
            transform: place,
            viewport,
            depth: ctx.depth + 1,
        };
        self.use_stack.push(marker.id());
        let found = self.children(marker, &inner);
        self.use_stack.pop();
        found
    }
}
