//! The Width tool, as in Illustrator: press on a line and drag away from it to
//! make it thicker or thinner there. Dragging a width along the line moves it,
//! dragging either side of it changes it, and Delete takes it away.

use eframe::egui::{self, Color32, Pos2, Stroke, Vec2 as ScreenVec};
use tandem_core::vector_tools::kurbo::{ParamCurve, ParamCurveArclen, ParamCurveNearest};
use tandem_core::vector_tools::{Path, Point, Subpath, Vec2};
use tandem_core::{
    Command, Document, FormatId, LayerId, LayerKind, LineProfile, LineStyle, Value, WIDTH_POINTS,
    Widths,
};
use tandem_i18n::tr;

use crate::editor::{Editor, Tool};

use super::vector::Gesture;
use super::*;

const ACCURACY: f64 = 1e-3;
/// How near two positions along a line are to count as one.
const SAME_PLACE: f64 = 1e-3;

/// A width being dragged.
pub(super) struct Widening {
    id: LayerId,
    format: FormatId,
    /// The part of the path it is on.
    part: usize,
    closed: bool,
    /// Widths that stay as they are.
    others: Vec<(f64, f64)>,
    /// The one in hand: position and width.
    held: (f64, f64),
    /// Whether the drag moves it along the line or sets how wide it is.
    /// Unknown until the pointer shows which way it goes.
    moving: Option<bool>,
    start: Pos2,
    moved: bool,
}

/// A segment of `sub` and how much of it lies before `at`, a share of the
/// whole length.
fn locate(sub: &Subpath, at: f64) -> Option<(Point, Vec2)> {
    let lengths: Vec<f64> = sub.segments().map(|s| s.arclen(ACCURACY)).collect();
    let mut left = at.clamp(0.0, 1.0) * lengths.iter().sum::<f64>();
    for (i, (segment, &length)) in sub.segments().zip(&lengths).enumerate() {
        if length > 0.0 && (left <= length || i + 1 == lengths.len()) {
            let t = segment.inv_arclen(left.min(length), ACCURACY);
            // Handles of no length have no direction right at the end.
            let near = t.clamp(1e-4, 1.0 - 1e-4);
            let direction = segment.eval(near + 1e-4) - segment.eval(near - 1e-4);
            let direction = if direction.hypot() > 0.0 {
                direction.normalize()
            } else {
                Vec2::new(1.0, 0.0)
            };
            return Some((segment.eval(t), direction));
        }
        left -= length;
    }
    None
}

/// The place on `path` nearest `point`: the part, the share of its length and
/// how far it is.
fn nearest(path: &Path, point: Point) -> Option<(usize, f64, f64)> {
    let mut best: Option<(usize, f64, f64)> = None;
    for (part, sub) in path.subpaths.iter().enumerate() {
        let total: f64 = sub.segments().map(|s| s.arclen(ACCURACY)).sum();
        if total <= 0.0 {
            continue;
        }
        let mut before = 0.0;
        for segment in sub.segments() {
            let hit = segment.nearest(point, ACCURACY);
            let distance = hit.distance_sq.sqrt();
            if best.is_none_or(|b| distance < b.2) {
                let along = before + segment.subsegment(0.0..hit.t).arclen(ACCURACY);
                best = Some((part, (along / total).clamp(0.0, 1.0), distance));
            }
            before += segment.arclen(ACCURACY);
        }
    }
    best
}

/// The width at `at`, changing evenly between the places given, in order.
fn width_at(points: &[(f64, f64)], at: f64) -> f64 {
    let after = points.iter().position(|p| p.0 >= at);
    match after {
        None => points.last().map_or(1.0, |p| p.1),
        Some(0) => points[0].1,
        Some(i) => {
            let ((a, from), (b, to)) = (points[i - 1], points[i]);
            if b - a < 1e-9 {
                to
            } else {
                from + (to - from) * (at - a) / (b - a)
            }
        }
    }
}

fn is_end(at: f64) -> bool {
    !(SAME_PLACE..=1.0 - SAME_PLACE).contains(&at)
}

