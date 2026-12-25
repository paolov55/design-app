//! The paint bucket, as Illustrator's Live Paint bucket: a click fills the
//! area that the outlines around it bound, such as the overlap of two shapes,
//! with the paint colour. Alt+click picks the colour up instead.

use eframe::egui::Modifiers;
use tandem_core::{Command, FormatId, LayerId, LayerKind, Target};
use tandem_i18n::tr;

use crate::editor::Editor;

use super::*;

impl Canvas {
    pub(super) fn paint_bucket(
        &mut self,
        editor: &mut Editor,
        under: Option<(FormatId, f32, f32)>,
        modifiers: Modifiers,
    ) {
        let Some((format, x, y)) = under else {
            editor.say("Click inside a shape.");
            return;
        };
        editor.active = format;
        if modifiers.alt {
            if let Some([r, g, b, _]) = editor.color_at(format, x, y) {
                editor.brush.blob = [r, g, b];
            }
            return;
        }
        let usable = |editor: &Editor, id: &LayerId| {
            editor.doc.layer(*id).is_some_and(|l| {
                let shape = matches!(
                    l.kind,
                    LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path
                );
                shape && !l.locked && l.props(format).visible
            })
        };
        let mut selected = editor.selection.clone();
        selected.retain(|id| usable(editor, id));
        let mut all: Vec<LayerId> = editor.doc.layers.iter().map(|l| l.id).collect();
        all.retain(|id| usable(editor, id));
        let [r, g, b] = editor.brush.blob;
        let target = Target {
            format,
            ..editor.target()
        };
        // The selected shapes bound the area, or with none under the pointer,
        // every shape.
        let before = editor.selection.clone();
        let mut problem = tr("Click inside a shape.").to_string();
        for ids in [selected, all] {
            if ids.is_empty() {
                continue;
            }
            let paint = Command::PaintRegion {
                ids,
                point: (x, y),
                color: [r, g, b, 255],
            };
            match editor.apply_batch(&[(target, paint)]) {
                Ok(_) => {
                    editor.selection = before;
                    return;
                }
                Err(error) => problem = error,
            }
        }
        editor.say(problem);
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;
    use crate::editor::Tool;
    use tandem_core::{Props, Rect};

    #[test]
    fn a_click_on_an_overlap_fills_it_and_one_undo_takes_it_back() {
        let mut w = Window::new(Tool::PaintBucket);
        for x in [200.0, 400.0] {
            let at = Rect::new(x, 300.0, 300.0, 300.0);
            w.editor.add_layer(LayerKind::Rect, at, Props::default());
            w.editor.commit();
        }
        w.editor.selection.clear();
        w.editor.brush.blob = [0, 200, 0];
        w.drag((450.0, 450.0), (450.0, 450.0));
        assert_eq!(w.editor.doc.layers.len(), 3);
        let made = &w.editor.doc.layers[2];
        assert_eq!(made.props(w.editor.active).fill, [0, 200, 0, 255]);
        let size = w
            .editor
            .rect(w.editor.doc.layers[2].id, w.editor.active)
            .unwrap();
        assert!((size.w - 100.0).abs() < 2.0, "{size:?}");
        w.editor.undo();
        assert_eq!(w.editor.doc.layers.len(), 2);
    }
}
