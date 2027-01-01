//! The gradient of the selected layer drawn over it while the Gradient tool is
//! in hand, as in Illustrator: drag either end, drag a colour stop along the
//! line, click the line for a new stop, and pull a stop off it or Alt-click it
//! to remove it.

use eframe::egui::{self, Color32, Modifiers, Pos2, Stroke, Vec2, vec2};
use tandem_core::vector_tools::kurbo::Point;
use tandem_core::vector_tools::paint::{Color, Stop};
use tandem_core::{FormatId, Gradient, GradientKind};

use super::Canvas;
use super::vector::Gesture;
use crate::editor::{Editor, box_point, box_unit};

/// How near a handle, in screen points, a press takes hold of it.
const REACH: f32 = 8.0;
/// How far under the line the stops hang.
const HANG: f32 = 12.0;
/// A stop dragged this far from the line comes off.
const OFF: f32 = 40.0;

/// What a press takes hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Hold {
    Start,
    End,
    Stop(usize),
}

/// The selected layer's gradient as it shows on screen.
pub(super) struct Shown {
    gradient: Gradient,
    start: Pos2,
    end: Pos2,
}

impl Shown {
    /// Where stop `offset` hangs.
    fn stop_at(&self, offset: f64) -> Pos2 {
        let along = self.end - self.start;
        let down = if along.length() > 0.5 {
            let n = vec2(-along.y, along.x).normalized();
            // Below the line, whichever way it runs.
            if n.y < 0.0 { -n } else { n }
        } else {
            vec2(0.0, 1.0)
        };
        self.start + along * offset as f32 + down * HANG
    }

    /// How far along the line `pos` is, and how far from it.
    fn project(&self, pos: Pos2) -> (f32, f32) {
        let along = self.end - self.start;
        let from = pos - self.start;
        let t = (from.dot(along) / along.length_sq().max(0.001)).clamp(0.0, 1.0);
        (t, (from - along * t).length())
    }

    /// Only these run from one end to the other.
    fn has_line_stops(&self) -> bool {
        !matches!(self.gradient.kind, GradientKind::Conic { .. })
    }
}

/// The ends of a gradient in the layer's unit box.
fn ends(kind: &GradientKind) -> (Point, Point) {
    match *kind {
        GradientKind::Linear { from, to } => (from, to),
        GradientKind::Radial { center, radius } => (center, center + (radius, 0.0)),
        GradientKind::Conic { center, start_deg } => {
            let (sin, cos) = start_deg.to_radians().sin_cos();
            (center, center + (cos * 0.35, sin * 0.35))
        }
    }
}

/// The colour the gradient has at `offset`.
fn colour_at(stops: &[Stop], offset: f64) -> Color {
    let after = stops.iter().position(|s| s.offset >= offset);
    let (a, b) = match after {
        Some(0) => return stops[0].color,
        Some(i) => (stops[i - 1], stops[i]),
        None => return stops.last().map_or(Color([0, 0, 0, 255]), |s| s.color),
    };
    let t = (offset - a.offset) / (b.offset - a.offset).max(1e-6);
    let mix = |i: usize| {
        let (x, y) = (f64::from(a.color.0[i]), f64::from(b.color.0[i]));
        (x + (y - x) * t).round() as u8
    };
    Color([mix(0), mix(1), mix(2), mix(3)])
}

impl Canvas {
    /// The gradient of the selected layer, where it shows in `format`.
    pub(super) fn shown_gradient(&self, editor: &mut Editor, format: FormatId) -> Option<Shown> {
        let filled = editor.gradient(format)?;
        let board = self.board(&editor.doc, format)?;
        let screen = |p: Point| {
            let unit = (p.x as f32, p.y as f32);
            let (x, y) = box_point(filled.rect, filled.rotation, unit);
            self.to_screen(board.min + vec2(x, y))
        };
        let (start, end) = ends(&filled.gradient.kind);
        Some(Shown {
            start: screen(start),
            end: screen(end),
            gradient: filled.gradient,
        })
    }

    /// Takes hold of a handle of the gradient, adds a stop or removes one.
    /// True when the press is dealt with here.
    pub(super) fn press_gradient(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        pos: Pos2,
        modifiers: Modifiers,
    ) -> bool {
        let Some(shown) = self.shown_gradient(editor, format) else {
            return false;
        };
        let mut gradient = shown.gradient.clone();
        let stop = shown.has_line_stops().then(|| {
            (gradient.stops.iter())
                .map(|s| shown.stop_at(s.offset).distance(pos))
                .enumerate()
                .filter(|(_, far)| *far <= REACH)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        });
        let hold = match stop.flatten() {
            Some(i) if modifiers.alt => {
                if gradient.stops.len() > 2 {
                    gradient.stops.remove(i);
                    editor.set_gradient(format, gradient);
                    editor.commit();
                }
                self.vector.gesture = Gesture::Idle;
                return true;
            }
            Some(i) => Hold::Stop(i),
            None if shown.start.distance(pos) <= REACH => Hold::Start,
            None if shown.end.distance(pos) <= REACH => Hold::End,
            None => {
                let (t, far) = shown.project(pos);
                let inside = t > 0.0 && t < 1.0;
                if !(shown.has_line_stops() && inside && far <= REACH) {
                    return false;
                }
                let offset = f64::from(t);
                let color = colour_at(&gradient.stops, offset);
                let at = gradient.stops.iter().filter(|s| s.offset <= offset).count();
                gradient.stops.insert(at, Stop { offset, color });
                editor.set_gradient(format, gradient.clone());
                Hold::Stop(at)
            }
        };
        self.vector.gesture = Gesture::GradientHandle {
            format,
            hold,
            base: gradient,
            was: shown.gradient,
        };
        true
    }

