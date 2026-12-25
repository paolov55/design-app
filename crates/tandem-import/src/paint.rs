//! Draws imported layers, for the parts the app cannot keep as editable layers.

use design_import as di;
use tandem_core::raster_tools::blend::composite;
use tandem_core::raster_tools::{Filter, Image};
use tandem_core::textpath::coloured_on_path;
use tandem_core::vector_tools::kurbo::Affine;
use tandem_core::{Props, TextEngine};
use tiny_skia as sk;

use crate::adjust;
use crate::styles;
use crate::text::{Block, along, split_styles};
use tandem_core::raster_tools::Adjustment;

/// Maps document coordinates to the pixels of the pixmap being drawn.
#[derive(Clone, Copy)]
pub(crate) struct View {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
}

impl View {
    fn transform(self) -> sk::Transform {
        sk::Transform::from_scale(self.scale as f32, self.scale as f32)
            .pre_translate(-self.x as f32, -self.y as f32)
    }
}

pub(crate) fn transform(t: &di::Transform) -> sk::Transform {
    sk::Transform::from_row(
        t.a as f32, t.b as f32, t.c as f32, t.d as f32, t.e as f32, t.f as f32,
    )
}

fn color(c: di::Color) -> sk::Color {
    sk::Color::from_rgba8(c.r, c.g, c.b, c.a)
}

pub(crate) fn path(geometry: &di::Geometry) -> Option<sk::Path> {
    let mut b = sk::PathBuilder::new();
    match geometry {
        di::Geometry::Rect { rect: r, rx, ry } => {
            let (x, y, w, h) = (r.x as f32, r.y as f32, r.width as f32, r.height as f32);
            let rx = (*rx as f32).min(w / 2.0).max(0.0);
            let ry = (*ry as f32).min(h / 2.0).max(0.0);
            if rx == 0.0 || ry == 0.0 {
                b.push_rect(sk::Rect::from_xywh(x, y, w, h)?);
            } else {
                // Cubic approximation of a quarter circle.
                let (kx, ky) = (rx * 0.552_284_8, ry * 0.552_284_8);
                let (right, bottom) = (x + w, y + h);
                b.move_to(x + rx, y);
                b.line_to(right - rx, y);
                b.cubic_to(right - rx + kx, y, right, y + ry - ky, right, y + ry);
                b.line_to(right, bottom - ry);
                b.cubic_to(
                    right,
                    bottom - ry + ky,
                    right - rx + kx,
                    bottom,
                    right - rx,
                    bottom,
                );
                b.line_to(x + rx, bottom);
                b.cubic_to(x + rx - kx, bottom, x, bottom - ry + ky, x, bottom - ry);
                b.line_to(x, y + ry);
                b.cubic_to(x, y + ry - ky, x + rx - kx, y, x + rx, y);
                b.close();
            }
        }
        di::Geometry::Ellipse { center, rx, ry } => b.push_oval(sk::Rect::from_xywh(
            (center.x - rx) as f32,
            (center.y - ry) as f32,
            (2.0 * rx) as f32,
            (2.0 * ry) as f32,
        )?),
        di::Geometry::Path(segments) => {
            for segment in segments {
                match *segment {
                    di::PathSegment::MoveTo(p) => b.move_to(p.x as f32, p.y as f32),
                    di::PathSegment::LineTo(p) => b.line_to(p.x as f32, p.y as f32),
                    di::PathSegment::QuadTo(c, p) => {
                        b.quad_to(c.x as f32, c.y as f32, p.x as f32, p.y as f32)
                    }
                    di::PathSegment::CubicTo(c, d, p) => b.cubic_to(
                        c.x as f32, c.y as f32, d.x as f32, d.y as f32, p.x as f32, p.y as f32,
                    ),
                    di::PathSegment::Close => b.close(),
                }
            }
        }
    }
    b.finish()
}

