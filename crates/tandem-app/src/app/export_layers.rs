//! A format's layers as separate pictures, for PSD files.

use std::ops::Range;

use design_export::scene::{LineCap, LineJoin};
use design_export::{
    LayeredImage, PsdAlign, PsdBlend, PsdFolder, PsdLayer, PsdLine, PsdLineAlign, PsdMask,
    PsdSettings, PsdShape, PsdSpan, PsdSubpath, PsdText, Raster, psd_can_adjust, psd_can_style,
};
use tandem_core::groups::{GroupBlend, GroupId};
use tandem_core::raster_tools::{BlendMode, Effect, Op};
use tandem_core::render::{
    Part, adjustment_reach, layer_rect, lines_rect, render_format, render_layer,
};
use tandem_core::vector_tools::FillRule;
use tandem_core::{
    Blend, Brush, Cap, Document, FillStyle, Format, Join, Layer, LayerKind, LineProfile, ListStyle,
    Prop, Props, StrokeAlign, TextAlign, TextEngine, TypeFeatures, Value,
};
use tandem_i18n::{tr, trf};

/// The same mode as Photoshop names it.
fn psd_blend(blend: Blend) -> PsdBlend {
    match blend {
        Blend::Normal => PsdBlend::Normal,
        Blend::Dissolve => PsdBlend::Dissolve,
        Blend::Darken => PsdBlend::Darken,
        Blend::Multiply => PsdBlend::Multiply,
        Blend::ColorBurn => PsdBlend::ColorBurn,
        Blend::LinearBurn => PsdBlend::LinearBurn,
        Blend::DarkerColor => PsdBlend::DarkerColor,
        Blend::Lighten => PsdBlend::Lighten,
        Blend::Screen => PsdBlend::Screen,
        Blend::ColorDodge => PsdBlend::ColorDodge,
        Blend::LinearDodge => PsdBlend::LinearDodge,
        Blend::LighterColor => PsdBlend::LighterColor,
        Blend::Overlay => PsdBlend::Overlay,
        Blend::SoftLight => PsdBlend::SoftLight,
        Blend::HardLight => PsdBlend::HardLight,
        Blend::VividLight => PsdBlend::VividLight,
        Blend::LinearLight => PsdBlend::LinearLight,
        Blend::PinLight => PsdBlend::PinLight,
        Blend::HardMix => PsdBlend::HardMix,
        Blend::Difference => PsdBlend::Difference,
        Blend::Exclusion => PsdBlend::Exclusion,
        Blend::Subtract => PsdBlend::Subtract,
        Blend::Divide => PsdBlend::Divide,
        Blend::Hue => PsdBlend::Hue,
        Blend::Saturation => PsdBlend::Saturation,
        Blend::Color => PsdBlend::Color,
        Blend::Luminosity => PsdBlend::Luminosity,
    }
}

