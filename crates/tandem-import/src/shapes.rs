//! Shapes the app can keep editable: rectangles and ellipses, turned or not,
//! and every other outline as a path, with plain or gradient fills.

use crate::outlines;
use design_import as di;
use tandem_core::vector_tools::kurbo::{Affine, BezPath, PathEl, Point, Shape as _, Vec2};
use tandem_core::vector_tools::paint::{Color, Gradient, GradientKind, Spread, Stop};
use tandem_core::vector_tools::{FillRule, Path};
use tandem_core::{Cap, FillStyle, Join, LayerKind, LineStyle, Props, Rect, StrokeAlign, outline};

/// Outlines with more points than this are too heavy to edit.
const MAX_ANCHORS: usize = 20_000;

pub(crate) struct Editable {
    pub kind: LayerKind,
    /// The box before turning, in document coordinates.
    pub rect: di::Rect,
    /// The box that holds everything once turned.
    pub bounds: di::Rect,
    /// Degrees clockwise about the centre of `rect`.
    pub rotation: f32,
    /// Lengths are document pixels.
    pub props: Props,
    /// For a pattern fill, maps its tile to the box before turning, measured
    /// from the box's top left corner.
    pub tiles: Option<Affine>,
}

/// `None` when only a picture can show the shape faithfully.
pub(crate) fn editable(layer: &di::Layer, shape: &di::Shape) -> Option<Editable> {
    let t = affine(&layer.transform);
    let frame = Frame::of(t)?;
    let (fill_solid, gradient) = match &shape.fill {
        None => ([0; 4], None),
        Some(di::Paint::Solid(c)) => (rgba(*c), None),
        Some(di::Paint::Pattern { .. }) => ([0; 4], None),
        Some(paint) => ([0; 4], Some(paint)),
    };
    let pattern = match &shape.fill {
        Some(di::Paint::Pattern { transform, .. }) => Some(affine(transform)),
        _ => None,
    };
    let mut props = Props {
        fill: fill_solid,
        ..Props::default()
    };
    if let Some(stroke) = &shape.stroke {
        line(&mut props, stroke, &frame)?;
        if stroke.join == di::LineJoin::Miter
            && miter_matters(&outline_of(&shape.geometry), stroke.miter_limit)
        {
            return None;
        }
    }
    // Where dashes start depends on where the outline starts, which only a path
    // remembers.
    let primitive = if props.line.dash > 0.0 {
        None
    } else {
        primitive(&shape.geometry, &frame)
    };

    let (kind, rect, rotation, radius) = match primitive {
        Some((kind, local, radius, own_turn)) => {
            let center = t * local.center();
            let (mut w, mut h) = (local.width() * frame.sx, local.height() * frame.sy);
            // Rectangles and ellipses look the same after half a turn, and a
            // quarter turn only swaps their sides.
            let mut turn = frame.angle + own_turn;
            turn -= 180.0 * (turn / 180.0).round();
            if turn.abs() < 0.01 {
                turn = 0.0;
            } else if (turn.abs() - 90.0).abs() < 0.01 {
                turn = 0.0;
                std::mem::swap(&mut w, &mut h);
            }
            let rect = di::Rect::new(center.x - w / 2.0, center.y - h / 2.0, w, h);
            (kind, rect, turn, radius * frame.sx)
        }
        None => {
            // A shape with nothing to show is left out rather than kept.
            let empty = fill_solid[3] == 0 && gradient.is_none() && pattern.is_none();
            if empty && props.stroke_width <= 0.0 {
                return None;
            }
            let mut path = Path::from_bez(&(t * outline_of(&shape.geometry)));
            if path.subpaths.iter().map(|s| s.anchors.len()).sum::<usize>() > MAX_ANCHORS {
                return None;
            }
            path.fill_rule = match shape.fill_rule {
                di::FillRule::NonZero => FillRule::NonZero,
                di::FillRule::EvenOdd => FillRule::EvenOdd,
            };
            let (unit, b) = outline::split(&path)?;
            props.outline = Some(unit);
            let rect = di::Rect::new(
                f64::from(b.x),
                f64::from(b.y),
                f64::from(b.w),
                f64::from(b.h),
            );
            (LayerKind::Path, rect, 0.0, 0.0)
        }
    };
    props.corner_radius = radius as f32;

    let center = Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
    let turned = Affine::rotate_about(rotation.to_radians(), center);
    if let Some(paint) = gradient {
        // Document coordinates to the box, whose corners are (0,0) and (1,1).
        let to_box = Affine::scale_non_uniform(1.0 / rect.width, 1.0 / rect.height)
            * Affine::translate((-rect.x, -rect.y))
            * turned.inverse()
            * t;
        let gradient = gradient_of(paint, to_box)?;
        // Shown if the gradient is switched off.
        props.fill = gradient.stops.first().map_or([0; 4], |s| s.color.0);
        props.fill_style = FillStyle::Gradient(gradient);
    }
    let tiles = pattern
        .map(|pattern| Affine::translate((-rect.x, -rect.y)) * turned.inverse() * t * pattern);
    let corners = turned.transform_rect_bbox(tandem_core::vector_tools::kurbo::Rect::new(
        rect.x,
        rect.y,
        rect.x + rect.width,
        rect.y + rect.height,
    ));
    Some(Editable {
        kind,
        rect,
        bounds: di::Rect::new(corners.x0, corners.y0, corners.width(), corners.height()),
        rotation: rotation as f32,
        props,
        tiles,
    })
}

