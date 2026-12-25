//! Smart guides: alignment and equal spacing while moving or drawing, and
//! distances while Alt is held.
//!
//! Everything is measured inside the format being touched. In "All formats"
//! the others follow the move proportionally, as for any drag.

use eframe::egui::{self, Align2, FontId, Pos2, Stroke, pos2, vec2};
use tandem_core::vector_tools::{Point, kurbo::Vec2};
use tandem_core::{FormatId, LayerId, Rect as DocRect};

use crate::editor::{Editor, Tool};
use crate::theme;

use super::geometry::best_snap;
use super::{Canvas, Drag, Guide, SNAP_REACH};

/// A distance to show, between two points of one format.
pub(super) struct Measure {
    pub(super) format: FormatId,
    pub(super) from: (f32, f32),
    pub(super) to: (f32, f32),
}

/// A gap along one axis, drawn at `cross` on the other one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    from: f32,
    to: f32,
    cross: f32,
}

fn flipped(r: DocRect) -> DocRect {
    DocRect::new(r.y, r.x, r.h, r.w)
}

fn contains_all(outer: DocRect, inner: DocRect) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.right() >= inner.right()
        && outer.bottom() >= inner.bottom()
}

/// Where `moved` has to go along x for two gaps in its row to be equal, and
/// those gaps. Returns the smallest adjustment within `reach`.
fn equal_spacing(moved: DocRect, others: &[DocRect], reach: f32) -> Option<(f32, [Span; 2])> {
    let row: Vec<DocRect> = others
        .iter()
        .copied()
        .filter(|o| o.y < moved.bottom() && o.bottom() > moved.y && !contains_all(*o, moved))
        .collect();
    let cross = |a: DocRect, b: DocRect| {
        let low = a.y.max(b.y).max(moved.y);
        let high = a.bottom().min(b.bottom()).min(moved.bottom());
        if low < high {
            (low + high) / 2.0
        } else {
            moved.center().1
        }
    };
    let span = |from: f32, to: f32, cross: f32| Span { from, to, cross };
    let mut found: Option<(f32, [Span; 2])> = None;
    for a in &row {
        // The neighbour to the right of `a`, with clear space between them.
        let Some(b) = row
            .iter()
            .filter(|b| b.x > a.right())
            .min_by(|p, q| p.x.total_cmp(&q.x))
        else {
            continue;
        };
        let gap = b.x - a.right();
        let at = cross(*a, *b);
        let w = moved.w;
        let after = b.right() + gap;
        let before = a.x - gap - w;
        let between = a.right() + (gap - w) / 2.0;
        let places = [
            (
                after,
                [span(a.right(), b.x, at), span(b.right(), after, at)],
                true,
            ),
            (
                before,
                [span(before + w, a.x, at), span(a.right(), b.x, at)],
                true,
            ),
            (
                between,
                [span(a.right(), between, at), span(between + w, b.x, at)],
                gap > w,
            ),
        ];
        for (x, spans, fits) in places {
            let adjust = x - moved.x;
            let free = !row.iter().any(|o| o.x < x + w && o.right() > x);
            let closer = found.is_none_or(|(best, _)| adjust.abs() < best.abs());
            if fits && free && closer && adjust.abs() <= reach {
                found = Some((adjust, spans));
            }
        }
    }
    found
}

/// The gaps between `from` and `to`: to each side of a box around it, or
/// across the space that separates them.
fn distances(from: DocRect, to: DocRect) -> Vec<((f32, f32), (f32, f32))> {
    let (cx, cy) = from.center();
    let mut lines = Vec::new();
    if contains_all(to, from) {
        lines.extend([
            ((to.x, cy), (from.x, cy)),
            ((from.right(), cy), (to.right(), cy)),
            ((cx, to.y), (cx, from.y)),
            ((cx, from.bottom()), (cx, to.bottom())),
        ]);
    } else {
        if to.x >= from.right() {
            lines.push(((from.right(), cy), (to.x, cy)));
        } else if to.right() <= from.x {
            lines.push(((to.right(), cy), (from.x, cy)));
        } else {
            lines.push(((to.x.min(from.x), cy), (to.x.max(from.x), cy)));
        }
        if to.y >= from.bottom() {
            lines.push(((cx, from.bottom()), (cx, to.y)));
        } else if to.bottom() <= from.y {
            lines.push(((cx, to.bottom()), (cx, from.y)));
        } else {
            lines.push(((cx, to.y.min(from.y)), (cx, to.y.max(from.y))));
        }
    }
    lines.retain(|(a, b)| (b.0 - a.0).abs() + (b.1 - a.1).abs() >= 0.5);
    lines
}

