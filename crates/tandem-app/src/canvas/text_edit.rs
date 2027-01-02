//! Typing into a text layer on the canvas.
//!
//! The caret and the selection are drawn over the layer itself, so the text
//! changes in every format as it is typed. Text bent along a warp or a path
//! has no straight lines to put a caret on, and is typed into a small box
//! under it instead.

use eframe::egui::{
    self, CursorIcon, Event, ImeEvent, Key, Modifiers, PointerButton, Pos2, Stroke, pos2,
};
use tandem_core::text::{CaretLine, line_of, offset_at};
use tandem_core::{Command, FormatId, LayerId, LayerKind, Props, Rect as DocRect, Value, turn};
use tandem_i18n::{noop, tr};

use crate::editor::{Editor, Tool};
use crate::theme;

use super::typing::{Outcome, Typing};
use super::*;

pub(super) const FINISH: &str = if cfg!(target_os = "macos") {
    noop("Esc or Cmd+Enter to finish")
} else {
    noop("Esc or Ctrl+Enter to finish")
};

/// What the app puts on the clipboard when layers are copied.
const LAYERS_MARKER: &str = crate::app::CLIPBOARD_MARKER;

fn typing_id() -> egui::Id {
    egui::Id::unique("canvas-typing")
}

pub(super) struct TextEditing {
    pub(super) layer: LayerId,
    format: FormatId,
    typing: Typing,
    /// Known from the first frame on. Picking another tool finishes.
    tool: Option<Tool>,
    /// A selection being dragged out with the pointer.
    selecting: bool,
    /// When the caret last moved, so that it does not blink while typing.
    moved: f64,
    /// A field styling the selected words had the keyboard last frame.
    waiting: bool,
}

/// The layer being typed into, as its format shows it.
struct Shown {
    props: Props,
    /// Its box in the format, with the height of the wrapped text.
    rect: DocRect,
    /// How far below the top of the box the lines start.
    lead: f32,
    degrees: f32,
    size: f32,
    board: Rect,
}

impl Shown {
    fn straight(&self) -> bool {
        !self.props.is_warped() && !self.props.is_on_path()
    }
}

impl Canvas {
    fn shown_text(&self, editor: &mut Editor, layer: LayerId, format: FormatId) -> Option<Shown> {
        let rect = editor.rect(layer, format)?;
        let board = self.board(&editor.doc, format)?;
        let layer = editor.doc.layer(layer)?;
        if layer.kind != LayerKind::Text || layer.locked {
            return None;
        }
        let props = layer.props(format);
        let placement = layer.placements.get(&format)?;
        let size = props.font_size * placement.scale;
        let lead = match props.seat() == 0.0 {
            true => 0.0,
            false => editor.text.seated(&props, size, placement.rect).y - rect.y,
        };
        Some(Shown {
            rect,
            lead,
            degrees: placement.rotation,
            size,
            props,
            board,
        })
    }

    /// A point of the text box, on screen.
    fn box_to_screen(&self, shown: &Shown, x: f32, y: f32) -> Pos2 {
        let at = (shown.rect.x + x, shown.rect.y + shown.lead + y);
        let (x, y) = turn(at, shown.rect.center(), shown.degrees);
        self.to_screen(shown.board.min + vec2(x, y))
    }

    /// Where a point on screen falls in the text box, and whether inside it.
    fn screen_to_box(&self, shown: &Shown, pos: Pos2) -> (f32, f32, bool) {
        let p = self.to_board(pos) - shown.board.min;
        let (x, y) = turn((p.x, p.y), shown.rect.center(), -shown.degrees);
        let (x, y) = (x - shown.rect.x, y - shown.rect.y);
        let inside = (0.0..=shown.rect.w).contains(&x) && (0.0..=shown.rect.h).contains(&y);
        (x, y - shown.lead, inside)
    }

    fn start_typing(&mut self, editor: &mut Editor, layer: LayerId, typing: Typing) {
        self.finish_text_editing(editor);
        editor.selection = vec![layer];
        self.editing = Some(TextEditing {
            layer,
            format: editor.active,
            typing,
            tool: None,
            selecting: false,
            moved: 0.0,
            waiting: false,
        });
        editor.say(FINISH);
    }

    /// Starts typing with the whole text selected.
    pub fn edit_text(&mut self, editor: &mut Editor, layer: LayerId) {
        let text = editor
            .doc
            .layer(layer)
            .map_or_else(String::new, |l| l.props(editor.active).text);
        self.start_typing(editor, layer, Typing::all(&text));
    }

