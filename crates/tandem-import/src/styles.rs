//! Layer styles: Photoshop's shadows, glows and the rest, which the app draws
//! itself.

use design_import as di;
use tandem_core::raster_tools::effects::{
    Bevel, BevelDirection, BevelStyle, ColorOverlay, Glow, GlowSource, GradientOverlay,
    GradientStyle, Shadow, StrokePosition, StrokeStyle,
};
use tandem_core::raster_tools::{Effect, Image, LayerStyle};
use tiny_skia as sk;

use crate::convert::blend;

/// The app's effects for a layer's style, with lengths in document pixels.
pub(crate) fn effects(style: &di::LayerStyle) -> Vec<Effect> {
    style.effects.iter().map(effect).collect()
}

/// The overlays of a style, and the rest of it. Under clipping mask layers,
/// overlays color the base alone and the rest goes around the whole run.
pub(crate) fn split(style: &di::LayerStyle) -> (Option<di::LayerStyle>, Option<di::LayerStyle>) {
    let (overlays, rest): (Vec<_>, Vec<_>) = style.effects.iter().cloned().partition(|e| {
        matches!(
            e,
            di::Effect::ColorOverlay(_) | di::Effect::GradientOverlay(_)
        )
    });
    if overlays.is_empty() {
        return (None, Some(style.clone()));
    }
    let inner = di::LayerStyle {
        fill_opacity: style.fill_opacity,
        effects: overlays,
    };
    let outer = (!rest.is_empty()).then_some(di::LayerStyle {
        fill_opacity: 1.0,
        effects: rest,
    });
    (Some(inner), outer)
}

/// Whether the app can keep the style live. It cannot fade a layer apart from
/// its effects, which only goes unnoticed under an overlay that hides it.
pub(crate) fn stays_live(style: &di::LayerStyle) -> bool {
    style.fill_opacity >= 0.999
        || style.effects.iter().any(|e| match e {
            di::Effect::ColorOverlay(o) => o.color.a == 255 && o.blend == di::BlendMode::Normal,
            di::Effect::GradientOverlay(g) => {
                g.opacity >= 0.999
                    && g.blend == di::BlendMode::Normal
                    && g.stops.iter().all(|s| s.color.a == 255)
            }
            _ => false,
        })
}

fn effect(effect: &di::Effect) -> Effect {
    let rgb = |c: di::Color| [c.r, c.g, c.b];
    let alpha = |c: di::Color| f32::from(c.a) / 255.0;
    let mode = |m| blend(m).raster();
    let shadow = |s: &di::Shadow| Shadow {
        enabled: true,
        opacity: alpha(s.color),
        blend: mode(s.blend),
        color: rgb(s.color),
        angle: s.angle,
        distance: s.distance,
        spread: s.spread,
        size: s.size,
        knockout: true,
    };
    let glow = |g: &di::Glow| Glow {
        enabled: true,
        opacity: alpha(g.color),
        blend: mode(g.blend),
        color: rgb(g.color),
        spread: g.spread,
        size: g.size,
        range: g.range,
        source: if g.from_center {
            GlowSource::Center
        } else {
            GlowSource::Edge
        },
    };
    match effect {
        di::Effect::DropShadow(s) => Effect::DropShadow(shadow(s)),
        di::Effect::InnerShadow(s) => Effect::InnerShadow(shadow(s)),
        di::Effect::OuterGlow(g) => Effect::OuterGlow(glow(g)),
        di::Effect::InnerGlow(g) => Effect::InnerGlow(glow(g)),
        di::Effect::Stroke(s) => Effect::Stroke(StrokeStyle {
            enabled: true,
            opacity: alpha(s.color),
            blend: mode(s.blend),
            color: rgb(s.color),
            width: s.width,
            position: match s.position {
                di::StrokeAlign::Inside => StrokePosition::Inside,
                di::StrokeAlign::Center => StrokePosition::Center,
                di::StrokeAlign::Outside => StrokePosition::Outside,
            },
        }),
        di::Effect::ColorOverlay(o) => Effect::ColorOverlay(ColorOverlay {
            enabled: true,
            opacity: alpha(o.color),
            blend: mode(o.blend),
            color: rgb(o.color),
        }),
        di::Effect::GradientOverlay(g) => Effect::GradientOverlay(GradientOverlay {
            enabled: true,
            opacity: g.opacity,
            blend: mode(g.blend),
            stops: g.stops.iter().map(|s| (s.offset, rgb(s.color))).collect(),
            angle: g.angle,
            scale: g.scale,
            style: if g.radial {
                GradientStyle::Radial
            } else {
                GradientStyle::Linear
            },
            reverse: g.reverse,
        }),
        di::Effect::Bevel(b) => Effect::BevelEmboss(Bevel {
            enabled: true,
            opacity: 1.0,
            blend: mode(b.highlight_blend),
            highlight_color: rgb(b.highlight),
            highlight_opacity: alpha(b.highlight),
            shadow_blend: mode(b.shadow_blend),
            shadow_color: rgb(b.shadow),
            shadow_opacity: alpha(b.shadow),
            style: match b.style {
                di::BevelStyle::Inner => BevelStyle::InnerBevel,
                di::BevelStyle::Outer => BevelStyle::OuterBevel,
                di::BevelStyle::Emboss => BevelStyle::Emboss,
            },
            direction: if b.down {
                BevelDirection::Down
            } else {
                BevelDirection::Up
            },
            depth: b.depth,
            size: b.size,
            soften: b.soften,
            angle: b.angle,
            altitude: b.altitude,
        }),
    }
}

