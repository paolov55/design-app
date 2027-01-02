//! Comments pinned to points of the formats: the Comment tool, the pins and the
//! card that writes and reads them. None of this is ever exported.

use eframe::egui::{
    self, Align2, Color32, FontId, Key, KeyboardShortcut, Modifiers, Painter, Pos2, Stroke, pos2,
    vec2,
};
use tandem_core::{Command, FormatId};
use tandem_i18n::{tr, trf};

use crate::app::dialog;
use crate::editor::{Editor, Tool};
use crate::theme;

use super::*;

/// The pin's circle on screen, and how far its centre sits from the point.
const RADIUS: f32 = 11.0;
const ABOVE: egui::Vec2 = egui::vec2(9.0, -12.0);

/// The open card.
pub(crate) struct Card {
    at: At,
    text: String,
    /// The text field takes the keyboard when the card opens.
    focus: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum At {
    New { format: FormatId, x: f32, y: f32 },
    Old(u64),
}

/// What a button of the card asks for.
enum Ask {
    Keep,
    Submit,
    Close,
    Resolve(bool),
    Delete,
}

impl Canvas {
    /// The centre of a comment's pin on screen.
    fn pin_centre(&self, editor: &Editor, format: FormatId, x: f32, y: f32) -> Option<Pos2> {
        let board = self.board(&editor.doc, format)?;
        Some(self.to_screen(board.min + vec2(x, y)) + ABOVE)
    }

    /// The topmost comment whose pin is under `pos`.
    fn comment_at(&self, editor: &Editor, pos: Pos2) -> Option<u64> {
        let hit = |c: &&tandem_core::Comment| {
            (self.pin_centre(editor, c.format, c.x, c.y))
                .is_some_and(|at| at.distance(pos) <= RADIUS + 2.0)
        };
        editor.doc.comments.iter().rev().find(hit).map(|c| c.id)
    }

    /// Opens the card of a comment, and shows the format it is on.
    pub(crate) fn open_comment(&mut self, editor: &mut Editor, id: u64) {
        self.settle_comment(editor);
        let Some(comment) = editor.doc.comment(id) else {
            return;
        };
        editor.active = comment.format;
        self.comment = Some(Card {
            at: At::Old(id),
            text: comment.text.clone(),
            focus: true,
        });
    }

    /// Closes the card, keeping what was typed in it.
    pub(crate) fn settle_comment(&mut self, editor: &mut Editor) {
        let Some(card) = self.comment.take() else {
            return;
        };
        let text = card.text.trim().to_string();
        if text.is_empty() {
            return;
        }
        match card.at {
            At::New { format, x, y } => {
                if editor.doc.format(format).is_some() {
                    editor.run(Command::AddComment { format, x, y, text });
                }
            }
            At::Old(id) => {
                if editor.doc.comment(id).is_some_and(|c| c.text != text) {
                    editor.run(Command::EditComment { id, text });
                }
            }
        }
    }

    /// Closes the card and drops what was typed. False if none was open.
    pub(crate) fn drop_comment_card(&mut self) -> bool {
        self.comment.take().is_some()
    }

    /// A press with the Comment tool: on a pin it takes hold of it, elsewhere on
    /// a format it starts a comment there.
    pub(super) fn begin_comment(
        &mut self,
        editor: &mut Editor,
        pos: Pos2,
        under: Option<(FormatId, f32, f32)>,
    ) {
        self.settle_comment(editor);
        if let Some(id) = self.comment_at(editor, pos) {
            self.drag = Drag::Comment {
                id,
                start: pos,
                moved: None,
            };
        } else if let Some((format, x, y)) = under {
            editor.active = format;
            self.comment = Some(Card {
                at: At::New { format, x, y },
                text: String::new(),
                focus: true,
            });
        }
    }

