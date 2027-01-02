//! The Curvature tool, as in Illustrator: click points and a smooth curve runs
//! through them. Alt+click makes a corner, a click on the first point closes
//! the shape, and Enter ends an open path. Holding the button moves the point
//! being placed.

use eframe::egui::{self, Color32, Modifiers, Pos2, Stroke};
use tandem_core::vector_tools::simplify::smooth;
use tandem_core::vector_tools::{Path, Point, Subpath};
use tandem_core::{FormatId, Props};

use crate::editor::Editor;

use super::vector::{Gesture, drawn_props};
use super::*;

/// A curve in progress, in the pixels of the format it started in.
pub(super) struct Curve {
    pub(super) format: FormatId,
    /// Each point, and whether it is a sharp corner.
    pub(super) points: Vec<(Point, bool)>,
}

/// The path through `points`, smooth everywhere but at the corners.
fn through(points: &[(Point, bool)], closed: bool) -> Path {
    let line = Subpath::polyline(points.iter().map(|p| p.0), closed);
    let mut path = smooth(&Path::new(vec![line]), 1.0);
    if let Some(sub) = path.subpaths.first_mut() {
        for (anchor, (_, corner)) in sub.anchors.iter_mut().zip(points) {
            if *corner {
                anchor.handle_in = None;
                anchor.handle_out = None;
            }
        }
    }
    path
}

impl Canvas {
    pub(super) fn curve_press(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let format = match &self.vector.curve {
            Some(curve) => curve.format,
            None => {
                let Some((format, ..)) = self.format_at(&editor.doc, pos) else {
                    editor.say("Draw inside a format.");
                    return;
                };
                // A new path starts from a clean selection.
                editor.selection.clear();
                format
            }
        };
        editor.active = format;
        let at = self.point_in(&editor.doc, format, pos);
        let reach = f64::from(HANDLE_REACH / self.zoom);
        let curve = self.vector.curve.get_or_insert_with(|| Curve {
            format,
            points: Vec::new(),
        });
        let points = &curve.points;
        if points.len() > 2 && points[0].0.distance(at) <= reach {
            self.finish_curve(editor, true);
            return;
        }
        // A second click in the same place is not another point.
        if points.last().is_none_or(|p| p.0.distance(at) > reach) {
            curve.points.push((at, modifiers.alt));
        }
        self.vector.gesture = Gesture::Curve;
        self.drag = Drag::Vector;
    }

    /// Moves the point being placed with the pointer.
    pub(super) fn curve_drag(&mut self, editor: &Editor, pos: Pos2) {
        let Some(format) = self.vector.curve.as_ref().map(|c| c.format) else {
            return;
        };
        let at = self.point_in(&editor.doc, format, pos);
        if let Some(last) = self.vector.curve.as_mut().and_then(|c| c.points.last_mut()) {
            last.0 = at;
        }
    }

    /// Makes a layer of the curve, if it has at least two points.
    pub(super) fn finish_curve(&mut self, editor: &mut Editor, closed: bool) {
        let Some(curve) = self.vector.curve.take() else {
            return;
        };
        if curve.points.len() < 2 {
            return;
        }
        let Some(size) = editor.doc.format(curve.format).map(|f| f.slide_size()) else {
            return;
        };
        editor.active = curve.format;
        let props: Props = drawn_props(size, closed);
        editor.add_path(&through(&curve.points, closed), props);
    }

    pub(super) fn paint_curve(
        &self,
        painter: &egui::Painter,
        editor: &Editor,
        pointer: Option<Pos2>,
        accent: Color32,
    ) {
        let Some(curve) = &self.vector.curve else {
            return;
        };
        let Some(board) = self.board(&editor.doc, curve.format) else {
            return;
        };
        // The curve as the next click would leave it.
        let mut points = curve.points.clone();
        if !matches!(self.vector.gesture, Gesture::Curve)
            && let Some(pos) = pointer
        {
            points.push((self.point_in(&editor.doc, curve.format, pos), false));
        }
        for segment in through(&points, false)
            .subpaths
            .iter()
            .flat_map(|s| s.segments())
        {
            self.paint_segment(painter, board, segment, Stroke::new(1.5, accent));
        }
        for &(at, _) in &curve.points {
            self.paint_anchor(painter, board, at, false, accent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;
    use crate::editor::Tool;
    use eframe::egui::Key;
    use tandem_core::LayerKind;

    #[test]
    fn clicks_make_a_smooth_shape_that_closes_on_its_first_point() {
        let mut w = Window::new(Tool::Curvature);
        let corners = [
            (200.0, 200.0),
            (600.0, 200.0),
            (600.0, 600.0),
            (200.0, 600.0),
        ];
        for at in corners {
            w.drag(at, at);
        }
        w.drag(corners[0], corners[0]);
        let id = w.editor.doc.layers[0].id;
        assert_eq!(w.editor.doc.layers[0].kind, LayerKind::Path);
        let path = w.editor.doc.outline_in(id, w.editor.active).unwrap();
        let sub = &path.subpaths[0];
        assert!(sub.closed);
        assert_eq!(sub.anchors.len(), 4);
        assert!(sub.anchors.iter().all(|a| a.handle_out.is_some()));
        // It bulges past the square the clicks made.
        assert!(path.bounds().unwrap().width() > 410.0);
    }

    #[test]
    fn corners_stay_sharp_and_enter_ends_an_open_path() {
        let mut w = Window::new(Tool::Curvature);
        for at in [(200.0, 200.0), (400.0, 400.0), (600.0, 200.0)] {
            w.drag(at, at);
        }
        w.key(Key::Enter);
        assert_eq!(w.editor.doc.layers.len(), 1);
        let points = [
            (Point::new(0.0, 0.0), false),
            (Point::new(10.0, 10.0), true),
            (Point::new(20.0, 0.0), false),
        ];
        let sub = &through(&points, false).subpaths[0];
        assert!(!sub.closed);
        assert!(sub.anchors[1].handle_in.is_none() && sub.anchors[1].handle_out.is_none());
        assert!(sub.anchors[0].handle_out.is_some());
    }
}
