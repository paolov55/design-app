//! The Rotate tool, as in Illustrator: drag to turn the selection about a
//! centre, click to put the centre somewhere else, hold Alt to turn a copy.
//! Shift keeps to steps of 15 degrees, and Ctrl+D repeats a turned copy, so a
//! ring of shapes takes one drag and a few key presses.

use eframe::egui::{self, Color32, Modifiers, Pos2, Stroke, vec2};
use tandem_core::{Command, FormatId, LayerId, wrap_degrees};

use crate::editor::Editor;

use super::*;

/// A pointer that moved less than this was a click.
const CLICK: f32 = 4.0;

/// A centre of rotation that was clicked, in the pixels of its format. It
/// holds while the same layers, or copies of them, stay selected.
pub(super) struct Pivot {
    format: FormatId,
    at: (f32, f32),
    of: Vec<LayerId>,
}

/// A drag of the Rotate tool.
pub(crate) struct Turning {
    format: FormatId,
    pivot: (f32, f32),
    press: Pos2,
    /// The pointer's direction from the pivot when pressed, in degrees.
    from: f32,
    originals: Vec<LayerId>,
    /// The copies in the preview, while Alt is held.
    copies: Vec<LayerId>,
    moved: bool,
    pub(super) degrees: f32,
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
            editor.say("Select something to rotate first.");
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
            from: angle_from(pos2(pivot.0, pivot.1), pos2(at.0, at.1)),
            originals,
            copies: Vec::new(),
            moved: false,
            degrees: 0.0,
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
        let pivot = pos2(turning.pivot.0, turning.pivot.1);
        let mut degrees = angle_from(pivot, pos2(at.x as f32, at.y as f32)) - turning.from;
        if modifiers.shift {
            degrees = (degrees / 15.0).round() * 15.0;
        }
        turning.degrees = wrap_degrees(degrees);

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
        editor.turn_layers(&ids, turning.pivot, turning.degrees);
    }

    pub(super) fn end_turn(&mut self, editor: &mut Editor, turning: Turning) {
        if turning.moved {
            editor.commit();
            if !turning.copies.is_empty() {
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
        if editor.tool != Tool::Rotate || editor.selection.is_empty() {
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
        painter.circle(at, 4.0, Color32::WHITE, line);
        for arm in [vec2(9.0, 0.0), vec2(0.0, 9.0)] {
            painter.line_segment([at - arm, at - arm * 0.5], line);
            painter.line_segment([at + arm * 0.5, at + arm], line);
        }
        if let Some(turning) = turning.filter(|t| t.moved)
            && let Some(pos) = painter.ctx().input(|i| i.pointer.interact_pos())
        {
            let text = format!("{:.1}\u{b0}", turning.degrees);
            let galley = painter.layout_no_wrap(text, crate::theme::semibold(12.0), Color32::WHITE);
            let label = egui::Rect::from_min_size(pos + vec2(14.0, 14.0), galley.size());
            painter.rect_filled(label.expand(4.0), 4.0, accent);
            painter.galley(label.min, galley, Color32::WHITE);
        }
    }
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