impl Canvas {
    /// How far to nudge a box being moved so that it lines up or spaces evenly,
    /// and records what to draw. `axes` says which directions may move.
    pub(super) fn snap_move(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        moved: DocRect,
        skip: &[LayerId],
        axes: (bool, bool),
    ) -> (f32, f32) {
        let reach = SNAP_REACH / self.zoom;
        let (xs, ys) = self.snap_lines(editor, format, skip);
        let others = self.neighbours(editor, format, skip);
        let own_x = [moved.x, moved.center().0, moved.right()];
        let own_y = [moved.y, moved.center().1, moved.bottom()];
        let turned: Vec<DocRect> = others.iter().copied().map(flipped).collect();

        let mut result = [0.0, 0.0];
        let sides = [
            (
                axes.0,
                best_snap(&own_x, &xs, reach),
                equal_spacing(moved, &others, reach),
            ),
            (
                axes.1,
                best_snap(&own_y, &ys, reach),
                equal_spacing(flipped(moved), &turned, reach),
            ),
        ];
        for (axis, (free, line, space)) in sides.into_iter().enumerate() {
            if !free {
                continue;
            }
            // The closer of the two wins; both show when they agree.
            let adjust = match (line, space) {
                (Some((l, _)), Some((s, _))) if s.abs() < l.abs() => s,
                (Some((l, _)), _) => l,
                (None, Some((s, _))) => s,
                (None, None) => continue,
            };
            result[axis] = adjust;
            if let Some((l, at)) = line
                && (l - adjust).abs() < 0.5
            {
                self.guides.push(Guide {
                    format,
                    vertical: axis == 0,
                    at,
                });
            }
            if let Some((s, spans)) = space
                && (s - adjust).abs() < 0.5
            {
                for span in spans {
                    let (mut from, mut to) = ((span.from, span.cross), (span.to, span.cross));
                    if axis == 1 {
                        from = (from.1, from.0);
                        to = (to.1, to.0);
                    }
                    self.measures.push(Measure { format, from, to });
                }
            }
        }
        (result[0], result[1])
    }

    /// The boxes of the other visible layers, leaving out full backgrounds.
    fn neighbours(&self, editor: &mut Editor, format: FormatId, skip: &[LayerId]) -> Vec<DocRect> {
        let Some((w, h)) = editor.doc.format(format).map(|f| f.size()) else {
            return Vec::new();
        };
        let ids: Vec<LayerId> = editor
            .doc
            .layers
            .iter()
            .filter(|l| !skip.contains(&l.id) && l.props(format).visible)
            .map(|l| l.id)
            .collect();
        ids.into_iter()
            .filter_map(|id| editor.bounds(id, format))
            .filter(|r| r.w < w * 0.95 || r.h < h * 0.95)
            .collect()
    }

    /// The nudge that lines any of the `moving` points of a path up with the
    /// `fixed` ones, the format, its layers, guides or grid, and the lines to
    /// draw for it. All in pixels of the format.
    pub(super) fn line_up(
        &self,
        editor: &mut Editor,
        format: FormatId,
        moving: &[Point],
        fixed: &[Point],
        skip: &[LayerId],
    ) -> (Vec2, Vec<Guide>) {
        let reach = SNAP_REACH / self.zoom;
        let (mut xs, mut ys) = self.snap_lines(editor, format, skip);
        xs.extend(fixed.iter().map(|p| p.x as f32));
        ys.extend(fixed.iter().map(|p| p.y as f32));
        let own_x: Vec<f32> = moving.iter().map(|p| p.x as f32).collect();
        let own_y: Vec<f32> = moving.iter().map(|p| p.y as f32).collect();
        let mut nudge = Vec2::ZERO;
        let mut guides = Vec::new();
        for (vertical, own, lines) in [(true, own_x, xs), (false, own_y, ys)] {
            if let Some((adjust, at)) = best_snap(&own, &lines, reach) {
                if vertical {
                    nudge.x = f64::from(adjust);
                } else {
                    nudge.y = f64::from(adjust);
                }
                guides.push(Guide {
                    format,
                    vertical,
                    at,
                });
            }
        }
        (nudge, guides)
    }

    /// A screen position pulled onto the nearest alignment lines of a format.
    pub(super) fn snap_point(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        screen: Pos2,
    ) -> Pos2 {
        let Some(board) = self.board(&editor.doc, format) else {
            return screen;
        };
        let (x, y) = self.in_format(&editor.doc, format, screen);
        let reach = SNAP_REACH / self.zoom;
        let (xs, ys) = self.snap_lines(editor, format, &[]);
        let mut at = (x, y);
        if let Some((adjust, line)) = best_snap(&[x], &xs, reach) {
            at.0 += adjust;
            self.guides.push(Guide {
                format,
                vertical: true,
                at: line,
            });
        }
        if let Some((adjust, line)) = best_snap(&[y], &ys, reach) {
            at.1 += adjust;
            self.guides.push(Guide {
                format,
                vertical: false,
                at: line,
            });
        }
        self.to_screen(board.min + vec2(at.0, at.1))
    }