/// Changes every length of the effects by `k`.
pub(crate) fn scale(effects: &mut [Effect], k: f32) {
    for effect in effects {
        match effect {
            Effect::DropShadow(s) | Effect::InnerShadow(s) => {
                s.distance *= k;
                s.size *= k;
            }
            Effect::OuterGlow(g) | Effect::InnerGlow(g) => g.size *= k,
            Effect::Stroke(s) => s.width *= k,
            Effect::BevelEmboss(b) => {
                b.size *= k;
                b.soften *= k;
            }
            Effect::ColorOverlay(_) | Effect::GradientOverlay(_) => {}
        }
    }
}

/// Draws `layer`, a picture as large as `target`, with its style over
/// `target`. `zoom` is target pixels per document pixel.
pub(crate) fn draw(
    style: &di::LayerStyle,
    layer: &sk::Pixmap,
    target: &mut sk::Pixmap,
    zoom: f32,
    mode: di::BlendMode,
    opacity: f32,
) {
    let (w, h) = (target.width(), target.height());
    // The effects are worked out over the whole picture they are given, which
    // adds up over many small layers. A gradient is laid out over that picture,
    // so it needs all of it.
    let whole = style
        .effects
        .iter()
        .any(|e| matches!(e, di::Effect::GradientOverlay(_)));
    let [left, top, right, bottom] = if whole {
        [0, 0, w, h]
    } else {
        match painted(layer) {
            Some(area) => area,
            None => return,
        }
    };
    let rows = (top..bottom).flat_map(|y| {
        let start = (y * w + left) as usize * 4;
        &layer.data()[start..start + (right - left) as usize * 4]
    });
    let cut = Image::from_premultiplied(right - left, bottom - top, rows.copied().collect());
    let under = Image::from_premultiplied(w, h, target.data().to_vec());
    let (Some(layer), Some(mut under)) = (cut, under) else {
        return;
    };
    let style = LayerStyle {
        effects: effects(style),
        fill_opacity: style.fill_opacity,
    };
    style.draw(
        &mut under,
        &layer,
        i64::from(left),
        i64::from(top),
        zoom,
        blend(mode).raster(),
        opacity,
    );
    target.data_mut().copy_from_slice(&under.to_premultiplied());
}

/// The part of `pixmap` with anything in it, as left, top, right and bottom.
fn painted(pixmap: &sk::Pixmap) -> Option<[u32; 4]> {
    let width = pixmap.width();
    let mut area: Option<[u32; 4]> = None;
    for (y, row) in (0..).zip(pixmap.pixels().chunks_exact(width as usize)) {
        let Some(first) = row.iter().position(|p| p.alpha() > 0) else {
            continue;
        };
        let last = row.iter().rposition(|p| p.alpha() > 0).unwrap_or(first);
        let (first, after) = (first as u32, last as u32 + 1);
        let [left, top, right, _] = area.unwrap_or([first, y, after, y]);
        area = Some([left.min(first), top, right.max(after), y + 1]);
    }
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_of_a_small_layer_look_as_if_worked_over_the_whole_picture() {
        let shadow = di::Shadow {
            color: di::Color::BLACK,
            blend: di::BlendMode::Normal,
            angle: 120.0,
            distance: 7.0,
            spread: 20.0,
            size: 9.0,
        };
        let style = di::LayerStyle {
            fill_opacity: 0.8,
            effects: vec![
                di::Effect::DropShadow(shadow.clone()),
                di::Effect::InnerShadow(shadow),
                di::Effect::Stroke(di::EffectStroke {
                    color: di::Color::rgb(0, 90, 200),
                    blend: di::BlendMode::Normal,
                    width: 3.0,
                    position: di::StrokeAlign::Outside,
                }),
            ],
        };
        // A square away from every edge of the picture.
        let mut layer = sk::Pixmap::new(90, 70).unwrap();
        let mut paint = sk::Paint::default();
        paint.set_color_rgba8(220, 40, 40, 255);
        let square = sk::Rect::from_xywh(31.0, 22.0, 17.0, 13.0).unwrap();
        layer.fill_rect(square, &paint, sk::Transform::identity(), None);

        let mut cut = sk::Pixmap::new(90, 70).unwrap();
        draw(&style, &layer, &mut cut, 1.0, di::BlendMode::Normal, 1.0);

        let image = |p: &sk::Pixmap| Image::from_premultiplied(90, 70, p.data().to_vec()).unwrap();
        let mut whole = image(&sk::Pixmap::new(90, 70).unwrap());
        let worked = LayerStyle {
            effects: effects(&style),
            fill_opacity: style.fill_opacity,
        };
        let mode = blend(di::BlendMode::Normal).raster();
        worked.draw(&mut whole, &image(&layer), 0, 0, 1.0, mode, 1.0);
        assert!(cut.data() == whole.to_premultiplied().as_slice());
    }
}
