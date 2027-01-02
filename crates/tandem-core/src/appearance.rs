//! The extra fills and lines of a layer (`Props::appearance`), as outlines to
//! fill, so that the canvas and the exports draw the same shapes.

use vector_tools::stroke::{StrokeStyle, render_outline};
use vector_tools::{Affine, BezPath, Path, Point};

use crate::geom::Rect;
use crate::model::LayerKind;
use crate::props::{Join, PaintKind, Props, Rgba};
use crate::text::TextEngine;
use crate::threed;

/// More than this many are not drawn.
pub const MAX_EXTRAS: usize = 16;

/// One extra fill or line in one place, in format pixels before the layer is
/// turned.
pub struct Painted {
    pub path: Path,
    /// Whether overlaps cancel, as in the layer's own path.
    pub even_odd: bool,
    pub color: Rgba,
    pub behind: bool,
}

/// What the extra fills and lines of a layer cover, in the order listed.
pub fn extras(
    kind: LayerKind,
    props: &Props,
    rect: Rect,
    scale: f32,
    text: &mut TextEngine,
) -> Vec<Painted> {
    if props.appearance.is_empty() || kind == LayerKind::Adjustment {
        return Vec::new();
    }
    let mut own = own_outlines(kind, props, rect, scale, text);
    if props.three_d.is_on() && kind != LayerKind::Image {
        own = in_space(kind, props, rect, scale, text, &own);
    }
    let letters = kind == LayerKind::Text;
    let mut out = Vec::new();
    for extra in props.appearance.iter().take(MAX_EXTRAS) {
        let [dx, dy] = extra.offset.map(|v| f64::from(v * scale));
        let width = f64::from(extra.width.clamp(0.0, 2000.0) * scale);
        if extra.color[3] == 0 || !(dx + dy + width).is_finite() {
            continue;
        }
        for outline in &own {
            let (path, even_odd) = match extra.kind {
                PaintKind::Fill => (outline.clone(), crate::outline::even_odd(outline)),
                PaintKind::Line => {
                    if width <= 0.0 {
                        continue;
                    }
                    // As for the layer's own line, the width given for text is
                    // what shows outside the letters.
                    let mut style = StrokeStyle::new(if letters { width * 2.0 } else { width });
                    if letters {
                        style.join = Join::Round;
                    } else {
                        style.join = props.line.join;
                        style.cap = props.line.cap;
                    }
                    let Ok(shape) = render_outline(outline, &style) else {
                        continue;
                    };
                    (Path::from_bez(&shape), false)
                }
            };
            out.push(Painted {
                path: path.transformed(Affine::translate((dx, dy))),
                even_odd,
                color: extra.color,
                behind: extra.behind,
            });
        }
    }
    out
}

/// `own` as the front of a 3D layer is seen.
fn in_space(
    kind: LayerKind,
    props: &Props,
    rect: Rect,
    scale: f32,
    text: &mut TextEngine,
    own: &[Path],
) -> Vec<Path> {
    // The same box as the layer itself is seen in.
    let mut area = rect;
    if kind == LayerKind::Text && !props.is_on_path() {
        area = text.seated(props, props.font_size * scale, rect);
    }
    let middle = (area.x + area.w / 2.0, area.y + area.h / 2.0);
    let camera = threed::Camera::new(props.three_d, middle, area.w, area.h, scale);
    own.iter()
        .filter_map(crate::render::skia_path)
        .map(|path| threed::outline(&camera.front(&threed::contours(&path))))
        .collect()
}

/// The shape of the layer, or of its letters.
fn own_outlines(
    kind: LayerKind,
    props: &Props,
    rect: Rect,
    scale: f32,
    text: &mut TextEngine,
) -> Vec<Path> {
    match kind {
        LayerKind::Path => (props.outline.iter())
            .map(|unit| crate::outline::place(unit, rect))
            .collect(),
        LayerKind::Rect | LayerKind::Ellipse | LayerKind::Image => vec![crate::outline::shape_in(
            kind,
            rect,
            props.corner_radius * scale,
        )],
        LayerKind::Adjustment => Vec::new(),
        LayerKind::Text => {
            let size = props.font_size * scale;
            let (paths, shift) = if props.is_on_path() {
                let paths = crate::textpath::coloured_on_path(text, props, size, rect);
                (paths, Affine::IDENTITY)
            } else {
                let lines = text.seated(props, size, rect);
                let shift = Affine::translate((f64::from(lines.x), f64::from(lines.y)));
                (text.coloured_paths(props, size, rect.w), shift)
            };
            paths
                .iter()
                .map(|(_, glyphs)| Path::from_bez(&(shift * bez(glyphs))))
                .collect()
        }
    }
}