/// `tile` holds the pixels of a pattern's tile; see [`Painter::tile`].
fn shader<'a>(paint: &di::Paint, tile: Option<&'a sk::Pixmap>) -> Option<sk::Shader<'a>> {
    let stops = |s: &[di::GradientStop]| {
        s.iter()
            .map(|s| sk::GradientStop::new(s.offset, color(s.color)))
            .collect::<Vec<_>>()
    };
    let spread = |s: &di::Spread| match s {
        di::Spread::Pad => sk::SpreadMode::Pad,
        di::Spread::Reflect => sk::SpreadMode::Reflect,
        di::Spread::Repeat => sk::SpreadMode::Repeat,
    };
    let point = |p: &di::Point| sk::Point::from_xy(p.x as f32, p.y as f32);
    match paint {
        di::Paint::Solid(c) => Some(sk::Shader::SolidColor(color(*c))),
        di::Paint::LinearGradient {
            start,
            end,
            stops: s,
            spread: m,
            transform: t,
        } => sk::LinearGradient::new(point(start), point(end), stops(s), spread(m), transform(t)),
        di::Paint::RadialGradient {
            center,
            focal,
            radius,
            stops: s,
            spread: m,
            transform: t,
        } => sk::RadialGradient::new(
            point(focal),
            0.0,
            point(center),
            *radius as f32,
            stops(s),
            spread(m),
            transform(t),
        ),
        di::Paint::Pattern {
            width,
            height,
            transform: t,
            ..
        } => tile.map(|tile| {
            let pixels = (
                (*width / f64::from(tile.width())) as f32,
                (*height / f64::from(tile.height())) as f32,
            );
            sk::Pattern::new(
                tile.as_ref(),
                sk::SpreadMode::Repeat,
                sk::FilterQuality::Bilinear,
                1.0,
                transform(t).pre_scale(pixels.0, pixels.1),
            )
        }),
    }
}

pub(crate) fn blend(mode: di::BlendMode) -> sk::BlendMode {
    use di::BlendMode as B;
    match mode {
        B::Multiply | B::LinearBurn | B::DarkerColor => sk::BlendMode::Multiply,
        B::Screen | B::LighterColor => sk::BlendMode::Screen,
        B::Overlay => sk::BlendMode::Overlay,
        B::Darken => sk::BlendMode::Darken,
        B::Lighten => sk::BlendMode::Lighten,
        B::ColorDodge => sk::BlendMode::ColorDodge,
        B::ColorBurn => sk::BlendMode::ColorBurn,
        B::HardLight => sk::BlendMode::HardLight,
        B::SoftLight => sk::BlendMode::SoftLight,
        B::Difference => sk::BlendMode::Difference,
        B::Exclusion => sk::BlendMode::Exclusion,
        B::Hue => sk::BlendMode::Hue,
        B::Saturation => sk::BlendMode::Saturation,
        B::Color => sk::BlendMode::Color,
        B::Luminosity => sk::BlendMode::Luminosity,
        B::LinearDodge => sk::BlendMode::Plus,
        _ => sk::BlendMode::SourceOver,
    }
}

pub(crate) fn pixmap_of(raster: &di::Raster) -> Option<sk::Pixmap> {
    let mut pixmap = sk::Pixmap::new(raster.width, raster.height)?;
    for (to, from) in pixmap
        .pixels_mut()
        .iter_mut()
        .zip(raster.rgba.chunks_exact(4))
    {
        *to = sk::ColorU8::from_rgba(from[0], from[1], from[2], from[3]).premultiply();
    }
    Some(pixmap)
}

/// Scales every channel of a premultiplied pixel.
fn faded(p: sk::PremultipliedColorU8, k: u8) -> sk::PremultipliedColorU8 {
    let m = |v: u8| ((v as u32 * k as u32 + 127) / 255) as u8;
    sk::PremultipliedColorU8::from_rgba(m(p.red()), m(p.green()), m(p.blue()), m(p.alpha()))
        .unwrap_or(sk::PremultipliedColorU8::TRANSPARENT)
}

pub(crate) struct Painter<'a> {
    pub text: &'a mut TextEngine,
}

