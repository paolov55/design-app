//! Draws one format with the CPU. The canvas and the exporter share this code,
//! so what is on screen is what gets exported.

use std::ops::Range;

use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, GradientStop, LinearGradient, Paint, Path,
    PathBuilder, Pattern, Pixmap, PixmapMut, PixmapPaint, RadialGradient, Rect as SkRect,
    SpreadMode, Stroke, Transform,
};

use crate::adjustment;
use crate::appearance;
use crate::asset::Level;
use crate::effects::draw_styled;
use crate::geom::Rect;
use crate::groups::{GroupBlend, GroupLook};
use crate::model::{Document, FormatId, Layer, LayerId, LayerKind, Placement};
use crate::photo;
use crate::props::{
    Blend, Cap, FillStyle, Freeform, Gradient, GradientKind, Join, LineStyle, PatternFill, Props,
    Rgba, ThreeD,
};
use crate::text::TextEngine;
use crate::threed;
use raster_tools::blend::blend_at;

/// The box a layer occupies in a format. Text boxes grow with their content.
pub fn layer_rect(text: &mut TextEngine, layer: &Layer, format: FormatId) -> Option<Rect> {
    let placement = layer.placements.get(&format)?;
    let mut rect = placement.rect;
    if layer.kind == LayerKind::Text
        && let props = layer.props(format)
        && !props.is_on_path()
    {
        rect = text.boxed(&props, props.font_size * placement.scale, rect);
    }
    Some(rect)
}

/// Where the lines of a layer's text are in `format`, before any turn; the
/// box of any other layer.
pub fn lines_rect(text: &mut TextEngine, layer: &Layer, format: FormatId) -> Option<Rect> {
    let placement = layer.placements.get(&format)?;
    let mut rect = placement.rect;
    if layer.kind == LayerKind::Text
        && let props = layer.props(format)
        && !props.is_on_path()
    {
        rect = text.seated(&props, props.font_size * placement.scale, rect);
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

/// The mode tiny-skia draws with, for those it has.
fn blend_mode(blend: Blend) -> Option<BlendMode> {
    Some(match blend {
        Blend::Normal => BlendMode::SourceOver,
        Blend::Darken => BlendMode::Darken,
        Blend::Multiply => BlendMode::Multiply,
        Blend::ColorBurn => BlendMode::ColorBurn,
        Blend::Lighten => BlendMode::Lighten,
        Blend::Screen => BlendMode::Screen,
        Blend::ColorDodge => BlendMode::ColorDodge,
        Blend::Overlay => BlendMode::Overlay,
        Blend::SoftLight => BlendMode::SoftLight,
        Blend::HardLight => BlendMode::HardLight,
        Blend::Difference => BlendMode::Difference,
        Blend::Exclusion => BlendMode::Exclusion,
        Blend::Hue => BlendMode::Hue,
        Blend::Saturation => BlendMode::Saturation,
        Blend::Color => BlendMode::Color,
        Blend::Luminosity => BlendMode::Luminosity,
        _ => return None,
    })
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

/// Pixels a side that the colours of a freeform gradient are worked out at.
/// They change slowly, so a small picture stretched over the box shows them.
const BLEND: u32 = 96;

/// The colours of a freeform gradient over a box of the shape of `area`.
fn freeform_colours(fill: &Freeform, area: Rect) -> Option<Pixmap> {
    if fill.points.is_empty() {
        return None;
    }
    // Distances are measured on the box as it is, not squared up.
    let longest = area.w.max(area.h).max(0.001);
    let (sx, sy) = (area.w / longest, area.h / longest);
    let points = &fill.points[..fill.points.len().min(Freeform::POINTS)];
    let mut colours = Pixmap::new(BLEND, BLEND)?;
    for (i, pixel) in colours.data_mut().chunks_exact_mut(4).enumerate() {
        let at = |n: usize| (n as f32 + 0.5) / BLEND as f32;
        let (x, y) = (at(i % BLEND as usize), at(i / BLEND as usize));
        let (mut sum, mut all) = ([0.0_f32; 4], 0.0);
        for p in points {
            let (dx, dy) = ((x - p.x) * sx, (y - p.y) * sy);
            let near = (dx * dx + dy * dy + 1e-4).powf(-1.25);
            let [r, g, b, a] = p.color.0.map(f32::from);
            // Premultiplied, so a see-through point lends no colour.
            for (total, part) in sum.iter_mut().zip([r * a, g * a, b * a, a * 255.0]) {
                *total += part / 255.0 * near;
            }
            all += near;
        }
        for (to, total) in pixel.iter_mut().zip(sum) {
            *to = (total / all).round().clamp(0.0, 255.0) as u8;
        }
    }
    Some(colours)
}

/// `colours` stretched over `area`.
fn freeform_paint(colours: &Pixmap, area: Rect, opacity: f32, blend: BlendMode) -> Paint<'_> {
    let place = Transform::from_translate(area.x, area.y)
        .pre_scale(area.w / BLEND as f32, area.h / BLEND as f32);
    Paint {
        shader: Pattern::new(
            colours.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Bilinear,
            opacity.clamp(0.0, 1.0),
            place,
        ),
        anti_alias: true,
        blend_mode: blend,
        ..Paint::default()
    }
}

/// A freeform gradient over all of `area`, at `factor` pixels to one of the
/// format's, for an exporter that clips it to the shape itself.
pub fn freeform_picture(fill: &Freeform, area: Rect, factor: f32) -> Option<Pixmap> {
    let side = |length: f32| (length * factor).round().max(1.0) as u32;
    let mut pixels = Pixmap::new(side(area.w), side(area.h))?;
    let view = Transform::from_scale(factor, factor).pre_translate(-area.x, -area.y);
    let colours = freeform_colours(fill, area)?;
    let paint = freeform_paint(&colours, area, 1.0, BlendMode::SourceOver);
    let all = SkRect::from_xywh(area.x, area.y, area.w, area.h)?;
    pixels.as_mut().fill_rect(all, &paint, view, None);
    Some(pixels)
}

/// The paint that tiles a picture of the design, starting at the top left
/// corner of `area`. `scale` is the pixels in a design unit and `view` the
/// transform the paint is drawn through.
#[allow(clippy::too_many_arguments)]
fn pattern_paint<'p, 'd: 'p>(
    doc: &'d Document,
    tile: &PatternFill,
    area: Rect,
    scale: f32,
    view: Transform,
    opacity: f32,
    blend: BlendMode,
    held: &'p mut Option<Level<'d>>,
) -> Option<Paint<'p>> {
    let asset = doc.asset(tile.asset)?;
    let size = tile.scale * scale;
    if !(size > 0.0 && size.is_finite() && tile.angle.is_finite()) {
        return None;
    }
    // Tiles drawn small are taken from a smaller copy, so they don't shimmer.
    let on_target = size * (view.sx * view.sx + view.ky * view.ky).sqrt();
    let mut level = 0;
    while level + 1 < asset.levels() && on_target * (1 << (level + 1)) as f32 <= 1.0 {
        level += 1;
    }
    let mip = held.insert(asset.level(level));
    let stretch = size * asset.width() as f32 / mip.width() as f32;
    let place = Transform::from_translate(area.x, area.y)
        .pre_concat(Transform::from_rotate(tile.angle))
        .pre_scale(stretch, stretch);
    Some(Paint {
        shader: Pattern::new(
            mip.as_ref(),
            SpreadMode::Repeat,
            FilterQuality::Bilinear,
            opacity,
            place,
        ),
        anti_alias: true,
        blend_mode: blend,
        ..Paint::default()
    })
}