    /// Starts typing with the caret where the pointer is.
    pub(super) fn edit_text_at(&mut self, editor: &mut Editor, layer: LayerId, pos: Pos2) {
        match self.shown_text(editor, layer, editor.active) {
            Some(shown) if shown.straight() => {
                let lines = editor
                    .text
                    .caret_lines(&shown.props, shown.size, shown.rect.w);
                let (x, y, _) = self.screen_to_box(&shown, pos);
                let at = offset_at(&lines, x, y);
                self.start_typing(editor, layer, Typing::at(at));
            }
            _ => self.edit_text(editor, layer),
        }
    }

    /// The text layer being typed into, if the pointer is over its box.
    pub(super) fn over_typed_text(&self, editor: &mut Editor, pos: Pos2) -> bool {
        let Some(editing) = &self.editing else {
            return false;
        };
        let (layer, format) = (editing.layer, editing.format);
        self.shown_text(editor, layer, format)
            .filter(Shown::straight)
            .is_some_and(|shown| self.screen_to_box(&shown, pos).2)
    }

    /// Clicking and dragging inside the text being typed. Returns whether the
    /// pointer was used up, so that no tool acts on it.
    pub(super) fn text_pointer(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        editor: &mut Editor,
        pos: Pos2,
    ) -> bool {
        let Some(editing) = &self.editing else {
            return false;
        };
        let (layer, format, selecting) = (editing.layer, editing.format, editing.selecting);
        let Some(shown) = self
            .shown_text(editor, layer, format)
            .filter(Shown::straight)
        else {
            return false;
        };
        let (pressed, down, shift, time) = ui.input(|i| {
            (
                i.pointer.button_pressed(PointerButton::Primary),
                i.pointer.button_down(PointerButton::Primary),
                i.modifiers.shift,
                i.time,
            )
        });
        let (x, y, inside) = self.screen_to_box(&shown, pos);
        let starts = pressed && inside && response.contains_pointer();
        let twice = inside && (response.double_clicked() || response.triple_clicked());
        if !(starts || selecting || twice) {
            return false;
        }
        let lines = editor
            .text
            .caret_lines(&shown.props, shown.size, shown.rect.w);
        let at = offset_at(&lines, x, y);
        let Some(editing) = &mut self.editing else {
            return false;
        };
        editing.moved = time;
        if starts {
            editing.typing.move_to(at, shift);
            editing.selecting = true;
        } else if response.triple_clicked() {
            editing.typing.select_paragraph(&shown.props.text, at);
        } else if response.double_clicked() {
            editing.typing.select_word(&shown.props.text, at);
        } else if down {
            editing.typing.move_to(at, true);
        }
        if !down {
            editing.selecting = false;
        }
        ui.ctx().request_repaint();
        true
    }

    /// Tells the editor which characters are selected, for the style controls.
    pub(super) fn share_text_range(&self, editor: &mut Editor) {
        editor.text_range = self.editing.as_ref().and_then(|editing| {
            let layer = editor.doc.layer(editing.layer)?;
            let text = layer.props(editing.format).text;
            let selected = editing.typing.selected();
            let start = text.get(..selected.start)?.chars().count();
            let length = text.get(selected)?.chars().count();
            (length > 0).then_some((editing.layer, start..start + length))
        });
    }

