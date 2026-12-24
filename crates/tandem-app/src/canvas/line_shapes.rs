//! The rest of Illustrator's line tools: Arc, Spiral, Rectangular grid and
//! Polar grid. Like the other shapes they are drawn by dragging; the arrow
//! keys change their counts while the button is held.

use eframe::egui::Modifiers;
use tandem_core::vector_tools::shapes::{Shape, drag_rect};
use tandem_core::vector_tools::{Affine, Anchor, Path, Point, Rect, Subpath, Vec2};

use crate::editor::{ShapeSettings, Tool};

use super::vector::Gesture;
use super::*;

/// The handle length that makes a cubic look like a quarter of an ellipse.
const KAPPA: f64 = 0.552_284_749_8;

/// Whether `tool` draws lines rather than a filled shape.
pub(super) fn is_line_shape(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::Arc | Tool::Spiral | Tool::Grid | Tool::PolarGrid
    )
}

/// The path of a drag from `a` to `b`. A click without a drag, `clicked`,
/// makes one of a usual size, `half` being half of it.
pub(super) fn line_shape(
    tool: Tool,
    (a, b): (Point, Point),
    clicked: bool,
    half: f64,
    modifiers: Modifiers,
    settings: ShapeSettings,
) -> Option<Path> {
    let b = if clicked {
        match tool {
            Tool::Spiral => a + Vec2::new(half, 0.0),
            _ => a + Vec2::new(half * 2.0, half * 2.0),
        }
    } else {
        b
    };
    match tool {
        Tool::Arc => arc(a, b, modifiers.shift),
        Tool::Spiral => spiral(a, b, modifiers.shift, settings),
        Tool::Grid | Tool::PolarGrid => {
            let rect = if clicked {
                Rect::new(a.x - half, a.y - half, a.x + half, a.y + half)
            } else {
                drag_rect(a, b, modifiers.shift, modifiers.alt)
            };
            if rect.width() < 1.0 || rect.height() < 1.0 {
                return None;
            }
            let shape = if tool == Tool::Grid {
                Shape::Grid {
                    rect,
                    columns: settings.columns,
                    rows: settings.rows,
                }
            } else {
                Shape::PolarGrid {
                    rect,
                    rings: settings.rings,
                    spokes: settings.spokes,
                }
            };
            Some(shape.to_path())
        }
        _ => None,
    }
}

/// A quarter of an ellipse that leaves `a` level and reaches `b` upright.
fn arc(a: Point, b: Point, even: bool) -> Option<Path> {
    let mut d = b - a;
    if even {
        let side = d.x.abs().max(d.y.abs());
        d = Vec2::new(side.copysign(d.x), side.copysign(d.y));
    }
    if d.hypot() < 1.0 {
        return None;
    }
    let end = a + d;
    let mut from = Anchor::corner(a);
    from.handle_out = Some(a + Vec2::new(d.x * KAPPA, 0.0));
    let mut to = Anchor::corner(end);
    to.handle_in = Some(end - Vec2::new(0.0, d.y * KAPPA));
    Some(Path::new(vec![Subpath {
        anchors: vec![from, to],
        closed: false,
    }]))
}

/// A spiral about `a` whose outer end is at `b`.
fn spiral(a: Point, b: Point, snap: bool, settings: ShapeSettings) -> Option<Path> {
    let d = b - a;
    if d.hypot() < 1.0 {
        return None;
    }
    let mut angle = d.y.atan2(d.x);
    if snap {
        let step = std::f64::consts::FRAC_PI_4;
        angle = (angle / step).round() * step;
    }
    let shape = Shape::Spiral {
        center: a,
        radius: d.hypot(),
        turns: f64::from(settings.turns),
        decay: f64::from(settings.decay),
    };
    Some(shape.to_path().transformed(Affine::rotate_about(angle, a)))
}

/// One press of an arrow key while a shape is being dragged: `up` and `right`
/// are -1, 0 or 1.
pub(super) fn step_counts(tool: Tool, settings: &mut ShapeSettings, up: i32, right: i32) {
    let step = |value: u32, by: i32, least: u32| value.saturating_add_signed(by).clamp(least, 60);
    match tool {
        Tool::Polygon => settings.sides = step(settings.sides, up, 3),
        Tool::Star => settings.points = step(settings.points, up, 3),
        Tool::Grid => {
            settings.rows = step(settings.rows, up, 1);
            settings.columns = step(settings.columns, right, 1);
        }
        Tool::PolarGrid => {
            settings.rings = step(settings.rings, up, 1);
            settings.spokes = step(settings.spokes, right, 0);
        }
        Tool::Spiral => settings.turns = (settings.turns + up as f32 * 0.25).clamp(0.25, 20.0),
        _ => {}
    }
}

impl Canvas {
    /// Whether a shape is being dragged out, which gives the arrow keys to it.
    pub(super) fn drawing_shape(&self) -> bool {
        matches!(self.vector.gesture, Gesture::Shape { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;
    use eframe::egui::Key;

    #[test]
    fn each_line_tool_adds_a_stroked_path() {
        let mut w = Window::new(Tool::Arc);
        // Anchors of the default 4 x 4 grid (a box and six lines), of four
        // rings with eight spokes, and of three turns.
        for (tool, anchors) in [
            (Tool::Arc, 2),
            (Tool::Grid, 4 + 6 * 2),
            (Tool::PolarGrid, 4 * 4 + 8 * 2),
            (Tool::Spiral, 13),
        ] {
            w.editor.tool = tool;
            w.drag((200.0, 200.0), (600.0, 500.0));
            let layer = w.editor.doc.layers.last().unwrap();
            let props = layer.props(w.editor.active);
            assert_eq!(props.fill[3], 0, "{tool:?}");
            assert!(props.stroke_width > 0.0);
            let path = w.editor.doc.outline_in(layer.id, w.editor.active);
            assert_eq!(path.unwrap().anchor_count(), anchors, "{tool:?}");
            assert_eq!(w.editor.tool, Tool::Move);
        }
    }

    #[test]
    fn arrows_change_the_counts_during_the_drag() {
        let mut settings = ShapeSettings::default();
        step_counts(Tool::Grid, &mut settings, 1, -1);
        assert_eq!((settings.rows, settings.columns), (5, 3));
        for _ in 0..10 {
            step_counts(Tool::PolarGrid, &mut settings, -1, -1);
        }
        assert_eq!((settings.rings, settings.spokes), (1, 0));

        let mut w = Window::new(Tool::Grid);
        let from = w.at(200.0, 200.0);
        w.press(from);
        w.key(Key::ArrowUp);
        w.key(Key::ArrowRight);
        assert_eq!((w.editor.shape.rows, w.editor.shape.columns), (5, 5));
    }
}