    /// Where the pin being dragged has got to, in its format. None while the
    /// pointer has not gone far enough to be a drag.
    pub(super) fn dragged_comment(
        &self,
        editor: &Editor,
        id: u64,
        start: Pos2,
        pos: Pos2,
    ) -> Option<(f32, f32)> {
        if start.distance(pos) < DRAG_START {
            return None;
        }
        let comment = editor.doc.comment(id)?;
        let held = self.pin_centre(editor, comment.format, comment.x, comment.y)?;
        let grip = start - held;
        Some(self.in_format(&editor.doc, comment.format, pos - grip - ABOVE))
    }

    pub(super) fn end_comment(&mut self, editor: &mut Editor, id: u64, moved: Option<(f32, f32)>) {
        match moved {
            Some((x, y)) => {
                editor.run(Command::MoveComment { id, x, y });
            }
            None => self.open_comment(editor, id),
        }
    }

    /// Draws the pins, when they are shown or the Comment tool is in hand.
    pub(super) fn paint_comments(&self, painter: &Painter, editor: &Editor) {
        if !self.show_comments && editor.tool != Tool::Comment {
            return;
        }
        let dragged = match self.drag {
            Drag::Comment {
                id,
                moved: Some(to),
                ..
            } => Some((id, to)),
            _ => None,
        };
        let open = self.comment.as_ref().map(|c| c.at);
        for (i, comment) in editor.doc.comments.iter().enumerate() {
            let (x, y) = match dragged {
                Some((id, to)) if id == comment.id => to,
                _ => (comment.x, comment.y),
            };
            if let Some(at) = self.pin_centre(editor, comment.format, x, y) {
                let strength = if comment.done { 0.45 } else { 1.0 };
                let chosen = open == Some(At::Old(comment.id));
                pin(painter, at, &(i + 1).to_string(), strength, chosen);
            }
        }
        if let Some(At::New { format, x, y }) = open
            && let Some(at) = self.pin_centre(editor, format, x, y)
        {
            let number = (editor.doc.comments.len() + 1).to_string();
            pin(painter, at, &number, 1.0, true);
        }
    }

