//! The pen tool: anchors are collected here and become a layer when the path
//! is closed or finished. As in Illustrator, pressing an end of an open path
//! carries it on, and on the selected path a press on the line adds a point, on
//! a point removes it, and with Alt turns it from corner to smooth.

use eframe::egui::{self, Color32, Modifiers, Pos2, Stroke};
use tandem_core::vector_tools::edit::{self, AnchorRef, Hit, hit_test};
use tandem_core::vector_tools::pen::{Pen, PenModifiers};
use tandem_core::vector_tools::{Path, Point};
use tandem_core::{Command, FormatId, LayerId, Props};

use crate::editor::{Editor, Tool};

use super::vector::{Gesture, drawn_props};
use super::*;

/// A path in progress, in the pixels of the format it started in.
pub(super) struct Drawing {
    pub(super) format: FormatId,
    pub(super) pen: Pen,
    /// The open path being carried on.
    onto: Option<Continued>,
    /// Where the button went down, until the pointer leaves that spot and
    /// the press becomes a drag.
    held_at: Option<Pos2>,
}

#[derive(Clone, Copy)]
struct Continued {
    layer: LayerId,
    /// Which part of the path.
    part: usize,
    /// Taken up from its start, so drawn backwards.
    reversed: bool,
}

/// What a press of the pen would do to a path that is already there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PenHint {
    Continue(LayerId, AnchorRef),
    Remove(LayerId, AnchorRef),
    Add(LayerId, usize, usize, f64),
}

impl Canvas {
    pub(super) fn pen_modifiers(&self, m: Modifiers) -> PenModifiers {
        PenModifiers {
            constrain: m.shift,
            break_handle: m.alt,
            reposition: self.space_held,
        }
    }

    /// The path under the pointer that the pen would change rather than draw
    /// over: the selected one, or any open one at an end.
    pub(super) fn pen_hint(
        &self,
        editor: &mut Editor,
        format: FormatId,
        pos: Pos2,
    ) -> Option<PenHint> {
        let at = self.point_in(&editor.doc, format, pos);
        let tolerance = f64::from(HANDLE_REACH / self.zoom);
        let on = |editor: &Editor, id: LayerId, selected: bool| {
            let layer = editor.doc.layer(id)?;
            if layer.locked || !layer.props(format).visible {
                return None;
            }
            let path = editor.shown_path(id, format)?;
            match hit_test(&path, at, tolerance, &[])? {
                Hit::Anchor(r) => {
                    let part = &path.subpaths[r.subpath];
                    let n = part.anchors.len();
                    let end = r.anchor == 0 || r.anchor + 1 == n;
                    if end && !part.closed && n >= 2 {
                        Some(PenHint::Continue(id, r))
                    } else {
                        selected.then_some(PenHint::Remove(id, r))
                    }
                }
                Hit::Segment {
                    subpath,
                    segment,
                    t,
                    ..
                } => selected.then_some(PenHint::Add(id, subpath, segment, t)),
                Hit::Handle(..) | Hit::Fill => None,
            }
        };
        if let [id] = editor.selection[..]
            && let Some(hint) = on(editor, id, true)
        {
            return Some(hint);
        }
        let (x, y) = self.in_format(&editor.doc, format, pos);
        let id = editor.hit(format, x, y)?;
        on(editor, id, false)
    }