/// Right-to-left writing, which the text written into a PSD does not set up.
fn right_to_left(c: char) -> bool {
    matches!(u32::from(c), 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Whether a text layer is plain enough for Photoshop to draw it the same.
/// `styled` says its effects go along as layer styles.
fn plain(props: &Props, styled: bool) -> bool {
    props.fill_style == FillStyle::Solid
        && props.fill[3] == 255
        && (props.stroke_width <= 0.0 || props.stroke[3] == 0)
        && (styled || props.effects.is_empty())
        && props.appearance.is_empty()
        && props.mask.is_none()
        && !props.is_on_path()
        && !props.is_in_area()
        && props.list == ListStyle::Off
        && props.features == TypeFeatures::default()
        && props.around.is_empty()
        && !props.three_d.is_on()
        && !props.is_warped()
        && props
            .runs
            .iter()
            .all(|r| r.fill.is_none_or(|c| c[3] == 255))
        && !props.text.chars().any(right_to_left)
}

/// `layer` as text Photoshop can edit, if it can be: upright fonts, its lines
/// broken where the canvas breaks them.
fn editable_text(
    layer: &Layer,
    format: &Format,
    text: &mut TextEngine,
    scale: f32,
    styled: bool,
) -> Option<PsdText> {
    let props = layer.props(format.id);
    if layer.kind != LayerKind::Text
        || !plain(&props, styled)
        || super::export_scene::reshaped(&props, text)
    {
        return None;
    }
    let placement = layer.placements.get(&format.id)?;
    let size = props.font_size * placement.scale;
    let pieces = text.pieces(&props, size, placement.rect.w);
    let first = pieces.first()?;
    // PSD text here has one size, so words of another size stay as pixels.
    if pieces
        .iter()
        .any(|p| p.size != first.size || p.fake_italic || p.outline.is_some() && !p.turned)
    {
        return None;
    }
    // One style of lines for the whole text.
    let (underline, strikethrough) = (first.underline, first.strikethrough);
    if pieces
        .iter()
        .any(|p| (p.underline, p.strikethrough) != (underline, strikethrough))
    {
        return None;
    }
    let named = |font| Some(text.font_file(font)?.postscript_name);
    let name = named(first.font)?;
    let [r, g, b, _] = props.fill;

    // The same rule as the text layout uses for the distance between lines.
    let leading = (first.size * props.line_height.clamp(0.5, 4.0)).max(1.0);
    let top = pieces
        .iter()
        .map(|p| p.baseline)
        .fold(f32::INFINITY, f32::min);
    // Each line as its characters, with the font and color of each.
    let mut lines: Vec<Vec<(char, String, [u8; 3])>> = Vec::new();
    // In the order they are read, which the pieces of a line may not be in.
    let mut ordered: Vec<_> = pieces.iter().collect();
    ordered.sort_by(|a, b| (a.baseline.total_cmp(&b.baseline)).then_with(|| a.start.cmp(&b.start)));
    for piece in ordered {
        // Blank lines have no pieces, so each piece says which line it is on.
        let line = ((piece.baseline - top) / leading).round() as usize;
        if line >= lines.len() {
            lines.resize(line + 1, Vec::new());
        }
        let font = named(piece.font)?;
        let color = piece.color.map_or([r, g, b], |[r, g, b, _]| [r, g, b]);
        lines[line].extend(piece.text.chars().map(|c| (c, font.clone(), color)));
    }
    let mut content = String::new();
    let mut spans: Vec<PsdSpan> = Vec::new();
    for (i, mut line) in lines.into_iter().enumerate() {
        while line.last().is_some_and(|(c, ..)| c.is_whitespace()) {
            line.pop();
        }
        if i > 0 {
            content.push('\n');
            match spans.last_mut() {
                Some(span) => span.chars += 1,
                None => spans.push(PsdSpan {
                    chars: 1,
                    font: name.clone(),
                    color: [r, g, b],
                }),
            }
        }
        for (c, font, color) in line {
            content.push(c);
            match spans.last_mut() {
                Some(span) if span.font == font && span.color == color => span.chars += 1,
                _ => spans.push(PsdSpan {
                    chars: 1,
                    font,
                    color,
                }),
            }
        }
    }
    // Text that looks the same all through needs no spans.
    if spans.iter().all(|s| s.font == name && s.color == [r, g, b]) {
        spans.clear();
    }

    let rect = placement.rect;
    let (align, x) = match props.align {
        TextAlign::Left => (PsdAlign::Left, rect.x),
        TextAlign::Center => (PsdAlign::Center, rect.x + rect.w / 2.0),
        TextAlign::Right => (PsdAlign::Right, rect.x + rect.w),
    };
    // Turned about the middle of the layer's box, as on the canvas.
    let (cx, cy) = layer_rect(text, layer, format.id)?.center();
    let rect = lines_rect(text, layer, format.id)?;
    let (sin, cos) = placement.rotation.to_radians().sin_cos();
    let (dx, dy) = (x - cx, rect.y + top - cy);
    let at = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
    Some(PsdText {
        content,
        font: name,
        size: first.size * scale,
        leading: leading * scale,
        tracking: props.tracking,
        underline,
        strikethrough,
        color: [r, g, b],
        align,
        transform: [cos, sin, -sin, cos, at.0 * scale, at.1 * scale],
        spans,
    })
}

/// The pixels of `pixmap` that are not empty, and where they start.
fn cropped(pixmap: &tiny_skia::Pixmap) -> Option<(Raster, i32, i32)> {
    let (width, height) = (pixmap.width(), pixmap.height());
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for (i, pixel) in pixmap.data().chunks_exact(4).enumerate() {
        if pixel[3] > 0 {
            let (x, y) = (i as u32 % width, i as u32 / width);
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
        }
    }
    if right <= left || bottom <= top {
        return None;
    }
    let mut data = Vec::with_capacity(((right - left) * (bottom - top) * 4) as usize);
    for y in top..bottom {
        let row = (y * width) as usize * 4;
        data.extend_from_slice(&pixmap.data()[row + left as usize * 4..row + right as usize * 4]);
    }
    let raster = Raster::from_premultiplied_rgba8(right - left, bottom - top, data).ok()?;
    Some((raster, left as i32, top as i32))
}

/// The layer as it looks when shown at full strength. A PSD keeps opacity and
/// visibility as settings of the layer, so they are not in its pixels.
fn at_full_strength(layer: &Layer, format: &Format) -> Layer {
    let mut layer = layer.clone();
    layer.shared.visible = true;
    layer.shared.opacity = 1.0;
    if let Some(placement) = layer.placements.get_mut(&format.id) {
        placement.overrides.clear(Prop::Visible);
        placement.overrides.clear(Prop::Opacity);
    }
    layer
}

/// The layer that stands for an adjustment: the picture as it has made it.
fn applied(name: &str, pixels: Option<(Raster, i32, i32)>) -> PsdLayer {
    let (pixels, left, top) = match pixels {
        Some((pixels, left, top)) => (Some(pixels), left, top),
        None => (None, 0, 0),
    };
    PsdLayer {
        name: trf!("{name} (applied)", name),
        pixels,
        left,
        top,
        opacity: 1.0,
        blend: PsdBlend::Normal,
        visible: true,
        clipped: false,
        text: None,
        adjustment: None,
        mask: None,
        effects: Vec::new(),
        shape: None,
    }
}

/// The mode of a layer's outer glows, when they share one other than Normal
/// and every other effect stays inside the layer.
fn glow_mode(props: &Props) -> Option<PsdBlend> {
    // A layer that blends has its effects blend with it.
    if props.blend != Blend::Normal {
        return None;
    }
    let mut mode = None;
    for effect in &props.effects {
        match effect {
            Effect::OuterGlow(glow) if glow.enabled => {
                if mode.is_some_and(|m| m != glow.blend) {
                    return None;
                }
                mode = Some(glow.blend);
            }
            Effect::OuterGlow(_)
            | Effect::InnerShadow(_)
            | Effect::InnerGlow(_)
            | Effect::ColorOverlay(_)
            | Effect::GradientOverlay(_) => {}
            _ => return None,
        }
    }
    mode.filter(|m| *m != BlendMode::Normal)
        .and_then(step_blend)
}

/// `layer` with these effects in `format`.
fn with_effects(layer: &Layer, format: &Format, effects: Vec<Effect>) -> Layer {
    let mut layer = layer.clone();
    if let Some(placement) = layer.placements.get_mut(&format.id) {
        placement.overrides.set(Value::Effects(effects));
    }
    layer
}

/// Photoshop's mode for a photo edit's.
fn step_blend(blend: BlendMode) -> Option<PsdBlend> {
    let found = Blend::ALL.iter().find(|b| b.raster() == blend)?;
    Some(psd_blend(*found))
}

/// The part of a mask of `width` by `height` that is not black.
fn cropped_mask(values: &[u8], width: u32, height: u32) -> PsdMask {
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for (i, value) in values.iter().enumerate() {
        if *value > 0 {
            let (x, y) = (i as u32 % width, i as u32 / width);
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
        }
    }
    if right <= left || bottom <= top {
        (left, top, right, bottom) = (0, 0, 0, 0);
    }
    let mut part = Vec::with_capacity(((right - left) * (bottom - top)) as usize);
    for y in top..bottom {
        let row = (y * width) as usize;
        part.extend_from_slice(&values[row + left as usize..row + right as usize]);
    }
    PsdMask {
        left: left as i32,
        top: top as i32,
        width: right - left,
        height: bottom - top,
        values: part,
    }
}

/// An adjustment layer as adjustment layers Photoshop computes itself, one for
/// each of its edits. `None` when Photoshop could not do it the same way, so a
/// picture has to stand for it.
fn adjustment_layers(
    doc: &Document,
    layer: &Layer,
    format: &Format,
    text: &mut TextEngine,
    (width, height): (u32, u32),
    scale: f32,
) -> Option<Vec<PsdLayer>> {
    let props = layer.props(format.id);
    let steps: Vec<_> = (props.edits.steps.iter())
        .filter(|s| s.enabled)
        .filter_map(|s| match &s.op {
            Op::Adjust(adjustment) => Some((s, adjustment)),
            _ => None,
        })
        .collect();
    // Edits one after the other only add up to separate layers where the layer
    // applies all of each.
    let plain = props.opacity >= 1.0 && props.blend == Blend::Normal && props.mask.is_none();
    if steps.is_empty() || (steps.len() > 1 && !plain) {
        return None;
    }
    let reach = adjustment_reach(doc, layer, format.id, text, width, height, scale);
    let mask = reach
        .iter()
        .any(|v| *v < 255)
        .then(|| cropped_mask(&reach, width, height));
    steps
        .into_iter()
        .map(|(step, adjustment)| {
            let strength = step.opacity.clamp(0.0, 1.0);
            // The layer and the edit each have a strength and a mode, and the
            // PSD layer has one of each.
            let blend = if step.blend == BlendMode::Normal {
                (props.blend == Blend::Normal || strength >= 1.0).then(|| psd_blend(props.blend))?
            } else {
                (props.blend == Blend::Normal).then(|| step_blend(step.blend))??
            };
            (step.mask.is_none() && psd_can_adjust(adjustment)).then(|| PsdLayer {
                name: layer.name.clone(),
                pixels: None,
                left: 0,
                top: 0,
                opacity: props.opacity * strength,
                blend,
                visible: props.visible,
                clipped: false,
                text: None,
                adjustment: Some(adjustment.clone()),
                mask: mask.clone(),
                effects: Vec::new(),
                shape: None,
            })
        })
        .collect()
}

/// Whether adjusting `base` on its own, as a clipped adjustment layer does,
/// looks like adjusting the picture through its outline, as the canvas does:
/// so when it covers what it covers completely, edges aside.
fn solid(base: &Layer, format: &Format, text: &mut TextEngine, doc: &Document, scale: f32) -> bool {
    let props = base.props(format.id);
    if props.opacity < 1.0 || props.blend != Blend::Normal || !props.effects.is_empty() {
        return false;
    }
    let size = |side: u32| (side as f32 * scale).round().max(1.0) as u32;
    let Some(mut alone) = tiny_skia::Pixmap::new(size(format.width), size(format.height)) else {
        return false;
    };
    render_layer(
        doc,
        &at_full_strength(base, format),
        format.id,
        Part::Styled,
        text,
        &mut alone.as_mut(),
        tiny_skia::Transform::from_scale(scale, scale),
    );
    let width = alone.width() as usize;
    let alpha: Vec<u8> = alone.data().chunks_exact(4).map(|p| p[3]).collect();
    let soft = |i: usize| alpha.get(i).is_some_and(|a| (8..248).contains(a));
    let covered = alpha.iter().filter(|a| **a > 0).count();
    // A see-through pixel among others is part of an area, not of an edge.
    let area = (width..alpha.len().saturating_sub(width))
        .filter(|&i| {
            [i, i - 1, i + 1, i - width, i + width]
                .into_iter()
                .all(soft)
        })
        .count();
    area * 100 <= covered
}

/// `effect` with its lengths times `by`.
fn scaled(effect: &Effect, by: f32) -> Effect {
    let mut effect = effect.clone();
    match &mut effect {
        Effect::DropShadow(s) | Effect::InnerShadow(s) => {
            s.distance *= by;
            s.size *= by;
        }
        Effect::OuterGlow(g) | Effect::InnerGlow(g) => g.size *= by,
        Effect::Stroke(s) => s.width *= by,
        Effect::BevelEmboss(b) => {
            b.size *= by;
            b.soften *= by;
        }
        Effect::ColorOverlay(_) | Effect::GradientOverlay(_) => {}
    }
    effect
}

/// The effects of `layer` as layer styles, when Photoshop can hold them and
/// draw them over the same things. `clipping` says other layers are clipped to
/// this one: the canvas draws those over its effects, and Photoshop under
/// all but the ones cast outside it.
fn styles(layer: &Layer, format: &Format, scale: f32, clipping: bool) -> Option<Vec<Effect>> {
    let placement = layer.placements.get(&format.id)?;
    let effects = layer.props(format.id).effects;
    let outside = |e: &Effect| matches!(e, Effect::DropShadow(_) | Effect::OuterGlow(_));
    if clipping && !effects.iter().all(outside) {
        return None;
    }
    let effects: Vec<_> = (effects.iter())
        .map(|e| scaled(e, placement.scale * scale))
        .collect();
    psd_can_style(&effects).then_some(effects)
}

/// How far past the picture a layer is kept so that `effects` have what they
/// are cast from, and no edge where the picture ends.
fn overhang(effects: &[Effect]) -> u32 {
    let reach = effects.iter().map(|effect| match effect {
        Effect::DropShadow(s) | Effect::InnerShadow(s) => s.distance + s.size * 1.5,
        Effect::OuterGlow(g) | Effect::InnerGlow(g) => g.size * 1.5,
        Effect::Stroke(s) => s.width,
        Effect::BevelEmboss(b) => b.size + b.soften * 1.5,
        Effect::ColorOverlay(_) | Effect::GradientOverlay(_) => 0.0,
    });
    reach.fold(0.0f32, f32::max).min(1024.0).ceil() as u32 + 2
}

/// The outline and paint of a rectangle, ellipse or path as Photoshop's shape
/// layers hold them, if they can. Its effects are not looked at.
fn shape_layer(doc: &Document, layer: &Layer, format: &Format, scale: f32) -> Option<PsdShape> {
    let props = layer.props(format.id);
    if !matches!(
        layer.kind,
        LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path
    ) || props.fill_style != FillStyle::Solid
        || props.three_d.is_on()
        || props.is_warped()
        || !props.appearance.is_empty()
        || props.mask.is_some()
        || !matches!(props.fill[3], 0 | 255)
    {
        return None;
    }
    let path = doc.shown_outline(layer.id, format.id)?;
    let fill = (props.fill[3] == 255).then(|| rgb(props.fill));
    let even_odd = path.fill_rule == FillRule::EvenOdd;
    // Photoshop fills parts of one shape by leaving out where they overlap.
    if path.subpaths.len() > 1 && !even_odd && fill.is_some() {
        return None;
    }
    let by = layer.placements.get(&format.id)?.scale * scale;
    let line = props.line;
    let stroked = props.stroke_width > 0.0 && props.stroke[3] > 0;
    if stroked
        && (line.start_arrow.is_some()
            || line.end_arrow.is_some()
            || line.profile != LineProfile::Uniform
            || line.brush != Brush::None)
    {
        return None;
    }
    let closed = path.subpaths.iter().all(|s| s.closed);
    let line = stroked.then(|| PsdLine {
        color: rgb(props.stroke),
        opacity: f32::from(props.stroke[3]) / 255.0,
        width: props.stroke_width * by,
        cap: match line.cap {
            Cap::Butt => LineCap::Butt,
            Cap::Round => LineCap::Round,
            Cap::Square => LineCap::Square,
        },
        join: match line.join {
            Join::Miter => LineJoin::Miter,
            Join::Round => LineJoin::Round,
            Join::Bevel => LineJoin::Bevel,
        },
        // An open line has no inside to keep to.
        align: match line.align {
            StrokeAlign::Inside if closed => PsdLineAlign::Inside,
            StrokeAlign::Outside if closed => PsdLineAlign::Outside,
            _ => PsdLineAlign::Center,
        },
        dash: (line.dash > 0.0).then(|| (line.dash * by, line.gap.max(0.0) * by)),
    });
    if fill.is_none() && line.is_none() {
        return None;
    }
    let subpaths = (path.subpaths.iter())
        .map(|subpath| PsdSubpath {
            closed: subpath.closed,
            knots: (subpath.anchors.iter())
                .map(|a| {
                    let handles = [a.handle_in, Some(a.pos), a.handle_out];
                    handles.map(|p| {
                        let p = p.unwrap_or(a.pos);
                        (p.x as f32 * scale, p.y as f32 * scale)
                    })
                })
                .collect(),
        })
        .collect();
    Some(PsdShape {
        subpaths,
        even_odd,
        fill,
        line,
    })
}

fn rgb([r, g, b, _]: [u8; 4]) -> [u8; 3] {
    [r, g, b]
}

/// The design's groups as folders around the PSD layers made from their
/// members. A group hidden as a whole becomes a hidden folder with its layers
/// showing inside, so that switching the folder on brings them back.
fn folders(
    doc: &Document,
    format: &Format,
    layers: &mut [PsdLayer],
    homes: &[(usize, Option<GroupId>)],
) -> Vec<PsdFolder> {
    let mut chains = vec![Vec::new(); layers.len()];
    for &(start, group) in homes {
        let chain = doc.group_chain(group);
        for slot in chains.iter_mut().skip(start) {
            slot.clone_from(&chain);
        }
    }
    let hidden = |group: GroupId| {
        doc.layers
            .iter()
            .filter(|l| doc.group_chain(l.group).contains(&group))
            .filter(|l| l.placements.contains_key(&format.id))
            .all(|l| !l.props(format.id).visible)
    };
    let mut folders = Vec::new();
    for group in &doc.groups {
        let mut inside = (0..chains.len()).filter(|&i| chains[i].contains(&group.id));
        let Some(start) = inside.next() else {
            continue;
        };
        let (mut end, mut count) = (start + 1, 1);
        for i in inside {
            (end, count) = (i + 1, count + 1);
        }
        // A clipping mask cannot reach into or out of a folder.
        let cuts = |at: usize| layers.get(at).is_some_and(|l| l.clipped);
        let look = group.look_in(format.id);
        let mode = match look.blend {
            GroupBlend::PassThrough => None,
            GroupBlend::Mode(mode) => Some(psd_blend(mode)),
        };
        if count != end - start || cuts(start) || cuts(end) {
            // Without a folder, the layers carry its look themselves.
            for (i, layer) in layers.iter_mut().enumerate() {
                if !chains[i].contains(&group.id) {
                    continue;
                }
                layer.opacity *= look.opacity;
                if let Some(mode) = mode.filter(|m| *m != PsdBlend::Normal) {
                    layer.blend = mode;
                }
            }
            continue;
        }
        let visible = !hidden(group.id);
        folders.push(PsdFolder {
            name: group.name.clone(),
            layers: start..end,
            visible,
            opacity: look.opacity,
            blend: mode,
        });
    }
    for folder in folders.iter().filter(|f| !f.visible) {
        for layer in &mut layers[folder.layers.clone()] {
            layer.visible = true;
        }
    }
    // Inside a hidden folder the inner ones show, for the same reason.
    let off: Vec<_> = folders
        .iter()
        .filter(|f| !f.visible)
        .map(|f| f.layers.clone())
        .collect();
    for folder in &mut folders {
        let within = |outer: &Range<usize>| {
            *outer != folder.layers
                && outer.start <= folder.layers.start
                && folder.layers.end <= outer.end
        };
        folder.visible |= off.iter().any(within);
    }
    folders
}

/// `format` at `scale`, with a background layer and one layer for each of the
/// design's, hidden ones included.
pub(super) fn layered(
    doc: &Document,
    format: &Format,
    text: &mut TextEngine,
    scale: f32,
    keep: &PsdSettings,
) -> Result<LayeredImage, String> {
    let editable_adjustments = keep.editable_adjustments;
    let too_large = tr("too large to draw");
    let composite = render_format(doc, format.id, text, scale).ok_or(too_large)?;
    let (width, height) = (composite.width(), composite.height());
    let raster = |data: Vec<u8>| {
        Raster::from_premultiplied_rgba8(width, height, data).map_err(|e| e.to_string())
    };

    let mut layers = Vec::new();
    let [r, g, b, a] = doc.background_of(format.id);
    if a > 0 {
        let pixels = [r, g, b, a].repeat((width * height) as usize);
        layers.push(PsdLayer {
            name: tr("Background").into(),
            pixels: Some(Raster::from_rgba8(width, height, pixels).map_err(|e| e.to_string())?),
            left: 0,
            top: 0,
            opacity: 1.0,
            blend: PsdBlend::Normal,
            visible: true,
            clipped: false,
            text: None,
            adjustment: None,
            mask: None,
            effects: Vec::new(),
            shape: None,
        });
    }

    // The group of the design each run of PSD layers comes from: where the run
    // starts, and the group.
    let mut homes: Vec<(usize, Option<GroupId>)> = Vec::new();

    // Masks and what is clipped to them, grouped as the canvas draws them.
    let mut index = 0;
    while index < doc.layers.len() {
        let end = index + 1 + doc.clipped_above(index);
        // A mask that this format does not have hides what it clips.
        let has_mask = doc.layers[index].placements.contains_key(&format.id);
        // The last adjustment that only reaches what is under it, if any.
        let mut within = None;
        // Those can stay editable only if all of them can.
        let shown = |layer: &Layer| {
            layer.placements.contains_key(&format.id) && layer.props(format.id).visible
        };
        let mut editable_clipped = editable_adjustments
            && doc.layers[index + 1..end]
                .iter()
                .any(|l| l.kind == LayerKind::Adjustment && shown(l))
            && solid(&doc.layers[index], format, text, doc, scale);
        for layer in &doc.layers[index + 1..end] {
            if editable_clipped && layer.kind == LayerKind::Adjustment && shown(layer) {
                editable_clipped =
                    adjustment_layers(doc, layer, format, text, (width, height), scale).is_some();
            }
        }
        for i in index..end {
            let layer = &doc.layers[i];
            homes.push((layers.len(), layer.group));
            if !layer.placements.contains_key(&format.id) {
                continue;
            }
            let props = layer.props(format.id);
            if layer.kind == LayerKind::Adjustment
                && editable_adjustments
                && (i == index || editable_clipped || !props.visible)
                && let Some(live) =
                    adjustment_layers(doc, layer, format, text, (width, height), scale)
            {
                layers.extend(live.into_iter().map(|mut l| {
                    l.visible &= i == index || has_mask;
                    l.clipped = i > index;
                    l
                }));
                continue;
            }
            // Otherwise its layer holds the picture as adjusted so far. Hiding
            // it shows the originals.
            if layer.kind == LayerKind::Adjustment && props.visible {
                // One limited to the layer under it comes after that layer and
                // all that is clipped to it.
                if i > index {
                    within = Some(&layer.name);
                    continue;
                }
                let mut upto = doc.clone();
                upto.layers.truncate(i + 1);
                let pixels = render_format(&upto, format.id, text, scale).ok_or(too_large)?;
                layers.push(applied(&layer.name, cropped(&pixels)));
                continue;
            }
            let full = at_full_strength(layer, format);
            let clipping = i == index && doc.layers[index + 1..end].iter().any(shown);
            let effects = keep
                .editable_effects
                .then(|| styles(layer, format, scale, clipping))
                .flatten();
            // A glow mixes with what is under the layer by its own blend mode,
            // which pixels shared with the layer would lose.
            let glow = glow_mode(&props).filter(|_| effects.is_none() && i == index);
            // And a layer that blends mixes with what is under its shadow and
            // glow, which keep their own modes in layers below it.
            let below: Vec<(Effect, PsdBlend)> = (props.effects.iter())
                .filter_map(|e| {
                    let mode = match e {
                        Effect::DropShadow(s) if s.enabled => s.blend,
                        Effect::OuterGlow(g) if g.enabled => g.blend,
                        _ => return None,
                    };
                    let blended = props.blend != Blend::Normal;
                    (blended && effects.is_none() && i == index)
                        .then(|| (e.clone(), step_blend(mode).unwrap_or(PsdBlend::Normal)))
                })
                .collect();
            // What is clipped to a layer would also show on its shadow or glow
            // if they shared its pixels, so those go in a layer below it.
            let behind = effects.is_none()
                && i == index
                && end > index + 1
                && !props.effects.is_empty()
                && props
                    .effects
                    .iter()
                    .all(|e| matches!(e, Effect::DropShadow(_) | Effect::OuterGlow(_)));
            let own = psd_blend(props.blend);
            // The glows go below with their mode, the rest stays with the layer.
            let (glows, others): (Vec<_>, Vec<_>) = props
                .effects
                .iter()
                .cloned()
                .partition(|e| matches!(e, Effect::OuterGlow(_)));
            let inner = glow.is_some() && !others.is_empty();
            let parts: Vec<(Layer, Part, &str, PsdBlend)> = if !below.is_empty() {
                let rest: Vec<Effect> = (props.effects.iter())
                    .filter(|e| !matches!(e, Effect::DropShadow(_) | Effect::OuterGlow(_)))
                    .cloned()
                    .collect();
                let main = match rest.is_empty() {
                    true => (full.clone(), Part::Shape, "", own),
                    false => (with_effects(&full, format, rest), Part::Styled, "", own),
                };
                (below.into_iter())
                    .map(|(effect, mode)| {
                        let source = with_effects(&full, format, vec![effect]);
                        let part = Part::effects(props.opacity, true);
                        (source, part, " effects", mode)
                    })
                    .chain([main])
                    .collect()
            } else if let Some(glow) = glow {
                let under = with_effects(&full, format, glows);
                let over = with_effects(&full, format, others);
                vec![
                    (under, Part::effects(props.opacity, false), " effects", glow),
                    (over, Part::Styled, "", own),
                ]
            } else if behind {
                vec![
                    (
                        full.clone(),
                        Part::effects(props.opacity, false),
                        " effects",
                        own,
                    ),
                    (full, Part::Shape, "", own),
                ]
            } else if effects.is_some() {
                vec![(full, Part::Shape, "", own)]
            } else {
                vec![(full, Part::Styled, "", own)]
            };
            for (source, part, suffix, blend) in &parts {
                let (part, suffix, blend) = (*part, *suffix, *blend);
                let pad = effects.as_deref().map_or(0, overhang);
                let mut alone =
                    tiny_skia::Pixmap::new(width + 2 * pad, height + 2 * pad).ok_or(too_large)?;
                render_layer(
                    doc,
                    source,
                    format.id,
                    part,
                    text,
                    &mut alone.as_mut(),
                    tiny_skia::Transform::from_scale(scale, scale)
                        .post_translate(pad as f32, pad as f32),
                );
                let pad = pad as i32;
                let (pixels, left, top) = match cropped(&alone) {
                    Some((pixels, left, top)) => (Some(pixels), left - pad, top - pad),
                    None => (None, 0, 0),
                };
                layers.push(PsdLayer {
                    name: format!("{}{suffix}", layer.name),
                    pixels,
                    left,
                    top,
                    opacity: props.opacity,
                    blend,
                    visible: props.visible && (i == index || has_mask),
                    clipped: i > index,
                    text: match part {
                        Part::Effects { .. } => None,
                        _ => editable_text(layer, format, text, scale, effects.is_some()),
                    },
                    adjustment: None,
                    mask: None,
                    effects: effects.clone().unwrap_or_default(),
                    // Pixels with effects in them have no outline of their own.
                    shape: match part {
                        Part::Effects { .. } => None,
                        Part::Styled if !props.effects.is_empty() => None,
                        Part::Shape if inner => None,
                        _ if keep.editable_shapes => shape_layer(doc, layer, format, scale),
                        _ => None,
                    },
                });
            }
        }
        // Clipped to the layer it adjusts, the picture would be faded and
        // blended a second time. On its own, cut to that layer's outline, it
        // shows exactly what the canvas does.
        let base = &doc.layers[index];
        if let Some(name) = within
            && has_mask
            && base.props(format.id).visible
        {
            let mut outline = tiny_skia::Pixmap::new(width, height).ok_or(too_large)?;
            render_layer(
                doc,
                &at_full_strength(base, format),
                format.id,
                Part::Styled,
                text,
                &mut outline.as_mut(),
                tiny_skia::Transform::from_scale(scale, scale),
            );
            let mut upto = doc.clone();
            upto.layers.truncate(end);
            let mut pixels = render_format(&upto, format.id, text, scale).ok_or(too_large)?;
            for (pixel, outline) in pixels
                .data_mut()
                .chunks_exact_mut(4)
                .zip(outline.data().chunks_exact(4))
            {
                if outline[3] == 0 {
                    pixel.fill(0);
                }
            }
            homes.push((layers.len(), base.group));
            layers.push(applied(name, cropped(&pixels)));
        }
        index = end;
    }
    let folders = folders(doc, format, &mut layers, &homes);
    Ok(LayeredImage {
        folders,
        composite: raster(composite.take())?,
        layers,
    })
}

#[cfg(test)]
mod tests {
    use design_export::{PsdSettings, to_psd};
    use tandem_core::command::{Command, Target};
    use tandem_core::raster_tools::{Adjustment, Op, Step};
    use tandem_core::runs::StyleRun;
    use tandem_core::{Props, Rect, Scope};

    use super::*;
    use crate::sample;

    fn keeping_adjustments() -> PsdSettings {
        PsdSettings {
            editable_adjustments: true,
            ..PsdSettings::default()
        }
    }

    #[test]
    fn every_layer_of_the_sample_is_in_the_psd() {
        let mut doc = sample::document();
        for layer in &mut doc.layers {
            match layer.name.as_str() {
                "Cup rim" => layer.clipped = true,
                "Coffee" => layer.shared.visible = false,
                "Glow" => layer.shared.opacity = 0.5,
                _ => {}
            }
        }
        let mut text = TextEngine::bundled_only();
        for format in &doc.formats {
            let image = layered(&doc, format, &mut text, 0.5, &PsdSettings::default()).unwrap();
            assert_eq!(image.layers.len(), doc.layers.len() + 1);
            assert_eq!(image.composite.width(), format.width / 2);
            let named = |name: &str| image.layers.iter().find(|l| l.name == name).unwrap();
            assert!(named("Cup rim").clipped);
            assert!(!named("Coffee").visible && named("Coffee").pixels.is_some());
            assert_eq!(named("Glow").opacity, 0.5);
            assert!(named("Headline").pixels.is_some());
            to_psd(&image, &PsdSettings::default()).unwrap();
        }
    }

    #[test]
    fn a_shadow_under_a_clipping_mask_gets_its_own_layer() {
        let mut doc = sample::document();
        let at = doc.layers.iter().position(|l| l.name == "Cup rim").unwrap();
        doc.layers[at].clipped = true;
        let base = &mut doc.layers[at - 1];
        base.shared.effects = vec![Effect::DropShadow(Default::default())];
        base.shared.blend = Blend::LinearBurn;
        let name = base.name.clone();
        let mut text = TextEngine::bundled_only();
        let image = layered(
            &doc,
            &doc.formats[0],
            &mut text,
            0.5,
            &PsdSettings::default(),
        )
        .unwrap();
        let found = image.layers.iter().position(|l| l.name == name).unwrap();
        let shadow = &image.layers[found - 1];
        assert_eq!(shadow.name, format!("{name} effects"));
        assert!(!shadow.clipped && shadow.pixels.is_some());
        // The shadow mixes by its own mode, as on the canvas, not the layer's.
        assert_eq!(shadow.blend, PsdBlend::Multiply);
        assert_eq!(image.layers[found].blend, PsdBlend::LinearBurn);
        assert!(image.layers[found + 1].clipped);
    }

    #[test]
    fn plain_text_is_offered_as_editable_with_its_lines() {
        let mut doc = sample::document();
        let mut text = TextEngine::bundled_only();
        let format = doc.formats[0].clone();
        let named = |doc: &Document, text: &mut TextEngine, name: &str| {
            let image = layered(doc, &format, text, 2.0, &PsdSettings::default()).unwrap();
            let layer = image.layers.into_iter().find(|l| l.name == name);
            layer.unwrap().text
        };
        let headline = named(&doc, &mut text, "Headline").unwrap();
        assert_eq!(headline.content, "Winter\nBlend");
        assert_eq!(headline.align, PsdAlign::Center);
        assert!(headline.font.starts_with("Poppins"), "{}", headline.font);
        let layer = doc.layers.iter().find(|l| l.name == "Headline").unwrap();
        let placement = &layer.placements[&format.id];
        let size = layer.props(format.id).font_size * placement.scale;
        assert_eq!(headline.size, size * 2.0);
        // The first baseline is inside the box, a little under one size down.
        let baseline = headline.transform[5] / 2.0 - placement.rect.y;
        assert!(baseline > size * 0.5 && baseline < size * 1.5, "{baseline}");
        assert!(named(&doc, &mut text, "Cup").is_none());

        let layer = doc
            .layers
            .iter_mut()
            .find(|l| l.name == "Headline")
            .unwrap();
        layer.shared.effects = vec![Effect::DropShadow(Default::default())];
        assert!(named(&doc, &mut text, "Headline").is_none());
    }

    #[test]
    fn a_word_with_its_own_color_or_weight_stays_that_way_in_editable_text() {
        let mut doc = sample::document();
        let mut text = TextEngine::bundled_only();
        let format = doc.formats[0].clone();
        let layer = doc
            .layers
            .iter_mut()
            .find(|l| l.name == "Headline")
            .unwrap();
        // "Winter" in red, "Blend" lighter than the bold headline.
        layer.shared.runs = vec![
            StyleRun {
                end: 6,
                fill: Some([200, 0, 0, 255]),
                ..StyleRun::default()
            },
            StyleRun {
                start: 7,
                end: 12,
                bold: Some(false),
                ..StyleRun::default()
            },
        ];
        let [r, g, b, _] = layer.shared.fill;
        let image = layered(&doc, &format, &mut text, 1.0, &PsdSettings::default()).unwrap();
        let headline = image.layers.iter().find(|l| l.name == "Headline").unwrap();
        let headline = headline.text.as_ref().unwrap();
        assert_eq!(headline.content, "Winter\nBlend");
        let [first, second] = &headline.spans[..] else {
            panic!("two spans, not {:?}", headline.spans)
        };
        // The line break belongs to the word before it.
        assert_eq!((first.chars, first.color), (7, [200, 0, 0]));
        assert_eq!(first.font, headline.font);
        assert_eq!((second.chars, second.color), (5, [r, g, b]));
        assert_ne!(second.font, headline.font);
    }

    /// What an app that knows nothing of our adjustments makes of the layers:
    /// each drawn over those below, clipped ones through the layer they are
    /// clipped to. Normal and Multiply are all this design needs.
    fn flattened(image: &LayeredImage, x: u32, y: u32) -> [f32; 3] {
        let at = |layer: &PsdLayer| {
            let pixels = layer.pixels.as_ref()?;
            let (x, y) = (
                u32::try_from(x as i32 - layer.left).ok()?,
                u32::try_from(y as i32 - layer.top).ok()?,
            );
            (x < pixels.width() && y < pixels.height()).then(|| {
                let i = ((y * pixels.width() + x) * 4) as usize;
                let p = &pixels.data()[i..i + 4];
                [p[0], p[1], p[2], p[3]].map(|c| f32::from(c) / 255.0)
            })
        };
        let over = |under: [f32; 3], layer: &PsdLayer, alpha: f32, p: [f32; 4]| {
            std::array::from_fn(|c| {
                let mixed = match layer.blend {
                    PsdBlend::Multiply => under[c] * p[c],
                    PsdBlend::Difference => (under[c] - p[c]).abs(),
                    _ => p[c],
                };
                under[c] + (mixed - under[c]) * alpha
            })
        };
        // What the mask of an adjustment layer lets through here.
        let through = |layer: &PsdLayer| {
            let Some(mask) = &layer.mask else { return 1.0 };
            let (x, y) = (x as i32 - mask.left, y as i32 - mask.top);
            let inside =
                (0..mask.width as i32).contains(&x) && (0..mask.height as i32).contains(&y);
            if inside {
                f32::from(mask.values[(y * mask.width as i32 + x) as usize]) / 255.0
            } else {
                0.0
            }
        };
        let inverted = |under: [f32; 3], layer: &PsdLayer| {
            assert_eq!(layer.adjustment, Some(Adjustment::Invert));
            let alpha = through(layer) * layer.opacity;
            std::array::from_fn(|c| under[c] + (1.0 - 2.0 * under[c]) * alpha)
        };
        let mut result = [0.0; 3];
        let mut index = 0;
        while index < image.layers.len() {
            let base = &image.layers[index];
            if base.adjustment.is_some() {
                if base.visible {
                    result = inverted(result, base);
                }
                index += 1;
                continue;
            }
            let mut group = at(base).filter(|_| base.visible);
            index += 1;
            while index < image.layers.len() && image.layers[index].clipped {
                let layer = &image.layers[index];
                if let Some(g) = &mut group
                    && layer.adjustment.is_some()
                    && layer.visible
                {
                    let mixed: [f32; 3] = inverted([g[0], g[1], g[2]], layer);
                    g[..3].copy_from_slice(&mixed);
                }
                if let (Some(g), Some(p)) = (&mut group, at(layer).filter(|_| layer.visible)) {
                    let mixed: [f32; 3] = over([g[0], g[1], g[2]], layer, p[3] * layer.opacity, p);
                    g[..3].copy_from_slice(&mixed);
                }
                index += 1;
            }
            if let Some(g) = group {
                result = over(result, base, g[3] * base.opacity, g);
            }
        }
        result.map(|c| c * 255.0)
    }

    #[test]
    fn an_adjustment_limited_to_a_faded_layer_is_not_faded_twice() {
        let mut doc = sample::document();
        let feed = doc.formats[0].id;
        let glow = doc.layers.iter().position(|l| l.name == "Glow").unwrap();
        doc.layers[glow].shared.opacity = 0.5;
        doc.layers[glow].shared.blend = Blend::Multiply;
        let id = doc.add_layer(
            LayerKind::Adjustment,
            feed,
            Rect::new(0.0, 0.0, 1080.0, 1350.0),
            Props::default(),
        );
        Command::AddEdit {
            id,
            step: Box::new(Step::new(Op::Adjust(Adjustment::Invert))),
        }
        .apply(
            &mut doc,
            Target {
                format: feed,
                scope: Scope::All,
            },
        )
        .unwrap();
        let mut look = doc.layers.pop().unwrap();
        look.name = "Look".into();
        look.clipped = true;
        doc.layers.insert(glow + 1, look);

        let mut text = TextEngine::bundled_only();
        let image = layered(
            &doc,
            &doc.formats[0],
            &mut text,
            0.25,
            &PsdSettings::default(),
        )
        .unwrap();
        let names: Vec<_> = image.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names[1..3], ["Glow", "Look (applied)"]);
        assert!(!image.layers[2].clipped);
        let canvas = render_format(&doc, feed, &mut text, 0.25).unwrap();
        for y in (0..canvas.height()).step_by(7) {
            for x in (0..canvas.width()).step_by(7) {
                let got = flattened(&image, x, y);
                let want = canvas.pixel(x, y).unwrap();
                for (got, want) in got.into_iter().zip([want.red(), want.green(), want.blue()]) {
                    assert!(
                        (got - f32::from(want)).abs() <= 2.0,
                        "{x},{y}: {got} {want}"
                    );
                }
            }
        }
    }

    /// Adds an adjustment layer of one edit on the first format of `doc`.
    fn adjustment(doc: &mut Document, name: &str, rect: Rect, adjustment: Adjustment) -> usize {
        let feed = doc.formats[0].id;
        let id = doc.add_layer(LayerKind::Adjustment, feed, rect, Props::default());
        Command::AddEdit {
            id,
            step: Box::new(Step::new(Op::Adjust(adjustment))),
        }
        .apply(
            doc,
            Target {
                format: feed,
                scope: Scope::All,
            },
        )
        .unwrap();
        let at = doc.layers.len() - 1;
        doc.layers[at].name = name.into();
        at
    }

    fn matches_canvas(doc: &Document, image: &LayeredImage, text: &mut TextEngine) {
        let canvas = render_format(doc, doc.formats[0].id, text, 0.2).unwrap();
        let mut worst: f32 = 0.0;
        let mut off = 0;
        let mut total = 0;
        for y in 0..canvas.height() {
            for x in 0..canvas.width() {
                let got = flattened(image, x, y);
                let want = canvas.pixel(x, y).unwrap();
                for (got, want) in got.into_iter().zip([want.red(), want.green(), want.blue()]) {
                    let by = (got - f32::from(want)).abs();
                    worst = worst.max(by);
                    off += usize::from(by > 3.0);
                    total += 1;
                }
            }
        }
        // A clipped adjustment may differ on the soft edge of its layer, where
        // the canvas also adjusts what shows through. Areas may not differ.
        assert!(
            off * 100 < total,
            "{off} of {total} differ, by up to {worst}"
        );
    }

    #[test]
    fn adjustments_stay_editable_where_the_picture_stays_the_same() {
        let mut doc = sample::document();
        let part = Rect::new(100.0, 200.0, 600.0, 500.0);
        let at = adjustment(&mut doc, "Part", part, Adjustment::Invert);
        doc.layers[at].shared.opacity = 0.7;
        let whole = Rect::new(-10.0, -10.0, 1100.0, 1400.0);
        adjustment(&mut doc, "Whole", whole, Adjustment::Invert);

        let mut text = TextEngine::bundled_only();
        let image = layered(
            &doc,
            &doc.formats[0],
            &mut text,
            0.2,
            &keeping_adjustments(),
        )
        .unwrap();
        let named = |name: &str| image.layers.iter().find(|l| l.name == name).unwrap();
        assert!(named("Part").pixels.is_none() && named("Part").adjustment.is_some());
        assert_eq!(named("Part").opacity, 0.7);
        let mask = named("Part").mask.as_ref().unwrap();
        assert_eq!(
            (mask.left, mask.top, mask.width, mask.height),
            (20, 40, 120, 100)
        );
        // Over the whole picture there is nothing to mask.
        assert!(named("Whole").mask.is_none());
        matches_canvas(&doc, &image, &mut text);
        to_psd(&image, &PsdSettings::default()).unwrap();

        // Without the choice, or with one Photoshop lacks, a picture stands in.
        let image = layered(
            &doc,
            &doc.formats[0],
            &mut text,
            0.2,
            &PsdSettings::default(),
        )
        .unwrap();
        assert!(image.layers.iter().any(|l| l.name == "Whole (applied)"));
        assert!(image.layers.iter().all(|l| l.adjustment.is_none()));
        let warmer = Adjustment::Temperature {
            temperature: 30.0,
            tint: 0.0,
        };
        adjustment(&mut doc, "Warm", whole, warmer);
        let image = layered(
            &doc,
            &doc.formats[0],
            &mut text,
            0.2,
            &keeping_adjustments(),
        )
        .unwrap();
        let names: Vec<_> = image.layers.iter().map(|l| l.name.as_str()).collect();
        assert!(names.contains(&"Whole") && names.contains(&"Warm (applied)"));
    }

    #[test]
    fn a_clipped_adjustment_stays_editable_on_a_solid_layer_only() {
        let mut doc = sample::document();
        let base = doc.layers.iter().position(|l| l.name == "Cup").unwrap();
        let name = doc.layers[base].name.clone();
        let whole = Rect::new(0.0, 0.0, 1080.0, 1350.0);
        let at = adjustment(&mut doc, "Look", whole, Adjustment::Invert);
        let mut look = doc.layers.remove(at);
        look.clipped = true;
        look.group = doc.layers[base].group;
        doc.layers.insert(base + 1, look);

        let mut text = TextEngine::bundled_only();
        let image = layered(
            &doc,
            &doc.formats[0],
            &mut text,
            0.2,
            &keeping_adjustments(),
        )
        .unwrap();
        let found = image.layers.iter().position(|l| l.name == "Look").unwrap();
        assert_eq!(image.layers[found - 1].name, name);
        assert!(image.layers[found].clipped && image.layers[found].adjustment.is_some());
        matches_canvas(&doc, &image, &mut text);

        // Faded, the layer would fade the adjustment a second time.
        doc.layers[base].shared.opacity = 0.5;
        let image = layered(
            &doc,
            &doc.formats[0],
            &mut text,
            0.2,
            &keeping_adjustments(),
        )
        .unwrap();
        assert!(image.layers.iter().any(|l| l.name == "Look (applied)"));
        assert!(image.layers.iter().all(|l| l.adjustment.is_none()));
        matches_canvas(&doc, &image, &mut text);
    }

    #[test]
    fn effects_can_go_along_as_layer_styles() {
        let mut doc = sample::document();
        let mut text = TextEngine::bundled_only();
        let format = doc.formats[0].clone();
        let layer = doc
            .layers
            .iter_mut()
            .find(|l| l.name == "Headline")
            .unwrap();
        layer.shared.effects = vec![
            Effect::DropShadow(Default::default()),
            Effect::Stroke(Default::default()),
        ];
        let size = layer.placements[&format.id].scale * 2.0;
        let keep = PsdSettings {
            editable_text: true,
            editable_effects: true,
            ..PsdSettings::default()
        };
        let named = |doc: &Document, text: &mut TextEngine, keep: &PsdSettings| {
            let image = layered(doc, &format, text, 2.0, keep).unwrap();
            let layer = image.layers.into_iter().find(|l| l.name == "Headline");
            layer.unwrap()
        };
        let styled = named(&doc, &mut text, &keep);
        assert!(styled.text.is_some());
        let [Effect::DropShadow(shadow), Effect::Stroke(stroke)] = &styled.effects[..] else {
            panic!("{:?}", styled.effects);
        };
        assert_eq!((shadow.distance, stroke.width), (5.0 * size, 3.0 * size));
        // The pixels are the letters alone, so smaller than with the effects.
        let flat = named(&doc, &mut text, &PsdSettings::default());
        assert!(flat.effects.is_empty() && flat.text.is_none());
        let width = |l: &PsdLayer| l.pixels.as_ref().unwrap().width();
        assert!(width(&styled) < width(&flat));

        // With something clipped to it, the stroke would go over that in
        // Photoshop, so the effects stay in the pixels.
        let at = doc
            .layers
            .iter()
            .position(|l| l.name == "Headline")
            .unwrap();
        doc.layers[at + 1].clipped = true;
        assert!(named(&doc, &mut text, &keep).effects.is_empty());
        doc.layers[at].shared.effects = vec![Effect::DropShadow(Default::default())];
        let image = layered(&doc, &format, &mut text, 2.0, &keep).unwrap();
        assert!(image.layers.iter().all(|l| l.name != "Headline effects"));
        assert_eq!(named(&doc, &mut text, &keep).effects.len(), 1);
    }

    #[test]
    fn a_shape_past_the_edge_keeps_what_its_stroke_needs() {
        let mut doc = Document::default();
        let format = doc.add_format("Square", 100, 100);
        let props = Props {
            effects: vec![Effect::Stroke(Default::default())],
            ..Props::default()
        };
        let rect = Rect::new(-20.0, -20.0, 60.0, 60.0);
        doc.add_layer(LayerKind::Rect, format, rect, props);
        doc.layers[0].placements.get_mut(&format).unwrap().scale = 1.0;
        let mut text = TextEngine::bundled_only();
        let keep = PsdSettings {
            editable_effects: true,
            ..PsdSettings::default()
        };
        let format = doc.format(format).unwrap().clone();
        let image = layered(&doc, &format, &mut text, 1.0, &keep).unwrap();
        let square = image.layers.last().unwrap();
        // Cut a little past the reach of the stroke, not at the edge.
        assert_eq!((square.left, square.top), (-5, -5));
    }

    #[test]
    fn shapes_can_go_along_as_shape_layers() {
        let mut doc = Document::default();
        let format = doc.add_format("Square", 100, 100);
        let rect = Rect::new(10.0, 20.0, 40.0, 30.0);
        let props = Props {
            stroke: [0, 0, 0, 128],
            stroke_width: 3.0,
            ..Props::default()
        };
        doc.add_layer(LayerKind::Rect, format, rect, props);
        doc.layers[0].placements.get_mut(&format).unwrap().scale = 1.0;
        // Set here, as a new layer's lengths are scaled to its format.
        doc.layers[0].shared.stroke_width = 3.0;
        let mut text = TextEngine::bundled_only();
        let format = doc.format(format).unwrap().clone();
        let keep = PsdSettings {
            editable_shapes: true,
            ..PsdSettings::default()
        };
        let mut square = |doc: &Document, keep: &PsdSettings| {
            let image = layered(doc, &format, &mut text, 2.0, keep).unwrap();
            image.layers.last().unwrap().clone()
        };
        assert!(square(&doc, &PsdSettings::default()).shape.is_none());
        let shape = square(&doc, &keep).shape.unwrap();
        let points: Vec<_> = shape.subpaths[0].knots.iter().map(|k| k[1]).collect();
        for corner in [(20.0, 40.0), (100.0, 40.0), (100.0, 100.0), (20.0, 100.0)] {
            assert!(points.contains(&corner), "{points:?}");
        }
        let line = shape.line.unwrap();
        assert_eq!((line.width, line.opacity), (6.0, 128.0 / 255.0));

        // An effect left in the pixels keeps the layer as pixels.
        doc.layers[0].shared.effects = vec![Effect::DropShadow(Default::default())];
        assert!(square(&doc, &keep).shape.is_none());
        let styled = square(
            &doc,
            &PsdSettings {
                editable_effects: true,
                ..keep.clone()
            },
        );
        assert!(styled.shape.is_some() && styled.effects.len() == 1);

        // A see-through fill has no shape layer to be in.
        doc.layers[0].shared.effects.clear();
        doc.layers[0].shared.fill = [10, 20, 30, 100];
        assert!(square(&doc, &keep).shape.is_none());
    }

    #[test]
    fn an_outer_glow_keeps_its_blend_mode_in_a_layer_of_its_own() {
        let mut doc = sample::document();
        let layer = doc.layers.iter_mut().find(|l| l.name == "Coffee").unwrap();
        layer.shared.effects = vec![Effect::OuterGlow(Default::default())];
        let mut text = TextEngine::bundled_only();
        let psd = |doc: &Document, text: &mut TextEngine, keep: &PsdSettings| {
            layered(doc, &doc.formats[0], text, 0.5, keep).unwrap()
        };
        let image = psd(&doc, &mut text, &PsdSettings::default());
        let at = image
            .layers
            .iter()
            .position(|l| l.name == "Coffee effects")
            .unwrap();
        assert_eq!(image.layers[at].blend, PsdBlend::Screen);
        assert_eq!(image.layers[at + 1].name, "Coffee");
        assert_eq!(image.layers[at + 1].blend, PsdBlend::Normal);

        // As a layer style Photoshop blends it itself.
        let keep = PsdSettings {
            editable_effects: true,
            ..PsdSettings::default()
        };
        let image = psd(&doc, &mut text, &keep);
        assert!(image.layers.iter().all(|l| l.name != "Coffee effects"));
    }

    #[test]
    fn a_layer_that_blends_has_its_shadow_in_a_layer_of_its_own() {
        let mut doc = Document::new_social();
        let home = doc.formats[0].id;
        let shaped = Props {
            blend: Blend::Difference,
            effects: vec![Effect::DropShadow(Default::default())],
            ..Props::default()
        };
        let area = Rect::new(100.0, 100.0, 300.0, 200.0);
        doc.add_layer(LayerKind::Rect, home, area, shaped);
        let mut text = TextEngine::bundled_only();
        let format = doc.formats[0].clone();
        let image = layered(&doc, &format, &mut text, 0.2, &PsdSettings::default()).unwrap();
        let blends: Vec<PsdBlend> = image.layers.iter().skip(1).map(|l| l.blend).collect();
        assert_eq!(blends, [PsdBlend::Multiply, PsdBlend::Difference]);
        matches_canvas(&doc, &image, &mut text);
    }

    #[test]
    fn groups_are_folders_that_come_back_from_the_psd() {
        let mut doc = sample::document();
        let id =
            |doc: &Document, name: &str| doc.layers.iter().find(|l| l.name == name).unwrap().id;
        let run = |doc: &mut Document, command: Command| {
            let target = Target {
                format: doc.formats[0].id,
                scope: Scope::All,
            };
            command.apply(doc, target).unwrap()
        };
        let cup = vec![id(&doc, "Cup rim"), id(&doc, "Coffee")];
        run(&mut doc, Command::Group { ids: cup });
        // A folder of one layer, and one with a folder and a layer inside it.
        let words = vec![id(&doc, "Headline")];
        run(&mut doc, Command::Group { ids: words });
        let outer = doc.group_path(id(&doc, "Headline"))[0];
        let name = "Texto & título".to_string();
        run(&mut doc, Command::RenameGroup { id: outer, name });
        let cup = doc.group_path(id(&doc, "Coffee"))[0];
        let multiply = GroupBlend::Mode(Blend::Multiply);
        for (id, opacity, blend) in [(outer, Some(0.75), None), (cup, None, Some(multiply))] {
            let command = Command::SetGroupLook { id, opacity, blend };
            run(&mut doc, command);
        }
        for layer in &mut doc.layers {
            if ["Cup rim", "Coffee"].contains(&layer.name.as_str()) {
                layer.shared.visible = false;
            }
            if layer.name == "Headline" {
                layer.shared.opacity = 0.5;
            }
        }

        let mut text = TextEngine::bundled_only();
        let format = doc.formats[0].clone();
        let image = layered(&doc, &format, &mut text, 1.0, &PsdSettings::default()).unwrap();
        assert_eq!(image.folders.len(), 2);
        let psd = to_psd(&image, &PsdSettings::default()).unwrap();
        let back = tandem_import::open_bytes(&psd.bytes, "card", &mut text)
            .unwrap()
            .document;

        let names = |doc: &Document| -> Vec<(String, Vec<String>)> {
            doc.layers
                .iter()
                .filter(|l| l.group.is_some())
                .map(|l| {
                    let path = doc.group_path(l.id);
                    let folders = path.iter().map(|g| doc.group(*g).unwrap().name.clone());
                    (l.name.clone(), folders.collect())
                })
                .collect()
        };
        assert_eq!(names(&back), names(&doc));
        assert_eq!(names(&back).len(), 3);
        let props = |name: &str| {
            let layer = back.layers.iter().find(|l| l.name == name).unwrap();
            layer.props(back.formats[0].id)
        };
        // The hidden folder hides its layers again, and opacity stays.
        assert!(!props("Cup rim").visible && !props("Coffee").visible);
        assert!((props("Headline").opacity - 0.5).abs() < 0.01);
        // Each folder's own opacity and blend mode are still the folder's.
        let look = |name: &str| {
            let layer = back.layers.iter().find(|l| l.name == name).unwrap();
            let group = back.group(layer.group.unwrap()).unwrap();
            group.look_in(back.formats[0].id)
        };
        assert!((look("Headline").opacity - 0.75).abs() < 0.01);
        assert_eq!(look("Headline").blend, GroupBlend::PassThrough);
        assert_eq!(look("Coffee").blend, multiply);
    }
}