    /// Draws equal gaps while dragging, and distances from the selection while
    /// Alt is held over the layer or format to measure to.
    pub(super) fn paint_measures(
        &self,
        painter: &egui::Painter,
        response: &egui::Response,
        editor: &mut Editor,
    ) {
        for m in &self.measures {
            self.paint_measure(painter, editor, m);
        }
        let (alt, hover) = painter
            .ctx()
            .input(|i| (i.modifiers.alt, i.pointer.hover_pos()));
        let idle = matches!(self.drag, Drag::None) && editor.tool == Tool::Move;
        let Some(hover) = hover.filter(|_| alt && idle && response.contains_pointer()) else {
            return;
        };
        let Some((format, x, y)) = self.format_at(&editor.doc, hover) else {
            return;
        };
        if format != editor.active {
            return;
        }
        let Some(from) = editor.selection_bounds(format) else {
            return;
        };
        let under = editor
            .hit(format, x, y)
            .filter(|id| !editor.selection.contains(id))
            .and_then(|id| editor.bounds(id, format));
        let to = match (under, editor.doc.format(format)) {
            (Some(r), _) => r,
            (None, Some(f)) => DocRect::new(0.0, 0.0, f.width as f32, f.height as f32),
            (None, None) => return,
        };
        for (from, to) in distances(from, to) {
            self.paint_measure(painter, editor, &Measure { format, from, to });
        }
    }

    fn paint_measure(&self, painter: &egui::Painter, editor: &Editor, m: &Measure) {
        let Some(board) = self.board(&editor.doc, m.format) else {
            return;
        };
        let a = self.to_screen(board.min + vec2(m.from.0, m.from.1));
        let b = self.to_screen(board.min + vec2(m.to.0, m.to.1));
        let stroke = Stroke::new(1.0, theme::GUIDE);
        painter.line_segment([a, b], stroke);
        let level = (a.y - b.y).abs() < (a.x - b.x).abs();
        let tick = if level {
            vec2(0.0, 4.0)
        } else {
            vec2(4.0, 0.0)
        };
        for end in [a, b] {
            painter.line_segment([end - tick, end + tick], stroke);
        }
        let middle = pos2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        let (at, anchor) = if level {
            (middle - vec2(0.0, 4.0), Align2::CENTER_BOTTOM)
        } else {
            (middle + vec2(6.0, 0.0), Align2::LEFT_CENTER)
        };
        let length = (m.to.0 - m.from.0).hypot(m.to.1 - m.from.1);
        let text = painter.layout_no_wrap(
            format!("{length:.0}"),
            FontId::proportional(11.0),
            egui::Color32::WHITE,
        );
        let area = anchor.anchor_size(at, text.size()).expand2(vec2(3.0, 1.0));
        painter.rect_filled(area, 3.0, theme::GUIDE);
        painter.galley(area.min + vec2(3.0, 1.0), text, egui::Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f32) -> DocRect {
        DocRect::new(x, 0.0, 100.0, 100.0)
    }

    #[test]
    fn a_third_box_continues_the_rhythm_on_either_side() {
        let others = [square(200.0), square(340.0)];
        let (adjust, spans) = equal_spacing(square(483.0), &others, 6.0).unwrap();
        assert_eq!(adjust, -3.0);
        assert_eq!((spans[0].from, spans[0].to), (300.0, 340.0));
        assert_eq!((spans[1].from, spans[1].to), (440.0, 480.0));
        let (adjust, _) = equal_spacing(square(58.0), &others, 6.0).unwrap();
        assert_eq!(adjust, 2.0);
        assert!(equal_spacing(square(520.0), &others, 6.0).is_none());
    }

    #[test]
    fn a_box_centres_between_two_others() {
        let others = [square(0.0), square(500.0)];
        let (adjust, spans) = equal_spacing(square(254.0), &others, 6.0).unwrap();
        assert_eq!(adjust, -4.0);
        assert_eq!(spans[0].to - spans[0].from, spans[1].to - spans[1].from);
    }

    #[test]
    fn spacing_ignores_other_rows_and_backgrounds() {
        let below = DocRect::new(200.0, 300.0, 100.0, 100.0);
        let back = DocRect::new(-50.0, -50.0, 2000.0, 500.0);
        assert!(equal_spacing(square(483.0), &[below, back, square(340.0)], 6.0).is_none());
    }

    #[test]
    fn distances_go_to_each_side_or_across_the_gap() {
        let inside = distances(square(100.0), DocRect::new(0.0, -20.0, 1000.0, 1000.0));
        assert_eq!(inside.len(), 4);
        assert_eq!(inside[0], ((0.0, 50.0), (100.0, 50.0)));
        let apart = distances(square(0.0), DocRect::new(160.0, 0.0, 100.0, 100.0));
        assert_eq!(apart, vec![((100.0, 50.0), (160.0, 50.0))]);
    }
}
