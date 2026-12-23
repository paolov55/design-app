//! Draws one format with the CPU. The canvas and the exporter share this code,
//! so what is on screen is what gets exported.

use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, GradientStop, LinearGradient, Paint, Path,
    PathBuilder, Pattern, Pixmap, PixmapMut, RadialGradient, Rect as SkRect, SpreadMode, Stroke,
    Transform,
};

use crate::geom::Rect;
use crate::model::{Document, FormatId, Layer, LayerKind};
use crate::photo;
use crate::props::{Blend, Cap, FillStyle, Gradient, GradientKind, Join, LineStyle, Props, Rgba};
use crate::text::TextEngine;
use vector_tools::stroke::{Arrowhead, StrokeStyle, render_outline};

/// The box a layer occupies in a format. Text boxes grow with their content.
pub fn layer_rect(text: &mut TextEngine, layer: &Layer, format: FormatId) -> Option<Rect> {
    let placement = layer.placements.get(&format)?;
    let mut rect = placement.rect;
    if layer.kind == LayerKind::Text {
        let props = layer.props(format);
        rect.h = text.height(&props, props.font_size * placement.scale, rect.w);
    }
    Some(rect)
}

fn color(c: Rgba, opacity: f32) -> Color {
    let a = (c[3] as f32 * opacity.clamp(0.0, 1.0)).round() as u8;
    Color::from_rgba8(c[0], c[1], c[2], a)
}

fn solid(c: Rgba, opacity: f32) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color(c, opacity));
    paint.anti_alias = true;
    paint
}

fn blend_mode(blend: Blend) -> BlendMode {
    match blend {
        Blend::Normal => BlendMode::SourceOver,
        Blend::Multiply => BlendMode::Multiply,
        Blend::Screen => BlendMode::Screen,
        Blend::Overlay => BlendMode::Overlay,
        Blend::Darken => BlendMode::Darken,
        Blend::Lighten => BlendMode::Lighten,
        Blend::SoftLight => BlendMode::SoftLight,
        Blend::Difference => BlendMode::Difference,
    }
}

fn rounded_rect(r: Rect, radius: f32) -> Option<Path> {
    let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
    if radius <= 0.0 {
        return Some(PathBuilder::from_rect(SkRect::from_xywh(
            r.x, r.y, r.w, r.h,
        )?));
    }
    // Cubic approximation of a quarter circle.
    let k = radius * 0.552_284_8;
    let (l, t, right, b) = (r.x, r.y, r.right(), r.bottom());
    let mut p = PathBuilder::new();
    p.move_to(l + radius, t);
    p.line_to(right - radius, t);
    p.cubic_to(
        right - radius + k,
        t,
        right,
        t + radius - k,
        right,
        t + radius,
    );
    p.line_to(right, b - radius);
    p.cubic_to(
        right,
        b - radius + k,
        right - radius + k,
        b,
        right - radius,
        b,
    );
    p.line_to(l + radius, b);
    p.cubic_to(l + radius - k, b, l, b - radius + k, l, b - radius);
    p.line_to(l, t + radius);
    p.cubic_to(l, t + radius - k, l + radius - k, t, l + radius, t);
    p.close();
    p.finish()
}

fn shape(kind: LayerKind, r: Rect, radius: f32) -> Option<Path> {
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    match kind {
        LayerKind::Ellipse => PathBuilder::from_oval(SkRect::from_xywh(r.x, r.y, r.w, r.h)?),
        _ => rounded_rect(r, radius),
    }
}

/// Fills with `pixels`, placed by `place`.
fn image_paint(pixels: &Pixmap, place: Transform, opacity: f32, mode: BlendMode) -> Paint<'_> {
    Paint {
        shader: Pattern::new(
            pixels.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Bilinear,
            opacity,
            place,
        ),
        anti_alias: true,
        blend_mode: mode,
        ..Paint::default()
    }
}