impl Painter<'_> {
    /// One tile of a pattern, `width` by `height` pixels.
    pub fn tile(&mut self, paint: &di::Paint, width: u32, height: u32) -> Option<sk::Pixmap> {
        let di::Paint::Pattern {
            layers,
            width: w,
            height: h,
            ..
        } = paint
        else {
            return None;
        };
        // Painted at one scale, then stretched to the size asked for.
        let (x, y) = (f64::from(width) / w, f64::from(height) / h);
        let scale = x.max(y).min(4096.0 / w.max(*h));
        let side = |length: f64| (length * scale).round().max(1.0) as u32;
        let mut drawn = sk::Pixmap::new(side(*w), side(*h))?;
        let view = View {
            x: 0.0,
            y: 0.0,
            scale,
        };
        self.layers(layers, &mut drawn, view);
        let mut tile = sk::Pixmap::new(width, height)?;
        let fit = sk::Transform::from_scale(
            width as f32 / drawn.width() as f32,
            height as f32 / drawn.height() as f32,
        );
        tile.draw_pixmap(0, 0, drawn.as_ref(), &bilinear(), fit, None);
        Some(tile)
    }

    /// Draws a list of sibling layers, bottom to top.
    pub fn layers(&mut self, layers: &[di::Layer], target: &mut sk::Pixmap, view: View) {
        let mut i = 0;
        while i < layers.len() {
            // A base layer and the layers clipped to it.
            let base = &layers[i];
            if let di::LayerKind::Adjustment(adjustment) = &base.kind {
                if base.visible {
                    self.adjustment(base, adjustment, target, view);
                }
                i += 1;
                continue;
            }
            let j = adjust::run_end(layers, i);
            // Adjustments that sit inside the run without being clipped.
            let (clipped, after): (Vec<_>, Vec<_>) = layers[i + 1..j]
                .iter()
                .partition(|l| l.clipped || !adjust::is_adjustment(l));
            if base.visible {
                let simple = clipped.is_empty()
                    && base.style.is_none()
                    && base.opacity >= 1.0
                    && base.blend_mode == di::BlendMode::Normal
                    && base.mask.is_none()
                    && base.clip.is_none();
                if simple {
                    self.content(base, target, view);
                } else if let Some(mut out) = sk::Pixmap::new(target.width(), target.height()) {
                    self.content(base, &mut out, view);
                    let (inner, outer) = match &base.style {
                        Some(style) if !clipped.is_empty() => styles::split(style),
                        style => (None, style.clone()),
                    };
                    if let Some(inner) = &inner
                        && let Some(mut styled) = sk::Pixmap::new(out.width(), out.height())
                    {
                        let zoom = view.scale as f32;
                        styles::draw(inner, &out, &mut styled, zoom, di::BlendMode::Normal, 1.0);
                        out = styled;
                    }
                    self.clipped(&clipped, &mut out, view);
                    match &outer {
                        Some(style) => styles::draw(
                            style,
                            &out,
                            target,
                            view.scale as f32,
                            base.blend_mode,
                            base.opacity,
                        ),
                        None => compose(target, &out, base.opacity, base.blend_mode),
                    }
                }
            }
            for layer in after.into_iter().filter(|l| l.visible) {
                if let di::LayerKind::Adjustment(adjustment) = &layer.kind {
                    self.adjustment(layer, adjustment, target, view);
                }
            }
            i = j;
        }
    }

    /// Draws clipping mask layers inside the pixels their base already has.
    fn clipped(&mut self, layers: &[&di::Layer], base: &mut sk::Pixmap, view: View) {
        if layers.is_empty() {
            return;
        }
        let alpha: Vec<u8> = base.pixels().iter().map(|p| p.alpha()).collect();
        for layer in layers.iter().filter(|l| l.visible) {
            if let di::LayerKind::Adjustment(adjustment) = &layer.kind {
                self.adjustment(layer, adjustment, base, view);
                continue;
            }
            let Some(mut out) = sk::Pixmap::new(base.width(), base.height()) else {
                return;
            };
            match &layer.style {
                Some(style) => {
                    let Some(mut alone) = sk::Pixmap::new(base.width(), base.height()) else {
                        return;
                    };
                    self.content(layer, &mut alone, view);
                    let zoom = view.scale as f32;
                    styles::draw(style, &alone, &mut out, zoom, di::BlendMode::Normal, 1.0);
                }
                None => self.content(layer, &mut out, view),
            }
            for (p, a) in out.pixels_mut().iter_mut().zip(&alpha) {
                *p = faded(*p, *a);
            }
            compose(base, &out, layer.opacity, layer.blend_mode);
        }
    }

    /// One layer with its mask and clip, but not its opacity or blend mode.
    pub fn content(&mut self, layer: &di::Layer, target: &mut sk::Pixmap, view: View) {
        if layer.mask.is_none() && layer.clip.is_none() && layer.blur <= 0.0 {
            return self.pixels(layer, target, view);
        }
        let Some(mut out) = sk::Pixmap::new(target.width(), target.height()) else {
            return;
        };
        self.pixels(layer, &mut out, view);
        // The blur comes before the mask and clip, which stay sharp.
        if layer.blur > 0.0 {
            blur(&mut out, layer.blur * view.scale);
        }
        if let Some(mask) = layer.mask.as_ref().filter(|m| m.enabled) {
            let width = out.width() as usize;
            for (i, p) in out.pixels_mut().iter_mut().enumerate() {
                *p = faded(*p, masked_at(mask, view, i, width));
            }
        }
        if let Some(clip) = &layer.clip
            && let Some(mut mask) = sk::Mask::new(out.width(), out.height())
        {
            for shape in &clip.shapes {
                if let Some(path) = path(&shape.geometry) {
                    let place = view.transform().pre_concat(transform(&shape.transform));
                    mask.fill_path(&path, rule(shape.fill_rule), true, place);
                }
            }
            out.apply_mask(&mask);
        }
        compose(target, &out, 1.0, di::BlendMode::Normal);
    }

    /// Runs an adjustment layer over what has been painted.
    fn adjustment(
        &mut self,
        layer: &di::Layer,
        adjustment: &Adjustment,
        target: &mut sk::Pixmap,
        view: View,
    ) {
        let step = adjust::step(adjustment, layer, 1.0);
        let width = target.width() as usize;
        match layer.mask.as_ref().filter(|m| m.enabled) {
            Some(mask) => adjust::pixels(&step, target, |i| masked_at(mask, view, i, width)),
            None => adjust::pixels(&step, target, |_| 255),
        }
    }

    fn pixels(&mut self, layer: &di::Layer, out: &mut sk::Pixmap, view: View) {
        let place = view.transform().pre_concat(transform(&layer.transform));
        // Shapes and text that the source program already rendered look exactly
        // as they did there.
        if matches!(layer.kind, di::LayerKind::Shape(_) | di::LayerKind::Text(_))
            && let Some(preview) = &layer.preview
            && let Some(pixmap) = pixmap_of(&preview.image)
        {
            let at = view
                .transform()
                .pre_translate(preview.x as f32, preview.y as f32);
            out.draw_pixmap(0, 0, pixmap.as_ref(), &bilinear(), at, None);
            return;
        }
        match &layer.kind {
            di::LayerKind::Group(group) => {
                if let Some(board) = &group.artboard
                    && let Some(background) = board.background
                    && let Some(rect) = sk::Rect::from_xywh(
                        board.rect.x as f32,
                        board.rect.y as f32,
                        board.rect.width as f32,
                        board.rect.height as f32,
                    )
                {
                    let mut paint = sk::Paint::default();
                    paint.set_color(color(background));
                    out.fill_rect(rect, &paint, view.transform(), None);
                }
                self.layers(&group.children, out, view);
            }
            di::LayerKind::Image(raster) => {
                if let Some(pixmap) = pixmap_of(raster) {
                    out.draw_pixmap(0, 0, pixmap.as_ref(), &bilinear(), place, None);
                }
            }
            // Changes what is already painted, in `layers`.
            di::LayerKind::Adjustment(_) => {}
            di::LayerKind::Shape(shape) => {
                let Some(path) = path(&shape.geometry) else {
                    return;
                };
                let tile = shape.fill.as_ref().and_then(|fill| {
                    let di::Paint::Pattern {
                        width,
                        height,
                        transform: t,
                        ..
                    } = fill
                    else {
                        return None;
                    };
                    // As many pixels as the tile covers on the canvas.
                    let t = place.pre_concat(transform(t));
                    let side = |length: f64, x: f32, y: f32| {
                        (length * f64::from(x.hypot(y))).round().clamp(1.0, 2048.0) as u32
                    };
                    self.tile(fill, side(*width, t.sx, t.ky), side(*height, t.kx, t.sy))
                });
                let filled = shape.fill.as_ref();
                if let Some(shader) = filled.and_then(|fill| shader(fill, tile.as_ref())) {
                    let paint = sk::Paint {
                        shader,
                        anti_alias: true,
                        ..Default::default()
                    };
                    out.fill_path(&path, &paint, rule(shape.fill_rule), place, None);
                }
                if let Some(stroke) = &shape.stroke
                    && let Some(shader) = shader(&stroke.paint, None)
                {
                    let paint = sk::Paint {
                        shader,
                        anti_alias: true,
                        ..Default::default()
                    };
                    // A line on one side of the edge is one twice as wide
                    // with the other half cut away.
                    let width = if stroke.align == di::StrokeAlign::Center {
                        stroke.width
                    } else {
                        stroke.width * 2.0
                    };
                    let line = sk::Stroke {
                        width: width as f32,
                        miter_limit: stroke.miter_limit as f32,
                        line_cap: match stroke.cap {
                            di::LineCap::Butt => sk::LineCap::Butt,
                            di::LineCap::Round => sk::LineCap::Round,
                            di::LineCap::Square => sk::LineCap::Square,
                        },
                        line_join: match stroke.join {
                            di::LineJoin::Miter => sk::LineJoin::Miter,
                            di::LineJoin::Round => sk::LineJoin::Round,
                            di::LineJoin::Bevel => sk::LineJoin::Bevel,
                        },
                        dash: sk::StrokeDash::new(
                            stroke.dash.iter().map(|d| *d as f32).collect(),
                            stroke.dash_offset as f32,
                        ),
                    };
                    let keep = match stroke.align {
                        di::StrokeAlign::Center => {
                            out.stroke_path(&path, &paint, &line, place, None);
                            return;
                        }
                        di::StrokeAlign::Inside => sk::BlendMode::DestinationIn,
                        di::StrokeAlign::Outside => sk::BlendMode::DestinationOut,
                    };
                    let (w, h) = (out.width(), out.height());
                    let (Some(mut ring), Some(mut inside)) =
                        (sk::Pixmap::new(w, h), sk::Pixmap::new(w, h))
                    else {
                        return;
                    };
                    ring.stroke_path(&path, &paint, &line, place, None);
                    let mut solid = sk::Paint {
                        anti_alias: true,
                        ..Default::default()
                    };
                    solid.set_color(sk::Color::BLACK);
                    inside.fill_path(&path, &solid, rule(shape.fill_rule), place, None);
                    let cut = sk::PixmapPaint {
                        blend_mode: keep,
                        ..Default::default()
                    };
                    let still = sk::Transform::identity();
                    ring.draw_pixmap(0, 0, inside.as_ref(), &cut, still, None);
                    out.draw_pixmap(
                        0,
                        0,
                        ring.as_ref(),
                        &sk::PixmapPaint::default(),
                        still,
                        None,
                    );
                }
            }
            di::LayerKind::Text(text) => match split_styles(self.text, text) {
                Some(pieces) => {
                    for (piece, x, y) in &pieces {
                        self.words(piece, place.pre_translate(*x as f32, *y as f32), out);
                    }
                }
                None => self.words(text, place, out),
            },
        }
    }

    /// Text of one style.
    fn words(&mut self, text: &di::Text, place: sk::Transform, out: &mut sk::Pixmap) {
        let Some(block) = Block::new(self.text, text) else {
            return;
        };
        // Words of another colour come as outlines of their own.
        let followed = text
            .path
            .as_ref()
            .and_then(|p| along(p, Affine::IDENTITY, 1.0, block.props.align));
        let (outlines, at) = match followed {
            // Laid out along the line, in local units.
            Some((rect, on_path)) => {
                let props = Props {
                    on_path,
                    ..block.props.clone()
                };
                let outlines = coloured_on_path(self.text, &props, block.size, rect);
                (outlines, place)
            }
            None => (
                self.text
                    .coloured_paths(&block.props, block.size, block.width),
                place.pre_translate(block.x, block.y),
            ),
        };
        let paint = |c: [u8; 4]| {
            let mut paint = sk::Paint::default();
            paint.set_color_rgba8(c[0], c[1], c[2], c[3]);
            paint.anti_alias = true;
            paint
        };
        if block.props.stroke_width > 0.0 {
            let line = sk::Stroke {
                width: block.props.stroke_width * 2.0,
                line_join: sk::LineJoin::Round,
                ..Default::default()
            };
            for (_, outline) in &outlines {
                out.stroke_path(outline, &paint(block.props.stroke), &line, at, None);
            }
        }
        // A gradient runs over the box the letters are set in.
        let gradient = text.gradient.as_ref().and_then(|g| {
            let height = self.text.height(&block.props, block.size, block.width);
            let size = (f64::from(block.width), f64::from(height));
            shader(&crate::text::gradient_over(g, &block, height, size), None)
        });
        for (colour, outline) in &outlines {
            let mut fill = paint(colour.unwrap_or(block.props.fill));
            if let Some(gradient) = &gradient {
                fill.shader = gradient.clone();
            }
            out.fill_path(outline, &fill, sk::FillRule::Winding, at, None);
        }
    }
}