fn bez(path: &tiny_skia::Path) -> BezPath {
    use tiny_skia::PathSegment;
    let at = |p: tiny_skia::Point| Point::new(f64::from(p.x), f64::from(p.y));
    let mut out = BezPath::new();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => out.move_to(at(p)),
            PathSegment::LineTo(p) => out.line_to(at(p)),
            PathSegment::QuadTo(c, p) => out.quad_to(at(c), at(p)),
            PathSegment::CubicTo(c, d, p) => out.curve_to(at(c), at(d), at(p)),
            PathSegment::Close => out.close_path(),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::model::{Document, Scope};
    use crate::props::{ExtraPaint, Value};

    #[test]
    fn extra_lines_show_under_and_over_a_shape_in_each_format() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let mut text = TextEngine::bundled_only();
        let props = Props {
            fill: [255, 0, 0, 255],
            ..Props::default()
        };
        let rect = Rect::new(100.0, 100.0, 200.0, 200.0);
        let id = doc.add_layer(LayerKind::Rect, feed, rect, props);
        let ring = ExtraPaint {
            color: [0, 0, 255, 255],
            width: 40.0,
            ..ExtraPaint::default()
        };
        let inner = ExtraPaint {
            color: [0, 255, 0, 255],
            width: 10.0,
            behind: false,
            ..ExtraPaint::default()
        };
        let value = Value::Appearance(vec![ring, inner]);
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        Command::Set { id, value }.apply(&mut doc, target).unwrap();
        for format in [feed, doc.formats[1].id] {
            let placement = &doc.layer(id).unwrap().placements[&format];
            let (rect, scale) = (placement.rect, placement.scale);
            let picture = crate::render::render_format(&doc, format, &mut text, 1.0).unwrap();
            let at = |x: f32, y: f32| {
                let p = picture.pixel(x as u32, y as u32).unwrap();
                [p.red(), p.green(), p.blue()]
            };
            let middle = rect.y + rect.h / 2.0;
            // Outside the box the line behind shows, on its edge the one over
            // it, and inside the fill covers the one behind.
            assert_eq!(at(rect.x - 15.0 * scale, middle), [0, 0, 255]);
            assert_eq!(at(rect.x, middle), [0, 255, 0]);
            assert_eq!(at(rect.x + 12.0 * scale, middle), [255, 0, 0]);
        }
    }

    #[test]
    fn a_headline_takes_a_second_outline() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let mut text = TextEngine::bundled_only();
        let props = Props {
            text: "I".into(),
            font_size: 200.0,
            fill: [255, 0, 0, 255],
            appearance: vec![ExtraPaint {
                color: [0, 0, 255, 255],
                width: 30.0,
                ..ExtraPaint::default()
            }],
            ..Props::default()
        };
        let rect = Rect::new(100.0, 100.0, 400.0, 260.0);
        let id = doc.add_layer(LayerKind::Text, feed, rect, props);
        let layer = doc.layer(id).unwrap();
        let placement = &layer.placements[&feed];
        let shapes = extras(
            layer.kind,
            &layer.props(feed),
            placement.rect,
            placement.scale,
            &mut text,
        );
        assert_eq!(shapes.len(), 1);
        let ring = shapes[0].path.bounds().unwrap();
        let glyph = text.path(&layer.props(feed), 200.0 * placement.scale, 400.0);
        let glyph = glyph.unwrap().bounds();
        let grown = f64::from(30.0 * placement.scale);
        assert!((ring.width() - (f64::from(glyph.width()) + 2.0 * grown)).abs() < 2.0);
    }
}
