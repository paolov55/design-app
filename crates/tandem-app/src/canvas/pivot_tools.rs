//! The Rotate, Scale and Reflect tools, as in Illustrator: drag to turn or
//! resize the selection about a centre, or to set the line it is mirrored
//! across; click to put the centre somewhere else, hold Alt
//! to work on a copy. Shift keeps turns to steps of 15 degrees and keeps
//! proportions while scaling. Ctrl+D repeats the change on a copy, so a ring
//! of shapes, or a row that shrinks, takes one drag and a few key presses.

use eframe::egui::{self, Color32, Modifiers, Pos2, Stroke, vec2};
use tandem_core::{Command, FormatId, LayerId, wrap_degrees};

use crate::editor::Editor;

use super::*;

/// A pointer that moved less than this was a click.
const CLICK: f32 = 4.0;

/// A centre that was clicked, in the pixels of its format. It
/// holds while the same layers, or copies of them, stay selected.
pub(super) struct Pivot {
    format: FormatId,
    at: (f32, f32),
    of: Vec<LayerId>,
}

/// Which of the tools a drag belongs to.
#[derive(Clone, Copy, PartialEq)]
enum Change {
    Turn,
    Scale,
    Reflect,
}

/// Whether `tool` works about a centre.
fn has_pivot(tool: Tool) -> bool {
    matches!(tool, Tool::Rotate | Tool::Scale | Tool::Reflect)
}

/// A drag of one of the tools.
pub(crate) struct Turning {
    format: FormatId,
    pivot: (f32, f32),
    press: Pos2,
    /// From the pivot to where the pointer was pressed, in format pixels.
    from: (f32, f32),
    change: Change,
    originals: Vec<LayerId>,
    /// The copies in the preview, while Alt is held.
    copies: Vec<LayerId>,
    moved: bool,
    pub(super) degrees: f32,
    factors: (f32, f32),
}

impl Canvas {
    /// The centre the selection turns about in the active format.
    fn pivot(&self, editor: &mut Editor) -> Option<(f32, f32)> {
        match &self.pivot {
            Some(p) if p.format == editor.active && p.of == editor.selection => Some(p.at),
            _ => editor.selection_bounds(editor.active).map(|r| r.center()),
        }
    }

    pub(super) fn begin_turn(
        &mut self,
        editor: &mut Editor,
        pos: Pos2,
        under: Option<(FormatId, f32, f32)>,
    ) {
        if let Some((format, x, y)) = under {
            editor.active = format;
            // With nothing selected, a click picks what to turn.
            if editor.selection.is_empty() {
                if let Some(id) = editor.hit(format, x, y) {
                    editor.selection = vec![id];
                }
                return;
            }
        }
        let originals = editor.selected_objects().concat();
        if originals.is_empty() {
            editor.say("Select something to transform first.");
            return;
        }
        editor.commit();
        editor.selection = originals.clone();
        let format = editor.active;
        let Some(pivot) = self.pivot(editor) else {
            return;
        };
        let at = self.point_in(&editor.doc, format, pos);
        let at = (at.x as f32, at.y as f32);
        self.drag = Drag::Turn(Box::new(Turning {
            format,
            pivot,
            press: pos,
            from: (at.0 - pivot.0, at.1 - pivot.1),
            change: match editor.tool {
                Tool::Scale => Change::Scale,
                Tool::Reflect => Change::Reflect,
                _ => Change::Turn,
            },
            originals,
            copies: Vec::new(),
            moved: false,
            degrees: 0.0,
            factors: (1.0, 1.0),
        }));
    }

