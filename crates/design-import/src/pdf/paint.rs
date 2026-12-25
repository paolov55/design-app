//! PDF colors, gradients, strokes and geometry.

use hayro_interpret::color::ColorSpace;
use hayro_interpret::kurbo::{Affine, BezPath, PathEl, Point as KPoint};
use hayro_interpret::pattern::Pattern;
use hayro_interpret::shading::ShadingType;
use hayro_interpret::{BlendMode as PdfBlend, Paint as PdfPaint};
use tandem_i18n::tr;

use crate::types::{
    BlendMode, Color, Geometry, GradientStop, Paint, PathSegment, Point, Rect, Spread, Transform,
};

pub(super) fn transform(a: Affine) -> Transform {
    let [a, b, c, d, e, f] = a.as_coeffs();
    Transform { a, b, c, d, e, f }
}

pub(super) fn blend(mode: PdfBlend) -> BlendMode {
    match mode {
        PdfBlend::Normal => BlendMode::Normal,
        PdfBlend::Multiply => BlendMode::Multiply,
        PdfBlend::Screen => BlendMode::Screen,
        PdfBlend::Overlay => BlendMode::Overlay,
        PdfBlend::Darken => BlendMode::Darken,
        PdfBlend::Lighten => BlendMode::Lighten,
        PdfBlend::ColorDodge => BlendMode::ColorDodge,
        PdfBlend::ColorBurn => BlendMode::ColorBurn,
        PdfBlend::HardLight => BlendMode::HardLight,
        PdfBlend::SoftLight => BlendMode::SoftLight,
        PdfBlend::Difference => BlendMode::Difference,
        PdfBlend::Exclusion => BlendMode::Exclusion,
        PdfBlend::Hue => BlendMode::Hue,
        PdfBlend::Saturation => BlendMode::Saturation,
        PdfBlend::Color => BlendMode::Color,
        PdfBlend::Luminosity => BlendMode::Luminosity,
    }
}

/// What a PDF paint turned into.
pub(super) struct Converted {
    pub paint: Paint,
    /// Set when the result only approximates the source.
    pub lost: Option<&'static str>,
}

fn solid(rgba: [u8; 4]) -> Color {
    Color {
        r: rgba[0],
        g: rgba[1],
        b: rgba[2],
        a: rgba[3],
    }
}

/// `to_local` maps document coordinates to the coordinates of the painted shape.
pub(super) fn convert(paint: &PdfPaint<'_>, to_local: Affine) -> Converted {
    let exact = |paint| Converted { paint, lost: None };
    match paint {
        PdfPaint::Color(color) => exact(Paint::Solid(solid(color.to_rgba().to_rgba8()))),
        PdfPaint::Pattern(pattern) => match pattern.as_ref() {
            Pattern::Shading(shading) => {
                let space = &shading.shading.color_space;
                let opacity = shading.opacity;
                match shading.shading.shading_type.as_ref() {
                    ShadingType::RadialAxial {
                        coords,
                        domain,
                        function,
                        axial,
                        ..
                    } => {
                        let sample = |t: f32| {
                            let mut out = [0.0f32; 32];
                            let n = usize::from(space.num_components()).min(out.len());
                            // Just inside the ends: a stitched function can
                            // hold a different color on the very boundary.
                            let t = t.clamp(1e-4, 1.0 - 1e-4);
                            let at = domain[0] + (domain[1] - domain[0]) * t;
                            function.eval(&[at], &mut out[..n])?;
                            Some(solid(space.to_rgba(&out[..n], opacity).to_rgba8()))
                        };
                        let Some(stops) = stops(sample) else {
                            return flat(space, opacity);
                        };
                        let matrix = transform(to_local * shading.matrix);
                        let c = coords.map(f64::from);
                        if *axial {
                            exact(Paint::LinearGradient {
                                start: Point { x: c[0], y: c[1] },
                                end: Point { x: c[2], y: c[3] },
                                stops,
                                spread: Spread::Pad,
                                transform: matrix,
                            })
                        } else {
                            radial(c, stops, matrix)
                        }
                    }
                    _ => flat(space, opacity),
                }
            }
            Pattern::Tiling(_) => Converted {
                paint: Paint::Solid(Color {
                    r: 128,
                    g: 128,
                    b: 128,
                    a: 255,
                }),
                lost: Some(tr("A repeating pattern fill was replaced with grey.")),
            },
        },
    }
}

