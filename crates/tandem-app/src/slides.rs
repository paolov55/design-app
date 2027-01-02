//! Slides of a carousel: which one is being worked on, and adding, copying,
//! moving and deleting them.

use tandem_core::Command;
use tandem_core::carousel::{MAX_SLIDES, SLIDE_WIDTH};
use tandem_i18n::noop;

use crate::editor::Editor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlideStep {
    Add,
    Duplicate,
    Left,
    Right,
    Delete,
}

impl SlideStep {
    pub const ALL: [SlideStep; 5] = [
        SlideStep::Add,
        SlideStep::Duplicate,
        SlideStep::Left,
        SlideStep::Right,
        SlideStep::Delete,
    ];

    /// The name in menus, in English: it is translated where it is drawn.
    pub fn label(self) -> &'static str {
        match self {
            SlideStep::Add => noop("Add slide"),
            SlideStep::Duplicate => noop("Duplicate slide"),
            SlideStep::Left => noop("Move slide left"),
            SlideStep::Right => noop("Move slide right"),
            SlideStep::Delete => noop("Delete slide"),
        }
    }
}

impl Editor {
    /// How many slides the active format holds.
    pub fn slides(&self) -> u32 {
        self.doc.format(self.active).map_or(1, |f| f.slides())
    }

    /// The slide, counted from 0, being worked on in the active format: the
    /// selection's, or else the one last clicked.
    pub fn current_slide(&self) -> u32 {
        let slides = self.slides();
        let selected =
            (self.selection.iter()).find_map(|id| self.doc.slide_holding(self.active, *id));
        selected.unwrap_or(self.slide).min(slides - 1)
    }

    /// A click at `x` on the board of `format`.
    pub fn clicked_slide(&mut self, x: f32) {
        self.slide = (x / SLIDE_WIDTH as f32).max(0.0) as u32;
    }

    pub fn can_change_slide(&self, step: SlideStep) -> bool {
        let Some(format) = self.doc.format(self.active) else {
            return false;
        };
        if !format.can_hold_slides() {
            return false;
        }
        match step {
            SlideStep::Add | SlideStep::Duplicate => format.slides() < MAX_SLIDES,
            SlideStep::Left => self.current_slide() > 0,
            SlideStep::Right => self.current_slide() + 1 < format.slides(),
            SlideStep::Delete => format.slides() > 1,
        }
    }

    /// Changes the slides around the one being worked on, as one step.
    pub fn change_slide(&mut self, step: SlideStep) {
        if !self.can_change_slide(step) {
            return;
        }
        let at = self.current_slide();
        let (command, now) = match step {
            SlideStep::Add => (Command::AddSlide { at: Some(at + 1) }, at + 1),
            SlideStep::Duplicate => (Command::DuplicateSlide { index: at }, at + 1),
            SlideStep::Left => (
                Command::MoveSlide {
                    from: at,
                    to: at - 1,
                },
                at - 1,
            ),
            SlideStep::Right => (
                Command::MoveSlide {
                    from: at,
                    to: at + 1,
                },
                at + 1,
            ),
            SlideStep::Delete => (
                Command::RemoveSlide { index: at },
                at.min(self.slides().saturating_sub(2)),
            ),
        };
        self.commit();
        let made = self.run(command);
        self.commit();
        self.slide = now;
        match step {
            SlideStep::Add | SlideStep::Delete => {
                self.selection.clear();
                self.entered = None;
            }
            SlideStep::Duplicate => {
                self.selection = made;
                self.entered = None;
            }
            // The selection moves with its slide, or stays where it was.
            SlideStep::Left | SlideStep::Right => {
                if self.current_slide() != now {
                    self.selection.clear();
                    self.entered = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slides_are_added_after_the_one_being_worked_on() {
        let doc = tandem_core::Document::new_social();
        let mut editor = Editor::new(doc, Default::default());
        editor.active = editor.doc.formats[0].id;
        assert!(!editor.can_change_slide(SlideStep::Delete));
        editor.change_slide(SlideStep::Add);
        assert_eq!((editor.slides(), editor.current_slide()), (2, 1));
        editor.clicked_slide(20.0);
        editor.change_slide(SlideStep::Add);
        assert_eq!((editor.slides(), editor.current_slide()), (3, 1));
        editor.change_slide(SlideStep::Delete);
        assert_eq!((editor.slides(), editor.current_slide()), (2, 1));
        editor.undo();
        assert_eq!(editor.slides(), 3);
    }

    #[test]
    fn each_slide_change_is_one_step_that_undoes_and_redoes_exactly() {
        let doc = tandem_core::Document::new_social();
        let mut editor = Editor::new(doc, Default::default());
        editor.active = editor.doc.formats[0].id;
        let rect = tandem_core::Rect::new(100.0, 100.0, 200.0, 200.0);
        editor
            .add_layer(tandem_core::LayerKind::Rect, rect, Default::default())
            .unwrap();
        editor.commit();
        let start = editor.history_position();
        let mut states = vec![editor.doc.clone()];
        for step in [
            SlideStep::Add,
            SlideStep::Duplicate,
            SlideStep::Right,
            SlideStep::Left,
            SlideStep::Delete,
        ] {
            if step == SlideStep::Duplicate {
                editor.selection.clear();
                editor.clicked_slide(20.0);
            }
            editor.change_slide(step);
            assert_eq!(editor.history_position(), start + states.len(), "{step:?}");
            states.push(editor.doc.clone());
        }
        for state in states.iter().rev().skip(1) {
            editor.undo();
            assert!(editor.doc == *state);
        }
        for state in states.iter().skip(1) {
            editor.redo();
            assert!(editor.doc == *state);
        }
    }
}