    pub(super) fn update_turn(
        &self,
        editor: &mut Editor,
        turning: &mut Turning,
        pos: Pos2,
        modifiers: Modifiers,
    ) {
        if !turning.moved && pos.distance(turning.press) < CLICK {
            return;
        }
        turning.moved = true;
        let at = self.point_in(&editor.doc, turning.format, pos);
        let from = turning.from;
        let to = (at.x as f32 - turning.pivot.0, at.y as f32 - turning.pivot.1);
        let angle = |v: (f32, f32)| v.1.atan2(v.0).to_degrees();
        let snap = |degrees: f32, step: f32| {
            if modifiers.shift {
                (degrees / step).round() * step
            } else {
                degrees
            }
        };
        match turning.change {
            Change::Turn => turning.degrees = wrap_degrees(snap(angle(to) - angle(from), 15.0)),
            // The line runs from the centre to the pointer.
            Change::Reflect => {
                let mut degrees = snap(angle(to), 45.0);
                // A hand meaning an upright or level line is a touch off.
                let square = (degrees / 90.0).round() * 90.0;
                if self.snapping && (degrees - square).abs() < 1.5 {
                    degrees = square;
                }
                turning.degrees = wrap_degrees(degrees);
            }
            Change::Scale => {
                // Too near the centre line to say how much that side should grow.
                let near = HANDLE_REACH / self.zoom;
                turning.factors = factors(from, to, near, modifiers.shift);
            }
        }

        // The preview starts over from the untouched design each time.
        editor.cancel();
        editor.selection = turning.originals.clone();
        turning.copies.clear();
        if modifiers.alt {
            let ids = editor.in_stack_order(&turning.originals);
            turning.copies = editor.run(Command::Duplicate { ids, offset: 0.0 });
            editor.selection = turning.copies.clone();
        }
        let ids = editor.selection.clone();
        match turning.change {
            Change::Turn => editor.turn_layers(&ids, turning.pivot, turning.degrees),
            Change::Reflect => editor.reflect_layers(&ids, turning.pivot, turning.degrees),
            Change::Scale => {
                if turning.factors != (1.0, 1.0)
                    && let Some(around) = editor.selection_bounds(turning.format)
                {
                    // The centre as a fraction of the box, which other formats share.
                    let anchor = (
                        (turning.pivot.0 - around.x) / around.w.max(1.0),
                        (turning.pivot.1 - around.y) / around.h.max(1.0),
                    );
                    editor.run(Command::Scale {
                        ids,
                        anchor,
                        factor: turning.factors,
                    });
                }
            }
        }
    }

    pub(super) fn end_turn(&mut self, editor: &mut Editor, turning: Turning) {
        if turning.moved {
            editor.commit();
            if !turning.copies.is_empty() && turning.change != Change::Reflect {
                let sources = editor.in_stack_order(&turning.originals);
                editor.remember_copies(sources, turning.copies);
            }
        }
        // A click puts the centre there; a drag keeps it for the next one.
        let at = if turning.moved {
            turning.pivot
        } else {
            self.snapped_pivot(editor, turning.format, turning.press)
        };
        self.pivot = Some(Pivot {
            format: turning.format,
            at,
            of: editor.selection.clone(),
        });
    }