/// A vector path in format pixels as a tiny-skia path.
fn skia_path(path: &vector_tools::Path) -> Option<Path> {
    use vector_tools::PathEl;
    let mut b = PathBuilder::new();
    let f = |p: vector_tools::Point| (p.x as f32, p.y as f32);
    for el in path.to_bez().elements() {
        match *el {
            PathEl::MoveTo(p) => b.move_to(f(p).0, f(p).1),
            PathEl::LineTo(p) => b.line_to(f(p).0, f(p).1),
            PathEl::QuadTo(c, p) => b.quad_to(f(c).0, f(c).1, f(p).0, f(p).1),
            PathEl::CurveTo(c, d, p) => b.cubic_to(f(c).0, f(c).1, f(d).0, f(d).1, f(p).0, f(p).1),
            PathEl::ClosePath => b.close(),
        }
    }
    b.finish()
}

/// The paint for a gradient over `area`, whose box the gradient is relative to.
fn gradient_paint(
    gradient: &Gradient,
    area: Rect,
    opacity: f32,
    blend: BlendMode,
) -> Option<Paint<'static>> {
    let stops = gradient
        .stops
        .iter()
        .map(|s| GradientStop::new(s.offset as f32, color(s.color.0, opacity)))
        .collect();
    let over = Transform::from_row(
        area.w.max(0.001),
        0.0,
        0.0,
        area.h.max(0.001),
        area.x,
        area.y,
    );
    let at = |p: vector_tools::Point| tiny_skia::Point::from_xy(p.x as f32, p.y as f32);
    let shader = match gradient.kind {
        GradientKind::Linear { from, to } => {
            LinearGradient::new(at(from), at(to), stops, SpreadMode::Pad, over)
        }
        GradientKind::Radial { center, radius } => RadialGradient::new(
            at(center),
            0.0,
            at(center),
            radius as f32,
            stops,
            SpreadMode::Pad,
            over,
        ),
        // tiny-skia has no sweep shader; the plain colour shows instead.
        GradientKind::Conic { .. } => None,
    }?;
    Some(Paint {
        shader,
        blend_mode: blend,
        anti_alias: true,
        ..Paint::default()
    })
}

/// Draws the line of `outline` (format pixels) the way the layer asks.
fn stroke_line(
    outline: &vector_tools::Path,
    props: &Props,
    scale: f32,
    paint: &Paint<'_>,
    target: &mut PixmapMut<'_>,
    view: Transform,
) {
    let line = props.line;
    let width = props.stroke_width * scale;
    if !line.is_plain() {
        let dash = f64::from(line.dash * scale);
        let gap = f64::from(line.gap * scale);
        let arrow = |kind| Arrowhead { kind, scale: 1.0 };
        let style = StrokeStyle {
            cap: line.cap,
            join: line.join,
            align: line.align,
            dashes: if dash > 0.0 {
                vec![dash, if gap > 0.0 { gap } else { dash }]
            } else {
                Vec::new()
            },
            start_arrow: line.start_arrow.map(arrow),
            end_arrow: line.end_arrow.map(arrow),
            ..StrokeStyle::new(f64::from(width))
        };
        // If the geometry cannot be built, a plain line still shows.
        if let Ok(shape) = render_outline(outline, &style) {
            if let Some(path) = skia_path(&vector_tools::Path::from_bez(&shape)) {
                target.fill_path(&path, paint, FillRule::Winding, view, None);
            }
            return;
        }
    }
    let Some(path) = skia_path(outline) else {
        return;
    };
    let stroke = Stroke {
        width,
        line_cap: match line.cap {
            Cap::Butt => tiny_skia::LineCap::Butt,
            Cap::Round => tiny_skia::LineCap::Round,
            Cap::Square => tiny_skia::LineCap::Square,
        },
        line_join: match line.join {
            Join::Miter => tiny_skia::LineJoin::Miter,
            Join::Round => tiny_skia::LineJoin::Round,
            Join::Bevel => tiny_skia::LineJoin::Bevel,
        },
        ..Stroke::default()
    };
    target.stroke_path(&path, paint, &stroke, view, None);
}