/// A PDF blends from one circle to another, `x0 y0 r0 x1 y1 r1`. The app's
/// gradients run from a point, so the stops move out past the smaller circle.
fn radial(c: [f64; 6], mut stops: Vec<GradientStop>, matrix: Transform) -> Converted {
    let mut from = (c[0], c[1], c[2]);
    let mut to = (c[3], c[4], c[5]);
    // Running inwards is the same as running outwards with the stops reversed.
    if from.2 > to.2 {
        std::mem::swap(&mut from, &mut to);
        stops.reverse();
        for stop in &mut stops {
            stop.offset = 1.0 - stop.offset;
        }
    }
    let (inner, outer) = (from.2.max(0.0), to.2.max(1e-6));
    let grows = outer - inner;
    // Where the radius would reach zero: the point the colors spread from.
    let back = if grows > 1e-6 { inner / grows } else { 0.0 };
    let focal = Point {
        x: from.0 - (to.0 - from.0) * back,
        y: from.1 - (to.1 - from.1) * back,
    };
    let k = (inner / outer).clamp(0.0, 1.0) as f32;
    for stop in &mut stops {
        stop.offset = k + stop.offset * (1.0 - k);
    }
    Converted {
        paint: Paint::RadialGradient {
            center: Point { x: to.0, y: to.1 },
            focal,
            radius: outer,
            stops,
            spread: Spread::Pad,
            transform: matrix,
        },
        lost: None,
    }
}

fn flat(space: &ColorSpace, opacity: f32) -> Converted {
    let middle = vec![0.5; usize::from(space.num_components())];
    Converted {
        paint: Paint::Solid(solid(space.to_rgba(&middle, opacity).to_rgba8())),
        lost: Some(tr("A gradient mesh was replaced with a flat color.")),
    }
}

/// Stops that reproduce a sampled gradient, keeping only the ones that matter.
fn stops(sample: impl Fn(f32) -> Option<Color>) -> Option<Vec<GradientStop>> {
    // Fine enough for the hard edges of a repeating gradient.
    const STEPS: usize = 256;
    let mut all = Vec::with_capacity(STEPS + 1);
    for i in 0..=STEPS {
        let offset = i as f32 / STEPS as f32;
        all.push(GradientStop {
            offset,
            color: sample(offset)?,
        });
    }
    let channels = |c: Color| [c.r, c.g, c.b, c.a].map(f32::from);
    let mut kept = vec![all[0]];
    let mut from = 0;
    for to in 2..all.len() {
        // Is every sample between `from` and `to` on a straight line?
        let (a, b) = (channels(all[from].color), channels(all[to].color));
        let straight = (from + 1..to).all(|i| {
            let t = (i - from) as f32 / (to - from) as f32;
            let got = channels(all[i].color);
            (0..4).all(|c| (a[c] + (b[c] - a[c]) * t - got[c]).abs() <= 2.0)
        });
        if !straight {
            from = to - 1;
            kept.push(all[from]);
        }
    }
    kept.push(all[STEPS]);
    Some(kept)
}

/// Recognises rectangles and ellipses, so they stay editable as such.
pub(super) fn geometry(path: &BezPath) -> Geometry {
    if let Some(rect) = as_rect(path) {
        return Geometry::Rect {
            rect,
            rx: 0.0,
            ry: 0.0,
        };
    }
    if let Some((center, rx, ry)) = as_ellipse(path) {
        return Geometry::Ellipse { center, rx, ry };
    }
    let point = |p: KPoint| Point { x: p.x, y: p.y };
    Geometry::Path(
        path.elements()
            .iter()
            .map(|el| match *el {
                PathEl::MoveTo(p) => PathSegment::MoveTo(point(p)),
                PathEl::LineTo(p) => PathSegment::LineTo(point(p)),
                PathEl::QuadTo(c, p) => PathSegment::QuadTo(point(c), point(p)),
                PathEl::CurveTo(c, d, p) => PathSegment::CubicTo(point(c), point(d), point(p)),
                PathEl::ClosePath => PathSegment::Close,
            })
            .collect(),
    )
}