/// A Gaussian blur, the one a picture's blur filter draws.
fn blur(pixmap: &mut sk::Pixmap, sigma: f64) {
    let (w, h) = (pixmap.width(), pixmap.height());
    if let Some(image) = Image::from_premultiplied(w, h, pixmap.data().to_vec()) {
        let soft = Filter::GaussianBlur {
            radius: sigma as f32,
        }
        .apply(&image, 1.0);
        pixmap.data_mut().copy_from_slice(&soft.to_premultiplied());
    }
}

/// The mask's value at pixel `i` of a pixmap `width` pixels wide.
fn masked_at(mask: &di::Mask, view: View, i: usize, width: usize) -> u8 {
    let dx = view.x + ((i % width) as f64 + 0.5) / view.scale;
    let dy = view.y + ((i / width) as f64 + 0.5) / view.scale;
    mask_value(mask, dx, dy)
}

/// The mask's value at a point of the document.
pub(crate) fn mask_value(mask: &di::Mask, dx: f64, dy: f64) -> u8 {
    let x = (dx - f64::from(mask.x)).floor();
    let y = (dy - f64::from(mask.y)).floor();
    let inside = x >= 0.0 && y >= 0.0 && x < f64::from(mask.width) && y < f64::from(mask.height);
    if !inside {
        return mask.default_value;
    }
    mask.data
        .get(y as usize * mask.width as usize + x as usize)
        .copied()
        .unwrap_or(mask.default_value)
}

