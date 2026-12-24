//! The layer effects after drop shadow and glow: stroke, inner shadow, inner
//! glow, colour and gradient overlays, and bevel. Sizes are design units.

use eframe::egui;
use tandem_core::raster_tools::Effect;
use tandem_core::raster_tools::effects::{
    Bevel, BevelDirection, BevelStyle, ColorOverlay, Glow, GlowSource, GradientOverlay,
    GradientStyle, Shadow, StrokePosition, StrokeStyle,
};

use super::{effect_color, field, pair};

/// The effects this module shows, in the order they are listed.
const KINDS: [&str; 6] = [
    "Stroke around",
    "Inner shadow",
    "Inner glow",
    "Color overlay",
    "Gradient overlay",
    "Bevel and emboss",
];

/// Which of `KINDS` an effect is, if it is one of them.
fn kind(effect: &Effect) -> Option<usize> {
    match effect {
        Effect::Stroke(_) => Some(0),
        Effect::InnerShadow(_) => Some(1),
        Effect::InnerGlow(_) => Some(2),
        Effect::ColorOverlay(_) => Some(3),
        Effect::GradientOverlay(_) => Some(4),
        Effect::BevelEmboss(_) => Some(5),
        Effect::DropShadow(_) | Effect::OuterGlow(_) => None,
    }
}

/// An effect as ticking its box first adds it.
fn new_effect(kind: usize) -> Effect {
    match kind {
        0 => Effect::Stroke(StrokeStyle {
            width: 6.0,
            ..StrokeStyle::default()
        }),
        1 => Effect::InnerShadow(Shadow {
            opacity: 0.5,
            distance: 8.0,
            size: 16.0,
            ..Shadow::default()
        }),
        2 => Effect::InnerGlow(Glow {
            size: 20.0,
            ..Glow::default()
        }),
        3 => Effect::ColorOverlay(ColorOverlay::default()),
        4 => Effect::GradientOverlay(GradientOverlay {
            stops: vec![(0.0, [0, 0, 0]), (1.0, [255, 255, 255])],
            // Half, so that the layer still shows when the box is first ticked.
            opacity: 0.5,
            ..GradientOverlay::default()
        }),
        _ => Effect::BevelEmboss(Bevel {
            size: 8.0,
            ..Bevel::default()
        }),
    }
}

/// A checkbox per effect, with its settings under it while it is on.
pub(super) fn more_effects(ui: &mut egui::Ui, effects: &mut Vec<Effect>) {
    for (which, label) in KINDS.into_iter().enumerate() {
        let found = effects.iter().position(|e| kind(e) == Some(which));
        let mut on = found.is_some();
        if ui.checkbox(&mut on, label).changed() {
            match found {
                Some(i) => {
                    effects.remove(i);
                }
                None => effects.push(new_effect(which)),
            }
        } else if let Some(effect) = found.and_then(|i| effects.get_mut(i)) {
            ui.push_id(label, |ui| settings(ui, effect));
        }
    }
}

fn opacity(ui: &mut egui::Ui, value: &mut f32) {
    let mut percent = *value * 100.0;
    if field(ui, "Opacity", &mut percent, 0.0..=100.0, false, "%") {
        *value = percent / 100.0;
    }
}

fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)]) {
    ui.horizontal_wrapped(|ui| {
        for &(option, label) in options {
            ui.selectable_value(value, option, label);
        }
    });
}

fn settings(ui: &mut egui::Ui, effect: &mut Effect) {
    match effect {
        Effect::Stroke(s) => {
            effect_color(ui, "color", &mut s.color);
            pair(ui, |a, b| {
                field(a, "Width", &mut s.width, 0.0..=250.0, false, "");
                opacity(b, &mut s.opacity);
            });
            choice(
                ui,
                &mut s.position,
                &[
                    (StrokePosition::Outside, "Outside"),
                    (StrokePosition::Center, "Center"),
                    (StrokePosition::Inside, "Inside"),
                ],
            );
        }
        Effect::InnerShadow(s) => {
            effect_color(ui, "color", &mut s.color);
            pair(ui, |a, b| {
                opacity(a, &mut s.opacity);
                field(b, "Angle", &mut s.angle, -180.0..=180.0, false, "°");
            });
            pair(ui, |a, b| {
                field(a, "Distance", &mut s.distance, 0.0..=1000.0, false, "");
                field(b, "Blur", &mut s.size, 0.0..=250.0, false, "");
            });
            field(ui, "Choke", &mut s.spread, 0.0..=100.0, false, "%");
        }
        Effect::InnerGlow(g) => {
            effect_color(ui, "color", &mut g.color);
            pair(ui, |a, b| {
                opacity(a, &mut g.opacity);
                field(b, "Size", &mut g.size, 0.0..=250.0, false, "");
            });
            choice(
                ui,
                &mut g.source,
                &[
                    (GlowSource::Edge, "From edge"),
                    (GlowSource::Center, "From center"),
                ],
            );
        }
        Effect::ColorOverlay(o) => {
            effect_color(ui, "color", &mut o.color);
            opacity(ui, &mut o.opacity);
        }
        Effect::GradientOverlay(g) => {
            ui.horizontal(|ui| {
                if let Some(first) = g.stops.first_mut() {
                    ui.color_edit_button_srgb(&mut first.1);
                    ui.label("From");
                }
                if let Some(last) = g.stops.last_mut() {
                    ui.color_edit_button_srgb(&mut last.1);
                    ui.label("To");
                }
            });
            pair(ui, |a, b| {
                opacity(a, &mut g.opacity);
                field(b, "Angle", &mut g.angle, -180.0..=180.0, false, "°");
            });
            choice(
                ui,
                &mut g.style,
                &[
                    (GradientStyle::Linear, "Linear"),
                    (GradientStyle::Radial, "Radial"),
                ],
            );
            ui.checkbox(&mut g.reverse, "Reverse");
        }
        Effect::BevelEmboss(b) => {
            choice(
                ui,
                &mut b.style,
                &[
                    (BevelStyle::InnerBevel, "Inner"),
                    (BevelStyle::OuterBevel, "Outer"),
                    (BevelStyle::Emboss, "Emboss"),
                ],
            );
            choice(
                ui,
                &mut b.direction,
                &[(BevelDirection::Up, "Up"), (BevelDirection::Down, "Down")],
            );
            pair(ui, |a, c| {
                field(a, "Size", &mut b.size, 0.0..=250.0, false, "");
                field(c, "Depth", &mut b.depth, 1.0..=1000.0, false, "%");
            });
            pair(ui, |a, c| {
                field(a, "Angle", &mut b.angle, -180.0..=180.0, false, "°");
                field(c, "Altitude", &mut b.altitude, 0.0..=90.0, false, "°");
            });
            field(ui, "Soften", &mut b.soften, 0.0..=16.0, false, "");
        }
        Effect::DropShadow(_) | Effect::OuterGlow(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_box_adds_its_own_effect_and_showing_it_changes_nothing() {
        let ctx = egui::Context::default();
        let mut effects: Vec<Effect> = (0..KINDS.len()).map(new_effect).collect();
        for (i, effect) in effects.iter().enumerate() {
            assert_eq!(kind(effect), Some(i));
        }
        let before = effects.clone();
        for _ in 0..2 {
            let mut output = ctx.run_ui(Default::default(), |ui| more_effects(ui, &mut effects));
            output.textures_delta.clear();
        }
        assert_eq!(effects, before);
    }
}