/// The tiles of a pattern fill over all of `area`, at `factor` pixels to one of
/// the format's, for an exporter that clips them to the shape itself.
pub fn pattern_tiles(
    doc: &Document,
    tile: &PatternFill,
    area: Rect,
    scale: f32,
    factor: f32,
) -> Option<Pixmap> {
    let side = |length: f32| (length * factor).round().max(1.0) as u32;
    let mut pixels = Pixmap::new(side(area.w), side(area.h))?;
    let view = Transform::from_scale(factor, factor).pre_translate(-area.x, -area.y);
    let mut held = None;
    let over = BlendMode::SourceOver;
    let paint = pattern_paint(doc, tile, area, scale, view, 1.0, over, &mut held)?;
    let all = SkRect::from_xywh(area.x, area.y, area.w, area.h)?;
    pixels.as_mut().fill_rect(all, &paint, view, None);
    Some(pixels)
}

/// A vector path in format pixels as a tiny-skia path.
pub(crate) fn skia_path(path: &vector_tools::Path) -> Option<Path> {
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
        // If the geometry cannot be built, a plain line still shows.
        if let Some(shape) = line.area(outline, width, scale) {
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
    let all = 0..doc.layers.len();
    let looked = doc.groups.iter().any(|g| !g.look_in(format).is_plain());
    draw_range(doc, format, text, target, view, all, looked.then_some(0));
}

/// Draws the layers of `range` over `target`. `depth` is how many groups
/// around them are drawn already; `None` when no group looks any different.
fn draw_range(
    doc: &Document,
    format: FormatId,
    text: &mut TextEngine,
    target: &mut PixmapMut<'_>,
    view: Transform,
    range: Range<usize>,
    depth: Option<usize>,
) {
    // Layers that show on their own, and the runs clipped to the one below.
    let mut index = range.start;
    while index < range.end {
        if let Some(depth) = depth
            && let Some((at, group)) = doc.looked_group(index, depth, format)
        {
            let end = doc.group_end(group, index).min(range.end);
            let look = doc
                .group(group)
                .map_or_else(Default::default, |g| g.look_in(format));
            composite(target, look, |target| {
                draw_range(doc, format, text, target, view, index..end, Some(at + 1));
            });
            index = end;
            continue;
        }
        let end = (index + 1 + doc.clipped_above(index)).min(range.end);
        let base = &doc.layers[index];
        let Some((props, placement)) = shown(base, format) else {
            // A hidden mask hides what it clips.
            index = end;
            continue;
        };
        let upright = turned(view, text, base, format, placement);
        let photo = followed(doc, format, base, &props);
        paint_layer(
            doc,
            base.kind,
            photo.as_ref(),
            &props,
            placement.rect,
            placement.scale,
            text,
            target,
            upright,
        );
        let run: Vec<_> = doc.layers[index + 1..end]
            .iter()
            .filter_map(|l| shown(l, format).map(|(props, p)| (l, props, p)))
            .collect();
        index = end;
        if run.is_empty() {
            continue;
        }
        // The mask is the base's own shape: no blend mode, and no effects.
        let (Some(mut mask), Some(mut inside)) = (
            Pixmap::new(target.width(), target.height()),
            Pixmap::new(target.width(), target.height()),
        ) else {
            continue;
        };
        let plain = Props {
            blend: Blend::Normal,
            ..props
        };
        draw_layer(
            doc,
            base.kind,
            &plain,
            placement.rect,
            placement.scale,
            text,
            &mut mask.as_mut(),
            upright,
        );
        // Clipped layers blend with what is really under them.
        inside.data_mut().copy_from_slice(target.data_mut());
        for (layer, props, p) in run {
            let upright = turned(view, text, layer, format, p);
            let photo = followed(doc, format, layer, &props);
            paint_layer(
                doc,
                layer.kind,
                photo.as_ref(),
                &props,
                p.rect,
                p.scale,
                text,
                &mut inside.as_mut(),
                upright,
            );
        }
        through_mask(target.data_mut(), inside.data(), mask.data());
    }
}

/// Draws what `draw` draws as one object with the opacity and blending of `look`.
fn composite(target: &mut PixmapMut<'_>, look: GroupLook, draw: impl FnOnce(&mut PixmapMut<'_>)) {
    let opacity = look.opacity.clamp(0.0, 1.0);
    if opacity.is_nan() || opacity <= 0.0 {
        return;
    }
    let Some(mut own) = Pixmap::new(target.width(), target.height()) else {
        return;
    };
    match look.blend {
        // The layers blend with what is there, and the whole change is faded.
        GroupBlend::PassThrough => {
            own.data_mut().copy_from_slice(target.data_mut());
            draw(&mut own.as_mut());
            let share = (opacity * 255.0).round() as u32;
            for (under, over) in target.data_mut().iter_mut().zip(own.data()) {
                let mixed = u32::from(*under) * (255 - share) + u32::from(*over) * share;
                *under = ((mixed + 127) / 255) as u8;
            }
        }
        GroupBlend::Mode(blend) => {
            draw(&mut own.as_mut());
            if opacity < 1.0 {
                // Premultiplied, so colour fades with how much of it there is.
                let share = (opacity * 255.0).round() as u32;
                for value in own.data_mut() {
                    *value = ((u32::from(*value) * share + 127) / 255) as u8;
                }
            }
            match blend_mode(blend) {
                Some(mode) => {
                    let paint = PixmapPaint {
                        blend_mode: mode,
                        ..PixmapPaint::default()
                    };
                    target.draw_pixmap(0, 0, own.as_ref(), &paint, Transform::identity(), None);
                }
                None => blend_over(target.data_mut(), &own, blend),
            }
        }
    }
}