pub(crate) fn affine(t: &di::Transform) -> Affine {
    Affine::new([t.a, t.b, t.c, t.d, t.e, t.f])
}

/// A transform seen as a turn and a stretch.
pub(crate) struct Frame {
    pub sx: f64,
    pub sy: f64,
    /// Degrees clockwise of the local x axis.
    pub angle: f64,
    pub skewed: bool,
    pub mirrored: bool,
    /// Lines keep their width in every direction.
    pub even: bool,
    /// What a length grows by, on average.
    pub scale: f64,
}

impl Frame {
    pub fn of(t: Affine) -> Option<Frame> {
        let [a, b, c, d, ..] = t.as_coeffs();
        let (sx, sy) = (a.hypot(b), c.hypot(d));
        let det = a * d - b * c;
        if !(det.abs() > 1e-9 && sx.is_finite() && sy.is_finite()) {
            return None;
        }
        let skewed = (a * c + b * d).abs() > 0.01 * sx * sy;
        Some(Frame {
            sx,
            sy,
            angle: b.atan2(a).to_degrees(),
            skewed,
            mirrored: det < 0.0,
            even: !skewed && (sx - sy).abs() <= 0.01 * sx.max(sy),
            scale: det.abs().sqrt(),
        })
    }
}

/// A rectangle or ellipse in local coordinates, with its corner radius.
fn primitive(
    geometry: &di::Geometry,
    frame: &Frame,
) -> Option<(LayerKind, tandem_core::vector_tools::kurbo::Rect, f64, f64)> {
    use tandem_core::vector_tools::kurbo::Rect as Area;
    if frame.skewed {
        return None;
    }
    let area = |r: &di::Rect| Area::new(r.x, r.y, r.x + r.width, r.y + r.height);
    match geometry {
        di::Geometry::Rect { rect, rx, ry }
            if (rx - ry).abs() < 0.01 && (*rx == 0.0 || frame.even) =>
        {
            Some((LayerKind::Rect, area(rect), *rx, 0.0))
        }
        di::Geometry::Ellipse { center, rx, ry } => Some((
            LayerKind::Ellipse,
            Area::new(center.x - rx, center.y - ry, center.x + rx, center.y + ry),
            0.0,
            0.0,
        )),
        di::Geometry::Path(segments) => {
            if let Some(rect) = crate::convert::path_rect(segments) {
                return Some((LayerKind::Rect, area(&rect), 0.0, 0.0));
            }
            let found = outlines::recognise(&outline_of(geometry))?;
            // Round corners and turned boxes do not survive being stretched.
            let plain = found.radius == 0.0 && found.turn == 0.0;
            if !plain && !frame.even {
                return None;
            }
            let kind = if found.ellipse {
                LayerKind::Ellipse
            } else {
                LayerKind::Rect
            };
            Some((kind, found.rect, found.radius, found.turn))
        }
        di::Geometry::Rect { .. } => None,
    }
}

