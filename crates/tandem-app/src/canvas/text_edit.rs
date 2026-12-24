//! Editing a text layer on the canvas.

use eframe::egui::{self, Key, Modifiers, pos2};
use tandem_core::{Command, Value};

use crate::editor::Editor;
use crate::theme;

use super::*;

const FINISH: &str = if cfg!(target_os = "macos") {
    "Esc or Cmd+Enter to finish"
} else {
    "Esc or Ctrl+Enter to finish"
};

impl Canvas {
    pub(super) fn text_editor(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        let Some(editing) = &mut self.editing else {
            return;
        };
        let id = editing.layer;
        let first = std::mem::take(&mut editing.first_frame);
        let format = editor.active;
        let Some(layer) = editor.doc.layer(id) else {
            self.editing = None;
            return;
        };
        let mut text = layer.props(format).text;
        let (Some(rect), Some(board)) = (editor.rect(id, format), self.board(&editor.doc, format))
        else {
            self.editing = None;
            return;
        };
        let screen = self.screen_rect(board, rect);
        let width = screen.width().clamp(240.0, 480.0);
        let at = pos2(
            screen
                .left()
                .clamp(self.area.left() + 8.0, self.area.right() - width - 24.0),
            (screen.bottom() + 10.0).min(self.area.bottom() - 90.0),
        );
        // Ctrl+Enter finishes, as in Photoshop and Figma. Taken before the
        // field sees it, so that it does not add a line.
        let mut done = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
        egui::Area::new(egui::Id::unique("canvas-text"))
            .fixed_pos(at)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    let output = egui::TextEdit::multiline(&mut text)
                        .id(egui::Id::unique(("canvas-text-field", id)))
                        .desired_width(width)
                        .desired_rows(2)
                        .show(ui);
                    if first {
                        // Typing replaces the text, as in other editors.
                        let mut state = output.state.clone();
                        let end = egui::text::CCursor::new(text.chars().count());
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::default(),
                                end,
                            )));
                        state.store(ui.ctx(), output.response.id);
                        output.response.request_focus();
                    } else if output.response.lost_focus() {
                        done = true;
                    }
                    if output.response.changed() {
                        editor.run(Command::Set {
                            id,
                            value: Value::Text(text.clone()),
                        });
                    }
                    ui.label(egui::RichText::new(FINISH).small().color(theme::DIM));
                });
            });
        if done || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.finish_text_editing(editor);
        }
    }
}