    /// Acts on a press over a path that is already there. False if the press
    /// should draw instead.
    fn pen_change(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        pos: Pos2,
        modifiers: Modifiers,
    ) -> bool {
        let Some(hint) = self.pen_hint(editor, format, pos) else {
            return false;
        };
        editor.active = format;
        let (PenHint::Continue(id, _) | PenHint::Remove(id, _) | PenHint::Add(id, ..)) = hint;
        let Some(mut path) = editor.shown_path(id, format) else {
            return false;
        };
        match hint {
            PenHint::Continue(_, r) | PenHint::Remove(_, r) if modifiers.alt => {
                editor.selection = vec![id];
                self.begin_convert(editor, format, id, path, r, pos);
                return true;
            }
            PenHint::Continue(_, r) => {
                let mut part = path.subpaths.swap_remove(r.subpath);
                let reversed = r.anchor == 0;
                if reversed {
                    part.reverse();
                }
                editor.selection = vec![id];
                self.vector.drawing = Some(Drawing {
                    format,
                    pen: Pen::resume(part),
                    held_at: None,
                    onto: Some(Continued {
                        layer: id,
                        part: r.subpath,
                        reversed,
                    }),
                });
                self.vector.gesture = Gesture::Pen;
                self.drag = Drag::Vector;
                return true;
            }
            PenHint::Remove(_, r) => {
                if edit::remove_anchor(&mut path, r, true).is_err() {
                    return false;
                }
            }
            PenHint::Add(_, part, segment, t) => {
                if edit::insert_anchor(&mut path, part, segment, t).is_err() {
                    return false;
                }
            }
        }
        if path.is_empty() {
            editor.delete_selected();
        } else {
            let path = editor.upright_path(id, format, path);
            editor.run_step([Command::SetOutline {
                id,
                path: Box::new(path),
            }]);
        }
        true
    }

    pub(super) fn pen_press(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let format = match &self.vector.drawing {
            Some(drawing) => drawing.format,
            None => {
                let Some((format, ..)) = self.format_at(&editor.doc, pos) else {
                    editor.say("Draw inside a format.");
                    return;
                };
                if self.pen_change(editor, format, pos, modifiers) {
                    return;
                }
                // A new path starts from a clean selection.
                editor.selection.clear();
                format
            }
        };
        editor.active = format;
        let at = self.point_in(&editor.doc, format, pos);
        let (at, guides) = self.pen_point(editor, format, at, modifiers);
        self.guides = guides;
        let tolerance = f64::from(HANDLE_REACH / self.zoom);
        let m = self.pen_modifiers(modifiers);
        let drawing = self.vector.drawing.get_or_insert_with(|| Drawing {
            format,
            pen: Pen::new(),
            onto: None,
            held_at: None,
        });
        drawing.pen.press(at, tolerance, m);
        drawing.held_at = Some(pos);
        self.vector.gesture = Gesture::Pen;
        self.drag = Drag::Vector;
    }

    /// Where a click at `at` puts a point: lined up with the other points of
    /// the path and with what is around, unless Ctrl or Shift is held.
    fn pen_point(
        &self,
        editor: &mut Editor,
        format: FormatId,
        at: Point,
        modifiers: Modifiers,
    ) -> (Point, Vec<Guide>) {
        let anchors: Vec<Point> = (self.vector.drawing.iter())
            .flat_map(|d| d.pen.anchors())
            .map(|a| a.pos)
            .collect();
        // A click meant to close the path stays on its first point.
        let near = f64::from(HANDLE_REACH / self.zoom);
        let closing = anchors.len() >= 2 && anchors[0].distance(at) <= near;
        if closing || !self.snapping || modifiers.command || modifiers.shift {
            return (at, Vec::new());
        }
        let (nudge, guides) = self.line_up(editor, format, &[at], &anchors, &[]);
        (at + nudge, guides)
    }

    /// Where the next click of the pen would go, before it is made.
    pub(super) fn pen_hover(
        &self,
        editor: &mut Editor,
        painter: &egui::Painter,
    ) -> Option<(Point, Vec<Guide>)> {
        if editor.tool != Tool::Pen || self.is_dragging() {
            return None;
        }
        let (pos, modifiers) = painter
            .ctx()
            .input(|i| (i.pointer.hover_pos(), i.modifiers));
        let pos = pos.filter(|p| painter.clip_rect().contains(*p))?;
        let format = match &self.vector.drawing {
            Some(drawing) => drawing.format,
            None => {
                let (format, ..) = self.format_at(&editor.doc, pos)?;
                // Over a path the click changes it instead.
                if self.pen_hint(editor, format, pos).is_some() {
                    return None;
                }
                format
            }
        };
        let at = self.point_in(&editor.doc, format, pos);
        Some(self.pen_point(editor, format, at, modifiers))
    }

