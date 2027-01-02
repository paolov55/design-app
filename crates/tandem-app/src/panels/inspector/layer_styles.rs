//! Layer effects: the settings for those after drop shadow and glow, and
//! adding or removing any of them by name. Sizes are design units.

use eframe::egui;
use tandem_core::raster_tools::Effect;
use tandem_core::raster_tools::effects::{
    Bevel, BevelDirection, BevelStyle, ColorOverlay, Glow, GlowSource, GradientOverlay,
    GradientStyle, Shadow, StrokePosition, StrokeStyle,
};
use tandem_i18n::{noop, tr};

use super::{effect_color, field, pair};
use crate::editor::Editor;

/// Every layer effect, in the order the panel lists them.
pub const EFFECTS: [&str; 8] = [
    noop("Drop shadow"),
    noop("Glow"),
    noop("Stroke around"),
    noop("Inner shadow"),
    noop("Inner glow"),
    noop("Color overlay"),
    noop("Gradient overlay"),
    noop("Bevel and emboss"),
];

/// The place of an effect in `EFFECTS`.
fn kind(effect: &Effect) -> usize {
    match effect {
        Effect::DropShadow(_) => 0,
        Effect::OuterGlow(_) => 1,
        Effect::Stroke(_) => 2,
        Effect::InnerShadow(_) => 3,
        Effect::InnerGlow(_) => 4,
        Effect::ColorOverlay(_) => 5,
        Effect::GradientOverlay(_) => 6,
        Effect::BevelEmboss(_) => 7,
    }
}

/// An effect as ticking its box first adds it.
pub(super) fn new_effect(which: usize) -> Effect {
    match which {
        0 => Effect::DropShadow(Shadow {
            opacity: 0.35,
            distance: 12.0,
            size: 24.0,
            ..Shadow::default()
        }),
        1 => Effect::OuterGlow(Glow {
            size: 30.0,
            ..Glow::default()
        }),
        2 => Effect::Stroke(StrokeStyle {
            width: 6.0,
            ..StrokeStyle::default()
        }),
        3 => Effect::InnerShadow(Shadow {
            opacity: 0.5,
            distance: 8.0,
            size: 16.0,
            ..Shadow::default()
        }),
        4 => Effect::InnerGlow(Glow {
            size: 20.0,
            ..Glow::default()
        }),
        5 => Effect::ColorOverlay(ColorOverlay::default()),
        6 => Effect::GradientOverlay(GradientOverlay {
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

/// Whether the first selected layer has the effect.
pub fn has_effect(editor: &Editor, which: usize) -> bool {
    let first = editor.selection.first();
    let layer = first.and_then(|id| editor.doc.layer(*id));
    layer.is_some_and(|l| {
        l.props(editor.active)
            .effects
            .iter()
            .any(|e| kind(e) == which)
    })
}

/// Removes the effect from the selected layers if the first of them has it,
/// and otherwise adds it to those that do not.
pub fn toggle_effect(editor: &mut Editor, which: usize) {
    let remove = has_effect(editor, which);
    for id in editor.selection.clone() {
        let Some(layer) = editor.doc.layer(id) else {
            continue;
        };
        let mut effects = layer.props(editor.active).effects.clone();
        let found = effects.iter().position(|e| kind(e) == which);
        match found {
            Some(i) if remove => {
                effects.remove(i);
            }
            None if !remove => effects.push(new_effect(which)),
            _ => continue,
        }
        editor.run(tandem_core::Command::Set {
            id,
            value: tandem_core::Value::Effects(effects),
        });
    }
    editor.commit();
}

/// A checkbox per effect, with its settings under it while it is on.
pub(super) fn more_effects(ui: &mut egui::Ui, effects: &mut Vec<Effect>) {
    for (which, label) in EFFECTS.into_iter().enumerate().skip(2) {
        let found = effects.iter().position(|e| kind(e) == which);
        let mut on = found.is_some();
        if crate::mirror::checkbox(ui, &mut on, tr(label)).changed() {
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
                    (StrokePosition::Outside, tr("Outside")),
                    (StrokePosition::Center, tr("Center")),
                    (StrokePosition::Inside, tr("Inside")),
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
                field(b, "Blur##size", &mut s.size, 0.0..=250.0, false, "");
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
                    (GlowSource::Edge, tr("From edge")),
                    (GlowSource::Center, tr("From center")),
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
                    ui.label(tr("From"));
                }
                if let Some(last) = g.stops.last_mut() {
                    ui.color_edit_button_srgb(&mut last.1);
                    ui.label(tr("To"));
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
                    (GradientStyle::Linear, tr("Linear")),
                    (GradientStyle::Radial, tr("Radial")),
                ],
            );
            crate::mirror::checkbox(ui, &mut g.reverse, tr("Reverse"));
        }
        Effect::BevelEmboss(b) => {
            choice(
                ui,
                &mut b.style,
                &[
                    (BevelStyle::InnerBevel, tr("Inner")),
                    (BevelStyle::OuterBevel, tr("Outer")),
                    (BevelStyle::Emboss, tr("Emboss")),
                ],
            );
            choice(
                ui,
                &mut b.direction,
                &[
                    (BevelDirection::Up, tr("Up")),
                    (BevelDirection::Down, tr("Down")),
                ],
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
        let mut effects: Vec<Effect> = (0..EFFECTS.len()).map(new_effect).collect();
        for (i, effect) in effects.iter().enumerate() {
            assert_eq!(kind(effect), i);
        }
        let before = effects.clone();
        for _ in 0..2 {
            let mut output = ctx.run_ui(Default::default(), |ui| more_effects(ui, &mut effects));
            output.textures_delta.clear();
        }
        assert_eq!(effects, before);
    }
}
