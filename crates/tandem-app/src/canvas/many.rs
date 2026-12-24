//! Handles around several selected layers, or a group, that resize them as one.

use eframe::egui::{self, Color32, Modifiers, Pos2, Stroke, StrokeKind, vec2};
use tandem_core::{Command, Document, FormatId, LayerId, LayerKind, Rect as DocRect};

use crate::editor::{Editor, Tool};

use super::geometry::resized;
use super::{Canvas, Drag, HANDLE_REACH};

pub(crate) struct ManyDrag {
    pub(super) handle: (i8, i8),
    start: Pos2,
    base: Box<Document>,
    ids: Vec<LayerId>,
    format: FormatId,
    bounds: DocRect,
}

/// The fractions of the box that stay put while `handle` is dragged.
fn anchor((hx, hy): (i8, i8), from_center: bool) -> (f32, f32) {
    let fixed = |dir: i8| {
        if from_center {
            0.5
        } else {
            match dir {
                -1 => 1.0,
                1 => 0.0,
                _ => 0.5,
            }
        }
    };
    (fixed(hx), fixed(hy))
}

impl Canvas {
    /// The layers that resize together and the box around them, in the active
    /// format. Needs two or more that are unlocked and showing.
    fn many(&self, editor: &mut Editor) -> Option<(Vec<LayerId>, DocRect)> {
        if editor.tool != Tool::Move || editor.selection.len() < 2 {
            return None;
        }
        let format = editor.active;
        let ids: Vec<LayerId> = editor
            .selection
            .iter()
            .copied()
            .filter(|id| {
                editor
                    .doc
                    .layer(*id)
                    .is_some_and(|l| !l.locked && l.props(format).visible)
            })
            .collect();
        if ids.len() < 2 {
            return None;
        }
        let bounds = ids
            .iter()
            .filter_map(|id| editor.bounds(*id, format))
            .reduce(|a, b| a.union(&b))?;
        Some((ids, bounds))
    }

    pub(super) fn many_handle_at(&self, editor: &mut Editor, pos: Pos2) -> Option<(i8, i8)> {
        let (_, bounds) = self.many(editor)?;
        let board = self.board(&editor.doc, editor.active)?;
        Self::handle_points(self.screen_rect(board, bounds), 0.0, LayerKind::Rect)
            .map(|(h, p)| (h, p.distance(pos)))
            .filter(|(_, d)| *d <= HANDLE_REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    }

    pub(super) fn begin_many(&mut self, editor: &mut Editor, pos: Pos2) -> bool {
        let Some(handle) = self.many_handle_at(editor, pos) else {
            return false;
        };
        let Some((ids, bounds)) = self.many(editor) else {
            return false;
        };
        self.drag = Drag::ResizeMany(Box::new(ManyDrag {
            handle,
            start: pos,
            base: Box::new(editor.doc.clone()),
            ids,
            format: editor.active,
            bounds,
        }));
        true
    }

    pub(super) fn update_many(
        &mut self,
        editor: &mut Editor,
        drag: &ManyDrag,
        pos: Pos2,
        modifiers: Modifiers,
    ) {
        if (pos - drag.start).length() < 1.0 {
            return;
        }
        editor.replace((*drag.base).clone());
        editor.active = drag.format;
        let delta = ((pos - drag.start) / self.zoom).round();
        // Corners keep the proportions unless Shift is held.
        let corner = drag.handle.0 != 0 && drag.handle.1 != 0;
        let keep = corner && !modifiers.shift;
        let old = drag.bounds;
        let new = resized(old, drag.handle, delta, keep, modifiers.alt);
        editor.run(Command::Scale {
            ids: drag.ids.clone(),
            anchor: anchor(drag.handle, modifiers.alt),
            factor: (new.w / old.w.max(1.0), new.h / old.h.max(1.0)),
        });
    }

    pub(super) fn paint_many(&self, painter: &egui::Painter, editor: &mut Editor, accent: Color32) {
        if self.is_editing_text() {
            return;
        }
        let Some((_, bounds)) = self.many(editor) else {
            return;
        };
        let Some(board) = self.board(&editor.doc, editor.active) else {
            return;
        };
        let screen = self.screen_rect(board, bounds);
        painter.rect_stroke(screen, 0.0, Stroke::new(1.0, accent), StrokeKind::Middle);
        for (_, p) in Self::handle_points(screen, 0.0, LayerKind::Rect) {
            let square = egui::Rect::from_center_size(p, vec2(8.0, 8.0));
            painter.rect_filled(square, 1.0, Color32::WHITE);
            painter.rect_stroke(square, 1.0, Stroke::new(1.0, accent), StrokeKind::Middle);
        }
    }
}
