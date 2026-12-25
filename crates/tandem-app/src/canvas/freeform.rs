//! Moving the colours of a freeform gradient about with the Gradient tool: drag
//! a point, click inside the box for a new one, Alt-click one to remove it.

use eframe::egui::{self, Color32, Modifiers, Pos2, Stroke, vec2};
use tandem_core::{ColorPoint, FormatId, Freeform};

use super::Canvas;
use crate::editor::{Editor, box_point, box_unit};

/// How near a point, in screen points, a press takes hold of it.
const REACH: f32 = 9.0;

impl Canvas {
    /// Where the points of the selected freeform gradient are on screen.
    fn freeform_handles(&self, editor: &mut Editor, format: FormatId) -> Vec<(Pos2, ColorPoint)> {
        let filled = editor.freeform(format);
        let (Some(filled), Some(board)) = (filled, self.board(&editor.doc, format)) else {
            return Vec::new();
        };
        (filled.fill.points.iter())
            .map(|p| {
                let (x, y) = box_point(filled.rect, filled.rotation, (p.x, p.y));
                (self.to_screen(board.min + vec2(x, y)), *p)
            })
            .collect()
    }

    /// Takes hold of a point of the selected freeform gradient, adds one or
    /// removes one. Returns the point to drag, or `Some(None)` when the press
    /// is dealt with; None when it is not for a freeform gradient.
    pub(super) fn press_freeform(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        pos: Pos2,
        modifiers: Modifiers,
    ) -> Option<Option<usize>> {
        let filled = editor.freeform(format)?;
        editor.active = format;
        let handles = self.freeform_handles(editor, format);
        let held = (handles.iter())
            .map(|(at, _)| at.distance(pos))
            .enumerate()
            .filter(|(_, far)| *far <= REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        let mut fill = filled.fill;
        match held {
            Some(i) if modifiers.alt => {
                if fill.points.len() > 1 {
                    fill.points.remove(i);
                    editor.set_freeform(filled.id, fill);
                    editor.commit();
                }
                Some(None)
            }
            Some(i) => Some(Some(i)),
            None => {
                let (x, y) = self.in_format(&editor.doc, format, pos);
                let (x, y) = box_unit(filled.rect, filled.rotation, (x, y));
                let inside = (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y);
                if !inside || fill.points.len() >= Freeform::POINTS {
                    return Some(None);
                }
                // The colour already there, so that adding it changes little.
                let far = |p: &ColorPoint| (p.x - x).powi(2) + (p.y - y).powi(2);
                let near = fill.points.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
                let color = near.map(|p| p.color)?;
                fill.points.push(ColorPoint { x, y, color });
                let added = fill.points.len() - 1;
                editor.set_freeform(filled.id, fill);
                Some(Some(added))
            }
        }
    }

    pub(super) fn drag_freeform(
        &self,
        editor: &mut Editor,
        format: FormatId,
        index: usize,
        pos: Pos2,
    ) {
        let Some(filled) = editor.freeform(format) else {
            return;
        };
        let (x, y) = self.in_format(&editor.doc, format, pos);
        let (x, y) = box_unit(filled.rect, filled.rotation, (x, y));
        let mut fill = filled.fill;
        if let Some(p) = fill.points.get_mut(index) {
            (p.x, p.y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
            editor.set_freeform(filled.id, fill);
        }
    }

    pub(super) fn paint_freeform(
        &self,
        painter: &egui::Painter,
        editor: &mut Editor,
        accent: Color32,
    ) {
        let format = editor.active;
        for (at, point) in self.freeform_handles(editor, format) {
            let [r, g, b, a] = point.color.0;
            painter.circle(at, 7.0, Color32::WHITE, Stroke::new(1.5, accent));
            painter.circle_filled(at, 4.5, Color32::from_rgba_unmultiplied(r, g, b, a));
        }
    }
}