/// Renders `format` into `target`. `view` maps format pixels to target pixels.
pub fn render(
    doc: &Document,
    format: FormatId,
    text: &mut TextEngine,
    target: &mut PixmapMut<'_>,
    view: Transform,
) {
    let Some(f) = doc.format(format) else { return };
    let (w, h) = f.size();
    if let Some(board) = SkRect::from_xywh(0.0, 0.0, w, h) {
        target.fill_rect(board, &solid(doc.background_of(format), 1.0), view, None);
    }
    for layer in &doc.layers {
        let Some(placement) = layer.placements.get(&format) else {
            continue;
        };
        let props = layer.props(format);
        if !props.visible || props.opacity <= 0.0 {
            continue;
        }
        let view = match layer_rect(text, layer, format) {
            Some(r) if placement.rotation != 0.0 => {
                let (cx, cy) = r.center();
                view.pre_concat(Transform::from_rotate_at(placement.rotation, cx, cy))
            }
            _ => view,
        };
        draw_layer(
            doc,
            layer.kind,
            &props,
            placement.rect,
            placement.scale,
            text,
            target,
            view,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_layer(
    doc: &Document,
    kind: LayerKind,
    props: &Props,
    rect: Rect,
    scale: f32,
    text: &mut TextEngine,
    target: &mut PixmapMut<'_>,
    view: Transform,
) {
    let stroke = Stroke {
        width: props.stroke_width * scale,
        ..Stroke::default()
    };
    let stroked = stroke.width > 0.0 && props.stroke[3] > 0;
    let mode = blend_mode(props.blend);
    let painted = |c: Rgba| Paint {
        blend_mode: mode,
        ..solid(c, props.opacity)
    };
    // A gradient is laid over the layer's box; text is drawn from its corner.
    let area = if kind == LayerKind::Text {
        Rect::new(0.0, 0.0, rect.w, rect.h)
    } else {
        rect
    };
    let gradient = match &props.fill_style {
        FillStyle::Gradient(g) => gradient_paint(g, area, props.opacity, mode),
        FillStyle::Solid => None,
    };
    let filled = gradient.is_some() || props.fill[3] > 0;
    let fill_paint = gradient.unwrap_or_else(|| painted(props.fill));
    let stroke_paint = painted(props.stroke);

    if kind == LayerKind::Path {
        let Some(outline) = &props.outline else {
            return;
        };
        let placed = crate::outline::place(outline, rect);
        let Some(path) = skia_path(&placed) else {
            return;
        };
        let rule = if crate::outline::even_odd(&placed) {
            FillRule::EvenOdd
        } else {
            FillRule::Winding
        };
        if filled {
            target.fill_path(&path, &fill_paint, rule, view, None);
        }
        if stroked {
            stroke_line(&placed, props, scale, &stroke_paint, target, view);
        }
        return;
    }

    if kind == LayerKind::Text {
        let Some(path) = text.path(props, props.font_size * scale, rect.w) else {
            return;
        };
        let at = view.pre_translate(rect.x, rect.y);
        // Outline behind the fill, so it does not eat into the letters.
        if stroked {
            let outline = Stroke {
                width: stroke.width * 2.0,
                line_join: tiny_skia::LineJoin::Round,
                ..stroke
            };
            target.stroke_path(&path, &stroke_paint, &outline, at, None);
        }
        target.fill_path(&path, &fill_paint, FillRule::Winding, at, None);
        return;
    }

    let Some(path) = shape(kind, rect, props.corner_radius * scale) else {
        return;
    };
    let asset = props.asset.and_then(|id| doc.asset(id));
    if let (LayerKind::Image, Some(asset)) = (kind, asset) {
        let to_target = (view.sx * view.sx + view.ky * view.ky).sqrt();
        if !photo::is_plain(props) {
            // Cropped or edited: the processed picture fills the box exactly.
            let Some(picture) =
                photo::picture(asset, props, rect.w * to_target, rect.h * to_target)
            else {
                return;
            };
            let place = Transform::from_row(
                rect.w / picture.width() as f32,
                0.0,
                0.0,
                rect.h / picture.height() as f32,
                rect.x,
                rect.y,
            );
            let paint = image_paint(&picture, place, props.opacity, mode);
            target.fill_path(&path, &paint, FillRule::Winding, view, None);
        } else {
            // Cover the box, cropping what does not fit.
            let (iw, ih) = (asset.width() as f32, asset.height() as f32);
            let cover = (rect.w / iw).max(rect.h / ih);
            let on_target = cover * to_target;
            let mut level = 0;
            while level + 1 < asset.mips.len() && on_target * (1 << (level + 1)) as f32 <= 1.0 {
                level += 1;
            }
            let mip: &Pixmap = &asset.mips[level];
            let sx = iw * cover / mip.width() as f32;
            let sy = ih * cover / mip.height() as f32;
            let place = Transform::from_row(
                sx,
                0.0,
                0.0,
                sy,
                rect.x + (rect.w - iw * cover) / 2.0,
                rect.y + (rect.h - ih * cover) / 2.0,
            );
            let paint = image_paint(mip, place, props.opacity, mode);
            target.fill_path(&path, &paint, FillRule::Winding, view, None);
        }
    } else if filled {
        target.fill_path(&path, &fill_paint, FillRule::Winding, view, None);
    }
    if stroked {
        if props.line == LineStyle::default() {
            target.stroke_path(&path, &stroke_paint, &stroke, view, None);
        } else {
            let outline = crate::outline::shape_in(kind, rect, props.corner_radius * scale);
            stroke_line(&outline, props, scale, &stroke_paint, target, view);
        }
    }
}

/// Renders a format at its own size times `factor`.
pub fn render_format(
    doc: &Document,
    format: FormatId,
    text: &mut TextEngine,
    factor: f32,
) -> Option<Pixmap> {
    let f = doc.format(format)?;
    let w = (f.width as f32 * factor).round().max(1.0) as u32;
    let h = (f.height as f32 * factor).round().max(1.0) as u32;
    let mut pixmap = Pixmap::new(w, h)?;
    render(
        doc,
        format,
        text,
        &mut pixmap.as_mut(),
        Transform::from_scale(factor, factor),
    );
    Some(pixmap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::Asset;
    use crate::command::{Command, Target};
    use crate::model::Scope;
    use raster_tools::{Adjustment, Framing, Step};

    /// A 40 x 20 picture, red on the left half and blue on the right.
    fn two_colours() -> Asset {
        let img = image::RgbaImage::from_fn(40, 20, |x, _| {
            image::Rgba(if x < 20 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            })
        });
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        Asset::decode("two.png", png.into_inner()).unwrap()
    }

    #[test]
    fn edits_and_framing_reach_the_pixels_of_each_format() {
        let mut doc = Document::default();
        let a = doc.add_format("A", 100, 100);
        let b = doc.add_format("B", 100, 100);
        let asset = doc.add_asset(two_colours());
        let layer = doc.add_layer(
            LayerKind::Image,
            a,
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Props {
                asset: Some(asset),
                ..Props::default()
            },
        );
        let pixel = |doc: &Document, format, x, y| {
            let p = render_format(doc, format, &mut TextEngine::new(), 1.0).unwrap();
            let c = p.pixel(x, y).unwrap();
            [c.red(), c.green(), c.blue()]
        };
        let run = |doc: &mut Document, format, scope, command: Command| {
            command.apply(doc, Target { format, scope }).unwrap()
        };
        assert_eq!(pixel(&doc, a, 20, 50), [255, 0, 0]);

        let invert = Box::new(Step::from(Adjustment::Invert));
        run(
            &mut doc,
            a,
            Scope::All,
            Command::AddEdit {
                id: layer,
                step: invert,
            },
        );
        assert_eq!(pixel(&doc, a, 20, 50), [0, 255, 255]);
        assert_eq!(pixel(&doc, b, 80, 50), [255, 255, 0]);

        // Flipped in one format only.
        let flipped = Framing {
            flip_h: true,
            ..Framing::default()
        };
        run(
            &mut doc,
            b,
            Scope::Format,
            Command::Set {
                id: layer,
                value: crate::props::Value::Framing(flipped),
            },
        );
        assert_eq!(pixel(&doc, b, 80, 50), [0, 255, 255]);
        assert_eq!(pixel(&doc, a, 80, 50), [255, 255, 0]);

        let json = crate::io::to_json(&doc).unwrap();
        let back = crate::io::from_json(&json).unwrap();
        assert_eq!(back.layers, doc.layers);
    }
}
