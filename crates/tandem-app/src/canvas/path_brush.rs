//! Illustrator's Smooth and Path Eraser tools: a drag along a path smooths or
//! rubs out the part it passes over. They work on the selected shapes, or with
//! nothing selected on the topmost one the drag touches.

use eframe::egui::{self, Color32, Stroke};
use tandem_core::vector_tools::brush::{erase_along, smooth_along};
use tandem_core::vector_tools::{Path, Point};
use tandem_core::{Command, FormatId, LayerId, LayerKind, turn};
use tandem_i18n::tr;

use crate::editor::{Editor, Tool};

use super::vector::Gesture;
use super::*;

/// How far from the pointer each tool reaches, in screen points.
fn reach(erase: bool) -> f32 {
    if erase { 8.0 } else { 16.0 }
}

/// Gives a shape its new outline; with none left, the layer goes.
fn replace_outline(editor: &mut Editor, id: LayerId, path: Path) {
    if path.is_empty() {
        editor.run(Command::Delete { ids: vec![id] });
        editor.selection.retain(|&other| other != id);
        return;
    }
    if editor
        .doc
        .layer(id)
        .is_some_and(|l| l.kind != LayerKind::Path)
    {
        editor.run(Command::ConvertToPath { id });
    }
    editor.run(Command::SetOutline {
        id,
        path: Box::new(path),
    });
}

impl Canvas {
    pub(super) fn begin_path_brush(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        pos: egui::Pos2,
    ) {
        self.vector.gesture = Gesture::PathBrush {
            format,
            erase: editor.tool == Tool::PathEraser,
            points: vec![self.point_in(&editor.doc, format, pos)],
        };
        self.drag = Drag::Vector;
    }

    pub(super) fn end_path_brush(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        points: &[Point],
        erase: bool,
    ) {
        let radius = f64::from(reach(erase) / self.zoom);
        let usable = |editor: &Editor, id: &LayerId| {
            editor.doc.layer(*id).is_some_and(|l| {
                let shape = matches!(
                    l.kind,
                    LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path
                );
                shape && !l.locked && l.props(format).visible
            })
        };
        let mut ids = editor.selection.clone();
        ids.retain(|id| usable(editor, id));
        let selected = !ids.is_empty();
        if !selected {
            ids = editor.doc.layers.iter().rev().map(|l| l.id).collect();
            ids.retain(|id| usable(editor, id));
        }
        editor.active = format;
        editor.commit();
        let mut changed = Vec::new();
        for id in ids {
            let (Some(mut path), Some(rect)) =
                (editor.doc.outline_in(id, format), editor.rect(id, format))
            else {
                continue;
            };
            // The stroke as the upright shape sees it.
            let degrees = editor.rotation(id, format);
            let stroke: Vec<Point> = points
                .iter()
                .map(|p| {
                    let (x, y) = turn((p.x as f32, p.y as f32), rect.center(), -degrees);
                    Point::new(f64::from(x), f64::from(y))
                })
                .collect();
            let touched = if erase {
                erase_along(&mut path, &stroke, radius)
            } else {
                smooth_along(&mut path, &stroke, radius)
            };
            if !touched {
                continue;
            }
            replace_outline(editor, id, path);
            changed.push(id);
            if !selected {
                break;
            }
        }
        editor.commit();
        if changed.is_empty() {
            editor.say(if selected {
                tr("Drag along the selected outline, or click away to pick another.")
            } else {
                tr("Drag along the outline of a shape or path.")
            });
        } else if !selected {
            changed.retain(|id| editor.doc.layer(*id).is_some());
            editor.selection = changed;
        }
    }

    /// The trail of the stroke, as wide as the tool reaches.
    pub(super) fn paint_path_brush(
        &self,
        painter: &egui::Painter,
        editor: &Editor,
        accent: Color32,
    ) {
        let Gesture::PathBrush {
            format,
            erase,
            points,
        } = &self.vector.gesture
        else {
            return;
        };
        let Some(board) = self.board(&editor.doc, *format) else {
            return;
        };
        let trail: Vec<_> = points
            .iter()
            .map(|&p| self.point_on_screen(board, p))
            .collect();
        let color = accent.gamma_multiply(0.3);
        let radius = reach(*erase);
        if trail.len() == 1 {
            painter.circle_filled(trail[0], radius, color);
        } else {
            painter.line(trail, Stroke::new(radius * 2.0, color));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;

    /// A window with one rectangle from 200 to 600 and nothing selected.
    fn square(tool: Tool) -> Window {
        let mut w = Window::new(Tool::Rect);
        w.drag((200.0, 200.0), (600.0, 600.0));
        w.editor.selection.clear();
        w.editor.tool = tool;
        w.frame(vec![]);
        w
    }

    #[test]
    fn the_path_eraser_opens_a_side_and_undoes_in_one_step() {
        let mut w = square(Tool::PathEraser);
        w.drag((300.0, 200.0), (500.0, 200.0));
        let id = w.editor.selection[0];
        let outline = w.editor.doc.outline_in(id, w.editor.active).unwrap();
        assert_eq!(outline.subpaths.len(), 1);
        assert!(!outline.subpaths[0].closed);
        w.editor.undo();
        assert_eq!(w.editor.doc.layer(id).unwrap().kind, LayerKind::Rect);
    }

    #[test]
    fn the_smooth_tool_rounds_a_corner() {
        let mut w = square(Tool::Smooth);
        w.drag((600.0, 200.0), (600.0, 200.0));
        let id = w.editor.selection[0];
        let outline = w.editor.doc.outline_in(id, w.editor.active).unwrap();
        let corner = Point::new(600.0, 200.0);
        assert!(outline.nearest(corner).unwrap().distance > 4.0);
    }

    #[test]
    fn a_drag_away_from_every_outline_changes_nothing() {
        let mut w = square(Tool::PathEraser);
        let before = w.editor.revision;
        w.drag((350.0, 400.0), (450.0, 400.0));
        assert_eq!(w.editor.revision, before);
    }
}
