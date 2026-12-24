//! Outline view, as with Illustrator's Outline mode: every object drawn as a
//! thin line with no fill, to find what is hidden and to line things up.

use eframe::egui::{self, Color32, Stroke};
use tandem_core::vector_tools::kurbo::{self, Shape as _};
use tandem_core::vector_tools::{Affine, Path, Point};
use tandem_core::{FormatId, LayerId, LayerKind, Rect as DocRect};

use crate::editor::Editor;

use super::*;

const INK: Color32 = Color32::from_rgb(0x20, 0x20, 0x20);

impl Canvas {
    pub(super) fn paint_outlines(
        &self,
        painter: &egui::Painter,
        editor: &mut Editor,
        format: FormatId,
        board: Rect,
    ) {
        let screen = Rect::from_min_max(self.to_screen(board.min), self.to_screen(board.max));
        painter.rect_filled(screen, 0.0, Color32::WHITE);
        let shown: Vec<(LayerId, LayerKind)> = editor
            .doc
            .layers
            .iter()
            .filter(|l| l.kind != LayerKind::Adjustment && l.props(format).visible)
            .map(|l| (l.id, l.kind))
            .collect();
        let line = Stroke::new(1.0, INK);
        for (id, kind) in shown {
            let Some(rect) = editor.rect(id, format) else {
                continue;
            };
            let path = match kind {
                LayerKind::Text => editor.doc.lettering(id, format, &mut editor.text),
                LayerKind::Image | LayerKind::Adjustment => None,
                _ => editor.doc.outline_in(id, format),
            };
            // A picture or a paint layer is its box with both diagonals.
            let path = path.unwrap_or_else(|| crossed_box(rect));
            let (x, y) = rect.center();
            let turn = Affine::rotate_about(
                f64::from(editor.rotation(id, format)).to_radians(),
                Point::new(f64::from(x), f64::from(y)),
            );
            for segment in path.transformed(turn).to_bez().segments() {
                // Only what can be seen.
                let reach = segment.bounding_box().inflate(1.0, 1.0);
                let corner = |x: f64, y: f64| self.point_on_screen(board, Point::new(x, y));
                let area =
                    Rect::from_two_pos(corner(reach.x0, reach.y0), corner(reach.x1, reach.y1));
                if area.intersects(self.area) {
                    self.paint_segment(painter, board, segment, line);
                }
            }
        }
    }
}

fn crossed_box(r: DocRect) -> Path {
    let [a, b, c, d] = [
        (r.x, r.y),
        (r.right(), r.y),
        (r.right(), r.bottom()),
        (r.x, r.bottom()),
    ]
    .map(|(x, y)| (f64::from(x), f64::from(y)));
    let mut bez = kurbo::BezPath::new();
    bez.move_to(a);
    for p in [b, c, d, a, c] {
        bez.line_to(p);
    }
    bez.move_to(b);
    bez.line_to(d);
    Path::from_bez(&bez)
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;
    use crate::editor::Tool;

    #[test]
    fn outline_view_draws_lines_and_changes_nothing() {
        let mut w = Window::new(Tool::Rect);
        w.drag((100.0, 100.0), (400.0, 400.0));
        let before = w.editor.revision;
        w.canvas.outline_view = true;
        w.frame(vec![]);
        assert_eq!(w.editor.revision, before);
    }

    #[test]
    fn a_box_gets_its_sides_and_diagonals() {
        let path = crossed_box(DocRect::new(0.0, 0.0, 10.0, 20.0));
        assert_eq!(path.to_bez().segments().count(), 6);
    }
}
