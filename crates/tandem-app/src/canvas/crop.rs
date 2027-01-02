//! The crop tool: drag the frame's handles inward, or drag a box over a picture,
//! to keep only that part of it.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};
use tandem_core::raster_tools::{Framing, Rect as SourceRect};
use tandem_core::{Command, FormatId, LayerId, LayerKind, Rect as DocRect, Value, photo, turn};

use crate::editor::{Editor, Tool};

use super::*;

impl Canvas {
    /// The picture that shows the crop frame: the one selected, if it can be
    /// cropped, with its box on screen.
    fn crop_frame(&self, editor: &mut Editor) -> Option<(LayerId, Rect)> {
        let [id] = editor.selection[..] else {
            return None;
        };
        let layer = editor.doc.layer(id)?;
        if layer.kind != LayerKind::Image || layer.locked {
            return None;
        }
        let shown = editor.rect(id, editor.active)?;
        let board = self.board(&editor.doc, editor.active)?;
        Some((id, self.screen_rect(board, shown)))
    }

    /// The handle of the crop frame under the pointer.
    pub(super) fn crop_handle_at(
        &self,
        editor: &mut Editor,
        pos: Pos2,
    ) -> Option<(LayerId, (i8, i8))> {
        let (id, picture) = self.crop_frame(editor)?;
        let degrees = editor.rotation(id, editor.active);
        // On a picture small on screen the middle stays free for drawing a box.
        let reach = HANDLE_REACH.min(picture.width().min(picture.height()) / 4.0);
        Self::handle_points(picture, degrees, LayerKind::Image)
            .map(|(h, p)| (h, p.distance(pos)))
            .filter(|(_, d)| *d <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| (id, h))
    }

    /// Starts a drag on a handle of the crop frame, or else on the picture under
    /// the pointer, preferring the selected one.
    pub(super) fn begin_crop(&mut self, editor: &mut Editor, pos: Pos2) {
        if let Some((id, handle)) = self.crop_handle_at(editor, pos) {
            self.drag = Drag::Crop {
                format: editor.active,
                id,
                start: pos,
                handle: Some(handle),
            };
            return;
        }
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
                    handle: None,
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
        handle: Option<(i8, i8)>,
    ) {
        if (end - start).length() < DRAG_START {
            return;
        }
        let Some(handle) = handle else {
            let a = self.in_format(&editor.doc, format, start);
            let b = self.in_format(&editor.doc, format, end);
            crop_to(editor, format, id, a, b);
            editor.tool = Tool::Move;
            return;
        };
        let (Some(shown), Some(board)) = (editor.rect(id, format), self.board(&editor.doc, format))
        else {
            return;
        };
        let picture = self.screen_rect(board, shown);
        let degrees = editor.rotation(id, format);
        let kept = dragged_edges(picture, degrees, handle, end);
        let [a, b] = [kept.min, kept.max]
            .map(|p| self.in_format(&editor.doc, format, turned(p, picture.center(), degrees)));
        // The tool stays, for the next edge.
        crop_to(editor, format, id, a, b);
    }