pub(crate) fn outline_of(geometry: &di::Geometry) -> BezPath {
    let mut path = BezPath::new();
    let point = |p: &di::Point| Point::new(p.x, p.y);
    match geometry {
        di::Geometry::Path(segments) => {
            for segment in segments {
                // A drawing command needs a starting point.
                if path.elements().is_empty() && !matches!(segment, di::PathSegment::MoveTo(_)) {
                    path.move_to((0.0, 0.0));
                }
                match segment {
                    di::PathSegment::MoveTo(p) => path.move_to(point(p)),
                    di::PathSegment::LineTo(p) => path.line_to(point(p)),
                    di::PathSegment::QuadTo(c, p) => path.quad_to(point(c), point(p)),
                    di::PathSegment::CubicTo(c, d, p) => {
                        path.curve_to(point(c), point(d), point(p));
                    }
                    di::PathSegment::Close => path.close_path(),
                }
            }
        }
        di::Geometry::Ellipse { center, rx, ry } => {
            path = tandem_core::vector_tools::kurbo::Ellipse::new(point(center), (*rx, *ry), 0.0)
                .to_path(0.01);
        }
        di::Geometry::Rect { rect: r, rx, ry } => {
            let (rx, ry) = (rx.min(r.width / 2.0), ry.min(r.height / 2.0));
            let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.width, r.y + r.height);
            // How far along a corner the handles of a quarter circle sit.
            let k = 1.0 - 0.552_284_8;
            path.move_to((x0 + rx, y0));
            path.line_to((x1 - rx, y0));
            path.curve_to((x1 - rx * k, y0), (x1, y0 + ry * k), (x1, y0 + ry));
            path.line_to((x1, y1 - ry));
            path.curve_to((x1, y1 - ry * k), (x1 - rx * k, y1), (x1 - rx, y1));
            path.line_to((x0 + rx, y1));
            path.curve_to((x0 + rx * k, y1), (x0, y1 - ry * k), (x0, y1 - ry));
            path.line_to((x0, y0 + ry));
            path.curve_to((x0, y0 + ry * k), (x0 + rx * k, y0), (x0 + rx, y0));
            path.close_path();
        }
    }
    path
}

fn line(props: &mut Props, stroke: &di::Stroke, frame: &Frame) -> Option<()> {
    let di::Paint::Solid(color) = &stroke.paint else {
        return None;
    };
    // A stretched line has a different width across and along.
    if !frame.even {
        return None;
    }
    let (mut dash, mut gap) = match stroke.dash.as_slice() {
        [] => (0.0, 0.0),
        [dash] => (*dash, *dash),
        [dash, gap] => (*dash, *gap),
        _ => return None,
    };
    // No gaps is a solid line. Dots made of caps alone are beyond the app.
    if gap <= 0.0 {
        (dash, gap) = (0.0, 0.0);
    } else if dash <= 0.0 {
        return None;
    }
    if dash > 0.0 && stroke.dash_offset.abs() > 0.01 {
        return None;
    }
    props.stroke = rgba(*color);
    props.stroke_width = (stroke.width * frame.scale) as f32;
    props.line = LineStyle {
        cap: match stroke.cap {
            di::LineCap::Butt => Cap::Butt,
            di::LineCap::Round => Cap::Round,
            di::LineCap::Square => Cap::Square,
        },
        join: match stroke.join {
            di::LineJoin::Miter => Join::Miter,
            di::LineJoin::Round => Join::Round,
            di::LineJoin::Bevel => Join::Bevel,
        },
        dash: (dash * frame.scale) as f32,
        gap: (gap * frame.scale) as f32,
        align: match stroke.align {
            di::StrokeAlign::Center => StrokeAlign::Center,
            di::StrokeAlign::Inside => StrokeAlign::Inside,
            di::StrokeAlign::Outside => StrokeAlign::Outside,
        },
        ..LineStyle::default()
    };
    Some(())
}

