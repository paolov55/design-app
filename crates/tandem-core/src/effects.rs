//! Layer effects (drop shadow, glow and the rest) over any kind of layer. The
//! drawing itself is `raster_tools::effects`; this places it on the artboard.

use raster_tools::{Effect, Image, LayerStyle};
use tiny_skia::{Pixmap, PixmapMut, Transform};

use crate::geom::Rect;
use crate::model::{Document, LayerKind};
use crate::props::{Blend, Props};
use crate::render::draw_layer;
use crate::text::TextEngine;

/// The furthest, in target pixels, that effects are followed past their layer.
const MAX_REACH: u32 = 1500;

/// How far past the layer the effects can show. `scale` is target pixels per
/// design unit.
fn reach(effects: &[Effect], scale: f32) -> u32 {
    let furthest = effects
        .iter()
        .map(|effect| match effect {
            Effect::DropShadow(s) if s.enabled => s.distance.max(0.0) + s.size * 1.5,
            Effect::OuterGlow(g) if g.enabled => g.size * 1.5,
            Effect::Stroke(s) if s.enabled => s.width,
            Effect::BevelEmboss(b) if b.enabled => b.size * 2.0,
            _ => 0.0,
        })
        .fold(0.0, f32::max);
    // The float to integer cast turns what is not a number into 0.
    ((furthest * scale).ceil() as u32)
        .saturating_add(2)
        .min(MAX_REACH)
}

/// Part of a picture as `x, y, width, height` in pixels.
type Area = (u32, u32, u32, u32);

/// The box around every pixel of `pixmap` that is not fully transparent.
fn inked(pixmap: &Pixmap) -> Option<Area> {
    let width = pixmap.width();
    let (mut left, mut top, mut right, mut bottom) = (u32::MAX, u32::MAX, 0, 0);
    for (i, pixel) in pixmap.data().chunks_exact(4).enumerate() {
        if pixel[3] > 0 {
            let (x, y) = (i as u32 % width, i as u32 / width);
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
        }
    }
    (right > left).then(|| (left, top, right - left, bottom - top))
}

fn cut(data: &[u8], stride: u32, (x, y, w, h): Area) -> Option<Image> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let start = ((row * stride + x) * 4) as usize;
        out.extend_from_slice(data.get(start..start + (w * 4) as usize)?);
    }
    Image::from_premultiplied(w, h, out)
}