/// The profile with these widths, which is uniform when none differs.
fn profile_of(points: Vec<(f64, f64)>) -> LineProfile {
    if points.iter().all(|p| (p.1 - 1.0).abs() < 1e-3) {
        LineProfile::Uniform
    } else {
        LineProfile::Custom(Widths::from(points))
    }
}

/// A shape's line as it shows in one format.
struct Line {
    path: Path,
    style: LineStyle,
    /// Half the plain width, in format pixels.
    half: f64,
}

fn line_of(doc: &Document, id: LayerId, format: FormatId) -> Option<Line> {
    let layer = doc.layer(id)?;
    if !matches!(
        layer.kind,
        LayerKind::Path | LayerKind::Rect | LayerKind::Ellipse
    ) {
        return None;
    }
    let props = layer.props(format);
    let scale = layer.placements.get(&format)?.scale;
    if layer.locked || !props.visible {
        return None;
    }
    let visible = props.stroke[3] > 0;
    Some(Line {
        path: doc.shown_outline(id, format)?,
        style: props.line,
        half: if visible {
            f64::from(props.stroke_width * scale) / 2.0
        } else {
            0.0
        },
    })
}

/// What a press on a line takes hold of.
struct Grab {
    part: usize,
    others: Vec<(f64, f64)>,
    held: (f64, f64),
    moving: Option<bool>,
}

/// The width under `at`: an existing one, by its point or its sides, or a new
/// one where `at` is on the line.
fn grab(line: &Line, at: Point, reach: f64) -> Option<Grab> {
    let mut points = line.style.profile.points();
    // An existing width, its sides before its point.
    let mut found: Option<(usize, usize, Option<bool>, f64)> = None;
    for (part, sub) in line.path.subpaths.iter().enumerate() {
        for (i, &(place, width)) in points.iter().enumerate() {
            let Some((on, direction)) = locate(sub, place) else {
                continue;
            };
            let side = direction.turn_90() * (line.half * width);
            let dot = on.distance(at);
            let edge = (on + side).distance(at).min((on - side).distance(at));
            let (distance, moving) = if line.half * width > reach && edge <= reach && edge < dot {
                (edge, Some(false))
            } else if dot <= reach {
                // An end stays at its end; elsewhere the drag shows which.
                (dot, is_end(place).then_some(false))
            } else {
                continue;
            };
            if found.is_none_or(|f| distance < f.3) {
                found = Some((part, i, moving, distance));
            }
        }
    }
    // The widths of an even line are only there once one is dragged.
    if line.style.profile != LineProfile::Uniform
        && let Some((part, i, moving, _)) = found
    {
        let held = points.remove(i);
        return Some(Grab {
            part,
            others: points,
            held,
            moving,
        });
    }
    let (part, place, distance) = nearest(&line.path, at)?;
    if distance > reach.max(line.half * width_at(&points, place)) {
        return None;
    }
    let held = (place, width_at(&points, place));
    // On top of an end, it is the end that changes.
    points.retain(|p| (p.0 - place).abs() >= SAME_PLACE);
    Some(Grab {
        part,
        others: points,
        held,
        moving: Some(false),
    })
}

impl Canvas {
    pub(super) fn width_press(&mut self, editor: &mut Editor, pos: Pos2) {
        let format = self
            .format_at(&editor.doc, pos)
            .map_or(editor.active, |(format, ..)| format);
        editor.active = format;
        let at = self.point_in(&editor.doc, format, pos);
        let reach = f64::from(HANDLE_REACH / self.zoom);
        // The selected shape first, then the others from the top down.
        let mut ids = editor.selection.clone();
        ids.extend(editor.doc.layers.iter().rev().map(|l| l.id));
        let mut bare = false;
        for id in ids {
            let Some(line) = line_of(&editor.doc, id, format) else {
                continue;
            };
            let Some(grab) = grab(&line, at, reach) else {
                continue;
            };
            if line.half <= 0.0 {
                bare = true;
                continue;
            }
            editor.selection = vec![id];
            if grab.others.len() >= WIDTH_POINTS {
                editor.say("This line is full of widths. Drag one, or press Delete on it.");
                return;
            }
            let existing = line.style.profile != LineProfile::Uniform
                && (width_at(&line.style.profile.points(), grab.held.0) - grab.held.1).abs() < 1e-9;
            self.vector.width_pick = existing.then_some((id, grab.held.0));
            self.vector.gesture = Gesture::Width(Box::new(Widening {
                id,
                format,
                part: grab.part,
                closed: line.path.subpaths[grab.part].closed,
                others: grab.others,
                held: grab.held,
                moving: grab.moving,
                start: pos,
                moved: false,
            }));
            self.drag = Drag::Vector;
            return;
        }
        editor.say(if bare {
            tr("This shape has no line to widen. Give it one in Properties.")
        } else {
            tr("Press on a shape's line and drag away from it.")
        });
    }