/// Whether some corner is sharp enough to be drawn differently under `limit`
/// than under the app's own miter limit.
fn miter_matters(path: &BezPath, limit: f64) -> bool {
    const APP_LIMIT: f64 = 4.0;
    let (low, high) = (limit.min(APP_LIMIT), limit.max(APP_LIMIT));
    // How far a miter at this turn reaches, in half widths.
    let sharp = |into: Vec2, out: Vec2| {
        let (into, out) = (into.normalize(), out.normalize());
        let ratio = (2.0 / (1.0 + into.dot(out)).max(1e-12)).sqrt();
        ratio.is_finite() && ratio > low && ratio <= high
    };
    let mut first: Option<Vec2> = None;
    let mut last: Option<Vec2> = None;
    let (mut start, mut at) = (Point::ZERO, Point::ZERO);
    for element in path.elements() {
        let points = match *element {
            PathEl::MoveTo(p) => {
                (first, last, start, at) = (None, None, p, p);
                continue;
            }
            PathEl::LineTo(p) => [p, p, p],
            PathEl::QuadTo(c, p) => [c, c, p],
            PathEl::CurveTo(c, d, p) => [c, d, p],
            PathEl::ClosePath => [start, start, start],
        };
        let [a, b, end] = points;
        let leaving = [a, b, end]
            .into_iter()
            .map(|p| p - at)
            .find(|v| v.hypot() > 1e-9);
        let arriving = [b, a, at]
            .into_iter()
            .map(|p| end - p)
            .find(|v| v.hypot() > 1e-9);
        if let (Some(leaving), Some(arriving)) = (leaving, arriving) {
            if last.is_some_and(|into| sharp(into, leaving)) {
                return true;
            }
            first = first.or(Some(leaving));
            last = Some(arriving);
        }
        at = end;
        if matches!(element, PathEl::ClosePath)
            && let (Some(into), Some(out)) = (last, first)
            && sharp(into, out)
        {
            return true;
        }
    }
    false
}

/// The app's gradients are laid over the layer's box and do not repeat.
pub(crate) fn gradient_of(paint: &di::Paint, to_box: Affine) -> Option<Gradient> {
    let stops = |stops: &[di::GradientStop]| -> Option<Vec<Stop>> {
        let mut out: Vec<Stop> = stops
            .iter()
            .map(|s| Stop {
                offset: f64::from(s.offset.clamp(0.0, 1.0)),
                color: Color(rgba(s.color)),
            })
            .collect();
        out.sort_by(|a, b| a.offset.total_cmp(&b.offset));
        (out.len() >= 2).then_some(out)
    };
    let (kind, stops) = match paint {
        di::Paint::Solid(_) | di::Paint::Pattern { .. } => return None,
        di::Paint::LinearGradient {
            start,
            end,
            stops: s,
            spread,
            transform,
        } => {
            if *spread != di::Spread::Pad {
                return None;
            }
            let m = to_box * affine(transform);
            let (start, end) = (Point::new(start.x, start.y), Point::new(end.x, end.y));
            let [a, b, c, d, ..] = m.as_coeffs();
            // Lines of one color run across the gradient. Carry one over, and
            // run the new gradient at right angles to it.
            let along = end - start;
            let across = (-along.y, along.x);
            let band = (a * across.0 + c * across.1, b * across.0 + d * across.1);
            let length = band.0.hypot(band.1);
            if length.is_nan() || length <= 1e-9 {
                return None;
            }
            let normal = Vec2::new(band.1, -band.0) / length;
            let from = m * start;
            let reach = (m * end - from).dot(normal);
            if reach.abs() < 1e-6 {
                return None;
            }
            let to = from + normal * reach;
            (GradientKind::Linear { from, to }, stops(s)?)
        }
        di::Paint::RadialGradient {
            center,
            focal,
            radius,
            stops: s,
            spread,
            transform,
        } => {
            let off_center = (focal.x - center.x).hypot(focal.y - center.y);
            let frame = Frame::of(to_box * affine(transform))?;
            // The app's radial gradients are circles in the box, from the middle.
            if *spread != di::Spread::Pad || off_center > 0.02 * radius || !frame.even {
                return None;
            }
            let center = to_box * affine(transform) * Point::new(center.x, center.y);
            let kind = GradientKind::Radial {
                center,
                radius: radius * frame.scale,
            };
            (kind, stops(s)?)
        }
    };
    Some(Gradient {
        kind,
        stops,
        spread: Spread::Pad,
    })
}

pub(crate) fn rgba(c: di::Color) -> [u8; 4] {
    [c.r, c.g, c.b, c.a]
}

/// The box of an item within its artboard.
pub(crate) fn local(r: di::Rect, area: di::Rect) -> Rect {
    Rect::new(
        (r.x - area.x) as f32,
        (r.y - area.y) as f32,
        r.width as f32,
        r.height as f32,
    )
}
