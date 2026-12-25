//! Image > Distort corners: the four corners of a picture can be dragged one by
//! one, to lay a screenshot onto a phone or a poster onto a wall.

use eframe::egui::{Color32, Key, Modifiers, Painter, Pos2, Shape, Stroke, vec2};
use tandem_core::{LayerId, photo, turn};

use crate::editor::{Editor, Tool};
use crate::theme;

use super::*;

impl Canvas {
    /// Leaves the mode once the picture is let go of, or with Enter.
    pub(super) fn settle_pins(&self, ui: &egui::Ui, editor: &mut Editor) {
        let Some(id) = editor.distorting else {
            return;
        };
        let typing = ui.ctx().egui_wants_keyboard_input();
        let done = !typing && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        if done || editor.selection != [id] || editor.tool != Tool::Move {
            editor.distorting = None;
        }
    }

    /// Where the corners of the picture being distorted are on screen.
    fn pins(&self, editor: &mut Editor) -> Option<(LayerId, [Pos2; 4])> {
        let id = editor.distorting?;
        let format = editor.active;
        let corners = editor.corners(id);
        let degrees = editor.rotation(id, format);
        let rect = editor.rect(id, format)?;
        let board = self.board(&editor.doc, format)?;
        let props = editor.doc.layer(id)?.props(format);
        let asset = editor.doc.asset(props.asset?)?;
        // The box shows the picture through a crop, turn or flip, which is
        // affine: three of its corners say where any point of the picture goes.
        let source = |u, v| photo::source_point(asset, &props, rect.w / rect.h, u, v);
        let (o, x, y) = (source(0.0, 0.0), source(1.0, 0.0), source(0.0, 1.0));
        let (ax, ay, bx, by) = (x.x - o.x, x.y - o.y, y.x - o.x, y.y - o.y);
        let det = ax * by - ay * bx;
        if det.abs() < 1e-6 {
            return None;
        }
        let (width, height) = (asset.width() as f32, asset.height() as f32);
        let on_screen = corners.map(|[cx, cy]| {
            let (px, py) = (cx * width - o.x, cy * height - o.y);
            let (u, v) = ((px * by - py * bx) / det, (py * ax - px * ay) / det);
            let point = (rect.x + u * rect.w, rect.y + v * rect.h);
            let (px, py) = turn(point, rect.center(), degrees);
            self.to_screen(board.min + vec2(px, py))
        });
        Some((id, on_screen))
    }

    /// The corner under the pointer.
    pub(super) fn pin_at(&self, editor: &mut Editor, pos: Pos2) -> Option<(LayerId, usize)> {
        let (id, pins) = self.pins(editor)?;
        (0..4)
            .map(|i| (i, pins[i].distance(pos)))
            .filter(|(_, d)| *d <= HANDLE_REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| (id, i))
    }

    pub(super) fn update_pin(&self, editor: &mut Editor, id: LayerId, index: usize, pos: Pos2) {
        let format = editor.active;
        let Some(at) = self.in_picture(editor, format, id, pos) else {
            return;
        };
        let size = editor
            .doc
            .layer(id)
            .and_then(|l| l.props(format).asset)
            .and_then(|a| editor.doc.asset(a))
            .map(|a| (a.width() as f32, a.height() as f32));
        if let Some((w, h)) = size {
            editor.move_corner(id, index, [at.x / w, at.y / h]);
        }
    }

    pub(super) fn paint_pins(&self, painter: &Painter, editor: &mut Editor) {
        let Some((_, pins)) = self.pins(editor) else {
            return;
        };
        painter.add(Shape::closed_line(
            pins.to_vec(),
            Stroke::new(1.0, theme::SHARED),
        ));
        for pin in pins {
            painter.circle(pin, 5.0, Color32::WHITE, Stroke::new(1.5, theme::SHARED));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;

    #[test]
    fn dragging_a_corner_of_a_picture_pins_it_there() {
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 40, 20);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[90u8; 40 * 20 * 4]).unwrap();
        }
        let mut w = Window::new(Tool::Move);
        let id = w.editor.add_image("photo.png", png, None).unwrap();
        assert!(w.editor.distort_picture());
        w.frame(Vec::new());
        let (_, pins) = w.canvas.pins(&mut w.editor).unwrap();
        let [top_left, _, bottom_right, _] = pins;
        // The top left corner, a quarter of the way to the bottom right.
        let to = top_left + (bottom_right - top_left) / 4.0;
        w.press(top_left);
        w.release(to);
        let corners = w.editor.corners(id);
        assert!((corners[0][0] - 0.25).abs() < 0.02, "{corners:?}");
        assert!((corners[0][1] - 0.25).abs() < 0.02, "{corners:?}");
        assert_eq!(corners[2], [1.0, 1.0]);
        assert_eq!(w.editor.distorting, Some(id));
        w.editor.undo();
        assert_eq!(w.editor.corners(id)[0], [0.0, 0.0]);
    }
}
