//! Live corners: dragging a dot inside a corner of a rectangle or picture rounds
//! all four, as in Illustrator.

use eframe::egui::{Align2, Color32, FontId, Painter, Pos2, Stroke, Vec2, vec2};
use tandem_core::{Command, Document, LayerId, LayerKind, Value};
use tandem_i18n::trf;

use crate::editor::{Editor, Tool};
use crate::theme;

use super::*;

/// How far in from its corner a dot sits at least, on screen.
const INSET: f32 = 14.0;
/// Boxes smaller than this on screen have no room for the dots.
const SMALLEST: f32 = 56.0;

/// A drag on one of the dots. Each frame starts again from `base`.
pub(crate) struct CornerDrag {
    base: Box<Document>,
    id: LayerId,
    /// The centre and turn of the box, to work in its upright frame.
    center: Pos2,
    degrees: f32,
    /// From the dragged corner towards the middle, one step on each axis.
    inward: Vec2,
    /// Where the pointer was pressed, in the upright frame.
    start: Pos2,
    /// The radius then, and the largest there is, in screen pixels.
    radius: f32,
    limit: f32,
    /// Screen pixels in a design unit.
    unit: f32,
}

/// The selected box whose corners can be rounded, as it is on screen.
struct Rounded {
    id: LayerId,
    screen: Rect,
    degrees: f32,
    radius: f32,
    unit: f32,
}

impl Rounded {
    fn limit(&self) -> f32 {
        self.screen.width().min(self.screen.height()) / 2.0
    }

    /// Each dot with the direction from its corner to the middle.
    fn dots(&self) -> [(Pos2, Vec2); 4] {
        let inset = self.radius.clamp(INSET, self.limit());
        let r = self.screen;
        [
            (r.left_top(), vec2(1.0, 1.0)),
            (r.right_top(), vec2(-1.0, 1.0)),
            (r.right_bottom(), vec2(-1.0, -1.0)),
            (r.left_bottom(), vec2(1.0, -1.0)),
        ]
        .map(|(corner, inward)| {
            let at = corner + inward * inset;
            (turned(at, r.center(), self.degrees), inward)
        })
    }
}

impl Canvas {
    fn rounded(&self, editor: &mut Editor) -> Option<Rounded> {
        if editor.tool != Tool::Move || self.is_editing_text() {
            return None;
        }
        let (id, kind, rect) = self.resizable(editor)?;
        if !matches!(kind, LayerKind::Rect | LayerKind::Image) {
            return None;
        }
        let screen = self.screen_rect(self.board(&editor.doc, editor.active)?, rect);
        if screen.width().min(screen.height()) < SMALLEST {
            return None;
        }
        let layer = editor.doc.layer(id)?;
        let unit = layer.placements.get(&editor.active)?.scale * self.zoom;
        Some(Rounded {
            id,
            screen,
            degrees: editor.rotation(id, editor.active),
            radius: layer.props(editor.active).corner_radius * unit,
            unit,
        })
    }

    /// Whether the pointer is on one of the dots.
    pub(super) fn on_corner_dot(&self, editor: &mut Editor, pos: Pos2) -> bool {
        self.rounded(editor)
            .is_some_and(|r| r.dots().iter().any(|d| d.0.distance(pos) <= HANDLE_REACH))
    }

    /// Takes hold of a dot under the pointer.
    pub(super) fn begin_corner(&mut self, editor: &mut Editor, pos: Pos2) -> bool {
        let Some(rounded) = self.rounded(editor) else {
            return false;
        };
        let dots = rounded.dots();
        let Some(&(_, inward)) = dots.iter().find(|d| d.0.distance(pos) <= HANDLE_REACH) else {
            return false;
        };
        let center = rounded.screen.center();
        self.drag = Drag::Corner(Box::new(CornerDrag {
            base: Box::new(editor.doc.clone()),
            id: rounded.id,
            center,
            degrees: rounded.degrees,
            inward,
            start: turned(pos, center, -rounded.degrees),
            radius: rounded.radius.min(rounded.limit()),
            limit: rounded.limit(),
            unit: rounded.unit,
        }));
        true
    }

    pub(super) fn update_corner(&self, editor: &mut Editor, drag: &CornerDrag, pos: Pos2) {
        let moved = turned(pos, drag.center, -drag.degrees) - drag.start;
        // A drag towards the middle rounds more, along either side or both.
        let along = (moved.x * drag.inward.x + moved.y * drag.inward.y) / 2.0;
        let radius = (drag.radius + along).clamp(0.0, drag.limit) / drag.unit;
        editor.replace((*drag.base).clone());
        editor.run(Command::Set {
            id: drag.id,
            value: Value::CornerRadius(radius.round()),
        });
    }

    pub(super) fn paint_corners(&self, painter: &Painter, editor: &mut Editor, accent: Color32) {
        let Some(rounded) = self.rounded(editor) else {
            return;
        };
        for (at, _) in rounded.dots() {
            painter.circle(at, 4.0, Color32::WHITE, Stroke::new(1.5, accent));
        }
        if let (Drag::Corner(_), Some(pointer)) = (&self.drag, painter.ctx().pointer_latest_pos()) {
            let text = trf!(
                "Radius {zoom}",
                zoom = format!("{:.0}", rounded.radius / self.zoom)
            );
            painter.text(
                pointer + vec2(14.0, 14.0),
                Align2::LEFT_TOP,
                text,
                FontId::proportional(11.0),
                theme::TEXT,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;

    fn radius(w: &Window, format: FormatId) -> f32 {
        let id = w.editor.selection[0];
        w.editor.doc.layer(id).unwrap().props(format).corner_radius
    }

    #[test]
    fn dragging_a_dot_rounds_the_corners_as_one_step() {
        let mut w = Window::new(Tool::Rect);
        w.drag((100.0, 100.0), (600.0, 500.0));
        w.editor.tool = Tool::Move;
        w.frame(vec![]);
        let format = w.editor.active;
        // How far in the dots sit while the corners are sharp, in board pixels.
        let inset = INSET / w.canvas.zoom;
        let near = 100.0 + inset;
        w.drag((near, near), (near + 100.0, near + 100.0));
        let first = radius(&w, format);
        assert!((first - 100.0).abs() <= 3.0, "{first}");
        // The box itself stays where it was.
        let id = w.editor.selection[0];
        let rect = w.editor.rect(id, format).unwrap();
        assert!((rect.w - 500.0).abs() <= 2.0 && (rect.h - 400.0).abs() <= 2.0);
        // Far past the middle stops at half the shorter side.
        let back = first.max(inset);
        w.drag((600.0 - back, 500.0 - back), (50.0, 50.0));
        assert!((radius(&w, format) - rect.h / 2.0).abs() <= 1.0);
        w.editor.undo();
        assert_eq!(radius(&w, format), first);
    }
}
