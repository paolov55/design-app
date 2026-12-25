//! The Measure tool: drag to read the distance and angle between two points,
//! as with Illustrator's Measure and Photoshop's Ruler. Nothing in the design
//! changes.

use eframe::egui::{Align2, Color32, FontId, Modifiers, Painter, Pos2, Stroke, vec2};
use tandem_core::{Document, FormatId};
use tandem_i18n::trf;

use crate::editor::{Editor, Tool};
use crate::theme;

use super::*;

/// The line on screen, kept in the pixels of the format it was drawn in.
#[derive(Clone, Copy)]
pub(super) struct Tape {
    format: FormatId,
    from: (f32, f32),
    to: (f32, f32),
}

impl Tape {
    fn across(&self) -> (f32, f32) {
        (self.to.0 - self.from.0, self.to.1 - self.from.1)
    }

    /// What it reads. Angles go anticlockwise from the horizontal.
    fn reading(&self) -> String {
        let (w, h) = self.across();
        let angle = (-h).atan2(w).to_degrees();
        // No "-0" for a flat line.
        let angle = if angle.abs() < 0.05 { 0.0 } else { angle };
        trf!(
            "{h} px  {angle}°\nW {abs}  H {abs2}",
            h = format!("{:.0}", w.hypot(h)),
            angle = format!("{:.1}", angle),
            abs = format!("{:.0}", w.abs()),
            abs2 = format!("{:.0}", h.abs())
        )
    }
}

impl Canvas {
    pub(super) fn begin_measure(
        &mut self,
        editor: &mut Editor,
        pos: Pos2,
        under: Option<(FormatId, f32, f32)>,
    ) {
        let format = under.map_or(editor.active, |u| u.0);
        editor.active = format;
        let at = self.in_format(&editor.doc, format, pos);
        self.tape = Some(Tape {
            format,
            from: at,
            to: at,
        });
        self.drag = Drag::Measure;
    }

    pub(super) fn update_measure(&mut self, doc: &Document, pos: Pos2, modifiers: Modifiers) {
        let Some(mut tape) = self.tape else {
            return;
        };
        tape.to = self.in_format(doc, tape.format, pos);
        if modifiers.shift {
            let (w, h) = tape.across();
            let step = std::f32::consts::FRAC_PI_4;
            let angle = (h.atan2(w) / step).round() * step;
            let length = w.hypot(h);
            tape.to = (
                tape.from.0 + length * angle.cos(),
                tape.from.1 + length * angle.sin(),
            );
        }
        self.tape = Some(tape);
    }

    pub(super) fn paint_tape(&self, painter: &Painter, editor: &Editor, accent: Color32) {
        let Some(tape) = self.tape.filter(|_| editor.tool == Tool::Measure) else {
            return;
        };
        let Some(board) = self.board(&editor.doc, tape.format) else {
            return;
        };
        let [from, to] = [tape.from, tape.to].map(|(x, y)| self.to_screen(board.min + vec2(x, y)));
        // A bare click leaves nothing behind.
        if from.distance(to) < DRAG_START {
            return;
        }
        // White under the accent, to show on any design.
        painter.line_segment([from, to], Stroke::new(3.0, Color32::WHITE));
        painter.line_segment([from, to], Stroke::new(1.0, accent));
        for end in [from, to] {
            painter.circle(end, 3.5, Color32::WHITE, Stroke::new(1.5, accent));
        }
        let text = painter.layout_no_wrap(tape.reading(), FontId::proportional(11.0), theme::TEXT);
        let at = Align2::LEFT_TOP.anchor_size(to + vec2(14.0, 14.0), text.size());
        painter.rect_filled(at.expand(5.0), 4.0, theme::CANVAS);
        painter.galley(at.min, text, theme::TEXT);
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;

    #[test]
    fn a_drag_reads_the_distance_and_angle() {
        let mut w = Window::new(Tool::Measure);
        w.drag((100.0, 400.0), (400.0, 100.0));
        let tape = w.canvas.tape.unwrap();
        let (across, down) = tape.across();
        assert!((across - 300.0).abs() < 2.0 && (down + 300.0).abs() < 2.0);
        assert!(
            tape.reading().starts_with("424 px  45.0°"),
            "{}",
            tape.reading()
        );
        assert!(w.editor.doc.layers.is_empty());
    }

    #[test]
    fn a_flat_line_reads_zero_degrees() {
        let tape = Tape {
            format: 1,
            from: (10.0, 5.0),
            to: (110.0, 5.0),
        };
        assert_eq!(tape.reading(), "100 px  0.0°\nW 100  H 0");
    }
}
