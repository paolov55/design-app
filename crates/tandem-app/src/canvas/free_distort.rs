//! Free distort: Ctrl+dragging a corner handle of a shape moves that corner
//! alone, as with Photoshop's Free Transform and Illustrator's Free Distort.

use eframe::egui::{Pos2, vec2};
use tandem_core::vector_tools::effects::corners_hold;
use tandem_core::{Command, Document, LayerId, LayerKind, PathOp, Rect as DocRect, turn};

use crate::editor::Editor;

use super::*;

/// A drag of one corner. Each frame starts again from `base`.
pub(crate) struct DistortDrag {
    base: Box<Document>,
    id: LayerId,
    /// 0 to 3: top left, top right, bottom right, bottom left.
    corner: usize,
    start: Pos2,
    /// The box as it was, in the active format's pixels.
    box_: DocRect,
    degrees: f32,
}

impl Canvas {
    /// Takes hold of a corner handle of a shape to distort it.
    pub(super) fn begin_distort(&mut self, editor: &mut Editor, pos: Pos2) -> bool {
        let Some(handle) = self.handle_at(editor, pos) else {
            return false;
        };
        let corner = match handle {
            (-1, -1) => 0,
            (1, -1) => 1,
            (1, 1) => 2,
            (-1, 1) => 3,
            _ => return false,
        };
        let Some((id, _, box_)) = self.resizable(editor) else {
            return false;
        };
        let kind = editor.doc.layer(id).map(|l| l.kind);
        if !matches!(
            kind,
            Some(LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path)
        ) {
            editor.say("Distort works on shapes and paths. Create outlines from text first.");
            return false;
        }
        self.drag = Drag::Distort(Box::new(DistortDrag {
            base: Box::new(editor.doc.clone()),
            id,
            corner,
            start: pos,
            box_,
            degrees: editor.rotation(id, editor.active),
        }));
        true
    }

    pub(super) fn update_distort(&self, editor: &mut Editor, drag: &DistortDrag, pos: Pos2) {
        // The pointer movement as the upright box sees it.
        let delta = (pos - drag.start) / self.zoom;
        let (dx, dy) = turn((delta.x, delta.y), (0.0, 0.0), -drag.degrees);
        let moved = vec2(dx / drag.box_.w.max(1.0), dy / drag.box_.h.max(1.0));
        let mut corners = [[0.0; 2]; 4];
        corners[drag.corner] = [moved.x, moved.y];
        // A corner dragged past its neighbours' diagonal stays where it was.
        let wide = corners.map(|c: [f32; 2]| c.map(f64::from));
        if moved.length() > 0.001 && !corners_hold(wide) {
            return;
        }
        editor.replace((*drag.base).clone());
        if moved.length() > 0.001 {
            editor.run(Command::Reshape {
                id: drag.id,
                op: PathOp::FreeDistort { corners },
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;
    use crate::editor::Tool;
    use eframe::egui::{Event, Modifiers};

    #[test]
    fn ctrl_dragging_a_corner_moves_that_corner_alone() {
        let mut w = Window::new(Tool::Rect);
        w.drag((200.0, 200.0), (600.0, 600.0));
        w.editor.tool = Tool::Move;
        w.frame(vec![]);
        let id = w.editor.selection[0];
        let format = w.editor.active;
        w.frame(vec![Event::ModifiersChanged(Modifiers::COMMAND)]);
        w.drag((200.0, 200.0), (300.0, 250.0));
        let outline = w.editor.doc.outline_in(id, format).unwrap();
        let points: Vec<_> = outline.subpaths[0]
            .anchors
            .iter()
            .map(|a| (a.pos.x, a.pos.y))
            .collect();
        let has = |x: f64, y: f64| {
            points
                .iter()
                .any(|p| (p.0 - x).abs() < 3.0 && (p.1 - y).abs() < 3.0)
        };
        assert!(has(300.0, 250.0), "{points:?}");
        for (x, y) in [(600.0, 200.0), (600.0, 600.0), (200.0, 600.0)] {
            assert!(has(x, y), "{x} {y} in {points:?}");
        }
        assert!(!has(200.0, 200.0));
        w.editor.undo();
        assert_eq!(w.editor.doc.layer(id).unwrap().kind, LayerKind::Rect);
    }
}