/// `draw_layer`, and the blend modes that tiny-skia does not have.
#[allow(clippy::too_many_arguments)]
fn paint_layer(
    doc: &Document,
    kind: LayerKind,
    photo: Option<&adjustment::Photo>,
    props: &Props,
    rect: Rect,
    scale: f32,
    text: &mut TextEngine,
    target: &mut PixmapMut<'_>,
    view: Transform,
) {
    if kind == LayerKind::Adjustment {
        if let Some(path) = shape(kind, rect, props.corner_radius * scale) {
            adjustment::apply(props, rect, &path, target, view, photo);
        }
        return;
    }
    if !props.effects.is_empty() {
        draw_styled(doc, kind, props, rect, scale, text, target, view, None);
        return;
    }
    let own = blend_mode(props.blend)
        .is_none()
        .then(|| Pixmap::new(target.width(), target.height()))
        .flatten();
    let Some(mut alone) = own else {
        draw_layer(doc, kind, props, rect, scale, text, target, view);
        return;
    };
    draw_layer(
        doc,
        kind,
        props,
        rect,
        scale,
        text,
        &mut alone.as_mut(),
        view,
    );
    blend_over(target.data_mut(), &alone, props.blend);
}

/// Puts `layer` over `target`, both premultiplied and of one size, mixing as `blend` says.
fn blend_over(target: &mut [u8], layer: &Pixmap, blend: Blend) {
    let straight = |p: &[u8]| {
        let a = u32::from(p[3]);
        let c = |v: u8| {
            (u32::from(v) * 255 + a / 2)
                .checked_div(a)
                .unwrap_or(0)
                .min(255) as u8
        };
        [c(p[0]), c(p[1]), c(p[2]), p[3]]
    };
    let width = layer.width() as usize;
    let mode = blend.raster();
    let pixels = target.chunks_exact_mut(4).zip(layer.data().chunks_exact(4));
    for (i, (under, over)) in pixels.enumerate() {
        if over[3] == 0 {
            continue;
        }
        let (x, y) = ((i % width) as u32, (i / width) as u32);
        let mut mixed = straight(under);
        blend_at(&mut mixed, straight(over), mode, 1.0, x, y);
        let a = u32::from(mixed[3]);
        for (to, from) in under.iter_mut().zip(mixed) {
            *to = ((u32::from(from) * a + 127) / 255) as u8;
        }
        under[3] = mixed[3];
    }
}

