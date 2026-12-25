//! The history list: every step that can be undone, to jump back to.

use eframe::egui::{self, RichText, vec2};
use tandem_i18n::tr;

use super::*;
use crate::theme;

#[derive(Default)]
pub(super) struct HistoryWindow {
    pub(super) open: bool,
    /// The steps as last named, and the history they were named from.
    steps: Vec<String>,
    named: Option<(tandem_i18n::Lang, (u64, u64))>,
}

impl TandemApp {
    pub(super) fn history_window(&mut self, ctx: &egui::Context) {
        let window = &mut self.history;
        if !window.open || !self.show_panels {
            return;
        }
        let version = (tandem_i18n::current(), self.editor.history_version());
        let moved = window.named != Some(version);
        if moved {
            window.steps = self.editor.history_steps();
            window.named = Some(version);
        }
        let at = self.editor.history_position();
        let mut go = None;
        let mut open = true;
        // Out of the way of the cards, beside the properties.
        let corner = ctx.content_rect().right_top() + vec2(-520.0, 96.0);
        egui::Window::new(tr("History"))
            .id(egui::Id::unique("history"))
            .open(&mut open)
            .default_pos(corner)
            .default_width(220.0)
            .collapsible(false)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        // Rows as wide as the window, with their names on the left.
                        let rows = egui::Layout::top_down_justified(egui::Align::LEFT);
                        ui.with_layout(rows, |ui| {
                            for (step, name) in window.steps.iter().enumerate() {
                                let text = RichText::new(name);
                                // What was undone is still there to go forward to.
                                let text = if step > at {
                                    text.color(theme::DIM)
                                } else {
                                    text
                                };
                                let row =
                                    ui.add(egui::Button::selectable(step == at, text).truncate());
                                if step == at && moved {
                                    row.scroll_to_me(None);
                                }
                                if row.clicked() {
                                    go = Some(step);
                                }
                            }
                        });
                    });
            });
        window.open = open;
        if let Some(step) = go {
            self.canvas.finish_text_editing(&mut self.editor);
            self.editor.go_to_step(step);
        }
    }
}