/// Draws a layer and its effects over `target`. `fill` fades the layer itself
/// but not its effects, so 0 draws the effects alone.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_styled(
    doc: &Document,
    kind: LayerKind,
    props: &Props,
    rect: Rect,
    scale: f32,
    text: &mut TextEngine,
    target: &mut PixmapMut<'_>,
    view: Transform,
    // Draw only the shadows and glows, of a layer that covers this much.
    behind: Option<f32>,
) {
    // How much the view enlarges; a turned view keeps lengths.
    let zoom = view.sx.hypot(view.ky);
    let lengths = scale * zoom;
    let pad = reach(&props.effects, lengths);
    let (width, height) = (target.width(), target.height());
    // The layer by itself, with room for what lies just off the target and
    // still casts onto it.
    let (Some(wide), Some(tall)) = (width.checked_add(pad * 2), height.checked_add(pad * 2)) else {
        return;
    };
    let Some(mut alone) = Pixmap::new(wide, tall) else {
        return;
    };
    let plain = Props {
        opacity: 1.0,
        blend: Blend::Normal,
        ..props.clone()
    };
    draw_layer(
        doc,
        kind,
        &plain,
        rect,
        scale,
        text,
        &mut alone.as_mut(),
        view.post_translate(pad as f32, pad as f32),
    );
    let Some(ink) = inked(&alone) else {
        return;
    };
    let Some(layer) = cut(alone.data(), wide, ink) else {
        return;
    };
    // The part of the target that the layer and its effects can touch.
    let (left, top) = (
        i64::from(ink.0) - i64::from(pad),
        i64::from(ink.1) - i64::from(pad),
    );
    let spread = i64::from(pad);
    let x0 = (left - spread).clamp(0, i64::from(width));
    let y0 = (top - spread).clamp(0, i64::from(height));
    let x1 = (left + i64::from(ink.2) + spread).clamp(0, i64::from(width));
    let y1 = (top + i64::from(ink.3) + spread).clamp(0, i64::from(height));
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let area = (x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
    let Some(mut under) = cut(target.data_mut(), width, area) else {
        return;
    };
    let style = LayerStyle {
        effects: props.effects.clone(),
        fill_opacity: 1.0,
    };
    let (x, y, opacity) = (left - x0, top - y0, props.opacity);
    match behind {
        Some(covers) => style.draw_behind(&mut under, &layer, x, y, lengths, covers, opacity),
        None => {
            let mode = props.blend.raster();
            style.draw(&mut under, &layer, x, y, lengths, mode, opacity);
        }
    }
    let drawn = under.to_premultiplied();
    let row = (area.2 * 4) as usize;
    for (y, pixels) in drawn.chunks_exact(row).enumerate() {
        let start = (((area.1 + y as u32) * width + area.0) * 4) as usize;
        if let Some(to) = target.data_mut().get_mut(start..start + row) {
            to.copy_from_slice(pixels);
        }
    }
}

#[cfg(test)]
mod tests {
    use raster_tools::Effect;
    use raster_tools::effects::{Glow, Shadow};

    use super::*;
    use crate::model::FormatId;
    use crate::render::render_format;

    /// A black square in the middle of a white board.
    fn square(effects: Vec<Effect>) -> (Document, FormatId) {
        let mut doc = Document::default();
        let format = doc.add_format("Square", 200, 200);
        let props = Props {
            fill: [0, 0, 0, 255],
            effects,
            ..Props::default()
        };
        doc.add_layer(
            LayerKind::Rect,
            format,
            Rect::new(60.0, 60.0, 80.0, 80.0),
            props,
        );
        // One design unit to one pixel, to measure by.
        doc.layers[0].placements.get_mut(&format).unwrap().scale = 1.0;
        (doc, format)
    }

    fn pixel(doc: &Document, format: FormatId, x: u32, y: u32, zoom: f32) -> [u8; 3] {
        let mut text = TextEngine::bundled_only();
        let picture = render_format(doc, format, &mut text, zoom).unwrap();
        let p = picture.pixel(x, y).unwrap();
        [p.red(), p.green(), p.blue()]
    }

    fn shadow() -> Effect {
        Effect::DropShadow(Shadow {
            opacity: 1.0,
            // Light from the left: the shadow falls to the right.
            angle: 180.0,
            distance: 30.0,
            size: 0.0,
            ..Shadow::default()
        })
    }

    #[test]
    fn a_drop_shadow_falls_beside_the_layer_at_any_zoom() {
        let (doc, format) = square(vec![shadow()]);
        for zoom in [1.0, 2.0] {
            let at =
                |x: f32, y: f32| pixel(&doc, format, (x * zoom) as u32, (y * zoom) as u32, zoom);
            assert_eq!(at(155.0, 100.0), [0, 0, 0]);
            assert_eq!(at(45.0, 100.0), [255, 255, 255]);
            assert_eq!(at(180.0, 100.0), [255, 255, 255]);
        }
    }

    #[test]
    fn a_glow_colours_the_surroundings_and_a_shadow_fades_with_the_layer() {
        let glow = Effect::OuterGlow(Glow {
            color: [255, 0, 0],
            opacity: 1.0,
            size: 20.0,
            ..Glow::default()
        });
        // Screen over white would not show, so glow over a dark board.
        let (mut doc, format) = square(vec![glow]);
        doc.background = [0, 0, 0, 255];
        let [r, g, b] = pixel(&doc, format, 56, 100, 1.0);
        assert!(r > 40 && g == 0 && b == 0, "{r} {g} {b}");

        let (mut doc, format) = square(vec![shadow()]);
        doc.layers[0].shared.opacity = 0.5;
        let [r, ..] = pixel(&doc, format, 155, 100, 1.0);
        assert!((126..=129).contains(&r), "{r}");
    }
}