    /// Takes what was typed this frame.
    pub(super) fn text_input(&mut self, ui: &mut egui::Ui, editor: &mut Editor) {
        let Some(editing) = &mut self.editing else {
            return;
        };
        let (id, format) = (editing.layer, editing.format);
        let tool = *editing.tool.get_or_insert(editor.tool);
        let selected = !editing.typing.selected().is_empty();
        // Choosing something else, anywhere in the window, finishes.
        let left = editor.active != format || editor.tool != tool || editor.selection != [id];
        let Some(shown) = self.shown_text(editor, id, format).filter(|_| !left) else {
            self.finish_text_editing(editor);
            return;
        };
        if !shown.straight() {
            return;
        }
        let focus = typing_id();
        if ui.memory(|m| m.focused()).is_some_and(|f| f != focus) {
            // A field in a panel has the keyboard now. With words selected it
            // is styling them, such as the font search, so typing waits.
            if let Some(editing) = &mut self.editing {
                editing.waiting = true;
            }
            if !selected {
                self.finish_text_editing(editor);
            }
            return;
        }
        ui.interact(
            Rect::from_min_size(self.area.min, vec2(1.0, 1.0)),
            focus,
            Sense::focusable_noninteractive(),
        );
        ui.memory_mut(|m| {
            m.request_focus(focus);
            // Tab, the arrows and Esc belong to the text, not to the window.
            m.set_focus_lock_filter(
                focus,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });

        let mac = ui.ctx().os().is_mac();
        let (events, time) = ui.input(|i| (i.events.clone(), i.time));
        let mut text = shown.props.text.clone();
        let mut lines: Option<Vec<CaretLine>> = None;
        let mut outcome = Outcome::Stay;
        let Some(editing) = &mut self.editing else {
            return;
        };
        editing.typing.fit(&text);
        // The Return or Esc that closed a field is not meant for the text.
        let waited = std::mem::take(&mut editing.waiting);
        for event in events.into_iter().filter(|_| !waited) {
            let typing = &mut editing.typing;
            let was = text.clone();
            match event {
                Event::Text(typed) if typed != "\n" && typed != "\r" => {
                    typing.insert(&mut text, &typed);
                }
                Event::Paste(pasted) if pasted != LAYERS_MARKER => {
                    typing.insert(&mut text, &pasted);
                }
                Event::Copy | Event::Cut => {
                    let selected = typing.selected();
                    if !selected.is_empty() {
                        ui.ctx().copy_text(text[selected].to_string());
                        if event == Event::Cut {
                            typing.remove_selection(&mut text);
                        }
                    }
                }
                Event::Ime(ImeEvent::Preedit { text: preview, .. }) => {
                    typing.compose(&mut text, &preview);
                }
                Event::Ime(ImeEvent::Commit(done)) => typing.commit(&mut text, &done),
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let lines = lines.get_or_insert_with(|| {
                        let mut props = shown.props.clone();
                        props.text = text.clone();
                        editor.text.caret_lines(&props, shown.size, shown.rect.w)
                    });
                    outcome = typing.key(&mut text, key, modifiers, lines, mac);
                }
                _ => continue,
            }
            editing.moved = time;
            if text != was {
                lines = None;
            }
            if outcome == Outcome::Finish {
                break;
            }
        }
        // These would otherwise reach whatever else listens for them.
        ui.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Escape);
            i.consume_key(Modifiers::NONE, Key::Enter);
        });
        if text != shown.props.text {
            editor.run(Command::Set {
                id,
                value: Value::Text(text),
            });
        }
        if outcome == Outcome::Finish {
            self.finish_text_editing(editor);
        }
    }

    /// The selection, the caret and the box of the text being typed.
    pub(super) fn paint_text_editing(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        editor: &mut Editor,
    ) {
        let Some(editing) = &self.editing else {
            return;
        };
        let Some(shown) = self
            .shown_text(editor, editing.layer, editing.format)
            .filter(Shown::straight)
        else {
            return;
        };
        let lines = editor
            .text
            .caret_lines(&shown.props, shown.size, shown.rect.w);
        let typing = &editing.typing;
        let at = |x: f32, y: f32| self.box_to_screen(&shown, x, y);
        let (w, h) = (shown.rect.w, shown.rect.h);
        // The frame is the box itself, wherever the lines sit in it.
        let (above, below) = (-shown.lead, h - shown.lead);
        let outline = vec![at(0.0, above), at(w, above), at(w, below), at(0.0, below)];
        painter.add(egui::Shape::closed_line(
            outline,
            Stroke::new(1.0, theme::SHARED),
        ));
        let mark = |from: usize, to: usize, fill: Option<egui::Color32>| {
            for (i, line) in lines.iter().enumerate() {
                let wraps = lines.get(i + 1).map_or(line.end(), |n| n.start());
                if to <= line.start() || from > line.end() || (from >= wraps && wraps > line.end())
                {
                    continue;
                }
                let left = line.x(from.max(line.start()));
                let mut right = line.x(to.min(line.end()));
                // A selected line break shows as a short tail.
                if to > line.end() && i + 1 < lines.len() {
                    right += shown.size * 0.25;
                }
                let (top, bottom) = (line.top, line.top + line.height);
                match fill {
                    Some(fill) => {
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                at(left, top),
                                at(right, top),
                                at(right, bottom),
                                at(left, bottom),
                            ],
                            fill,
                            Stroke::NONE,
                        ));
                    }
                    // Underlines what is still being composed.
                    None => {
                        painter.line_segment(
                            [at(left, bottom), at(right, bottom)],
                            Stroke::new(1.5, theme::SHARED),
                        );
                    }
                }
            }
        };
        let selected = typing.selected();
        if !selected.is_empty() {
            mark(
                selected.start,
                selected.end,
                Some(theme::SHARED.gamma_multiply(0.35)),
            );
        }
        if let Some(composing) = &typing.composing {
            mark(composing.start, composing.end, None);
        }

        let caret = typing.caret.min(shown.props.text.len());
        let line = &lines[line_of(&lines, caret)];
        let x = line.x(caret);
        let (top, bottom) = (at(x, line.top), at(x, line.top + line.height));
        let since = ui.input(|i| i.time) - editing.moved;
        if since.rem_euclid(1.0) < 0.55 {
            // Dark under light, so that it shows on any background.
            painter.line_segment([top, bottom], Stroke::new(3.0, egui::Color32::BLACK));
            painter.line_segment([top, bottom], Stroke::new(1.5, egui::Color32::WHITE));
        }
        // The next frame is wanted only when the caret next turns on or off.
        ui.ctx().request_repaint_after(until_blink(since));

        // Lets input methods and dead keys compose, next to the caret.
        let cursor_rect = Rect::from_two_pos(top, bottom);
        let box_rect = Rect::from_points(&[at(0.0, 0.0), at(w, 0.0), at(w, h), at(0.0, h)]);
        ui.ctx().output_mut(|o| {
            o.ime = Some(egui::output::IMEOutput {
                purpose: egui::IMEPurpose::Normal,
                rect: box_rect,
                cursor_rect,
                should_interrupt_composition: false,
            });
        });
    }

    pub(super) fn text_cursor(&self, ui: &egui::Ui, editor: &mut Editor) {
        let hover = ui.input(|i| i.pointer.hover_pos());
        if hover.is_some_and(|p| self.over_typed_text(editor, p)) {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
    }

    /// The box under text that cannot take a caret.
    pub(super) fn text_box(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        let Some(editing) = &self.editing else {
            return;
        };
        let (id, format) = (editing.layer, editing.format);
        let fresh = editing.moved == 0.0;
        let Some(shown) = self
            .shown_text(editor, id, format)
            .filter(|s| !s.straight())
        else {
            return;
        };
        let mut text = shown.props.text.clone();
        let screen = self.screen_rect(shown.board, shown.rect);
        let width = screen.width().clamp(240.0, 480.0);
        let at = pos2(
            screen
                .left()
                .clamp(self.area.left() + 8.0, self.area.right() - width - 24.0),
            (screen.bottom() + 10.0).min(self.area.bottom() - 90.0),
        );
        // Taken before the field sees it, so that it does not add a line.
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
                    if fresh {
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
                    ui.label(egui::RichText::new(tr(FINISH)).small().color(theme::DIM));
                });
            });
        if let Some(editing) = &mut self.editing {
            editing.moved = ctx.input(|i| i.time).max(f64::MIN_POSITIVE);
        }
        if done || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.finish_text_editing(editor);
        }
    }
}