    pub(super) fn width_drag(&mut self, editor: &mut Editor, drag: &mut Widening, pos: Pos2) {
        if !drag.moved && (pos - drag.start).length() < DRAG_START {
            return;
        }
        drag.moved = true;
        let Some(mut line) = line_of(&editor.doc, drag.id, drag.format) else {
            return;
        };
        let Some(sub) = line.path.subpaths.get(drag.part) else {
            return;
        };
        let at = self.point_in(&editor.doc, drag.format, pos);
        let Some((on, direction)) = locate(sub, drag.held.0) else {
            return;
        };
        let moving = *drag.moving.get_or_insert_with(|| {
            let way: ScreenVec = pos - drag.start;
            let way = Vec2::new(f64::from(way.x), f64::from(way.y));
            way.dot(direction).abs() > way.cross(direction).abs()
        });
        if moving {
            let alone = Path::new(vec![sub.clone()]);
            if let Some((_, place, _)) = nearest(&alone, at) {
                drag.held.0 = place.clamp(SAME_PLACE, 1.0 - SAME_PLACE);
            }
        } else if line.half > 0.0 {
            drag.held.1 = (at - on).cross(direction).abs() / line.half;
        }
        let mut points = drag.others.clone();
        points.retain(|p| (p.0 - drag.held.0).abs() >= SAME_PLACE);
        points.push(drag.held);
        // Where a closed line meets itself, its start and end are one.
        if drag.closed && is_end(drag.held.0) {
            for p in points.iter_mut().filter(|p| is_end(p.0)) {
                p.1 = drag.held.1;
            }
        }
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        line.style.profile = profile_of(points);
        editor.run(Command::Set {
            id: drag.id,
            value: Value::Line(line.style),
        });
        self.vector.width_pick = Some((drag.id, drag.held.0));
    }

    /// Takes away the picked width. An end goes back to the plain width.
    /// False when none is picked, so that Delete means what it usually does.
    pub(super) fn delete_width(&mut self, editor: &mut Editor) -> bool {
        let Some((id, place)) = self.vector.width_pick.take() else {
            return false;
        };
        let Some(mut line) = line_of(&editor.doc, id, editor.active) else {
            return false;
        };
        if editor.selection != [id] || line.style.profile == LineProfile::Uniform {
            return false;
        }
        let mut points = line.style.profile.points();
        if is_end(place) {
            for p in points
                .iter_mut()
                .filter(|p| (p.0 - place).abs() < SAME_PLACE)
            {
                p.1 = 1.0;
            }
        } else {
            points.retain(|p| (p.0 - place).abs() >= SAME_PLACE);
        }
        line.style.profile = profile_of(points);
        editor.run(Command::Set {
            id,
            value: Value::Line(line.style),
        });
        editor.commit();
        true
    }

