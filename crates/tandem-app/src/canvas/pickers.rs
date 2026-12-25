//! Illustrator's Lasso and Magic Wand. The Lasso is a loop drawn by hand:
//! around points of the selected path it picks those points, otherwise it
//! selects the layers inside it. The Magic Wand takes everything that has the
//! colour of what is clicked.

use eframe::egui::{self, Color32, Modifiers, Pos2, Stroke};
use tandem_core::vector_tools::edit::AnchorRef;
use tandem_core::vector_tools::{Path, Point, Subpath};
use tandem_core::{FormatId, LayerId, turn};

use crate::editor::{Editor, Same, Tool};

use super::vector::Gesture;
use super::*;

/// The anchors of `path` inside `area`.
fn anchors_inside(path: &Path, area: &Path) -> Vec<AnchorRef> {
    let mut found = Vec::new();
    for (subpath, sub) in path.subpaths.iter().enumerate() {
        for (anchor, a) in sub.anchors.iter().enumerate() {
            if area.contains(a.pos) {
                found.push(AnchorRef { subpath, anchor });
            }
        }
    }
    found
}

/// Whether the loop takes in the middle of a layer or a point of its outline.
fn lassoed(editor: &mut Editor, id: LayerId, format: FormatId, area: &Path) -> bool {
    let Some(rect) = editor.rect(id, format) else {
        return false;
    };
    let middle = rect.center();
    let point = |(x, y): (f32, f32)| Point::new(f64::from(x), f64::from(y));
    if area.contains(point(middle)) {
        return true;
    }
    if let Some(path) = editor.shown_path(id, format) {
        return !anchors_inside(&path, area).is_empty();
    }
    let degrees = editor.rotation(id, format);
    let corners = [
        (rect.x, rect.y),
        (rect.x + rect.w, rect.y),
        (rect.x + rect.w, rect.y + rect.h),
        (rect.x, rect.y + rect.h),
    ];
    corners
        .into_iter()
        .any(|c| area.contains(point(turn(c, middle, degrees))))
}

impl Canvas {
    pub(super) fn begin_lasso(&mut self, editor: &mut Editor, format: FormatId, pos: Pos2) {
        editor.active = format;
        self.vector.gesture = Gesture::Lasso {
            format,
            points: vec![self.point_in(&editor.doc, format, pos)],
        };
        self.drag = Drag::Vector;
    }

    pub(super) fn end_lasso(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        points: &[Point],
        modifiers: Modifiers,
    ) {
        let area = Path::new(vec![Subpath::polyline(points.iter().copied(), true)]);
        // Points of the path being worked on come first.
        if let [id] = editor.selection[..]
            && let Some(path) = editor.shown_path(id, format)
        {
            let inside = anchors_inside(&path, &area);
            if !inside.is_empty() {
                if !modifiers.shift || self.vector.picked_in != Some(id) {
                    self.vector.anchors.clear();
                }
                for r in inside {
                    if !self.vector.anchors.contains(&r) {
                        self.vector.anchors.push(r);
                    }
                }
                // Direct select drags them.
                self.vector.picked_in = Some(id);
                editor.tool = Tool::Node;
                return;
            }
        }
        let open: Vec<LayerId> = editor
            .doc
            .layers
            .iter()
            .filter(|l| !l.locked && l.props(format).visible)
            .map(|l| l.id)
            .collect();
        let mut picked = if modifiers.shift {
            editor.selection.clone()
        } else {
            Vec::new()
        };
        for id in open {
            if !picked.contains(&id) && lassoed(editor, id, format, &area) {
                picked.push(id);
            }
        }
        editor.selection = picked;
    }