/// What of a layer to draw by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The layer and its effects.
    Styled,
    /// The layer alone, as a clipping mask sees it.
    Shape,
    /// Its shadows and glows without the layer, to lie under it. `covers` is
    /// how much the layer over them takes away of what is under its opaque
    /// pixels, out of 255: its opacity, or 0 when it blends in a way of its
    /// own.
    Effects { covers: u8 },
}

impl Part {
    /// The shadows and glows of a layer drawn with `opacity` that mixes as
    /// usual, or not.
    pub fn effects(opacity: f32, blends: bool) -> Part {
        let covers = match blends {
            true => 0.0,
            false => opacity.clamp(0.0, 1.0) * 255.0,
        };
        Part::Effects {
            covers: covers.round() as u8,
        }
    }
}

/// Draws one layer by itself, placed as `format` has it and without its blend
/// mode, for an exporter that needs the pixels of a single layer.
pub fn render_layer(
    doc: &Document,
    layer: &Layer,
    format: FormatId,
    part: Part,
    text: &mut TextEngine,
    target: &mut PixmapMut<'_>,
    view: Transform,
) {
    let Some((props, placement)) = shown(layer, format) else {
        return;
    };
    let view = turned(view, text, layer, format, placement);
    let plain = Props {
        blend: Blend::Normal,
        ..props
    };
    let (rect, scale) = (placement.rect, placement.scale);
    let behind = match part {
        Part::Effects { covers } => Some(f32::from(covers) / 255.0),
        _ => None,
    };
    if part == Part::Shape || plain.effects.is_empty() {
        if behind.is_none() {
            draw_layer(doc, layer.kind, &plain, rect, scale, text, target, view);
        }
        return;
    }
    draw_styled(
        doc, layer.kind, &plain, rect, scale, text, target, view, behind,
    );
}

/// `view` turned the way the layer is, about the centre of its box.
fn turned(
    view: Transform,
    text: &mut TextEngine,
    layer: &Layer,
    format: FormatId,
    placement: &Placement,
) -> Transform {
    match layer_rect(text, layer, format) {
        Some(r) if placement.rotation != 0.0 => {
            let (cx, cy) = r.center();
            view.pre_concat(Transform::from_rotate_at(placement.rotation, cx, cy))
        }
        _ => view,
    }
}

/// The picture under `layer`, when it is an adjustment whose mask follows one.
fn followed(
    doc: &Document,
    format: FormatId,
    layer: &Layer,
    props: &Props,
) -> Option<adjustment::Photo> {
    let follows = layer.kind == LayerKind::Adjustment
        && props.mask.as_ref().is_some_and(|m| m.on_photo.is_some());
    follows
        .then(|| photo_under(doc, format, layer.id))
        .flatten()
}

