//! Adjustment layers. They become the app's own where those reach the same
//! layers. Inside a group that keeps its adjustments to itself, which the app
//! has no equal of, each one is applied to what lies under it instead: pictures
//! get it as a photo edit that can be changed or removed, and plain colors are
//! changed outright.

use design_import as di;
use tandem_core::adjustment::MASK_SIDE;
use tandem_core::raster_tools::effects::GradientOverlay;
use tandem_core::raster_tools::{
    Adjustment, EditStack, Effect, Image, Mask, MaskShape, MaskSpec, Step, edit,
};
use tandem_core::{FillStyle, Props};
use tiny_skia as sk;

use crate::convert::{Item, blend};
use crate::paint;

/// The adjustment as a photo edit, with the layer's strength and blend mode.
pub(crate) fn step(adjustment: &Adjustment, layer: &di::Layer, opacity: f32) -> Step {
    let mut step = Step::from(adjustment.clone());
    step.opacity = (opacity * layer.opacity).clamp(0.0, 1.0);
    step.blend = blend(layer.blend_mode).raster();
    step
}

pub(crate) fn is_adjustment(layer: &di::Layer) -> bool {
    matches!(layer.kind, di::LayerKind::Adjustment(_))
}

/// Where the run that starts with the base layer `layers[i]` ends. It holds
/// the layers clipped to the base, and any adjustment layer between them: that
/// one does not break the run, and applies once the run is complete.
pub(crate) fn run_end(layers: &[di::Layer], i: usize) -> usize {
    let mut end = i + 1;
    let mut j = i + 1;
    while j < layers.len() && (layers[j].clipped || is_adjustment(&layers[j])) {
        j += 1;
        if layers[j - 1].clipped {
            end = j;
        }
    }
    end
}

/// Whether adjusting each layer of a clipping run on its own looks like
/// adjusting the run: not so when the layers above blend with those below, and
/// a mask can only be applied to the finished picture.
pub(crate) fn separable(run: &[&di::Layer], adjustments: &[&di::Layer]) -> bool {
    adjustments.is_empty()
        || (run.iter().all(|l| l.blend_mode == di::BlendMode::Normal)
            && !adjustments.iter().any(|l| l.visible && masked(l)))
}

/// Whether a mask or clip keeps the adjustment from part of the canvas.
pub(crate) fn masked(layer: &di::Layer) -> bool {
    layer.clip.is_some()
        || layer.mask.as_ref().is_some_and(|m| {
            m.enabled && (m.default_value != 255 || m.data.iter().any(|v| *v != 255))
        })
}

/// The layer's mask and clip over `area`, kept the way the app keeps the mask of
/// an adjustment layer: on a square stretched over its box.
pub(crate) fn mask(layer: &di::Layer, area: di::Rect) -> Option<MaskSpec> {
    if !masked(layer) {
        return None;
    }
    // As fine as the app draws it.
    let side = MASK_SIDE / 2;
    let clip = layer.clip.as_ref().and_then(|clip| {
        let mut out = sk::Mask::new(side, side)?;
        let view = sk::Transform::from_scale(
            side as f32 / area.width as f32,
            side as f32 / area.height as f32,
        )
        .pre_translate(-area.x as f32, -area.y as f32);
        for shape in &clip.shapes {
            if let Some(path) = paint::path(&shape.geometry) {
                let place = view.pre_concat(paint::transform(&shape.transform));
                out.fill_path(&path, paint::rule(shape.fill_rule), true, place);
            }
        }
        Some(out)
    });
    let raster = layer.mask.as_ref().filter(|m| m.enabled);
    let mut drawn = Mask::new(side, side);
    for (i, value) in drawn.data.iter_mut().enumerate() {
        let at = |cell: usize, start: f64, length: f64| {
            start + (cell as f64 + 0.5) / f64::from(side) * length
        };
        let x = at(i % side as usize, area.x, area.width);
        let y = at(i / side as usize, area.y, area.height);
        let painted = raster.map_or(255, |m| paint::mask_value(m, x, y));
        let inside = clip.as_ref().map_or(255, |c| c.data()[i]);
        *value = ((u32::from(painted) * u32::from(inside) + 127) / 255) as u8;
    }
    Some(MaskSpec::new(MaskShape::bitmap(&drawn)))
}

pub(crate) fn item(step: &Step, item: &mut Item) {
    let mut stack = EditStack::default();
    stack.push(step.clone());
    if item.image.is_some() {
        item.props.edits.push(step.clone());
        effects(&stack, &mut item.props.effects);
    } else {
        props(&stack, &mut item.props);
    }
}

/// One color as the adjustment leaves it.
pub(crate) fn color(stack: &EditStack, [r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let Some(pixel) = Image::from_premultiplied(1, 1, vec![r, g, b, 255]) else {
        return [r, g, b, a];
    };
    let out = edit::render(&pixel, stack, 1.0).to_premultiplied();
    [out[0], out[1], out[2], a]
}

fn props(stack: &EditStack, props: &mut Props) {
    props.fill = color(stack, props.fill);
    props.stroke = color(stack, props.stroke);
    if let FillStyle::Gradient(gradient) = &mut props.fill_style {
        for stop in &mut gradient.stops {
            stop.color.0 = color(stack, stop.color.0);
        }
    }
    effects(stack, &mut props.effects);
}

fn effects(stack: &EditStack, effects: &mut [Effect]) {
    let rgb = |c: &mut [u8; 3]| {
        let [r, g, b, _] = color(stack, [c[0], c[1], c[2], 255]);
        *c = [r, g, b];
    };
    for effect in effects {
        match effect {
            Effect::DropShadow(s) | Effect::InnerShadow(s) => rgb(&mut s.color),
            Effect::OuterGlow(g) | Effect::InnerGlow(g) => rgb(&mut g.color),
            Effect::Stroke(s) => rgb(&mut s.color),
            Effect::ColorOverlay(o) => rgb(&mut o.color),
            Effect::GradientOverlay(GradientOverlay { stops, .. }) => {
                for (_, c) in stops {
                    rgb(c);
                }
            }
            Effect::BevelEmboss(b) => {
                rgb(&mut b.highlight_color);
                rgb(&mut b.shadow_color);
            }
        }
    }
}

/// Applies an adjustment to painted pixels. `amount` says how much of it each
/// pixel gets, from 0 to 255.
pub(crate) fn pixels(step: &Step, target: &mut sk::Pixmap, amount: impl Fn(usize) -> u8) {
    let (w, h) = (target.width(), target.height());
    let Some(before) = Image::from_premultiplied(w, h, target.data().to_vec()) else {
        return;
    };
    let mut stack = EditStack::default();
    stack.push(step.clone());
    let after = edit::render(&before, &stack, 1.0).to_premultiplied();
    let pairs = target.data_mut().chunks_exact_mut(4);
    for (i, (old, new)) in pairs.zip(after.chunks_exact(4)).enumerate() {
        let k = u32::from(amount(i));
        for (o, n) in old.iter_mut().zip(new) {
            *o = ((u32::from(*n) * k + u32::from(*o) * (255 - k) + 127) / 255) as u8;
        }
    }
}
