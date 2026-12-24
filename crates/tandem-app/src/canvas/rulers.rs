//! Rulers, the guides pulled out of them, and the layout grid.
//!
//! Rulers measure the active format. A guide dragged in "All formats" shows in
//! every format, anchored to the nearest edge or the middle; one dragged in
//! "This format" stays in that format.

use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2,
};
use tandem_core::{Command, Document, FormatId, GuideId};

use crate::editor::{Editor, Tool};
use crate::theme;

use super::geometry::best_snap;
use super::{Canvas, DRAG_START, Drag, SNAP_REACH};

/// Width of a ruler, in screen points.
const RULER: f32 = 18.0;
/// How close to a guide a press takes hold of it.
const GRAB: f32 = 4.0;
const GRID_FILL: Color32 = Color32::from_rgba_premultiplied(20, 6, 13, 20);

pub(crate) struct GuideDrag {
    /// `None` for a guide being pulled out of a ruler.
    id: Option<GuideId>,
    vertical: bool,
    base: Box<Document>,
    start: Pos2,
    moved: bool,
}

/// The distance between ruler labels, in document pixels.
fn step(zoom: f32) -> f32 {
    [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0]
        .into_iter()
        .find(|s| s * zoom >= 56.0)
        .unwrap_or(2000.0)
}

impl Canvas {
    /// How much of the top of the canvas the ruler covers.
    pub(super) fn ruler_height(&self) -> f32 {
        if self.show_rulers { RULER } else { 0.0 }
    }

    /// The ruler under a screen position, as the direction of the guide it
    /// makes: the top ruler makes horizontal ones, the left one vertical ones.
    fn ruler_at(&self, pos: Pos2) -> Option<bool> {
        if !self.show_rulers || !self.area.contains(pos) {
            return None;
        }
        if pos.y < self.area.top() + RULER {
            Some(false)
        } else if pos.x < self.area.left() + RULER {
            Some(true)
        } else {
            None
        }
    }

