//! The crop tool: drag over a picture to keep only that part of it.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};
use tandem_core::raster_tools::{Framing, Rect as SourceRect};
use tandem_core::{Command, FormatId, LayerId, LayerKind, Rect as DocRect, Value, photo, turn};

use crate::editor::{Editor, Tool};

use super::*;

impl Canvas {
    /// Starts a drag on the picture under the pointer, preferring the selected one.
    pub(super) fn begin_crop(&mut self, editor: &mut Editor, pos: Pos2) {
        let Some((format, x, y)) = self.format_at(&editor.doc, pos) else {
            return;
        };
        editor.active = format;
        let is_image = |editor: &Editor, id: LayerId| {
            editor
                .doc
                .layer(id)
                .is_some_and(|l| l.kind == LayerKind::Image && !l.locked)
        };
        let selected = editor.selection.first().copied().filter(|id| {
            let degrees = editor.rotation(*id, format);
            is_image(editor, *id)
                && editor.rect(*id, format).is_some_and(|r| {
                    let (x, y) = turn((x, y), r.center(), -degrees);
                    r.contains(x, y)
                })
        });
        let id = selected.or_else(|| editor.hit(format, x, y).filter(|id| is_image(editor, *id)));
        match id {
            Some(id) => {
                editor.selection = vec![id];
                self.drag = Drag::Crop {
                    format,
                    id,
                    start: pos,
                };
            }
            None => editor.say("Drag over a picture to crop it."),
        }
    }

    pub(super) fn end_crop(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        start: Pos2,
        end: Pos2,
    ) {
        let a = self.in_format(&editor.doc, format, start);
        let b = self.in_format(&editor.doc, format, end);
        if (end - start).length() < DRAG_START {
            return;
        }
        crop_to(editor, format, id, a, b);
        editor.tool = Tool::Move;
    }

    pub(super) fn paint_crop(&self, painter: &Painter, editor: &mut Editor) {
        let Drag::Crop { format, id, start } = self.drag else {
            return;
        };
        let pointer = painter.ctx().input(|i| i.pointer.interact_pos());
        let (Some(pointer), Some(shown), Some(board)) = (
            pointer,
            editor.rect(id, format),
            self.board(&editor.doc, format),
        ) else {
            return;
        };
        let picture = self.screen_rect(board, shown);
        // Work in the picture's upright frame, then turn the result back with it.
        let degrees = editor.rotation(id, format);
        let centre = picture.center();
        let upright = |p| turned(p, centre, -degrees);
        let kept = Rect::from_two_pos(upright(start), upright(pointer)).intersect(picture);
        let corners = |r: Rect| {
            [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
            ]
            .map(|p| turned(p, centre, degrees))
            .to_vec()
        };
        // Dim what will be cut away.
        let shade = Color32::from_black_alpha(140);
        for part in [
            Rect::from_min_max(picture.min, Pos2::new(picture.max.x, kept.min.y)),
            Rect::from_min_max(Pos2::new(picture.min.x, kept.max.y), picture.max),
            Rect::from_min_max(
                Pos2::new(picture.min.x, kept.min.y),
                Pos2::new(kept.min.x, kept.max.y),
            ),
            Rect::from_min_max(
                Pos2::new(kept.max.x, kept.min.y),
                Pos2::new(picture.max.x, kept.max.y),
            ),
        ] {
            if part.is_positive() {
                painter.add(Shape::convex_polygon(corners(part), shade, Stroke::NONE));
            }
        }
        painter.add(Shape::closed_line(
            corners(kept),
            Stroke::new(1.0, Color32::WHITE),
        ));
    }
}

