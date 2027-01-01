//! On the canvas a carousel has its slides numbered, and a row of buttons
//! under the board in use to add, copy, move and delete them.

use eframe::egui::{self, Align2, pos2};
use tandem_i18n::{tr, trf};

use super::Canvas;
use crate::editor::Editor;
use crate::icons::Icon;
use crate::slides::SlideStep;
use crate::theme;

impl Canvas {
    /// Does what a slide button or menu entry asks, and keeps the slide in view.
    pub fn change_slide(&mut self, editor: &mut Editor, step: SlideStep) {
        self.finish_text_editing(editor);
        let seen = self.boards(&editor.doc).iter().all(|(_, board)| {
            self.area.contains(self.to_screen(board.min))
                && self.area.contains(self.to_screen(board.max))
        });
        editor.change_slide(step);
        if seen {
            // Everything was in view, so it all stays there.
            self.fit_requested = true;
        } else if let Some(board) = self.board(&editor.doc, editor.active) {
            let middle = (editor.current_slide() as f32 + 0.5) / editor.slides() as f32;
            let at = pos2(board.left() + board.width() * middle, board.center().y);
            if !self.area.contains(self.to_screen(at)) {
                self.center.x = at.x;
            }
        }
    }

    pub(super) fn slide_row(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        let slides = editor.slides();
        if slides < 2 || self.is_dragging() {
            return;
        }
        let Some(board) = self.board(&editor.doc, editor.active) else {
            return;
        };
        let under = pos2(board.center().x, board.bottom());
        let at = self.to_screen(under) + egui::vec2(0.0, 10.0);
        let number = editor.current_slide() + 1;
        let mut asked = None;
        egui::Area::new(egui::Id::unique("slide-row"))
            .order(egui::Order::Middle)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(at)
            .constrain_to(self.area)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let mut button = |ui: &mut egui::Ui, icon, step: SlideStep| {
                            let can = editor.can_change_slide(step);
                            ui.add_enabled_ui(can, |ui| {
                                let tip = tr(step.label());
                                if self.icons.button(ui, icon, 24.0, false, tip).clicked() {
                                    asked = Some(step);
                                }
                            });
                        };
                        button(ui, Icon::ChevronLeft, SlideStep::Left);
                        let which = trf!("Slide {number} of {slides}", number, slides);
                        ui.label(egui::RichText::new(which).font(theme::semibold(12.0)));
                        button(ui, Icon::ChevronRight, SlideStep::Right);
                        ui.separator();
                        button(ui, Icon::Plus, SlideStep::Add);
                        button(ui, Icon::Duplicate, SlideStep::Duplicate);
                        button(ui, Icon::Delete, SlideStep::Delete);
                    });
                });
            });
        if let Some(step) = asked {
            self.change_slide(editor, step);
        }
    }
}