pub(crate) fn rule(rule: di::FillRule) -> sk::FillRule {
    match rule {
        di::FillRule::EvenOdd => sk::FillRule::EvenOdd,
        di::FillRule::NonZero => sk::FillRule::Winding,
    }
}

fn bilinear() -> sk::PixmapPaint {
    sk::PixmapPaint {
        quality: sk::FilterQuality::Bilinear,
        ..Default::default()
    }
}

fn compose(target: &mut sk::Pixmap, source: &sk::Pixmap, opacity: f32, mode: di::BlendMode) {
    use di::BlendMode as B;
    // Modes the drawing library lacks are blended the way the app does it.
    if matches!(
        mode,
        B::Dissolve
            | B::LinearBurn
            | B::DarkerColor
            | B::LighterColor
            | B::VividLight
            | B::LinearLight
            | B::PinLight
            | B::HardMix
            | B::Subtract
            | B::Divide
    ) {
        let (w, h) = (target.width(), target.height());
        let image = |p: &sk::Pixmap| Image::from_premultiplied(w, h, p.data().to_vec());
        if let (Some(mut under), Some(over)) = (image(target), image(source)) {
            let mode = crate::convert::blend(mode).raster();
            composite(&mut under, &over, 0, 0, mode, opacity, None);
            target.data_mut().copy_from_slice(&under.to_premultiplied());
        }
        return;
    }
    let paint = sk::PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        blend_mode: blend(mode),
        ..Default::default()
    };
    target.draw_pixmap(
        0,
        0,
        source.as_ref(),
        &paint,
        sk::Transform::identity(),
        None,
    );
}