pub(super) fn as_rect(path: &BezPath) -> Option<Rect> {
    let mut points = Vec::with_capacity(5);
    let elements = path.elements();
    for (i, el) in elements.iter().enumerate() {
        match *el {
            PathEl::MoveTo(p) if i == 0 => points.push(p),
            PathEl::LineTo(p) if points.len() < 5 => points.push(p),
            PathEl::ClosePath if i + 1 == elements.len() => {}
            _ => return None,
        }
    }
    let same = |a: f64, b: f64| (a - b).abs() < 1e-3;
    if points.len() == 5 && same(points[4].x, points[0].x) && same(points[4].y, points[0].y) {
        points.pop();
    }
    if points.len() != 4 {
        return None;
    }
    let flat_first = same(points[0].y, points[1].y);
    for i in 0..4 {
        let (a, b) = (points[i], points[(i + 1) % 4]);
        let horizontal = (i % 2 == 0) == flat_first;
        if (horizontal && !same(a.y, b.y)) || (!horizontal && !same(a.x, b.x)) {
            return None;
        }
    }
    let (p, q) = (points[0], points[2]);
    Some(Rect::new(
        p.x.min(q.x),
        p.y.min(q.y),
        (p.x - q.x).abs(),
        (p.y - q.y).abs(),
    ))
}

/// Four curves, the way every design program draws a circle or ellipse.
fn as_ellipse(path: &BezPath) -> Option<(Point, f64, f64)> {
    const KAPPA: f64 = 0.552_284_8;
    let elements = path.elements();
    let [PathEl::MoveTo(start), rest @ ..] = elements else {
        return None;
    };
    let curves: Vec<_> = rest
        .iter()
        .filter_map(|el| match *el {
            PathEl::CurveTo(a, b, p) => Some((a, b, p)),
            _ => None,
        })
        .collect();
    let closes = matches!(rest.last(), Some(PathEl::ClosePath));
    if curves.len() != 4 || rest.len() != 4 + usize::from(closes) {
        return None;
    }
    let ends: Vec<KPoint> = std::iter::once(*start)
        .chain(curves.iter().map(|c| c.2))
        .collect();
    let min_x = ends.iter().map(|p| p.x).fold(f64::MAX, f64::min);
    let max_x = ends.iter().map(|p| p.x).fold(f64::MIN, f64::max);
    let min_y = ends.iter().map(|p| p.y).fold(f64::MAX, f64::min);
    let max_y = ends.iter().map(|p| p.y).fold(f64::MIN, f64::max);
    let (cx, cy) = ((min_x + max_x) / 2.0, (min_y + max_y) / 2.0);
    let (rx, ry) = ((max_x - min_x) / 2.0, (max_y - min_y) / 2.0);
    if rx <= 0.0 || ry <= 0.0 {
        return None;
    }
    let slack = 0.01 * rx.max(ry);
    let near = |a: KPoint, x: f64, y: f64| (a.x - x).abs() <= slack && (a.y - y).abs() <= slack;
    for (i, (a, b, to)) in curves.iter().enumerate() {
        let from = ends[i];
        // Unit directions of both ends from the center.
        let (ux, uy) = (((from.x - cx) / rx).round(), ((from.y - cy) / ry).round());
        let (vx, vy) = (((to.x - cx) / rx).round(), ((to.y - cy) / ry).round());
        if ux.abs() + uy.abs() != 1.0 || vx.abs() + vy.abs() != 1.0 || ux * vx + uy * vy != 0.0 {
            return None;
        }
        if !near(from, cx + ux * rx, cy + uy * ry)
            || !near(*a, cx + (ux + KAPPA * vx) * rx, cy + (uy + KAPPA * vy) * ry)
            || !near(*b, cx + (vx + KAPPA * ux) * rx, cy + (vy + KAPPA * uy) * ry)
        {
            return None;
        }
    }
    Some((Point { x: cx, y: cy }, rx, ry))
}
