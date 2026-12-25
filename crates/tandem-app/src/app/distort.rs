//! Settings for the Distort effects, previewed on the canvas as they change.

use eframe::egui::{self, Align2, Color32, vec2};
use tandem_core::{LayerId, PathOp};
use tandem_i18n::{noop, tr};

use crate::theme;

use super::*;

/// The open effect dialog.
pub(crate) struct DistortDialog {
    op: PathOp,
    /// The layers the effect was opened on.
    ids: Vec<LayerId>,
    /// The editor's revision after the last preview, to notice other changes.
    revision: u64,
}

impl TandemApp {
    pub(super) fn open_distort(&mut self, op: PathOp) {
        let ids = self.editor.reshapable_selection();
        if ids.is_empty() {
            self.editor.say("Select a shape or path first.");
            return;
        }
        self.editor.commit();
        self.editor.preview_reshape(&ids, op);
        let revision = self.editor.revision;
        self.distort = Some(DistortDialog { op, ids, revision });
    }

    pub(super) fn distort_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.distort.take() else {
            return;
        };
        // Something else, such as the AI, changed the design and kept the
        // preview with it, so there is nothing left to confirm.
        if self.editor.revision != dialog.revision {
            return;
        }
        let before = dialog.op;
        let mut choice = None;
        let id = egui::Id::unique("distort");
        let enter = super::default_button::entered(ctx, "distort");
        // Off to the side and without dimming, so the shapes stay in view.
        let area = egui::Modal::default_area(id).anchor(Align2::RIGHT_TOP, vec2(-16.0, 96.0));
        let modal = egui::Modal::new(id)
            .area(area)
            .backdrop_color(Color32::TRANSPARENT)
            .show(ctx, |ui| {
                ui.set_width(240.0);
                let title = title(&dialog.op);
                ui.label(egui::RichText::new(tr(title)).font(theme::semibold(14.0)));
                ui.add_space(8.0);
                settings(ui, &mut dialog.op);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        choice = Some(true);
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        choice = Some(false);
                    }
                });
            });
        if choice.is_none() && modal.should_close() {
            choice = Some(false);
        } else if choice.is_none() && enter {
            choice = Some(true);
        }
        if dialog.op != before {
            self.editor.preview_reshape(&dialog.ids, dialog.op);
            dialog.revision = self.editor.revision;
        }
        match choice {
            Some(true) => self.editor.commit(),
            Some(false) => self.editor.cancel(),
            None => self.distort = Some(dialog),
        }
    }
}

fn title(op: &PathOp) -> &'static str {
    match op {
        PathOp::ZigZag { smooth: true, .. } => noop("Wave"),
        PathOp::ZigZag { .. } => noop("Zig-zag"),
        PathOp::Roughen { .. } => noop("Roughen"),
        PathOp::PuckerBloat { .. } => noop("Pucker and bloat"),
        PathOp::Twirl { .. } => noop("Twirl"),
        PathOp::Skew { .. } => noop("Skew"),
        PathOp::Perspective { .. } => noop("Perspective"),
        _ => noop("Effect"),
    }
}

fn settings(ui: &mut egui::Ui, op: &mut PathOp) {
    match op {
        PathOp::ZigZag {
            size,
            ridges,
            smooth,
        } => {
            ui.add(egui::Slider::new(size, 0.0..=100.0).text(tr("Size")));
            ui.add(egui::Slider::new(ridges, 1..=30).text(tr("Ridges")));
            ui.checkbox(smooth, tr("Smooth##points"));
        }
        PathOp::Roughen { size, detail, seed } => {
            ui.add(egui::Slider::new(size, 0.0..=50.0).text(tr("Size")));
            ui.add(egui::Slider::new(detail, 1.0..=50.0).text(tr("Detail")));
            if ui.button(tr("Shuffle")).clicked() {
                *seed = seed.wrapping_add(1);
            }
        }
        PathOp::PuckerBloat { amount } => {
            let mut percent = *amount * 100.0;
            let changed = ui
                .add(egui::Slider::new(&mut percent, -100.0..=100.0).suffix("%"))
                .changed();
            if changed {
                *amount = percent / 100.0;
            }
            ui.label(tr("Left pulls the points out, right pushes the sides out."));
        }
        PathOp::Twirl { degrees } => {
            ui.add(
                egui::Slider::new(degrees, -360.0..=360.0)
                    .suffix("°")
                    .text(tr("Angle")),
            );
        }
        PathOp::Skew {
            horizontal,
            vertical,
        } => {
            let angle = -75.0..=75.0;
            ui.add(
                egui::Slider::new(horizontal, angle.clone())
                    .suffix("°")
                    .text(tr("Across")),
            );
            ui.add(
                egui::Slider::new(vertical, angle)
                    .suffix("°")
                    .text(tr("Up and down")),
            );
        }
        PathOp::Perspective {
            horizontal,
            vertical,
        } => {
            let side = -0.9..=0.9;
            ui.add(egui::Slider::new(vertical, side.clone()).text(tr("Top or bottom")));
            ui.add(egui::Slider::new(horizontal, side).text(tr("Left or right")));
        }
        _ => {}
    }
}