    /// The guide under a screen position, and the format it is seen in.
    fn guide_at(&self, doc: &Document, pos: Pos2) -> Option<(GuideId, bool, FormatId)> {
        if !self.show_guides || self.lock_guides {
            return None;
        }
        let (format, ..) = self.format_at(doc, pos)?;
        let board = self.board(doc, format)?;
        let size = doc.format(format)?.size();
        doc.guides_in(format)
            .map(|g| {
                let at = g.position(size);
                let away = if g.vertical {
                    (self.to_screen(board.min + vec2(at, 0.0)).x - pos.x).abs()
                } else {
                    (self.to_screen(board.min + vec2(0.0, at)).y - pos.y).abs()
                };
                (away, g.id, g.vertical)
            })
            .filter(|(away, ..)| *away <= GRAB)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id, vertical)| (id, vertical, format))
    }

    /// Takes a press that belongs to a ruler or a guide. Handles of the
    /// selection come first.
    pub(super) fn begin_guide(&mut self, editor: &mut Editor, pos: Pos2) -> bool {
        let (id, vertical) = if let Some(vertical) = self.ruler_at(pos) {
            self.show_guides = true;
            (None, vertical)
        } else {
            if editor.tool != Tool::Move
                || self.space_held
                || self.handle_at(editor, pos).is_some()
                || self.many_handle_at(editor, pos).is_some()
                || self.rotate_zone(editor, pos).is_some()
            {
                return false;
            }
            let Some((id, vertical, format)) = self.guide_at(&editor.doc, pos) else {
                return false;
            };
            editor.active = format;
            (Some(id), vertical)
        };
        self.drag = Drag::Guide(Box::new(GuideDrag {
            id,
            vertical,
            base: Box::new(editor.doc.clone()),
            start: pos,
            moved: false,
        }));
        true
    }

    /// The position to put a guide at, on a nearby edge if there is one.
    fn guide_position(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        vertical: bool,
        pos: Pos2,
        snap: bool,
    ) -> Option<f32> {
        let (x, y) = self.in_format(&editor.doc, format, pos);
        let size = editor.doc.format(format)?.size();
        let (mut at, length) = if vertical { (x, size.0) } else { (y, size.1) };
        if snap {
            let (xs, ys) = self.content_lines(editor, format, &[]);
            let lines = if vertical { xs } else { ys };
            if let Some((adjust, _)) = best_snap(&[at], &lines, SNAP_REACH / self.zoom) {
                at += adjust;
            }
        }
        Some(at.round().clamp(0.0, length))
    }

    pub(super) fn update_guide(
        &mut self,
        editor: &mut Editor,
        drag: &mut GuideDrag,
        pos: Pos2,
        snap: bool,
    ) {
        if !drag.moved && (pos - drag.start).length() < DRAG_START {
            return;
        }
        drag.moved = true;
        editor.replace((*drag.base).clone());
        match drag.id {
            None => {
                if self.ruler_at(pos).is_some() {
                    return;
                }
                let Some((format, ..)) = self.format_at(&editor.doc, pos) else {
                    return;
                };
                editor.active = format;
                if let Some(at) = self.guide_position(editor, format, drag.vertical, pos, snap) {
                    editor.run(Command::AddGuide {
                        vertical: drag.vertical,
                        at,
                    });
                }
            }
            // Back onto a ruler throws the guide away.
            Some(id) if self.ruler_at(pos).is_some() => {
                editor.run(Command::RemoveGuide { id });
            }
            Some(id) => {
                let format = editor.active;
                if let Some(at) = self.guide_position(editor, format, drag.vertical, pos, snap) {
                    editor.run(Command::MoveGuide { id, at });
                }
            }
        }
    }

    pub(super) fn end_guide(&mut self, editor: &mut Editor, drag: &GuideDrag) {
        if editor.doc.guides == drag.base.guides {
            editor.cancel();
        }
    }

    pub(super) fn guide_cursor(&self, doc: &Document, pos: Pos2, tool: Tool) -> Option<CursorIcon> {
        let vertical = match &self.drag {
            Drag::Guide(drag) => drag.vertical,
            Drag::None => match self.ruler_at(pos) {
                Some(vertical) => vertical,
                None if tool == Tool::Move => self.guide_at(doc, pos)?.1,
                None => return None,
            },
            _ => return None,
        };
        Some(if vertical {
            CursorIcon::ResizeHorizontal
        } else {
            CursorIcon::ResizeVertical
        })
    }

    /// Guide and grid lines that moving edges can stick to.
    pub(super) fn ruled_lines(
        &self,
        editor: &Editor,
        format: FormatId,
        xs: &mut Vec<f32>,
        ys: &mut Vec<f32>,
    ) {
        let Some(size) = editor.doc.format(format).map(|f| f.size()) else {
            return;
        };
        if self.show_guides {
            for guide in editor.doc.guides_in(format) {
                let lines = if guide.vertical { &mut *xs } else { &mut *ys };
                lines.push(guide.position(size));
            }
        }
        if let Some(grid) = editor.doc.grid.filter(|_| self.show_grid) {
            let (columns, rows) = grid.tracks(size);
            xs.extend(columns.into_iter().flat_map(|(a, b)| [a, b]));
            ys.extend(rows.into_iter().flat_map(|(a, b)| [a, b]));
        }
    }

    pub(super) fn paint_guides(&self, painter: &egui::Painter, editor: &Editor) {
        for (format, board) in self.boards(&editor.doc) {
            let Some(size) = editor.doc.format(format).map(|f| f.size()) else {
                continue;
            };
            let at = |x: f32, y: f32| self.to_screen(board.min + vec2(x, y));
            if let Some(grid) = editor.doc.grid.filter(|_| self.show_grid) {
                let (columns, rows) = grid.tracks(size);
                let margin = grid.margin * tandem_core::adapt::unit(size);
                for (a, b) in columns {
                    let r = Rect::from_min_max(at(a, margin), at(b, size.1 - margin));
                    painter.rect_filled(r, 0.0, GRID_FILL);
                }
                for (a, b) in rows {
                    let r = Rect::from_min_max(at(margin, a), at(size.0 - margin, b));
                    painter.rect_filled(r, 0.0, GRID_FILL);
                }
                let inner =
                    Rect::from_min_max(at(margin, margin), at(size.0 - margin, size.1 - margin));
                if inner.is_positive() {
                    painter.rect_stroke(
                        inner,
                        0.0,
                        Stroke::new(1.0, theme::GUIDE.linear_multiply(0.5)),
                        StrokeKind::Middle,
                    );
                }
            }
            if !self.show_guides {
                continue;
            }
            for guide in editor.doc.guides_in(format) {
                let color = if guide.format.is_some() {
                    theme::LOCAL
                } else {
                    theme::SHARED
                };
                let p = guide.position(size);
                let line = if guide.vertical {
                    [at(p, 0.0), at(p, size.1)]
                } else {
                    [at(0.0, p), at(size.0, p)]
                };
                painter.add(Shape::line_segment(line, Stroke::new(1.0, color)));
            }
        }
    }

    pub(super) fn paint_rulers(&self, painter: &egui::Painter, editor: &Editor) {
        if !self.show_rulers {
            return;
        }
        let area = self.area;
        let top = Rect::from_min_size(area.min, vec2(area.width(), RULER));
        let left = Rect::from_min_size(area.min, vec2(RULER, area.height()));
        for strip in [top, left] {
            painter.rect_filled(strip, 0.0, theme::PANEL);
        }
        let Some(board) = self.board(&editor.doc, editor.active) else {
            return;
        };
        let origin = self.to_screen(board.min);
        let step = step(self.zoom);
        let minor = step / 5.0;
        let show_minor = minor * self.zoom >= 5.0;
        let tick = Stroke::new(1.0, theme::DIM.linear_multiply(0.6));
        let font = FontId::proportional(9.0);
        for vertical in [false, true] {
            // Along the top ruler positions are x, down the left one y.
            let (zero, from, to) = if vertical {
                (origin.y, area.top() + RULER, area.bottom())
            } else {
                (origin.x, area.left() + RULER, area.right())
            };
            let unit = if show_minor { minor } else { step };
            let first = ((from - zero) / self.zoom / unit).ceil() as i64;
            let last = ((to - zero) / self.zoom / unit).floor() as i64;
            for i in first..=last {
                let value = i as f32 * unit;
                let at = zero + value * self.zoom;
                let major = (value / step - (value / step).round()).abs() < 0.01;
                let long = if major { RULER } else { 4.0 };
                let line = if vertical {
                    [
                        pos2(area.left() + RULER - long, at),
                        pos2(area.left() + RULER, at),
                    ]
                } else {
                    [
                        pos2(at, area.top() + RULER - long),
                        pos2(at, area.top() + RULER),
                    ]
                };
                painter.line_segment(line, tick);
                if !major {
                    continue;
                }
                let label = format!("{:.0}", value);
                if vertical {
                    // Reads from the bottom up, as in other design software.
                    let galley = painter.layout_no_wrap(label, font.clone(), theme::DIM);
                    let pos = pos2(area.left() + 2.0, at + galley.size().x + 3.0);
                    painter.add(
                        egui::epaint::TextShape::new(pos, galley, theme::DIM)
                            .with_angle(-std::f32::consts::FRAC_PI_2),
                    );
                } else {
                    painter.text(
                        pos2(at + 3.0, area.top() + 1.0),
                        Align2::LEFT_TOP,
                        label,
                        font.clone(),
                        theme::DIM,
                    );
                }
            }
        }
        if let Some(p) = painter.ctx().input(|i| i.pointer.hover_pos())
            && area.contains(p)
        {
            let mark = Stroke::new(1.0, theme::GUIDE);
            painter.line_segment([pos2(p.x, area.top()), pos2(p.x, area.top() + RULER)], mark);
            painter.line_segment(
                [pos2(area.left(), p.y), pos2(area.left() + RULER, p.y)],
                mark,
            );
        }
        painter.rect_filled(
            Rect::from_min_size(area.min, vec2(RULER, RULER)),
            0.0,
            theme::PANEL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use tandem_core::{Scope, TextEngine};

    #[test]
    fn ruler_labels_never_crowd() {
        assert_eq!(step(1.0), 100.0);
        assert_eq!(step(0.25), 500.0);
        assert_eq!(step(8.0), 10.0);
    }

    #[test]
    fn guides_snap_and_are_skipped_when_hidden() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let feed = editor.active;
        editor.doc.add_guide(feed, Scope::All, true, 64.0);
        let mut canvas = Canvas::default();
        let (xs, _) = canvas.snap_lines(&mut editor, feed, &[]);
        assert!(xs.contains(&64.0));
        canvas.show_guides = false;
        let (xs, _) = canvas.snap_lines(&mut editor, feed, &[]);
        assert!(!xs.contains(&64.0));
    }
}
