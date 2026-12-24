//! What the keys do to the text being typed on the canvas.

use std::ops::Range;

use eframe::egui::{Key, Modifiers};
use tandem_core::text::{CaretLine, line_of};
use unicode_segmentation::UnicodeSegmentation;

/// The caret, the selection and the undo history of one editing session.
/// Positions are byte offsets into the text.
#[derive(Default)]
pub(super) struct Typing {
    pub(super) caret: usize,
    /// The other end of the selection. Equal to `caret` when nothing is
    /// selected.
    pub(super) anchor: usize,
    /// Letters an input method or a dead key is still composing.
    pub(super) composing: Option<Range<usize>>,
    /// The column that the up and down arrows try to keep.
    column: Option<f32>,
    undo: Vec<(String, usize, usize)>,
    redo: Vec<(String, usize, usize)>,
    /// Whether the last change was typing that the next letter can join.
    typing_on: bool,
}

/// What a key press asks of the canvas.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Stay,
    Finish,
}

fn before(text: &str, at: usize) -> usize {
    text[..at]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(i, _)| i)
}

fn after(text: &str, at: usize) -> usize {
    text[at..]
        .graphemes(true)
        .next()
        .map_or(at, |g| at + g.len())
}

fn is_word(segment: &str) -> bool {
    segment.chars().any(char::is_alphanumeric)
}

fn word_before(text: &str, at: usize) -> usize {
    text[..at]
        .split_word_bound_indices()
        .rev()
        .find(|(_, s)| is_word(s))
        .map_or(0, |(i, _)| i)
}

fn word_after(text: &str, at: usize) -> usize {
    text[at..]
        .split_word_bound_indices()
        .find(|(_, s)| is_word(s))
        .map_or(text.len(), |(i, s)| at + i + s.len())
}

/// The last place the caret can stand on `line` and still be shown on it.
fn line_end(text: &str, lines: &[CaretLine], line: usize) -> usize {
    let end = lines[line].end();
    match lines.get(line + 1) {
        Some(next) if next.start() <= end => before(text, next.start()),
        _ => end,
    }
}

impl Typing {
    /// The whole text selected, so that typing replaces it.
    pub(super) fn all(text: &str) -> Typing {
        Typing {
            caret: text.len(),
            ..Typing::default()
        }
    }

    pub(super) fn at(offset: usize) -> Typing {
        Typing {
            caret: offset,
            anchor: offset,
            ..Typing::default()
        }
    }