    /// Selects what has the colour of the layer clicked. Shift adds those to
    /// the selection, Alt takes them out of it.
    pub(super) fn magic_wand(
        &mut self,
        editor: &mut Editor,
        under: Option<(FormatId, f32, f32)>,
        modifiers: Modifiers,
    ) {
        let hit = under.and_then(|(format, x, y)| {
            editor.active = format;
            editor.hit(format, x, y)
        });
        let Some(id) = hit else {
            if !modifiers.shift && !modifiers.alt {
                editor.selection.clear();
            }
            return;
        };
        let format = editor.active;
        let filled = editor.doc.layer(id).is_some_and(|l| {
            let props = l.props(format);
            props.fill[3] > 0 || props.fill_style != Default::default()
        });
        let before = std::mem::replace(&mut editor.selection, vec![id]);
        // A bare line has no fill to go by.
        editor.select_same(if filled { Same::Fill } else { Same::LineColour });
        if modifiers.alt {
            let taken = std::mem::replace(&mut editor.selection, before);
            editor.selection.retain(|id| !taken.contains(id));
        } else if modifiers.shift {
            for id in before {
                if !editor.selection.contains(&id) {
                    editor.selection.push(id);
                }
            }
        }
    }

    /// The loop as it is drawn.
    pub(super) fn paint_lasso(&self, painter: &egui::Painter, editor: &Editor, accent: Color32) {
        let Gesture::Lasso { format, points } = &self.vector.gesture else {
            return;
        };
        let Some(board) = self.board(&editor.doc, *format) else {
            return;
        };
        let mut trail: Vec<_> = points
            .iter()
            .map(|&p| self.point_on_screen(board, p))
            .collect();
        trail.extend(trail.first().copied());
        let line = Stroke::new(1.0, accent);
        painter.extend(egui::Shape::dashed_line(&trail, line, 5.0, 4.0));
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;
    use eframe::egui::Event;
    use tandem_core::{LayerKind, Props, Rect};

    fn add(w: &mut Window, x: f32, fill: [u8; 4]) -> LayerId {
        let props = Props {
            fill,
            ..Props::default()
        };
        let at = Rect::new(x, 200.0, 100.0, 100.0);
        let id = w.editor.add_layer(LayerKind::Rect, at, props).unwrap();
        w.editor.commit();
        id
    }

    /// Drags round the points given, in pixels of the first format.
    fn lasso(w: &mut Window, points: &[(f32, f32)]) {
        let start = w.at(points[0].0, points[0].1);
        w.press(start);
        for &(x, y) in &points[1..] {
            let to = w.at(x, y);
            w.frame(vec![Event::PointerMoved(to)]);
        }
        w.release(start);
    }

    #[test]
    fn a_loop_selects_the_layers_inside_it() {
        let mut w = Window::new(Tool::Lasso);
        let left = add(&mut w, 100.0, [255, 0, 0, 255]);
        add(&mut w, 600.0, [255, 0, 0, 255]);
        w.editor.selection.clear();
        lasso(
            &mut w,
            &[(50.0, 150.0), (300.0, 150.0), (300.0, 400.0), (50.0, 400.0)],
        );
        assert_eq!(w.editor.selection, vec![left]);
    }

    #[test]
    fn a_loop_round_one_side_of_a_path_picks_its_points() {
        let mut w = Window::new(Tool::Lasso);
        let id = add(&mut w, 100.0, [255, 0, 0, 255]);
        w.editor.convert_selected_to_path();
        lasso(
            &mut w,
            &[
                (150.0, 150.0),
                (250.0, 150.0),
                (250.0, 350.0),
                (150.0, 350.0),
            ],
        );
        assert_eq!(w.editor.tool, Tool::Node);
        assert_eq!(w.editor.selection, vec![id]);
        w.frame(Vec::new());
        assert_eq!(w.canvas.vector.anchors.len(), 2);
    }

    #[test]
    fn the_wand_takes_every_layer_of_the_colour_clicked() {
        let mut w = Window::new(Tool::MagicWand);
        let red = add(&mut w, 100.0, [255, 0, 0, 255]);
        let blue = add(&mut w, 300.0, [0, 0, 255, 255]);
        let other_red = add(&mut w, 600.0, [255, 0, 0, 255]);
        w.drag((150.0, 250.0), (150.0, 250.0));
        assert_eq!(w.editor.selection, vec![red, other_red]);
        w.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
        w.drag((350.0, 250.0), (350.0, 250.0));
        assert_eq!(w.editor.selection.len(), 3);
        w.frame(vec![Event::ModifiersChanged(Modifiers::ALT)]);
        w.drag((150.0, 250.0), (150.0, 250.0));
        assert_eq!(w.editor.selection, vec![blue]);
    }
}
