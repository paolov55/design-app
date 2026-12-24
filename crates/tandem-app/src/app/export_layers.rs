//! A format's layers as separate pictures, for PSD files.

use design_export::{LayeredImage, PsdAlign, PsdBlend, PsdLayer, PsdText, Raster};
use tandem_core::raster_tools::Effect;
use tandem_core::render::layer_rect;
use tandem_core::render::{Part, render_format, render_layer};
use tandem_core::{
    Blend, Document, FillStyle, Format, Layer, LayerKind, Prop, Props, TextAlign, TextEngine,
};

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
fn plain(props: &Props) -> bool {
    props.fill_style == FillStyle::Solid
        && props.fill[3] == 255
        && (props.stroke_width <= 0.0 || props.stroke[3] == 0)
        && props.effects.is_empty()
        && props.mask.is_none()
        && !props.is_on_path()
        && !props.is_warped()
        && !props.text.chars().any(right_to_left)
}

/// `layer` as text Photoshop can edit, if it can be: one upright font, its
/// lines broken where the canvas breaks them.
fn editable_text(
    layer: &Layer,
    format: &Format,
    text: &mut TextEngine,
    scale: f32,
) -> Option<PsdText> {
    let props = layer.props(format.id);
    if layer.kind != LayerKind::Text || !plain(&props) {
        return None;
    }
    let placement = layer.placements.get(&format.id)?;
    let size = props.font_size * placement.scale;
    let pieces = text.pieces(&props, size, placement.rect.w);
    let first = pieces.first()?;
    let font = first.font;
    if pieces
        .iter()
        .any(|p| p.font != font || p.fake_italic || p.outline.is_some())
    {
        return None;
    }
    let name = text.font_file(font)?.postscript_name;

    // The same rule as the text layout uses for the distance between lines.
    let leading = (first.size * props.line_height.clamp(0.5, 4.0)).max(1.0);
    let top = pieces
        .iter()
        .map(|p| p.baseline)
        .fold(f32::INFINITY, f32::min);
    let mut lines: Vec<String> = Vec::new();
    for piece in &pieces {
        // Blank lines have no pieces, so each piece says which line it is on.
        let line = ((piece.baseline - top) / leading).round() as usize;
        if line >= lines.len() {
            lines.resize(line + 1, String::new());
        }
        lines[line].push_str(&piece.text);
    }
    let lines: Vec<&str> = lines.iter().map(|l| l.trim_end()).collect();

    let rect = placement.rect;
    let (align, x) = match props.align {
        TextAlign::Left => (PsdAlign::Left, rect.x),
        TextAlign::Center => (PsdAlign::Center, rect.x + rect.w / 2.0),
        TextAlign::Right => (PsdAlign::Right, rect.x + rect.w),
    };
    // Turned about the middle of the layer's box, as on the canvas.
    let (cx, cy) = layer_rect(text, layer, format.id)?.center();
    let (sin, cos) = placement.rotation.to_radians().sin_cos();
    let (dx, dy) = (x - cx, rect.y + top - cy);
    let at = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
    Some(PsdText {
        content: lines.join("\n"),
        font: name,
        size: first.size * scale,
        leading: leading * scale,
        tracking: props.tracking,
        color: [props.fill[0], props.fill[1], props.fill[2]],
        align,
        transform: [cos, sin, -sin, cos, at.0 * scale, at.1 * scale],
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
        name: format!("{name} (applied)"),
        pixels,
        left,
        top,
        opacity: 1.0,
        blend: PsdBlend::Normal,
        visible: true,
        clipped: false,
        text: None,
    }
}

/// `format` at `scale`, with a background layer and one layer for each of the
/// design's, hidden ones included.
pub(super) fn layered(
    doc: &Document,
    format: &Format,
    text: &mut TextEngine,
    scale: f32,
) -> Result<LayeredImage, String> {
    let too_large = "too large to draw";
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
            name: "Background".into(),
            pixels: Some(Raster::from_rgba8(width, height, pixels).map_err(|e| e.to_string())?),
            left: 0,
            top: 0,
            opacity: 1.0,
            blend: PsdBlend::Normal,
            visible: true,
            clipped: false,
            text: None,
        });
    }

    // Masks and what is clipped to them, grouped as the canvas draws them.
    let mut index = 0;
    while index < doc.layers.len() {
        let end = index + 1 + doc.clipped_above(index);
        // A mask that this format does not have hides what it clips.
        let has_mask = doc.layers[index].placements.contains_key(&format.id);
        // The last adjustment that only reaches what is under it, if any.
        let mut within = None;
        for i in index..end {
            let layer = &doc.layers[i];
            if !layer.placements.contains_key(&format.id) {
                continue;
            }
            let props = layer.props(format.id);
            // PSD readers would not apply our adjustment, so its layer holds the
            // picture as adjusted so far. Hiding it shows the originals.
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
            // What is clipped to a layer would also show on its shadow or glow
            // if they shared its pixels, so those go in a layer below it.
            let behind = i == index
                && end > index + 1
                && !props.effects.is_empty()
                && props
                    .effects
                    .iter()
                    .all(|e| matches!(e, Effect::DropShadow(_) | Effect::OuterGlow(_)));
            let parts: &[(Part, &str)] = if behind {
                &[(Part::Effects, " effects"), (Part::Shape, "")]
            } else {
                &[(Part::Styled, "")]
            };
            for &(part, suffix) in parts {
                let mut alone = tiny_skia::Pixmap::new(width, height).ok_or(too_large)?;
                render_layer(
                    doc,
                    &full,
                    format.id,
                    part,
                    text,
                    &mut alone.as_mut(),
                    tiny_skia::Transform::from_scale(scale, scale),
                );
                let (pixels, left, top) = match cropped(&alone) {
                    Some((pixels, left, top)) => (Some(pixels), left, top),
                    None => (None, 0, 0),
                };
                layers.push(PsdLayer {
                    name: format!("{}{suffix}", layer.name),
                    pixels,
                    left,
                    top,
                    opacity: props.opacity,
                    blend: psd_blend(props.blend),
                    visible: props.visible && (i == index || has_mask),
                    clipped: i > index,
                    text: match part {
                        Part::Effects => None,
                        _ => editable_text(layer, format, text, scale),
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
            layers.push(applied(name, cropped(&pixels)));
        }
        index = end;
    }
    Ok(LayeredImage {
        composite: raster(composite.take())?,
        layers,
    })
}

#[cfg(test)]
mod tests {
    use design_export::{PsdSettings, to_psd};
    use tandem_core::command::{Command, Target};
    use tandem_core::raster_tools::{Adjustment, Op, Step};
    use tandem_core::{Props, Rect, Scope};

    use super::*;
    use crate::sample;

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
            let image = layered(&doc, format, &mut text, 0.5).unwrap();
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
        let image = layered(&doc, &doc.formats[0], &mut text, 0.5).unwrap();
        let found = image.layers.iter().position(|l| l.name == name).unwrap();
        let shadow = &image.layers[found - 1];
        assert_eq!(shadow.name, format!("{name} effects"));
        assert!(!shadow.clipped && shadow.pixels.is_some());
        assert_eq!(shadow.blend, PsdBlend::LinearBurn);
        assert_eq!(image.layers[found].blend, PsdBlend::LinearBurn);
        assert!(image.layers[found + 1].clipped);
    }

    #[test]
    fn plain_text_is_offered_as_editable_with_its_lines() {
        let mut doc = sample::document();
        let mut text = TextEngine::bundled_only();
        let format = doc.formats[0].clone();
        let named = |doc: &Document, text: &mut TextEngine, name: &str| {
            let image = layered(doc, &format, text, 2.0).unwrap();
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
                    _ => p[c],
                };
                under[c] + (mixed - under[c]) * alpha
            })
        };
        let mut result = [0.0; 3];
        let mut index = 0;
        while index < image.layers.len() {
            let base = &image.layers[index];
            let mut group = at(base).filter(|_| base.visible);
            index += 1;
            while index < image.layers.len() && image.layers[index].clipped {
                let layer = &image.layers[index];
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
        let image = layered(&doc, &doc.formats[0], &mut text, 0.25).unwrap();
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
}
