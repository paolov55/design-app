//! The pen tool: anchors are collected here and become a layer when the path
//! is closed or finished.

use eframe::egui::{Modifiers, Pos2};
use tandem_core::vector_tools::Path;
use tandem_core::vector_tools::pen::{Pen, PenModifiers};
use tandem_core::{FormatId, Props};

use crate::editor::Editor;

use super::vector::{Gesture, drawn_props};
use super::*;

/// A path in progress, in the pixels of the format it started in.
pub(super) struct Drawing {
    pub(super) format: FormatId,
    pub(super) pen: Pen,
}

impl Canvas {
    pub(super) fn pen_modifiers(&self, m: Modifiers) -> PenModifiers {
        PenModifiers {
            constrain: m.shift,
            break_handle: m.alt,
            reposition: self.space_held,
        }
    }

    pub(super) fn pen_press(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let format = match &self.vector.drawing {
            Some(drawing) => drawing.format,
            None => {
                let Some((format, ..)) = self.format_at(&editor.doc, pos) else {
                    editor.say("Draw inside a format.");
                    return;
                };
                // A new path starts from a clean selection.
                editor.selection.clear();
                format
            }
        };
        editor.active = format;
        let at = self.point_in(&editor.doc, format, pos);
        let tolerance = f64::from(HANDLE_REACH / self.zoom);
        let m = self.pen_modifiers(modifiers);
        let drawing = self.vector.drawing.get_or_insert_with(|| Drawing {
            format,
            pen: Pen::new(),
        });
        drawing.pen.press(at, tolerance, m);
        self.vector.gesture = Gesture::Pen;
        self.drag = Drag::Vector;
    }

    pub(super) fn pen_drag(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let m = self.pen_modifiers(modifiers);
        let Some(format) = self.vector.drawing.as_ref().map(|d| d.format) else {
            return;
        };
        let at = self.point_in(&editor.doc, format, pos);
        if let Some(drawing) = &mut self.vector.drawing {
            drawing.pen.drag(at, m);
        }
    }

    pub(super) fn pen_release(&mut self, editor: &mut Editor) {
        let closed = self.vector.drawing.as_mut().and_then(|d| d.pen.release());
        if let Some(path) = closed {
            self.add_drawn(editor, &path);
        }
    }

    /// Ends the path in progress, keeping it if it has at least two anchors.
    pub(super) fn finish_pen(&mut self, editor: &mut Editor) {
        let finished = self.vector.drawing.as_mut().and_then(|d| d.pen.finish());
        match finished {
            Some(path) => self.add_drawn(editor, &path),
            None => self.vector.drawing = None,
        }
    }

    fn add_drawn(&mut self, editor: &mut Editor, path: &Path) {
        let Some(drawing) = self.vector.drawing.take() else {
            return;
        };
        let Some(size) = editor.doc.format(drawing.format).map(|f| f.size()) else {
            return;
        };
        editor.active = drawing.format;
        let closed = path.subpaths.iter().all(|s| s.closed);
        let props: Props = drawn_props(size, closed);
        editor.add_path(path, props);
    }
}