    pub(super) fn paint_crop(&self, painter: &Painter, editor: &mut Editor) {
        let Drag::Crop {
            format,
            id,
            start,
            handle,
        } = self.drag
        else {
            if editor.tool == Tool::Crop
                && let Some((id, picture)) = self.crop_frame(editor)
            {
                let degrees = editor.rotation(id, editor.active);
                paint_frame(painter, picture, picture.center(), degrees);
            }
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
        let kept = match handle {
            Some(handle) => dragged_edges(picture, degrees, handle, pointer),
            None => Rect::from_two_pos(upright(start), upright(pointer)).intersect(picture),
        };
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
        paint_frame(painter, kept, centre, degrees);
    }
}

/// The picture's box, upright, with the sides that `handle` holds moved to the
/// pointer, no further out than they were.
fn dragged_edges(picture: Rect, degrees: f32, (hx, hy): (i8, i8), pointer: Pos2) -> Rect {
    let p = turned(pointer, picture.center(), -degrees);
    let mut kept = picture;
    let least = 1.0;
    if hx < 0 {
        kept.min.x = p.x.clamp(picture.min.x, picture.max.x - least);
    } else if hx > 0 {
        kept.max.x = p.x.clamp(picture.min.x + least, picture.max.x);
    }
    if hy < 0 {
        kept.min.y = p.y.clamp(picture.min.y, picture.max.y - least);
    } else if hy > 0 {
        kept.max.y = p.y.clamp(picture.min.y + least, picture.max.y);
    }
    kept
}

/// An outline with a handle on each corner and side, turned about `pivot` with
/// the layer.
fn paint_frame(painter: &Painter, frame: Rect, pivot: Pos2, degrees: f32) {
    let at = |p| turned(p, pivot, degrees);
    let corners = [
        frame.left_top(),
        frame.right_top(),
        frame.right_bottom(),
        frame.left_bottom(),
    ];
    painter.add(Shape::closed_line(
        corners.map(at).to_vec(),
        Stroke::new(1.0, Color32::WHITE),
    ));
    let dark = Stroke::new(1.0, Color32::from_black_alpha(160));
    for (_, p) in Canvas::handle_points(frame, 0.0, LayerKind::Image) {
        let square = Rect::from_center_size(at(p), vec2(9.0, 9.0));
        painter.rect_filled(square, 0.0, Color32::WHITE);
        painter.rect_stroke(square, 0.0, dark, StrokeKind::Outside);
    }
}

impl Editor {
    /// Image > Crop to selection: the picture is cropped to the smallest box
    /// that holds what is selected of it, and the selection is let go.
    pub fn crop_to_selection(&mut self) -> bool {
        let Some(id) = self.area.as_ref().map(|a| a.layer) else {
            return false;
        };
        let format = self.active;
        let Some(layer) = self.doc.layer(id).filter(|l| !l.locked) else {
            return false;
        };
        let props = layer.props(format);
        let (Some(rect), Some(mask), Some(asset)) = (
            self.rect(id, format),
            self.area_of(id),
            props.asset.and_then(|a| self.doc.asset(a)),
        ) else {
            return false;
        };
        let Some((w, h, alpha)) = photo::mask_view(asset, &props, mask, rect.w, rect.h) else {
            return false;
        };
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        for (i, _) in alpha.iter().enumerate().filter(|(_, a)| **a >= 128) {
            let (x, y) = (i as u32 % w, i as u32 / w);
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
        }
        if right == 0 || (left, top, right, bottom) == (0, 0, w, h) {
            return false;
        }
        let at = |x: u32, y: u32| {
            let point = (
                rect.x + rect.w * x as f32 / w as f32,
                rect.y + rect.h * y as f32 / h as f32,
            );
            turn(point, rect.center(), self.rotation(id, format))
        };
        let (a, b) = (at(left, top), at(right, bottom));
        crop_to(self, format, id, a, b);
        self.deselect_area();
        true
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
        // A new box, begun and ended between the handles of the frame.
        let (from, to) = (
            at(before.x + before.w * 0.25, before.y + 1.0),
            at(before.x + before.w * 0.75, before.bottom() - 1.0),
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
    fn dragging_a_handle_of_the_crop_frame_moves_that_side_only() {
        for degrees in [0.0, 180.0] {
            let (mut editor, id) = editor_with_photo();
            editor.run_step([Command::SetRotation { id, degrees }]);
            editor.selection = vec![id];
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
            // The handle in the middle of the side seen on the left, dragged to
            // the middle of the picture.
            let middle = before.y + before.h / 2.0;
            let from = at(before.x, middle);
            let to = at(before.x + before.w / 2.0, middle + 20.0);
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
            let after = layer.placements[&format].rect;
            assert!(
                (after.w - before.w / 2.0).abs() < 3.0,
                "{degrees} {after:?}"
            );
            assert!((after.h - before.h).abs() < 0.01, "{degrees} {after:?}");
            assert!((after.right() - before.right()).abs() < 3.0, "{after:?}");
            // Ready for the next side.
            assert_eq!(editor.tool, Tool::Crop);
            // Upside down, the left of the screen is the right of the picture.
            let crop = layer.props(format).framing.crop.unwrap();
            let x = if degrees == 0.0 { 20.0 } else { 0.0 };
            assert!((crop.x - x).abs() < 0.5, "{degrees} {crop:?}");
        }
    }

    #[test]
    fn dragging_inside_a_selection_moves_its_outline() {
        use tandem_core::raster_tools::{Combine, MaskShape};
        let (mut editor, id) = editor_with_photo();
        editor.selection = vec![id];
        editor.tool = Tool::Area;
        let left = SourceRect::new(0.0, 0.0, 20.0, 20.0);
        editor.select_area(id, MaskShape::Rect { rect: left }, Combine::Replace);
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
        let placed = editor.doc.layer(id).unwrap().placements[&format].rect;
        let board = canvas.board(&editor.doc, format).unwrap();
        let at = |x: f32| {
            let y = placed.y + placed.h / 2.0;
            canvas.to_screen(board.min + egui::vec2(placed.x + placed.w * x, y))
        };
        let (from, to) = (at(0.25), at(0.75));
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

        let parts = &editor.area.as_ref().unwrap().mask.parts;
        let MaskShape::Moved { x, y, .. } = parts[0].shape else {
            panic!("{parts:?}");
        };
        assert!((x - 20.0).abs() < 0.5 && y.abs() < 0.5, "{x} {y}");

        // A click inside it, without dragging, lets go.
        frame(&mut canvas, &mut editor, vec![button(to, true)]);
        frame(&mut canvas, &mut editor, vec![button(to, false)]);
        assert!(editor.area.is_none());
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
    fn cropping_to_a_selection_keeps_the_box_around_it() {
        use tandem_core::raster_tools::{Combine, MaskShape};
        for degrees in [0.0, 180.0] {
            let (mut editor, id) = editor_with_photo();
            let format = editor.active;
            editor.run_step([Command::SetRotation { id, degrees }]);
            let before = editor.doc.layer(id).unwrap().placements[&format].rect;
            editor.selection = vec![id];
            assert!(!editor.crop_to_selection());
            // The right half of the photo, as stored.
            let rect = SourceRect::new(20.0, 0.0, 20.0, 20.0);
            editor.select_area(id, MaskShape::Rect { rect }, Combine::Replace);
            assert!(editor.crop_to_selection());
            assert!(editor.area.is_none());
            let layer = editor.doc.layer(id).unwrap();
            let after = layer.placements[&format].rect;
            assert!((after.w - before.w / 2.0).abs() < 2.0, "{after:?}");
            // Upside down, that half is on the left.
            let x = if degrees == 0.0 {
                before.x + before.w / 2.0
            } else {
                before.x
            };
            assert!((after.x - x).abs() < 2.0, "{after:?}");
            let crop = layer.props(format).framing.crop.unwrap();
            assert!((crop.x - 20.0).abs() < 0.5, "{crop:?}");
        }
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