    /// Moves the handle held, starting each time from the gradient as pressed.
    pub(super) fn drag_gradient_handle(
        &self,
        editor: &mut Editor,
        format: FormatId,
        hold: Hold,
        base: &Gradient,
        pos: Pos2,
        modifiers: Modifiers,
    ) {
        let Some(filled) = editor.gradient(format) else {
            return;
        };
        let (x, y) = self.in_format(&editor.doc, format, pos);
        let (x, y) = box_unit(filled.rect, filled.rotation, (x, y));
        let mut at = Point::new(f64::from(x), f64::from(y));
        let mut gradient = base.clone();
        match hold {
            Hold::Stop(i) => {
                // Where the line is now, which a stop does not move.
                let Some(shown) = self.shown_gradient(editor, format) else {
                    return;
                };
                let (t, far) = shown.project(pos);
                let Some(mut stop) = gradient.stops.get(i).copied() else {
                    return;
                };
                gradient.stops.remove(i);
                if far <= OFF || gradient.stops.len() < 2 {
                    stop.offset = f64::from(t);
                    let at = gradient.stops.iter().filter(|s| s.offset <= stop.offset);
                    gradient.stops.insert(at.count(), stop);
                }
            }
            Hold::Start | Hold::End => {
                let (from, to) = ends(&gradient.kind);
                let other = if hold == Hold::Start { to } else { from };
                if modifiers.shift {
                    // Level, upright or at 45°, as the box shows it.
                    let size = (f64::from(filled.rect.w), f64::from(filled.rect.h));
                    let away = Vec2::new(
                        ((at.x - other.x) * size.0) as f32,
                        ((at.y - other.y) * size.1) as f32,
                    );
                    let eighth = std::f32::consts::FRAC_PI_4;
                    let angle = (away.angle() / eighth).round() * eighth;
                    let away = Vec2::angled(angle) * away.length();
                    at = Point::new(
                        other.x + f64::from(away.x) / size.0.max(0.001),
                        other.y + f64::from(away.y) / size.1.max(0.001),
                    );
                }
                gradient.kind = match (gradient.kind, hold) {
                    (GradientKind::Linear { to, .. }, Hold::Start) => {
                        GradientKind::Linear { from: at, to }
                    }
                    (GradientKind::Linear { from, .. }, _) => GradientKind::Linear { from, to: at },
                    (GradientKind::Radial { radius, .. }, Hold::Start) => {
                        GradientKind::Radial { center: at, radius }
                    }
                    (GradientKind::Radial { center, .. }, _) => GradientKind::Radial {
                        center,
                        radius: center.distance(at),
                    },
                    (GradientKind::Conic { start_deg, .. }, Hold::Start) => GradientKind::Conic {
                        center: at,
                        start_deg,
                    },
                    (GradientKind::Conic { center, .. }, _) => GradientKind::Conic {
                        center,
                        start_deg: (at - center).atan2().to_degrees(),
                    },
                };
            }
        }
        editor.set_gradient(format, gradient);
    }

    pub(super) fn paint_gradient(
        &self,
        painter: &egui::Painter,
        editor: &mut Editor,
        accent: Color32,
    ) {
        let Some(shown) = self.shown_gradient(editor, editor.active) else {
            return;
        };
        let line = [shown.start, shown.end];
        painter.line_segment(line, Stroke::new(3.5, Color32::WHITE));
        painter.line_segment(line, Stroke::new(1.5, accent));
        painter.circle(shown.start, 5.0, Color32::WHITE, Stroke::new(1.5, accent));
        let end = egui::Rect::from_center_size(shown.end, Vec2::splat(9.0));
        painter.rect(
            end,
            0.0,
            Color32::WHITE,
            Stroke::new(1.5, accent),
            egui::StrokeKind::Middle,
        );
        if shown.has_line_stops() {
            for stop in &shown.gradient.stops {
                let [r, g, b, a] = stop.color.0;
                let at = shown.stop_at(stop.offset);
                painter.circle(at, 6.5, Color32::WHITE, Stroke::new(1.0, accent));
                painter.circle_filled(at, 4.5, Color32::from_rgba_unmultiplied(r, g, b, a));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_stop_takes_the_colour_already_there() {
        let stop = |offset, grey| Stop {
            offset,
            color: Color([grey, grey, grey, 255]),
        };
        let stops = [stop(0.2, 0), stop(0.8, 200)];
        assert_eq!(colour_at(&stops, 0.5), Color([100, 100, 100, 255]));
        assert_eq!(colour_at(&stops, 0.0), stops[0].color);
        assert_eq!(colour_at(&stops, 1.0), stops[1].color);
    }
}