    pub(super) fn selected(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    /// Keeps the positions inside a text that changed from outside.
    pub(super) fn fit(&mut self, text: &str) {
        let fit = |at: usize| {
            let mut at = at.min(text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        self.caret = fit(self.caret);
        self.anchor = fit(self.anchor);
        if let Some(range) = &self.composing
            && (range.end > text.len() || text.get(range.clone()).is_none())
        {
            self.composing = None;
        }
    }

    pub(super) fn move_to(&mut self, offset: usize, extend: bool) {
        self.caret = offset;
        if !extend {
            self.anchor = offset;
        }
        self.column = None;
        self.typing_on = false;
    }

    pub(super) fn select_word(&mut self, text: &str, offset: usize) {
        let word = text
            .split_word_bound_indices()
            .find(|(i, s)| offset < i + s.len())
            .or_else(|| text.split_word_bound_indices().next_back());
        if let Some((i, s)) = word {
            self.anchor = i;
            self.caret = i + s.len();
            self.typing_on = false;
        }
    }

    pub(super) fn select_paragraph(&mut self, text: &str, offset: usize) {
        self.anchor = text[..offset].rfind('\n').map_or(0, |i| i + 1);
        self.caret = text[offset..].find('\n').map_or(text.len(), |i| offset + i);
        self.typing_on = false;
    }

    fn remember(&mut self, text: &str) {
        self.undo.push((text.to_string(), self.caret, self.anchor));
        self.redo.clear();
    }

    fn replace(&mut self, text: &mut String, range: Range<usize>, with: &str) {
        text.replace_range(range.clone(), with);
        self.caret = range.start + with.len();
        self.anchor = self.caret;
        self.column = None;
    }

    /// Typed or pasted text takes the place of the selection.
    pub(super) fn insert(&mut self, text: &mut String, with: &str) {
        let with: String = with
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
            .filter(|c| *c == '\n' || !c.is_control())
            .collect();
        if with.is_empty() {
            return;
        }
        let range = self.selected();
        let letter = range.is_empty() && with.chars().all(|c| !c.is_whitespace());
        if !(letter && self.typing_on) {
            self.remember(text);
        }
        self.replace(text, range, &with);
        self.typing_on = with.chars().all(|c| !c.is_whitespace());
    }

    /// Removes the selection, or `from` the caret when nothing is selected.
    fn delete(&mut self, text: &mut String, from: usize) {
        let mut range = self.selected();
        if range.is_empty() {
            range = from.min(self.caret)..from.max(self.caret);
        }
        if range.is_empty() {
            return;
        }
        self.remember(text);
        self.replace(text, range, "");
        self.typing_on = false;
    }

    /// Removes the selection, for Cut.
    pub(super) fn remove_selection(&mut self, text: &mut String) {
        self.delete(text, self.caret);
    }

    /// Text an input method is still composing; it may change or vanish.
    pub(super) fn compose(&mut self, text: &mut String, preview: &str) {
        let range = match self.composing.take() {
            Some(range) => range,
            None if preview.is_empty() => return,
            None => {
                self.remember(text);
                self.selected()
            }
        };
        let start = range.start;
        self.replace(text, range, preview);
        if !preview.is_empty() {
            self.composing = Some(start..self.caret);
        }
        self.typing_on = false;
    }

    /// The input method's final answer.
    pub(super) fn commit(&mut self, text: &mut String, with: &str) {
        match self.composing.take() {
            Some(range) => {
                self.replace(text, range, with);
                self.typing_on = false;
            }
            None => self.insert(text, with),
        }
    }

    fn step_back(&mut self, text: &mut String, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some((old, caret, anchor)) = from.pop() else {
            return;
        };
        to.push((std::mem::replace(text, old), self.caret, self.anchor));
        self.caret = caret;
        self.anchor = anchor;
        self.column = None;
        self.typing_on = false;
    }

    /// A key press, with the habits of the platform: `mac` moves by word with
    /// Option and by line with Command.
    pub(super) fn key(
        &mut self,
        text: &mut String,
        key: Key,
        m: Modifiers,
        lines: &[CaretLine],
        mac: bool,
    ) -> Outcome {
        let by_word = if mac { m.alt } else { m.ctrl };
        let by_line = mac && m.mac_cmd;
        let extend = m.shift;
        let caret = self.caret;
        let line = line_of(lines, caret);
        let selected = self.selected();
        match key {
            Key::Escape => return Outcome::Finish,
            Key::Enter if m.command => return Outcome::Finish,
            Key::Enter => self.insert(text, "\n"),
            Key::Backspace => {
                let from = if by_line {
                    lines.get(line).map_or(0, CaretLine::start)
                } else if by_word {
                    word_before(text, caret)
                } else {
                    before(text, caret)
                };
                self.delete(text, from);
            }
            Key::Delete => {
                let from = if by_word {
                    word_after(text, caret)
                } else {
                    after(text, caret)
                };
                self.delete(text, from);
            }
            Key::ArrowLeft | Key::ArrowRight => {
                let right = key == Key::ArrowRight;
                let to = if by_line && !lines.is_empty() {
                    if right {
                        line_end(text, lines, line)
                    } else {
                        lines[line].start()
                    }
                } else if by_word {
                    if right {
                        word_after(text, caret)
                    } else {
                        word_before(text, caret)
                    }
                } else if !selected.is_empty() && !extend {
                    // An arrow drops the selection at that side of it.
                    if right { selected.end } else { selected.start }
                } else if right {
                    after(text, caret)
                } else {
                    before(text, caret)
                };
                self.move_to(to, extend);
            }
            Key::ArrowUp | Key::ArrowDown if !lines.is_empty() => {
                let down = key == Key::ArrowDown;
                if by_line {
                    self.move_to(if down { text.len() } else { 0 }, extend);
                    return Outcome::Stay;
                }
                let column = self.column.unwrap_or_else(|| lines[line].x(caret));
                let to = if down && line + 1 < lines.len() {
                    lines[line + 1]
                        .offset_at(column)
                        .min(line_end(text, lines, line + 1))
                } else if !down && line > 0 {
                    lines[line - 1]
                        .offset_at(column)
                        .min(line_end(text, lines, line - 1))
                } else if down {
                    text.len()
                } else {
                    0
                };
                self.move_to(to, extend);
                self.column = Some(column);
            }
            Key::Home | Key::End if !lines.is_empty() => {
                let end = key == Key::End;
                let to = if m.command {
                    if end { text.len() } else { 0 }
                } else if end {
                    line_end(text, lines, line)
                } else {
                    lines[line].start()
                };
                self.move_to(to, extend);
            }
            Key::A if m.command => {
                self.anchor = 0;
                self.caret = text.len();
                self.typing_on = false;
            }
            Key::Z if m.command => self.step_back(text, m.shift),
            Key::Y if m.command => self.step_back(text, true),
            _ => {}
        }
        Outcome::Stay
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Props, TextEngine};

    fn lines(text: &str, width: f32) -> Vec<CaretLine> {
        let props = Props {
            text: text.to_string(),
            ..Props::default()
        };
        TextEngine::bundled_only().caret_lines(&props, 100.0, width)
    }

    /// Ctrl on Windows and Linux.
    const CTRL: Modifiers = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };

    fn press(typing: &mut Typing, text: &mut String, key: Key, m: Modifiers) -> Outcome {
        let lines = lines(text, 4000.0);
        typing.key(text, key, m, &lines, false)
    }

    #[test]
    fn typing_replaces_the_selection_and_keeps_accents_whole() {
        let mut text = "Your text".to_string();
        let mut typing = Typing::all(&text);
        for letter in ["P", "r", "o", "m", "o", "ç", "ã", "o"] {
            typing.insert(&mut text, letter);
        }
        assert_eq!(text, "Promoção");
        press(&mut typing, &mut text, Key::ArrowLeft, Modifiers::NONE);
        press(&mut typing, &mut text, Key::Backspace, Modifiers::NONE);
        assert_eq!(text, "Promoço");
        // A letter followed by a combining accent goes in one stroke.
        text = "cafe\u{301}".to_string();
        typing = Typing::at(text.len());
        press(&mut typing, &mut text, Key::Backspace, Modifiers::NONE);
        assert_eq!(text, "caf");
    }

    #[test]
    fn a_dead_key_shows_the_accent_until_the_letter_lands() {
        let mut text = "Ol".to_string();
        let mut typing = Typing::at(2);
        typing.compose(&mut text, "´");
        assert_eq!(text, "Ol´");
        assert_eq!(typing.composing, Some(2..4));
        typing.compose(&mut text, "");
        typing.commit(&mut text, "á");
        assert_eq!(text, "Olá");
        assert_eq!(typing.caret, text.len());
        // An empty answer with nothing being composed leaves the text alone.
        let mut all = Typing::all(&text);
        all.compose(&mut text, "");
        all.commit(&mut text, "");
        assert_eq!(text, "Olá");
    }

    #[test]
    fn words_move_and_delete_together() {
        let mut text = "Café da manhã".to_string();
        let mut typing = Typing::at(text.len());
        press(&mut typing, &mut text, Key::ArrowLeft, CTRL);
        assert_eq!(&text[typing.caret..], "manhã");
        press(&mut typing, &mut text, Key::Backspace, CTRL);
        assert_eq!(text, "Café manhã");
        typing.select_word(&text, 1);
        assert_eq!(&text[typing.selected()], "Café");
    }

    #[test]
    fn up_and_down_keep_the_column() {
        let mut text = "abcdef\nx\nabcdef".to_string();
        let mut typing = Typing::at(5);
        press(&mut typing, &mut text, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(typing.caret, 8);
        press(&mut typing, &mut text, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(typing.caret, 14);
        press(&mut typing, &mut text, Key::Home, Modifiers::SHIFT);
        assert_eq!(typing.selected(), 9..14);
    }

    #[test]
    fn end_stays_on_a_wrapped_line() {
        let mut text = "uma frase que não cabe".to_string();
        let lines = lines(&text, 300.0);
        let mut typing = Typing::at(0);
        typing.key(&mut text, Key::End, Modifiers::NONE, &lines, false);
        assert_eq!(line_of(&lines, typing.caret), 0);
        assert!(typing.caret > 0);
    }

    #[test]
    fn undo_takes_back_a_word_and_redo_returns_it() {
        let mut text = String::new();
        let mut typing = Typing::at(0);
        for letter in ["o", "i", " ", "t", "u"] {
            typing.insert(&mut text, letter);
        }
        press(&mut typing, &mut text, Key::Z, CTRL);
        assert_eq!(text, "oi ");
        press(&mut typing, &mut text, Key::Z, CTRL);
        assert_eq!(text, "oi");
        press(&mut typing, &mut text, Key::Y, CTRL);
        assert_eq!(text, "oi ");
    }

    #[test]
    fn enter_adds_a_line_and_the_command_key_finishes() {
        let mut text = "a".to_string();
        let mut typing = Typing::at(1);
        assert_eq!(
            press(&mut typing, &mut text, Key::Enter, Modifiers::NONE),
            Outcome::Stay
        );
        assert_eq!(text, "a\n");
        assert_eq!(
            press(&mut typing, &mut text, Key::Enter, CTRL),
            Outcome::Finish
        );
        assert_eq!(text, "a\n");
    }
}