    /// The selected line's widths, drawn across it.
    pub(super) fn paint_widths(&self, painter: &egui::Painter, editor: &Editor, accent: Color32) {
        if editor.tool != Tool::Width {
            return;
        }
        let &[id] = &editor.selection[..] else {
            return;
        };
        let Some(line) = line_of(&editor.doc, id, editor.active) else {
            return;
        };
        let Some(board) = self.board(&editor.doc, editor.active) else {
            return;
        };
        self.paint_path(painter, board, &line.path, accent);
        if line.style.profile == LineProfile::Uniform {
            return;
        }
        for sub in &line.path.subpaths {
            for (place, width) in line.style.profile.points() {
                let Some((on, direction)) = locate(sub, place) else {
                    continue;
                };
                let side = direction.turn_90() * (line.half * width);
                let ends = [on + side, on - side].map(|p| self.point_on_screen(board, p));
                painter.line_segment(ends, Stroke::new(1.0, accent));
                for end in ends {
                    painter.circle(end, 3.0, Color32::WHITE, Stroke::new(1.0, accent));
                }
                let picked = self
                    .vector
                    .width_pick
                    .is_some_and(|p| p.0 == id && (p.1 - place).abs() < SAME_PLACE);
                self.paint_anchor(painter, board, on, picked, accent);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector::tests::Window;
    use super::*;
    use eframe::egui::Key;

    /// A window with one level line selected, 40 pixels wide.
    fn line() -> (Window, LayerId) {
        let mut w = Window::new(Tool::Line);
        w.drag((200.0, 400.0), (600.0, 400.0));
        let id = w.editor.doc.layers[0].id;
        w.editor.tool = Tool::Width;
        w.editor.selection = vec![id];
        w.editor.set_selected(Value::StrokeWidth(40.0));
        w.editor.commit();
        (w, id)
    }

    fn widths(w: &Window, id: LayerId) -> Vec<(f64, f64)> {
        let layer = w.editor.doc.layer(id).unwrap();
        match layer.props(w.editor.active).line.profile {
            LineProfile::Custom(widths) => widths.into(),
            LineProfile::Uniform => Vec::new(),
            other => panic!("{other:?}"),
        }
    }

    fn half(w: &Window, id: LayerId) -> f32 {
        line_of(&w.editor.doc, id, w.editor.active).unwrap().half as f32
    }

    #[test]
    fn dragging_away_from_a_line_widens_it_there() {
        let (mut w, id) = line();
        let half = half(&w, id);
        // A click alone changes nothing.
        w.drag((300.0, 400.0), (300.0, 400.0));
        assert!(widths(&w, id).is_empty());
        w.drag((300.0, 400.0), (300.0, 400.0 - 3.0 * half));
        let points = widths(&w, id);
        assert_eq!(points.len(), 3, "{points:?}");
        assert_eq!((points[0], points[2]), ((0.0, 1.0), (1.0, 1.0)));
        assert!((points[1].0 - 0.25).abs() < 0.01, "{points:?}");
        assert!((points[1].1 - 3.0).abs() < 0.1, "{points:?}");
        // One drag is one step.
        w.editor.undo();
        assert!(widths(&w, id).is_empty());
    }

    #[test]
    fn a_width_moves_along_the_line_and_delete_takes_it_away() {
        let (mut w, id) = line();
        let half = half(&w, id);
        w.drag((300.0, 400.0), (300.0, 400.0 - 8.0 * half));
        // Along the line: the same width, further on.
        w.drag((300.0, 400.0), (500.0, 400.0));
        let points = widths(&w, id);
        assert_eq!(points.len(), 3, "{points:?}");
        assert!((points[1].0 - 0.75).abs() < 0.01, "{points:?}");
        assert!((points[1].1 - 8.0).abs() < 0.2, "{points:?}");
        // By its side: the same place, narrower.
        w.drag((500.0, 400.0 - 8.0 * half), (500.0, 400.0 - 5.0 * half));
        let points = widths(&w, id);
        assert!((points[1].1 - 5.0).abs() < 0.2, "{points:?}");
        w.key(Key::Delete);
        assert!(widths(&w, id).is_empty());
        assert_eq!(w.editor.doc.layers.len(), 1);
    }

    #[test]
    fn the_width_shows_in_every_format_until_one_is_edited_alone() {
        let (mut w, id) = line();
        let half = half(&w, id);
        w.drag((400.0, 400.0), (400.0, 400.0 - 4.0 * half));
        let story = w.editor.doc.formats[1].id;
        let profile =
            |w: &Window, format| w.editor.doc.layer(id).unwrap().props(format).line.profile;
        assert_eq!(profile(&w, story), profile(&w, w.editor.active));
        assert_ne!(profile(&w, story), LineProfile::Uniform);
        assert_eq!(width_at(&[(0.0, 0.0), (1.0, 2.0)], 0.25), 0.5);
    }
}
