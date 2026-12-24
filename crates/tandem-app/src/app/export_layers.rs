//! A format's layers as separate pictures, for PSD files.

use design_export::{LayeredImage, PsdBlend, PsdLayer, Raster};
use tandem_core::raster_tools::Effect;
use tandem_core::render::{Part, render_format, render_layer};
use tandem_core::{Blend, Document, Format, Layer, Prop, TextEngine};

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
        });
    }

    // Masks and what is clipped to them, grouped as the canvas draws them.
    let mut index = 0;
    while index < doc.layers.len() {
        let end = index + 1 + doc.clipped_above(index);
        // A mask that this format does not have hides what it clips.
        let has_mask = doc.layers[index].placements.contains_key(&format.id);
        for i in index..end {
            let layer = &doc.layers[i];
            if !layer.placements.contains_key(&format.id) {
                continue;
            }
            let props = layer.props(format.id);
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
                });
            }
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
}
