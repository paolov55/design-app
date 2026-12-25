//! The Scissors tool: a click on the outline of a shape or path cuts it there,
//! as with Illustrator's Scissors. A closed shape opens; an open path splits
//! into two parts.

use eframe::egui::Pos2;
use tandem_core::vector_tools::edit::{self, AnchorRef};
use tandem_core::vector_tools::{Path, Point};
use tandem_core::{Command, FormatId, LayerId, LayerKind, turn};
use tandem_i18n::tr;

use crate::editor::Editor;

use super::*;

/// Cuts `path` at its point closest to `at`, snapping to an anchor within
/// `reach`. None when the outline is farther than that.
fn cut_near(path: &mut Path, at: Point, reach: f64) -> Option<Result<(), String>> {
    let near = path.nearest(at).filter(|n| n.distance <= reach)?;
    let anchor = path
        .subpaths
        .get(near.subpath)?
        .anchors
        .iter()
        .position(|a| a.pos.distance(at) <= reach);
    let cut = match anchor {
        Some(anchor) => edit::cut_at_anchor(
            path,
            AnchorRef {
                subpath: near.subpath,
                anchor,
            },
        ),
        None => edit::cut_at_point(path, near.subpath, near.segment, near.t),
    };
    Some(cut.map_err(|_| tr("The path already ends at that point.").to_string()))
}

impl Canvas {
    pub(super) fn scissors(&mut self, editor: &mut Editor, format: FormatId, pos: Pos2) {
        let at = self.point_in(&editor.doc, format, pos);
        let reach = f64::from(HANDLE_REACH / self.zoom);
        // The selection first, then whatever lies on top.
        let ids: Vec<LayerId> = (editor.selection.iter().copied())
            .chain(editor.doc.layers.iter().rev().map(|l| l.id))
            .collect();
        for id in ids {
            let Some(layer) = editor.doc.layer(id) else {
                continue;
            };
            let kind = layer.kind;
            let shape = matches!(kind, LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path);
            if !shape || layer.locked || !layer.props(format).visible {
                continue;
            }
            let (Some(mut path), Some(rect)) =
                (editor.doc.outline_in(id, format), editor.rect(id, format))
            else {
                continue;
            };
            // The click as the upright shape sees it.
            let (x, y) = turn(
                (at.x as f32, at.y as f32),
                rect.center(),
                -editor.rotation(id, format),
            );
            let here = Point::new(f64::from(x), f64::from(y));
            let Some(cut) = cut_near(&mut path, here, reach) else {
                continue;
            };
            if let Err(message) = cut {
                editor.say(message);
                return;
            }
            let parts = path.subpaths.len();
            editor.active = format;
            editor.commit();
            if kind != LayerKind::Path {
                editor.run(Command::ConvertToPath { id });
            }
            editor.run(Command::SetOutline {
                id,
                path: Box::new(path),
            });
            editor.commit();
            editor.selection = vec![id];
            editor.say(if parts > 1 {
                tr("Cut. Object > Release compound path separates the parts.")
            } else {
                tr("Cut. Edit points (A) pulls the ends apart.")
            });
            return;
        }
        editor.say("Click on the outline of a shape or path.");
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;
    use crate::editor::Tool;

    #[test]
    fn a_click_on_a_side_opens_a_rectangle_there() {
        let mut w = Window::new(Tool::Rect);
        w.drag((200.0, 200.0), (600.0, 600.0));
        w.editor.tool = Tool::Scissors;
        w.frame(vec![]);
        let id = w.editor.selection[0];
        let format = w.editor.active;
        // Halfway along the top, then halfway along the bottom.
        w.drag((400.0, 200.0), (400.0, 200.0));
        let outline = w.editor.doc.outline_in(id, format).unwrap();
        assert_eq!(outline.subpaths.len(), 1);
        assert!(!outline.subpaths[0].closed);
        assert_eq!(outline.subpaths[0].anchors.len(), 6);
        w.drag((400.0, 600.0), (400.0, 600.0));
        let outline = w.editor.doc.outline_in(id, format).unwrap();
        assert_eq!(outline.subpaths.len(), 2);
        // The message's advice works: the halves become two layers.
        w.editor.run_step([Command::ReleaseCompoundPath { id }]);
        assert_eq!(w.editor.doc.layers.len(), 2);
        w.editor.undo();
        // Each cut is its own undo step.
        w.editor.undo();
        w.editor.undo();
        assert_eq!(w.editor.doc.layer(id).unwrap().kind, LayerKind::Rect);
    }

    #[test]
    fn a_click_away_from_every_outline_changes_nothing() {
        let mut w = Window::new(Tool::Rect);
        w.drag((200.0, 200.0), (600.0, 600.0));
        w.editor.tool = Tool::Scissors;
        w.frame(vec![]);
        let before = w.editor.revision;
        w.drag((400.0, 400.0), (400.0, 400.0));
        assert_eq!(w.editor.revision, before);
    }
}