    /// The clicked point, pulled onto the middle of the format or of a layer
    /// when it is close to one.
    fn snapped_pivot(&self, editor: &mut Editor, format: FormatId, pos: Pos2) -> (f32, f32) {
        let at = self.point_in(&editor.doc, format, pos);
        let at = pos2(at.x as f32, at.y as f32);
        if !self.snapping {
            return (at.x, at.y);
        }
        let middle = editor.doc.format(format).map(|f| {
            let (w, h) = f.size();
            (w / 2.0, h / 2.0)
        });
        let layers: Vec<LayerId> = editor
            .doc
            .layers
            .iter()
            .filter(|l| l.props(format).visible)
            .map(|l| l.id)
            .collect();
        let centres: Vec<(f32, f32)> = layers
            .into_iter()
            .filter_map(|id| editor.rect(id, format).map(|r| r.center()))
            .collect();
        let reach = HANDLE_REACH / self.zoom;
        middle
            .into_iter()
            .chain(centres)
            .map(|c| (c, at.distance(pos2(c.0, c.1))))
            .filter(|(_, d)| *d <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or((at.x, at.y), |(c, _)| c)
    }

    /// The centre mark, and the angle while turning.
    pub(super) fn paint_pivot(
        &mut self,
        painter: &egui::Painter,
        editor: &mut Editor,
        accent: Color32,
    ) {
        if !has_pivot(editor.tool) || editor.selection.is_empty() {
            return;
        }
        // Repeating a turned copy keeps the centre with the newest one.
        if let Some(pivot) = &mut self.pivot
            && editor.selection_copies(&pivot.of)
        {
            pivot.of = editor.selection.clone();
        }
        let turning = match &self.drag {
            Drag::Turn(turning) => Some(turning),
            _ => None,
        };
        let Some(pivot) = turning.map(|t| t.pivot).or_else(|| self.pivot(editor)) else {
            return;
        };
        let Some(board) = self.board(&editor.doc, editor.active) else {
            return;
        };
        let at = self.to_screen(board.min + vec2(pivot.0, pivot.1));
        let line = Stroke::new(1.5, accent);
        // The line being mirrored across, over the whole format.
        if let Some(turning) = turning.filter(|t| t.moved && t.change == Change::Reflect) {
            let (sin, cos) = turning.degrees.to_radians().sin_cos();
            let along = vec2(cos, sin) * board.width().hypot(board.height()) * self.zoom;
            let dashes = egui::Shape::dashed_line(&[at - along, at + along], line, 8.0, 6.0);
            painter.extend(dashes);
        }
        painter.circle(at, 4.0, Color32::WHITE, line);
        for arm in [vec2(9.0, 0.0), vec2(0.0, 9.0)] {
            painter.line_segment([at - arm, at - arm * 0.5], line);
            painter.line_segment([at + arm * 0.5, at + arm], line);
        }
        if let Some(turning) = turning.filter(|t| t.moved)
            && let Some(pos) = painter.ctx().input(|i| i.pointer.interact_pos())
        {
            let (x, y) = turning.factors;
            let text = if turning.change != Change::Scale {
                format!("{:.1}\u{b0}", turning.degrees)
            } else if x == y {
                format!("{:.0}%", x * 100.0)
            } else {
                format!("{:.0}% \u{d7} {:.0}%", x * 100.0, y * 100.0)
            };
            let galley =
                painter.layout_no_wrap(text, crate::theme::semibold(12.0), crate::theme::ON_ACCENT);
            let label = egui::Rect::from_min_size(pos + vec2(14.0, 14.0), galley.size());
            painter.rect_filled(label.expand(4.0), 4.0, accent);
            painter.galley(label.min, galley, crate::theme::ON_ACCENT);
        }
    }
}

/// How much each side grows when the pointer goes from `from` to `to`, both
/// measured from the centre. A side the drag started `near` the centre line of
/// is left alone, unless `even` keeps the proportions.
fn factors(from: (f32, f32), to: (f32, f32), near: f32, even: bool) -> (f32, f32) {
    let clamp = |f: f32| f.abs().clamp(0.01, 100.0);
    if even {
        let f = clamp(to.0.hypot(to.1) / from.0.hypot(from.1).max(1.0));
        return (f, f);
    }
    let side = |from: f32, to: f32| {
        if from.abs() <= near {
            1.0
        } else {
            clamp(to / from)
        }
    };
    (side(from.0, to.0), side(from.1, to.1))
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;
    use crate::editor::Tool;
    use eframe::egui::Event;
    use tandem_core::{LayerKind, Props, Rect};

    fn centre(w: &mut Window, index: usize) -> (f32, f32) {
        let id = w.editor.doc.layers[index].id;
        let format = w.editor.active;
        w.editor.rect(id, format).unwrap().center()
    }

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 2.0 && (a.1 - b.1).abs() < 2.0
    }

    /// A square 300 to the right of the middle of the feed, and a window with
    /// the centre of rotation clicked at that middle.
    fn ring() -> (Window, (f32, f32)) {
        let mut w = Window::new(Tool::Rotate);
        let (width, height) = w.editor.doc.formats[0].size();
        let middle = (width / 2.0, height / 2.0);
        let square = Rect::new(middle.0 + 260.0, middle.1 - 40.0, 80.0, 80.0);
        w.editor
            .add_layer(LayerKind::Rect, square, Props::default());
        w.editor.commit();
        w.drag(middle, middle);
        (w, middle)
    }

    #[test]
    fn a_drag_scales_about_the_clicked_centre() {
        let (mut w, (x, y)) = ring();
        w.editor.tool = Tool::Scale;
        w.drag((x + 300.0, y + 100.0), (x + 600.0, y + 100.0));
        let id = w.editor.doc.layers[0].id;
        let rect = w.editor.rect(id, w.editor.active).unwrap();
        // Twice as wide and twice as far out, and no taller.
        assert!(close((rect.w, rect.h), (160.0, 80.0)), "{rect:?}");
        assert!(close(rect.center(), (x + 600.0, y)), "{rect:?}");
    }