/// Keeps the part of picture `id` between the corners `a` and `b`, in pixels of
/// `format`: the layer's box becomes that rectangle and shows what was under it.
/// On a turned layer the rectangle is turned with it.
fn crop_to(editor: &mut Editor, format: FormatId, id: LayerId, a: (f32, f32), b: (f32, f32)) {
    let Some(layer) = editor.doc.layer(id) else {
        return;
    };
    let props = layer.props(format);
    let Some((placed, degrees)) = layer.placements.get(&format).map(|p| (p.rect, p.rotation))
    else {
        return;
    };
    let a = turn(a, placed.center(), -degrees);
    let b = turn(b, placed.center(), -degrees);
    let Some(asset) = props.asset.and_then(|a| editor.doc.asset(a)) else {
        return;
    };
    let x0 = a.0.min(b.0).max(placed.x);
    let y0 = a.1.min(b.1).max(placed.y);
    let x1 = a.0.max(b.0).min(placed.right());
    let y1 = a.1.max(b.1).min(placed.bottom());
    if x1 - x0 < 2.0 || y1 - y0 < 2.0 || placed.w <= 0.0 || placed.h <= 0.0 {
        return;
    }
    let (sw, sh) = (asset.width(), asset.height());
    let now = photo::shown(sw, sh, &props.framing, props.focus, placed.w / placed.h);
    let Some(crop) = now.crop else {
        return;
    };
    let w = crop.w * (x1 - x0) / placed.w;
    let h = crop.h * (y1 - y0) / placed.h;
    let centre = now.output_to_source(
        ((x0 + x1) / 2.0 - placed.x) / placed.w,
        ((y0 + y1) / 2.0 - placed.y) / placed.h,
        sw,
        sh,
    );
    let framing = Framing {
        crop: Some(SourceRect::new(
            centre.x - w / 2.0,
            centre.y - h / 2.0,
            w,
            h,
        )),
        ..now
    };
    editor.run_step([
        Command::Set {
            id,
            value: Value::Framing(framing),
        },
        Command::Set {
            id,
            value: Value::Focus([0.5, 0.5]),
        },
        Command::SetRect {
            id,
            rect: DocRect::new(x0, y0, x1 - x0, y1 - y0).pinned(&placed, degrees),
        },
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Event, Modifiers, PointerButton};
    use tandem_core::{Document, TextEngine};

    fn editor_with_photo() -> (Editor, LayerId) {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 40, 20);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[90u8; 40 * 20 * 4])
                .unwrap();
        }
        let id = editor.add_image("photo.png", png, None).unwrap();
        (editor, id)
    }

    #[test]
    fn dragging_with_the_crop_tool_on_the_canvas_crops() {
        let (mut editor, id) = editor_with_photo();
        editor.tool = Tool::Crop;
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut canvas = Canvas::default();
        let mut time = 0.0;
        let mut frame = |canvas: &mut Canvas, editor: &mut Editor, events: Vec<Event>| {
            time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1200.0, 800.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                canvas.show(ui, editor);
            });
            output.textures_delta.clear();
        };
        frame(&mut canvas, &mut editor, Vec::new());
        frame(&mut canvas, &mut editor, Vec::new());

        let format = editor.active;
        let before = editor.doc.layer(id).unwrap().placements[&format].rect;
        let board = canvas.board(&editor.doc, format).unwrap();
        let at = |x: f32, y: f32| canvas.to_screen(board.min + egui::vec2(x, y));
        let (from, to) = (
            at(before.x + 1.0, before.y + 1.0),
            at(before.x + before.w / 2.0, before.bottom() - 1.0),
        );
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(&mut canvas, &mut editor, vec![Event::PointerMoved(from)]);
        frame(&mut canvas, &mut editor, vec![button(from, true)]);
        frame(&mut canvas, &mut editor, vec![Event::PointerMoved(to)]);
        frame(&mut canvas, &mut editor, vec![button(to, false)]);

        let layer = editor.doc.layer(id).unwrap();
        let rect = layer.placements[&format].rect;
        assert!((rect.w - before.w / 2.0).abs() < 3.0, "{rect:?}");
        assert!(layer.props(format).framing.crop.is_some());
        assert_eq!(editor.tool, Tool::Move);
        editor.undo();
        assert_eq!(
            editor.doc.layer(id).unwrap().placements[&format].rect,
            before
        );
    }

    #[test]
    fn cropping_keeps_what_was_under_the_drag() {
        let (mut editor, id) = editor_with_photo();
        let format = editor.active;
        let before = editor.doc.layer(id).unwrap().placements[&format].rect;
        // The right half of the picture.
        let a = (before.x + before.w / 2.0, before.y);
        let b = (before.right() + 50.0, before.bottom() + 50.0);
        crop_to(&mut editor, format, id, a, b);
        let layer = editor.doc.layer(id).unwrap();
        let rect = layer.placements[&format].rect;
        assert_eq!((rect.x, rect.w, rect.h), (a.0, before.w / 2.0, before.h));
        let crop = layer.props(format).framing.crop.unwrap();
        assert_eq!((crop.x, crop.y, crop.w, crop.h), (20.0, 0.0, 20.0, 20.0));
    }

    #[test]
    fn cropping_a_turned_picture_keeps_what_was_under_the_drag() {
        let (mut editor, id) = editor_with_photo();
        let format = editor.active;
        editor.run_step([Command::SetRotation { id, degrees: 180.0 }]);
        let before = editor.doc.layer(id).unwrap().placements[&format].rect;
        // The right half as seen on screen is the left half of the upside-down picture.
        let a = (before.x + before.w / 2.0, before.y);
        let b = (before.right() + 50.0, before.bottom() + 50.0);
        crop_to(&mut editor, format, id, a, b);
        let layer = editor.doc.layer(id).unwrap();
        let rect = layer.placements[&format].rect;
        assert!((rect.x - a.0).abs() < 0.01, "{rect:?}");
        assert!((rect.w - before.w / 2.0).abs() < 0.01, "{rect:?}");
        let crop = layer.props(format).framing.crop.unwrap();
        assert!(crop.x.abs() < 0.01 && (crop.w - 20.0).abs() < 0.01);
    }
}