    pub(super) fn pen_drag(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let m = self.pen_modifiers(modifiers);
        let Some(format) = self.vector.drawing.as_ref().map(|d| d.format) else {
            return;
        };
        let at = self.point_in(&editor.doc, format, pos);
        if let Some(drawing) = &mut self.vector.drawing {
            // A click that shakes a little still makes a corner.
            if drawing
                .held_at
                .is_some_and(|from| from.distance(pos) < DRAG_START)
            {
                return;
            }
            drawing.held_at = None;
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
        let Some(size) = editor.doc.format(drawing.format).map(|f| f.slide_size()) else {
            return;
        };
        editor.active = drawing.format;
        if let Some(onto) = drawing.onto {
            Self::carry_on(editor, drawing.format, onto, path);
            return;
        }
        let closed = path.subpaths.iter().all(|s| s.closed);
        let props: Props = drawn_props(size, closed);
        editor.add_path(path, props);
    }

    /// Puts the longer part back into the path it was taken from.
    fn carry_on(editor: &mut Editor, format: FormatId, onto: Continued, drawn: &Path) {
        let Some(mut path) = editor.shown_path(onto.layer, format) else {
            return;
        };
        let (Some(part), Some(mut longer)) = (
            path.subpaths.get_mut(onto.part),
            drawn.subpaths.first().cloned(),
        ) else {
            return;
        };
        // The line keeps its direction, so arrowheads stay at their ends.
        if onto.reversed && !longer.closed {
            longer.reverse();
        }
        if *part == longer {
            return;
        }
        *part = longer;
        let path = editor.upright_path(onto.layer, format, path);
        editor.run_step([Command::SetOutline {
            id: onto.layer,
            path: Box::new(path),
        }]);
        editor.selection = vec![onto.layer];
    }

    /// Whether the pen is at work on a path, which then stands in for the box
    /// round the selection.
    pub(super) fn pen_shows_path(&self, editor: &Editor, format: FormatId) -> bool {
        self.vector.drawing.is_some()
            || matches!(editor.selection[..], [id] if editor.shown_path(id, format).is_some())
    }

    /// The selected path and its points, so the pen can be aimed at them.
    pub(super) fn paint_pen_points(
        &self,
        painter: &egui::Painter,
        editor: &Editor,
        accent: Color32,
    ) {
        let [id] = editor.selection[..] else {
            return;
        };
        if editor.tool != Tool::Pen || self.vector.drawing.is_some() {
            return;
        }
        let format = editor.active;
        let visible = editor
            .doc
            .layer(id)
            .is_some_and(|l| !l.locked && l.props(format).visible);
        let Some(path) = visible.then(|| editor.shown_path(id, format)).flatten() else {
            return;
        };
        let Some(board) = self.board(&editor.doc, format) else {
            return;
        };
        self.paint_path(painter, board, &path, accent);
        for anchor in path.subpaths.iter().flat_map(|s| &s.anchors) {
            self.paint_anchor(painter, board, anchor.pos, false, accent);
        }
    }

    /// A ring round the point a press would act on: the start of the path being
    /// drawn, to close it, or a point of the selected path.
    pub(super) fn paint_pen_target(
        &self,
        painter: &egui::Painter,
        editor: &Editor,
        pos: Pos2,
        accent: Color32,
    ) {
        if editor.tool != Tool::Pen || self.is_dragging() {
            return;
        }
        let (format, points): (FormatId, Vec<Point>) =
            match (&self.vector.drawing, &editor.selection) {
                (Some(drawing), _) => {
                    let anchors = drawing.pen.anchors();
                    let first = anchors.first().filter(|_| anchors.len() >= 2);
                    (drawing.format, first.map(|a| a.pos).into_iter().collect())
                }
                (None, selection) => {
                    let format = editor.active;
                    let path = match selection[..] {
                        [id] => editor.shown_path(id, format),
                        _ => None,
                    };
                    let anchors = path.iter().flat_map(|p| &p.subpaths);
                    let points = anchors.flat_map(|s| &s.anchors).map(|a| a.pos).collect();
                    (format, points)
                }
            };
        let Some(board) = self.board(&editor.doc, format) else {
            return;
        };
        let under = points
            .iter()
            .map(|&p| self.point_on_screen(board, p))
            .find(|p| p.distance(pos) <= HANDLE_REACH);
        if let Some(at) = under {
            painter.circle_stroke(at, 8.0, Stroke::new(1.5, accent));
        }
    }
}