/// The picture the layer `id` lies over in `format`: the nearest one shown below it
/// that covers at least half of its box.
pub fn photo_under(doc: &Document, format: FormatId, id: LayerId) -> Option<adjustment::Photo> {
    let index = doc.layers.iter().position(|l| l.id == id)?;
    let over = doc.layers[index].placements.get(&format)?.rect;
    doc.layers[..index].iter().rev().find_map(|layer| {
        if layer.kind != LayerKind::Image {
            return None;
        }
        let (props, placement) = shown(layer, format)?;
        let r = placement.rect;
        let across = (r.x + r.w).min(over.x + over.w) - r.x.max(over.x);
        let down = (r.y + r.h).min(over.y + over.h) - r.y.max(over.y);
        if across.max(0.0) * down.max(0.0) < over.w * over.h * 0.5 || r.w <= 0.0 || r.h <= 0.0 {
            return None;
        }
        let asset = doc.asset(props.asset?)?;
        let at = |u, v| photo::source_point(asset, &props, r.w / r.h, u, v);
        let (start, right, down) = (at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0));
        let (sx, ky) = ((right.x - start.x) / r.w, (right.y - start.y) / r.w);
        let (kx, sy) = ((down.x - start.x) / r.h, (down.y - start.y) / r.h);
        let (tx, ty) = (start.x - sx * r.x - kx * r.y, start.y - ky * r.x - sy * r.y);
        let (cx, cy) = r.center();
        Some(adjustment::Photo {
            from_format: Transform::from_row(sx, ky, kx, sy, tx, ty)
                .pre_concat(Transform::from_rotate_at(-placement.rotation, cx, cy)),
            size: [asset.width(), asset.height()],
        })
    })
}

/// How much of each pixel of `format` the adjustment layer `layer` changes,
/// whether it is shown or not: its box and painted mask, 0 to 255, row by row
/// over a picture of `width` by `height` at `scale`. Its opacity is not in it.
pub fn adjustment_reach(
    doc: &Document,
    layer: &Layer,
    format: FormatId,
    text: &mut TextEngine,
    width: u32,
    height: u32,
    scale: f32,
) -> Vec<u8> {
    let mut all = vec![0; width as usize * height as usize];
    let Some(placement) = layer.placements.get(&format) else {
        return all;
    };
    let props = layer.props(format);
    let view = Transform::from_scale(scale, scale);
    let view = turned(view, text, layer, format, placement);
    let radius = props.corner_radius * placement.scale;
    let photo = followed(doc, format, layer, &props);
    let reach = shape(layer.kind, placement.rect, radius).and_then(|path| {
        let size = (width, height);
        adjustment::reach(&props, placement.rect, &path, view, size, photo.as_ref())
    });
    if let Some(reach) = reach {
        let row = reach.amount.width as usize;
        for (y, values) in reach.amount.data.chunks_exact(row).enumerate() {
            let at = (reach.top as usize + y) * width as usize + reach.left as usize;
            all[at..at + row].copy_from_slice(values);
        }
    }
    all
}

/// A layer as `format` shows it, if it shows at all.
fn shown(layer: &Layer, format: FormatId) -> Option<(Props, &Placement)> {
    let placement = layer.placements.get(&format)?;
    let props = layer.props(format);
    (props.visible && props.opacity > 0.0).then_some((props, placement))
}