/// How long until the caret next changes, `since` seconds after it last moved:
/// it shows for 0.55 of every second.
fn until_blink(since: f64) -> std::time::Duration {
    let phase = since.rem_euclid(1.0);
    let next = if phase < 0.55 { 0.55 } else { 1.0 };
    // Just past the change, so that the frame it asks for draws it.
    std::time::Duration::from_secs_f64(next - phase + 0.005)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, RawInput, vec2};
    use tandem_core::{Document, TextEngine};

    struct Window {
        ctx: egui::Context,
        canvas: Canvas,
        editor: Editor,
        time: f64,
    }

    impl Window {
        /// A canvas with one line of text on every format, not yet edited.
        fn new() -> (Window, LayerId) {
            let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
            let props = Props {
                text: "Your text".into(),
                font_size: 64.0,
                fill: [20, 20, 20, 255],
                ..Props::default()
            };
            let rect = DocRect::new(100.0, 100.0, 600.0, 80.0);
            let id = editor.add_layer(LayerKind::Text, rect, props).unwrap();
            editor.commit();
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx);
            let mut window = Window {
                ctx,
                canvas: Canvas::default(),
                editor,
                time: 1.0,
            };
            window.frame(Vec::new());
            window.frame(Vec::new());
            (window, id)
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.05;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let (canvas, editor) = (&mut self.canvas, &mut self.editor);
            let mut output = self.ctx.run_ui(input, |ui| {
                canvas.show(ui, editor);
            });
            output.textures_delta.clear();
        }

        fn text(&self, id: LayerId, format: usize) -> String {
            let format = self.editor.doc.formats[format].id;
            self.editor.doc.layer(id).unwrap().props(format).text
        }
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn what_is_typed_shows_in_every_format_as_one_undo_step() {
        let (mut window, id) = Window::new();
        window.canvas.edit_text(&mut window.editor, id);
        window.frame(Vec::new());
        window.frame(vec![Event::Text("Promo".into())]);
        window.frame(vec![Event::Ime(ImeEvent::Preedit {
            text: "~".into(),
            active_range_chars: None,
        })]);
        window.frame(vec![Event::Ime(ImeEvent::Commit("ção".into()))]);
        for format in 0..window.editor.doc.formats.len() {
            assert_eq!(window.text(id, format), "Promoção");
        }
        assert!(window.canvas.is_editing_text());
        window.frame(vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(!window.canvas.is_editing_text());
        window.editor.undo();
        assert_eq!(window.text(id, 0), "Your text");
    }

    #[test]
    fn a_double_click_puts_the_caret_in_the_text() {
        let (mut window, id) = Window::new();
        let format = window.editor.active;
        let rect = window.editor.rect(id, format).unwrap();
        let board = window.canvas.board(&window.editor.doc, format).unwrap();
        // Far left of the line, so the caret lands before the first letter.
        let at = window
            .canvas
            .to_screen(board.min + vec2(rect.x + 1.0, rect.y + rect.h / 2.0));
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        window.frame(vec![Event::PointerMoved(at)]);
        for _ in 0..2 {
            window.frame(vec![button(true)]);
            window.frame(vec![button(false)]);
        }
        assert!(window.canvas.is_editing_text());
        window.frame(vec![Event::Text("A ".into())]);
        assert_eq!(window.text(id, 0), "A Your text");

        // A click inside the box moves the caret and keeps typing.
        let end = window
            .canvas
            .to_screen(board.min + vec2(rect.right() - 1.0, rect.y + rect.h / 2.0));
        let click = |pressed| Event::PointerButton {
            pos: end,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        window.time += 1.0;
        window.frame(vec![Event::PointerMoved(end), click(true)]);
        window.frame(vec![click(false)]);
        assert!(window.canvas.is_editing_text());
        window.frame(vec![Event::Text("!".into())]);
        assert_eq!(window.text(id, 0), "A Your text!");
    }

    #[test]
    fn the_text_tool_types_into_text_it_clicks() {
        let (mut window, id) = Window::new();
        window.editor.tool = Tool::Text;
        let format = window.editor.active;
        let rect = window.editor.rect(id, format).unwrap();
        let board = window.canvas.board(&window.editor.doc, format).unwrap();
        let at = window
            .canvas
            .to_screen(board.min + vec2(rect.x + 1.0, rect.y + rect.h / 2.0));
        let layers = window.editor.doc.layers.len();
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        window.frame(vec![Event::PointerMoved(at), button(true)]);
        window.frame(vec![button(false)]);
        window.frame(vec![Event::Text("> ".into())]);
        assert_eq!(window.editor.doc.layers.len(), layers);
        assert_eq!(window.text(id, 0), "> Your text");
    }

    #[test]
    fn choosing_another_tool_finishes_the_typing() {
        let (mut window, id) = Window::new();
        window.canvas.edit_text(&mut window.editor, id);
        window.frame(Vec::new());
        window.editor.tool = Tool::Hand;
        window.frame(Vec::new());
        assert!(!window.canvas.is_editing_text());
    }

    #[test]
    fn the_return_that_closes_a_field_leaves_the_selected_words_alone() {
        let (mut window, id) = Window::new();
        window.canvas.edit_text(&mut window.editor, id);
        window.frame(Vec::new());
        let field = egui::Id::unique("size-field");
        window.ctx.memory_mut(|m| m.request_focus(field));
        window.frame(Vec::new());
        window.ctx.memory_mut(|m| m.surrender_focus(field));
        window.frame(vec![key(Key::Enter, Modifiers::NONE)]);
        assert!(window.canvas.is_editing_text());
        assert_eq!(window.text(id, 0), "Your text");
        window.frame(vec![Event::Text("Hi".into())]);
        assert_eq!(window.text(id, 0), "Hi");
    }
}