    /// The card next to the open pin.
    pub(super) fn comment_card(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        if self.comment.is_some() && editor.tool != Tool::Comment {
            self.settle_comment(editor);
        }
        let Some(card) = self.comment.as_mut() else {
            return;
        };
        let (format, x, y, old) = match card.at {
            At::New { format, x, y } => (format, x, y, None),
            At::Old(id) => match editor.doc.comment(id) {
                Some(c) => (c.format, c.x, c.y, Some(c.clone())),
                // Undone, or deleted by the assistant.
                None => {
                    self.comment = None;
                    return;
                }
            },
        };
        let area = self.area;
        let at = self.pin_centre(editor, format, x, y);
        let Some(at) = at.filter(|_| editor.doc.format(format).is_some()) else {
            self.comment = None;
            return;
        };
        let Some(card) = self.comment.as_mut() else {
            return;
        };
        let mut ask = Ask::Keep;
        let title = match &old {
            Some(c) => trf!("Comment {number}", number = editor.doc.comment_number(c.id)),
            None => tr("New comment").to_string(),
        };
        egui::Area::new(egui::Id::unique("comment-card"))
            .order(egui::Order::Foreground)
            .fixed_pos(at + vec2(RADIUS + 8.0, -RADIUS))
            .constrain_to(area)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    // Room for the three buttons of a posted comment in one row.
                    ui.set_width(280.0);
                    crate::mirror::inside(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(title).font(theme::semibold(13.0)));
                            ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
                                let close = ui.add(theme::cross()).on_hover_text(tr("Close"));
                                close.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Close"))
                                });
                                if close.clicked() {
                                    ask = Ask::Close;
                                }
                            });
                        });
                        // Enter posts, and Shift+Enter starts a new line.
                        let new_line = KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter);
                        let field = ui.add(
                            egui::TextEdit::multiline(&mut card.text)
                                .hint_text(tr("Write a comment"))
                                .desired_width(f32::INFINITY)
                                .desired_rows(3)
                                .char_limit(tandem_core::review::MAX_COMMENT)
                                .return_key(new_line),
                        );
                        ui.ctx().accesskit_node_builder(field.id, |node| {
                            node.set_label(tr("Write a comment"));
                        });
                        // Only once the click that opened the card is over, or
                        // letting go of the button would take the focus away.
                        if card.focus {
                            if ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
                                ui.ctx().request_repaint();
                            } else {
                                card.focus = false;
                                field.request_focus();
                            }
                        }
                        let entered = field.has_focus()
                            && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
                        if entered {
                            ask = Ask::Submit;
                        }
                        ui.horizontal_wrapped(|ui| {
                            let written = !card.text.trim().is_empty();
                            let changed = old.as_ref().is_none_or(|c| c.text != card.text.trim());
                            let label = if old.is_some() {
                                tr("Save")
                            } else {
                                tr("Post")
                            };
                            let post = dialog::primary(label);
                            if ui.add_enabled(written && changed, post).clicked() {
                                ask = Ask::Submit;
                            }
                            if let Some(c) = &old {
                                let label = if c.done { tr("Reopen") } else { tr("Resolve") };
                                if ui.add(dialog::secondary(label)).clicked() {
                                    ask = Ask::Resolve(!c.done);
                                }
                                if ui.add(dialog::secondary(tr("Delete"))).clicked() {
                                    ask = Ask::Delete;
                                }
                            }
                        });
                    });
                });
            });
        let id = old.map(|c| c.id);
        match ask {
            Ask::Keep => {}
            Ask::Close => self.comment = None,
            Ask::Submit => self.settle_comment(editor),
            Ask::Resolve(done) => {
                self.settle_comment(editor);
                if let Some(id) = id {
                    editor.run(Command::ResolveComment { id, done });
                }
            }
            Ask::Delete => {
                self.comment = None;
                if let Some(id) = id {
                    editor.run(Command::DeleteComment { id });
                }
            }
        }
    }
}

/// A numbered circle with its tail on the point.
fn pin(painter: &Painter, at: Pos2, number: &str, strength: f32, chosen: bool) {
    let fade = |c: Color32| c.gamma_multiply(strength);
    let tip = at - ABOVE;
    let edge = if chosen { theme::LOCAL } else { theme::SHARED };
    let line = Stroke::new(2.0, fade(edge));
    painter.add(egui::Shape::convex_polygon(
        vec![tip, at + vec2(-RADIUS, 1.0), at + vec2(-1.0, RADIUS)],
        fade(edge),
        Stroke::NONE,
    ));
    painter.circle(at, RADIUS, fade(Color32::WHITE), line);
    painter.text(
        pos2(at.x, at.y),
        Align2::CENTER_CENTER,
        number,
        FontId::proportional(11.0),
        fade(theme::CANVAS),
    );
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;

    #[test]
    fn a_click_pins_a_comment_and_a_drag_moves_it() {
        let mut w = Window::new(Tool::Comment);
        let at = w.at(300.0, 400.0);
        w.press(at);
        w.release(at);
        assert!(w.canvas.comment.is_some());
        assert!(w.editor.doc.comments.is_empty());
        // The card has the keyboard once the click is over, and Enter posts.
        w.frame(Vec::new());
        w.frame(Vec::new());
        w.frame(vec![egui::Event::Text("Bigger".into())]);
        w.frame(vec![egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        assert!(w.canvas.comment.is_none());
        let comment = w.editor.doc.comments[0].clone();
        assert!((comment.x - 300.0).abs() < 2.0 && (comment.y - 400.0).abs() < 2.0);

        let pin = at + ABOVE;
        w.press(pin);
        w.release(pin + vec2(40.0, 0.0));
        assert!(w.editor.doc.comments[0].x > comment.x + 10.0);
        w.editor.undo();
        assert_eq!(w.editor.doc.comments[0].x, comment.x);
    }
}