/// Moves `target` towards `inside` by the alpha of `mask`. All are
/// premultiplied RGBA of one size.
fn through_mask(target: &mut [u8], inside: &[u8], mask: &[u8]) {
    let pixels = target
        .chunks_exact_mut(4)
        .zip(inside.chunks_exact(4))
        .zip(mask.chunks_exact(4));
    for ((t, i), m) in pixels {
        let a = u32::from(m[3]);
        if a == 0 {
            continue;
        }
        for (t, i) in t.iter_mut().zip(i) {
            *t = ((u32::from(*t) * (255 - a) + u32::from(*i) * a + 127) / 255) as u8;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_layer(
    doc: &Document,
    kind: LayerKind,
    props: &Props,
    rect: Rect,
    scale: f32,
    text: &mut TextEngine,
    target: &mut PixmapMut<'_>,
    view: Transform,
) {
    let bent = crate::outline::bent(kind, props, rect, scale);
    let (kind, props) = match &bent {
        Some(bent) => (LayerKind::Path, bent),
        None => (kind, props),
    };
    let extras = appearance::extras(kind, props, rect, scale, text);
    for behind in [true, false] {
        if !behind {
            draw_own(doc, kind, props, rect, scale, text, target, view);
        }
        for extra in extras.iter().filter(|e| e.behind == behind) {
            let Some(path) = skia_path(&extra.path) else {
                continue;
            };
            let paint = Paint {
                blend_mode: blend_mode(props.blend).unwrap_or(BlendMode::SourceOver),
                ..solid(extra.color, props.opacity)
            };
            let rule = if extra.even_odd {
                FillRule::EvenOdd
            } else {
                FillRule::Winding
            };
            target.fill_path(&path, &paint, rule, view, None);
        }
    }
}

/// The layer's own fill and line, without the extra ones.
#[allow(clippy::too_many_arguments)]
fn draw_own(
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
    // Modes tiny-skia lacks are applied by `paint_layer`, after drawing.
    let mode = blend_mode(props.blend).unwrap_or(BlendMode::SourceOver);
    let painted = |c: Rgba| Paint {
        blend_mode: mode,
        ..solid(c, props.opacity)
    };
    // A gradient or pattern is laid over the layer's box; text is drawn from
    // its corner.
    let area = if kind == LayerKind::Text && !props.is_on_path() {
        // Over all the lines, which may run past the box as it was drawn.
        let height = match props.fill_style {
            FillStyle::Solid => rect.h,
            _ => text.height(props, props.font_size * scale, rect.w),
        };
        Rect::new(0.0, 0.0, rect.w, height)
    } else {
        rect
    };
    let colours;
    let mut tiles = None;
    let styled = match &props.fill_style {
        FillStyle::Freeform(fill) => {
            colours = freeform_colours(fill, area);
            (colours.as_ref()).map(|c| freeform_paint(c, area, props.opacity, mode))
        }
        FillStyle::Gradient(g) => gradient_paint(g, area, props.opacity, mode),
        FillStyle::Pattern(tile) => {
            let opacity = props.opacity;
            pattern_paint(doc, tile, area, scale, view, opacity, mode, &mut tiles)
        }
        FillStyle::Solid => None,
    };
    let filled = styled.is_some() || props.fill[3] > 0;
    let fill_paint = styled.unwrap_or_else(|| painted(props.fill));
    let stroke_paint = painted(props.stroke);

    if kind == LayerKind::Path {
        let Some(outline) = &props.outline else {
            return;
        };
        let mut placed = crate::outline::place(outline, rect);
        let Some(mut path) = skia_path(&placed) else {
            return;
        };
        let even_odd = crate::outline::even_odd(&placed);
        if props.three_d.is_on() {
            let face = if filled { props.fill } else { props.stroke };
            let side = threed::side_color(props.three_d, face);
            let (front, walls) = in_space(props.three_d, &path, rect, scale, side);
            draw_walls(walls, &painted, target, view);
            placed = threed::outline(&front);
            let Some(seen) = threed::skia(&front) else {
                return;
            };
            path = seen;
        }
        let rule = if even_odd {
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
        let size = props.font_size * scale;
        // The lines may stand lower in the box than its top.
        let rect = match props.is_on_path() {
            true => rect,
            false => text.seated(props, size, rect),
        };
        // Emoji are pictures, made as large as they will be on the target.
        let zoom = view.sx.hypot(view.ky);
        let mut letters = if props.is_on_path() {
            crate::textpath::colour_letters_on_path(text, props, size, rect, zoom)
        } else {
            text.colour_letters(props, size, rect.w, zoom)
        };
        // Text on a path is built in format pixels, other text from its box.
        let (mut paths, at) = if props.is_on_path() {
            (
                crate::textpath::coloured_on_path(text, props, size, rect),
                view,
            )
        } else {
            let at = view.pre_translate(rect.x, rect.y);
            (text.coloured_paths(props, size, rect.w), at)
        };
        if props.three_d.is_on() {
            let camera = if props.is_on_path() {
                let middle = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
                threed::Camera::new(props.three_d, middle, rect.w, rect.h, scale)
            } else {
                let height = text.height(props, size, rect.w);
                let middle = (rect.w / 2.0, height / 2.0);
                threed::Camera::new(props.three_d, middle, rect.w, height, scale)
            };
            let face = if filled { props.fill } else { props.stroke };
            let mut walls = Vec::new();
            for (colour, path) in &mut paths {
                let contours = threed::contours(path);
                let side = threed::side_color(props.three_d, colour.unwrap_or(face));
                camera.sides(&contours, side, &mut walls);
                if let Some(front) = threed::skia(&camera.front(&contours)) {
                    *path = front;
                }
            }
            // A picture can't be slanted in depth: it keeps to the box that
            // its place on the front of the letters fills.
            for letter in &mut letters {
                if let Some(flat) = letter.bounds() {
                    let contours = threed::contours(&PathBuilder::from_rect(flat));
                    if let Some(front) = threed::skia(&camera.front(&contours)) {
                        letter.fit(flat, front.bounds());
                    }
                }
            }
            draw_walls(walls, &painted, target, at);
        }
        // Outline behind the fill, so it does not eat into the letters.
        if stroked {
            let outline = Stroke {
                width: stroke.width * 2.0,
                line_join: tiny_skia::LineJoin::Round,
                ..stroke
            };
            for (_, path) in &paths {
                target.stroke_path(path, &stroke_paint, &outline, at, None);
            }
        }
        for (colour, path) in &paths {
            // A word with a colour of its own keeps it over the layer's fill.
            let own = colour.map(&painted);
            let paint = own.as_ref().unwrap_or(&fill_paint);
            target.fill_path(path, paint, FillRule::Winding, at, None);
        }
        let picture = PixmapPaint {
            opacity: props.opacity,
            blend_mode: mode,
            quality: FilterQuality::Bilinear,
        };
        for letter in &letters {
            let place = letter.place.post_concat(at);
            target.draw_pixmap(0, 0, letter.pixels.as_ref(), &picture, place, None);
        }
        return;
    }

    let Some(mut path) = shape(kind, rect, props.corner_radius * scale) else {
        return;
    };
    // The outline of a shape seen in space, for its line to follow.
    let mut seen = None;
    if props.three_d.is_on() && matches!(kind, LayerKind::Rect | LayerKind::Ellipse) {
        let face = if filled { props.fill } else { props.stroke };
        let side = threed::side_color(props.three_d, face);
        let (front, walls) = in_space(props.three_d, &path, rect, scale, side);
        draw_walls(walls, &painted, target, view);
        let Some(turned) = threed::skia(&front) else {
            return;
        };
        (path, seen) = (turned, Some(threed::outline(&front)));
    }
    if kind == LayerKind::Adjustment {
        // It has nothing to show alone, only what it does to `target`.
        return;
    }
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
            while level + 1 < asset.levels() && on_target * (1 << (level + 1)) as f32 <= 1.0 {
                level += 1;
            }
            let mip = asset.level(level);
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
            let paint = image_paint(&mip, place, props.opacity, mode);
            target.fill_path(&path, &paint, FillRule::Winding, view, None);
        }
    } else if filled {
        target.fill_path(&path, &fill_paint, FillRule::Winding, view, None);
    }
    if stroked {
        if props.line == LineStyle::default() {
            target.stroke_path(&path, &stroke_paint, &stroke, view, None);
        } else {
            let outline = seen.unwrap_or_else(|| {
                crate::outline::shape_in(kind, rect, props.corner_radius * scale)
            });
            stroke_line(&outline, props, scale, &stroke_paint, target, view);
        }
    }
}

/// The front of a shape that fills `rect`, seen in space, and its walls.
fn in_space(
    three: ThreeD,
    path: &Path,
    rect: Rect,
    scale: f32,
    side: Rgba,
) -> (Vec<threed::Contour>, Vec<threed::Side>) {
    let middle = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    let camera = threed::Camera::new(three, middle, rect.w, rect.h, scale);
    let contours = threed::contours(path);
    let mut walls = Vec::new();
    camera.sides(&contours, side, &mut walls);
    (camera.front(&contours), walls)
}

/// Paints the walls of a 3D layer, under its front.
fn draw_walls(
    walls: Vec<threed::Side>,
    painted: &dyn Fn(Rgba) -> Paint<'static>,
    target: &mut PixmapMut<'_>,
    view: Transform,
) {
    // A hair of a line in the same colour closes the seams between walls.
    let seam = Stroke {
        width: 0.7,
        ..Stroke::default()
    };
    for (color, path) in threed::painted(walls) {
        let paint = painted(color);
        target.fill_path(&path, &paint, FillRule::Winding, view, None);
        if color[3] == 255 {
            target.stroke_path(&path, &paint, &seam, view, None);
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
    fn a_freeform_gradient_colours_each_part_after_its_points() {
        use crate::props::{Color, ColorPoint, Freeform};
        let point = |x, color| ColorPoint {
            x,
            y: 0.5,
            color: Color(color),
        };
        let fill = Freeform {
            points: vec![point(0.0, [255, 0, 0, 255]), point(1.0, [0, 0, 255, 255])],
        };
        let area = Rect::new(20.0, 10.0, 200.0, 100.0);
        let drawn = freeform_picture(&fill, area, 1.0).unwrap();
        let at = |x| drawn.pixel(x, 50).unwrap();
        assert!(at(2).red() > 240 && at(2).blue() < 15);
        assert!(at(197).blue() > 240 && at(197).red() < 15);
        let middle = at(100);
        assert!(middle.red().abs_diff(middle.blue()) < 12, "{middle:?}");

        // No file or assistant gets points that are nowhere, or too many.
        let many = vec![r#"{"x":0.5,"y":9,"color":[0,0,0,255]}"#; 40].join(",");
        let read: Freeform = serde_json::from_str(&format!(r#"{{"points":[{many}]}}"#)).unwrap();
        assert_eq!(read.points.len(), Freeform::POINTS);
        assert!(read.points.iter().all(|p| p.y == 2.0));
    }

    #[test]
    fn a_pattern_repeats_over_the_shape_in_every_format() {
        let mut doc = Document::default();
        let a = doc.add_format("A", 200, 200);
        let b = doc.add_format("B", 400, 400);
        let asset = doc.add_asset(two_colours());
        doc.add_layer(
            LayerKind::Rect,
            a,
            Rect::new(0.0, 0.0, 200.0, 200.0),
            Props {
                fill_style: FillStyle::Pattern(PatternFill::new(asset)),
                ..Props::default()
            },
        );
        let mut text = TextEngine::new();
        for format in [a, b] {
            let picture = render_format(&doc, format, &mut text, 1.0).unwrap();
            let placed = &doc.layers[0].placements[&format];
            let (rect, step) = (placed.rect, 40.0 * placed.scale);
            let at = |x: f32| {
                let p = picture
                    .pixel((rect.x + x) as u32, (rect.y + 10.0 * placed.scale) as u32)
                    .unwrap();
                [p.red(), p.green(), p.blue()]
            };
            // Each tile is red then blue, and the next one starts over.
            for tile in 0..3 {
                let start = tile as f32 * step;
                assert_eq!(at(start + step * 0.25), [255, 0, 0], "{format} {tile}");
                assert_eq!(at(start + step * 0.75), [0, 0, 255], "{format} {tile}");
            }
        }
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

    #[test]
    fn every_blend_mode_mixes_with_what_is_under() {
        let mut doc = Document::default();
        let format = doc.add_format("A", 10, 10);
        let square = |doc: &mut Document, grey| {
            doc.add_layer(
                LayerKind::Rect,
                format,
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Props {
                    fill: [grey, grey, grey, 255],
                    ..Props::default()
                },
            )
        };
        square(&mut doc, 200);
        let top = square(&mut doc, 128);
        let mut shows = |blend, opacity| {
            let set = |doc: &mut Document, value| {
                Command::Set { id: top, value }
                    .apply(
                        doc,
                        Target {
                            format,
                            scope: Scope::All,
                        },
                    )
                    .unwrap();
            };
            set(&mut doc, crate::props::Value::BlendMode(blend));
            set(&mut doc, crate::props::Value::Opacity(opacity));
            let p = render_format(&doc, format, &mut TextEngine::new(), 1.0).unwrap();
            p.pixel(5, 5).unwrap().red()
        };
        // Some that tiny-skia draws, some that it does not.
        assert_eq!(shows(Blend::Multiply, 1.0), 100);
        assert_eq!(shows(Blend::LinearBurn, 1.0), 73);
        assert_eq!(shows(Blend::Subtract, 1.0), 72);
        assert_eq!(shows(Blend::LinearDodge, 1.0), 255);
        assert_eq!(shows(Blend::Dissolve, 1.0), 128);
        assert!((135..=137).contains(&shows(Blend::LinearBurn, 0.5)));
        for &blend in Blend::ALL {
            shows(blend, 0.7);
        }
    }

    #[test]
    fn a_layer_mask_stays_on_the_same_part_of_the_picture() {
        use raster_tools::{Combine, MaskPart, MaskShape, MaskSpec};

        let mut doc = Document::default();
        let format = doc.add_format("A", 100, 100);
        let asset = doc.add_asset(two_colours());
        let layer = doc.add_layer(
            LayerKind::Image,
            format,
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Props {
                asset: Some(asset),
                ..Props::default()
            },
        );
        // Keep the red half of the picture.
        let size = doc.asset(asset).unwrap();
        let (w, h) = (size.width() as f32, size.height() as f32);
        let mask = MaskSpec {
            parts: vec![MaskPart {
                combine: Combine::Replace,
                shape: MaskShape::Rect {
                    rect: raster_tools::Rect::new(0.0, 0.0, w / 2.0, h),
                },
            }],
            ..MaskSpec::default()
        };
        let run = |doc: &mut Document, value| {
            let target = Target {
                format,
                scope: Scope::All,
            };
            Command::Set { id: layer, value }
                .apply(doc, target)
                .unwrap();
        };
        run(
            &mut doc,
            crate::props::Value::Mask(Some(std::sync::Arc::new(mask))),
        );
        let pixel = |doc: &Document, x| {
            let p = render_format(doc, format, &mut TextEngine::new(), 1.0).unwrap();
            let c = p.pixel(x, 50).unwrap();
            [c.red(), c.green(), c.blue()]
        };
        assert_eq!(pixel(&doc, 20), [255, 0, 0]);
        assert_eq!(pixel(&doc, 80), [255, 255, 255]);
        // Flipping the picture takes the mask with it.
        run(
            &mut doc,
            crate::props::Value::Framing(Framing {
                flip_h: true,
                ..Framing::default()
            }),
        );
        assert_eq!(pixel(&doc, 80), [255, 0, 0]);
        assert_eq!(pixel(&doc, 20), [255, 255, 255]);
    }
}