    #[test]
    fn repeating_a_scaled_copy_goes_on_shrinking() {
        let (mut w, (x, y)) = ring();
        w.editor.tool = Tool::Scale;
        w.frame(vec![Event::ModifiersChanged(Modifiers {
            alt: true,
            shift: true,
            ..Modifiers::NONE
        })]);
        w.drag((x + 300.0, y), (x + 150.0, y));
        w.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        w.editor.duplicate();
        let id = w.editor.selection[0];
        let rect = w.editor.rect(id, w.editor.active).unwrap();
        assert!(close((rect.w, rect.h), (20.0, 20.0)), "{rect:?}");
        assert!(close(rect.center(), (x + 75.0, y)), "{rect:?}");
    }

    #[test]
    fn flat_lines_close_in_on_the_centre() {
        let mut w = Window::new(Tool::Line);
        w.drag((200.0, 200.0), (600.0, 200.0));
        w.editor.tool = Tool::Scale;
        w.drag((400.0, 1000.0), (400.0, 1000.0));
        w.frame(vec![Event::ModifiersChanged(Modifiers {
            alt: true,
            shift: true,
            ..Modifiers::NONE
        })]);
        w.drag((400.0, 200.0), (400.0, 600.0));
        w.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        w.editor.duplicate();
        // Each copy is half as far from the centre as the one before.
        assert!(close(centre(&mut w, 1), (400.0, 600.0)));
        assert!(close(centre(&mut w, 2), (400.0, 800.0)));
    }

    #[test]
    fn a_drag_mirrors_across_the_line_it_sets() {
        let (mut w, (x, y)) = ring();
        w.editor.tool = Tool::Reflect;
        // An upright line through the centre, leaving a copy behind.
        w.frame(vec![Event::ModifiersChanged(Modifiers::ALT)]);
        w.drag((x, y - 200.0), (x, y - 300.0));
        w.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        assert_eq!(w.editor.doc.layers.len(), 2);
        assert!(close(centre(&mut w, 0), (x + 300.0, y)));
        assert!(close(centre(&mut w, 1), (x - 300.0, y)));
        let id = w.editor.doc.layers[1].id;
        assert!(w.editor.rotation(id, w.editor.active).abs() < 0.5);
    }

    #[test]
    fn a_mirrored_path_points_the_other_way() {
        let mut w = Window::new(Tool::Pencil);
        w.drag((200.0, 200.0), (300.0, 300.0));
        let id = w.editor.doc.layers[0].id;
        w.editor.selection = vec![id];
        w.editor.tool = Tool::Reflect;
        w.drag((500.0, 600.0), (500.0, 600.0));
        w.drag((500.0, 100.0), (500.0, 50.0));
        let path = w.editor.shown_path(id, w.editor.active).unwrap();
        let ends = &path.subpaths[0].anchors;
        let (first, last) = (ends[0].pos, ends[ends.len() - 1].pos);
        assert!((first.x - 800.0).abs() < 3.0 && (first.y - 200.0).abs() < 3.0);
        assert!((last.x - 700.0).abs() < 3.0 && (last.y - 300.0).abs() < 3.0);
    }

    #[test]
    fn a_drag_turns_about_the_clicked_centre() {
        let (mut w, (x, y)) = ring();
        w.drag((x + 300.0, y), (x, y + 300.0));
        assert!(close(centre(&mut w, 0), (x, y + 300.0)));
        let id = w.editor.doc.layers[0].id;
        assert!((w.editor.rotation(id, w.editor.active) - 90.0).abs() < 0.5);
        // The centre stays for the next drag.
        w.drag((x, y + 300.0), (x - 300.0, y));
        assert!(close(centre(&mut w, 0), (x - 300.0, y)));
        w.editor.undo();
        assert!(close(centre(&mut w, 0), (x, y + 300.0)));
    }

    #[test]
    fn a_turned_copy_is_repeated_round_the_ring() {
        let (mut w, (x, y)) = ring();
        w.frame(vec![Event::ModifiersChanged(Modifiers::ALT)]);
        w.drag((x + 300.0, y), (x, y + 300.0));
        w.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        for _ in 0..2 {
            w.editor.duplicate();
            w.frame(Vec::new());
        }
        let newest = w.editor.selection.clone();
        assert_eq!(w.canvas.pivot(&mut w.editor), Some((x, y)));
        assert_eq!(w.editor.selection, newest);
        assert_eq!(w.editor.doc.layers.len(), 4);
        let expected = [
            (x + 300.0, y),
            (x, y + 300.0),
            (x - 300.0, y),
            (x, y - 300.0),
        ];
        for (index, at) in expected.into_iter().enumerate() {
            assert!(close(centre(&mut w, index), at), "copy {index}");
        }
    }
}
