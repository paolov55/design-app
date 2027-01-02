//! Path tools: what the pointer and keyboard do with them, and their overlays.
//! The pen is in `pen.rs` and point editing in `nodes.rs`.

use std::cell::RefCell;

use eframe::egui::{self, Color32, Key, Modifiers, Pos2, Stroke, StrokeKind, vec2};
use tandem_core::vector_tools::edit::AnchorRef;
use tandem_core::vector_tools::freehand::{FitOptions, fit};
use tandem_core::vector_tools::kurbo::{self, PathEl};
use tandem_core::vector_tools::pen::snap_45;
use tandem_core::vector_tools::shapes::{Shape, drag_rect};
use tandem_core::vector_tools::{Path, Point, Rect as PathRect, Subpath};
use tandem_core::{Document, FormatId, LayerId, Props};

use crate::editor::{Editor, Tool};

use super::curvature::Curve;
use super::line_shapes::{is_line_shape, line_shape, step_counts};
use super::nodes::NodeDrag;
use super::pen::Drawing;
use super::width_tool::Widening;
use super::*;

#[derive(Default)]
pub(super) struct VectorState {
    /// The pen path in progress.
    pub(super) drawing: Option<Drawing>,
    /// The Curvature tool's path in progress.
    pub(super) curve: Option<Curve>,
    /// Anchors picked with the node tool, in the layer `picked_in`.
    pub(super) anchors: Vec<AnchorRef>,
    pub(super) picked_in: Option<LayerId>,
    /// The width last taken hold of, for Delete: its layer and place.
    pub(super) width_pick: Option<(LayerId, f64)>,
    /// What the pressed pointer is doing.
    pub(super) gesture: Gesture,
    /// The area the Shape Builder would act on, kept between frames.
    build_hover: RefCell<Option<BuildHover>>,
}

struct BuildHover {
    /// The document, format and shapes the area was worked out for.
    of: (u64, u64, FormatId, Vec<LayerId>),
    area: Path,
}

#[derive(Default)]
pub(super) enum Gesture {
    #[default]
    Idle,
    Pen,
    /// Placing a point of a curve.
    Curve,
    /// The Lasso's loop, in format pixels.
    Lasso {
        format: FormatId,
        points: Vec<Point>,
    },
    /// A stroke of the Smooth or Path eraser tool, in format pixels.
    PathBrush {
        format: FormatId,
        erase: bool,
        points: Vec<Point>,
    },
    Node(Box<NodeDrag>),
    /// A width of a line being dragged.
    Width(Box<Widening>),
    /// A marquee around anchors.
    Anchors {
        start: Pos2,
        keep: Vec<AnchorRef>,
    },
    Line {
        format: FormatId,
        start: Pos2,
    },
    Pencil {
        format: FormatId,
        points: Vec<Point>,
    },
    Shape {
        format: FormatId,
        start: Pos2,
    },
    /// The eraser rubbing out parts of shapes.
    Erase {
        format: FormatId,
        points: Vec<Point>,
    },
    /// A Blob Brush stroke.
    Blob {
        format: FormatId,
        points: Vec<Point>,
    },
    /// A point of a freeform gradient on the move.
    FreeformPoint {
        format: FormatId,
        index: usize,
    },
    /// A handle or stop of the gradient on the move.
    GradientHandle {
        format: FormatId,
        hold: super::gradient::Hold,
        /// The gradient as pressed.
        base: tandem_core::Gradient,
        /// The same before a press added a stop: when a drag ends back there,
        /// nothing is recorded.
        was: tandem_core::Gradient,
    },
    /// A Gradient tool drag.
    Gradient {
        format: FormatId,
        start: Pos2,
    },
    /// A Shape Builder drag and the areas it has passed over.
    Build {
        format: FormatId,
        points: Vec<(f32, f32)>,
        area: Path,
    },
    /// The line the knife is drawing.
    Knife {
        format: FormatId,
        points: Vec<Point>,
    },
}

/// Line width of new open paths, in design units.
const LINE_WIDTH: f32 = 4.0;

/// How a new path looks: closed ones are filled like other shapes, open ones
/// are a line.
pub(super) fn drawn_props(size: (f32, f32), closed: bool) -> Props {
    if closed {
        Props::default()
    } else {
        Props {
            fill: [0, 0, 0, 0],
            stroke: [20, 20, 20, 255],
            stroke_width: LINE_WIDTH * tandem_core::adapt::unit(size),
            ..Props::default()
        }
    }
}

impl Canvas {
    /// A screen position in the pixels of a format.
    pub(super) fn point_in(&self, doc: &Document, format: FormatId, pos: Pos2) -> Point {
        let (x, y) = self.in_format(doc, format, pos);
        Point::new(f64::from(x), f64::from(y))
    }

    pub(super) fn point_on_screen(&self, board: egui::Rect, p: Point) -> Pos2 {
        self.to_screen(board.min + vec2(p.x as f32, p.y as f32))
    }

    /// Finishes or forgets state that the last change of tool, selection or
    /// document left behind.
    pub(super) fn settle_vector(&mut self, editor: &mut Editor) {
        if let Some(drawing) = &self.vector.drawing {
            if editor.doc.format(drawing.format).is_none() {
                self.vector.drawing = None;
            } else if editor.tool != Tool::Pen && !self.is_dragging() {
                self.finish_pen(editor);
                editor.commit();
            }
        }
        if let Some(curve) = &self.vector.curve {
            if editor.doc.format(curve.format).is_none() {
                self.vector.curve = None;
            } else if editor.tool != Tool::Curvature && !self.is_dragging() {
                self.finish_curve(editor, false);
                editor.commit();
            }
        }
        let selected = match editor.selection[..] {
            [id] => Some(id),
            _ => None,
        };
        if editor.tool != Tool::Width {
            self.vector.width_pick = None;
        }
        if editor.tool != Tool::Node || self.vector.picked_in != selected {
            self.vector.anchors.clear();
            self.vector.picked_in = selected;
        }
    }

    pub(super) fn begin_vector(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        match editor.tool {
            Tool::Pen => self.pen_press(editor, pos, modifiers),
            Tool::Curvature => self.curve_press(editor, pos, modifiers),
            Tool::Node => self.node_press(editor, pos, modifiers),
            Tool::ShapeBuilder => self.build_press(editor, pos),
            Tool::Width => self.width_press(editor, pos),
            Tool::Eraser => {
                // A stroke may start outside the format, to cut in from there.
                let format = self
                    .format_at(&editor.doc, pos)
                    .map_or(editor.active, |(format, ..)| format);
                editor.active = format;
                self.vector.gesture = Gesture::Erase {
                    format,
                    points: vec![self.point_in(&editor.doc, format, pos)],
                };
                self.drag = Drag::Vector;
            }
            Tool::BlobBrush => {
                let under = self.format_at(&editor.doc, pos);
                if modifiers.alt {
                    // As with other brushes, Alt picks up the colour.
                    let hit = under.and_then(|(format, x, y)| {
                        let id = editor.hit(format, x, y)?;
                        Some(editor.doc.layer(id)?.props(format).fill)
                    });
                    if let Some([r, g, b, _]) = hit {
                        editor.brush.blob = [r, g, b];
                    }
                    return;
                }
                // Like the eraser, a stroke may start outside the format.
                let format = under.map_or(editor.active, |(format, ..)| format);
                editor.active = format;
                self.vector.gesture = Gesture::Blob {
                    format,
                    points: vec![self.point_in(&editor.doc, format, pos)],
                };
                self.drag = Drag::Vector;
            }
            Tool::Gradient => {
                if editor.selection.is_empty() {
                    editor.say("Select a layer, then drag across it.");
                    return;
                }
                // The drag may start outside the format, to start the fade there.
                let format = self
                    .format_at(&editor.doc, pos)
                    .map_or(editor.active, |(format, ..)| format);
                editor.active = format;
                match self.press_freeform(editor, format, pos, modifiers) {
                    Some(Some(index)) => {
                        self.vector.gesture = Gesture::FreeformPoint { format, index };
                    }
                    Some(None) => return,
                    None if self.press_gradient(editor, format, pos, modifiers) => {}
                    None => self.vector.gesture = Gesture::Gradient { format, start: pos },
                }
                self.drag = Drag::Vector;
            }
            Tool::Lasso => {
                // The loop may start outside the format, to go round its edge.
                let format = self
                    .format_at(&editor.doc, pos)
                    .map_or(editor.active, |(format, ..)| format);
                self.begin_lasso(editor, format, pos);
            }
            Tool::Smooth | Tool::PathEraser => {
                // The stroke may start outside the format, next to what it changes.
                let format = self
                    .format_at(&editor.doc, pos)
                    .map_or(editor.active, |(format, ..)| format);
                self.begin_path_brush(editor, format, pos);
            }
            tool => {
                // A cut may start outside the format, next to what it cuts.
                let format = match self.format_at(&editor.doc, pos) {
                    Some((format, ..)) => format,
                    None if tool == Tool::Knife => editor.active,
                    None => {
                        editor.say("Draw inside a format.");
                        return;
                    }
                };
                editor.active = format;
                self.vector.gesture = match tool {
                    Tool::Line => Gesture::Line { format, start: pos },
                    Tool::Pencil => Gesture::Pencil {
                        format,
                        points: vec![self.point_in(&editor.doc, format, pos)],
                    },
                    Tool::Knife => Gesture::Knife {
                        format,
                        points: vec![self.point_in(&editor.doc, format, pos)],
                    },
                    _ => Gesture::Shape { format, start: pos },
                };
                self.drag = Drag::Vector;
            }
        }
    }

    /// Lays the gradient from where the drag started to `pos`.
    fn gradient_to(
        &self,
        editor: &mut Editor,
        format: FormatId,
        start: Pos2,
        pos: Pos2,
        modifiers: Modifiers,
    ) {
        if (pos - start).length() < DRAG_START {
            return;
        }
        let from = self.point_in(&editor.doc, format, start);
        let mut to = self.point_in(&editor.doc, format, pos);
        if modifiers.shift {
            to = snap_45(from, to);
        }
        editor.active = format;
        editor.drag_gradient((from.x as f32, from.y as f32), (to.x as f32, to.y as f32));
    }

    /// Stripes the inside of an area, which egui cannot fill when it has
    /// hollows.
    fn hatch(&self, painter: &egui::Painter, board: egui::Rect, area: &Path, accent: Color32) {
        let mut edges = Vec::new();
        let (mut first, mut last) = (Point::ZERO, Point::ZERO);
        let tolerance = f64::from(0.5 / self.zoom);
        kurbo::flatten(area.to_bez(), tolerance, |el| match el {
            PathEl::MoveTo(p) => (first, last) = (p, p),
            PathEl::LineTo(p) => {
                edges.push((last, p));
                last = p;
            }
            PathEl::ClosePath => edges.push((last, first)),
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
        });
        let Some(bounds) = area.bounds() else {
            return;
        };
        let stripe = Stroke::new(1.0, accent.gamma_multiply(0.8));
        let step = f64::from(6.0 / self.zoom);
        let mut y = bounds.y0 + step / 2.0;
        while y < bounds.y1 {
            let mut crossings: Vec<f64> = edges
                .iter()
                .filter(|(a, b)| (a.y <= y) != (b.y <= y))
                .map(|(a, b)| a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x))
                .collect();
            crossings.sort_by(f64::total_cmp);
            for pair in crossings.chunks_exact(2) {
                let ends =
                    [pair[0], pair[1]].map(|x| self.point_on_screen(board, Point::new(x, y)));
                painter.line_segment(ends, stripe);
            }
            y += step;
        }
    }

    /// Before a press, shows which area a click would merge, or with Alt
    /// erase, as Illustrator does.
    fn paint_build_hover(
        &self,
        painter: &egui::Painter,
        editor: &Editor,
        pos: Pos2,
        erase: bool,
        accent: Color32,
    ) {
        if editor.tool != Tool::ShapeBuilder
            || self.is_dragging()
            || !painter.clip_rect().contains(pos)
        {
            return;
        }
        let ids = editor.reshapable_selection();
        if ids.len() < 2 {
            return;
        }
        let format = self
            .format_at(&editor.doc, pos)
            .map_or(editor.active, |(format, ..)| format);
        let Some(board) = self.board(&editor.doc, format) else {
            return;
        };
        let p = self.point_in(&editor.doc, format, pos);
        let of = (editor.revision, editor.generation, format, ids);
        let mut hover = self.vector.build_hover.borrow_mut();
        let known = hover
            .as_ref()
            .is_some_and(|h| h.of == of && h.area.contains(p));
        if !known {
            let at = (p.x as f32, p.y as f32);
            let area = editor.doc.shape_area(&of.3, format, &[at]);
            *hover = area.ok().map(|area| BuildHover { of, area });
        }
        let Some(BuildHover { area, .. }) = hover.as_ref().filter(|h| !h.area.is_empty()) else {
            return;
        };
        self.hatch(painter, board, area, accent);
        for segment in area.subpaths.iter().flat_map(|s| s.segments()) {
            self.paint_segment(painter, board, segment, Stroke::new(2.0, accent));
        }
        // What a click does, beside the pointer.
        let at = pos + vec2(14.0, 14.0);
        let line = Stroke::new(1.5, accent);
        painter.circle(at, 7.0, Color32::WHITE, line);
        painter.line_segment([at - vec2(4.0, 0.0), at + vec2(4.0, 0.0)], line);
        if !erase {
            painter.line_segment([at - vec2(0.0, 4.0), at + vec2(0.0, 4.0)], line);
        }
    }

    fn build_press(&mut self, editor: &mut Editor, pos: Pos2) {
        if editor.reshapable_selection().len() < 2 {
            editor.say("Select two or more overlapping shapes, then drag across them.");
            return;
        }
        // A drag may start outside the format, next to the shapes.
        let format = self
            .format_at(&editor.doc, pos)
            .map_or(editor.active, |(format, ..)| format);
        editor.active = format;
        let mut gesture = Gesture::Build {
            format,
            points: Vec::new(),
            area: Path::default(),
        };
        self.build_point(editor, &mut gesture, pos);
        self.vector.gesture = gesture;
        self.drag = Drag::Vector;
    }

    /// Adds a point to a Shape Builder drag, and the area it lands on.
    fn build_point(&self, editor: &Editor, gesture: &mut Gesture, pos: Pos2) {
        let Gesture::Build {
            format,
            points,
            area,
        } = gesture
        else {
            return;
        };
        let p = self.point_in(&editor.doc, *format, pos);
        let point = (p.x as f32, p.y as f32);
        points.push(point);
        if area.contains(p) {
            return;
        }
        let ids = editor.reshapable_selection();
        if let Ok(piece) = editor.doc.shape_area(&ids, *format, &[point])
            && !piece.is_empty()
        {
            // Pieces never overlap, so they can simply sit side by side.
            area.subpaths.extend(piece.subpaths);
        }
    }

    pub(super) fn update_vector(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let mut gesture = std::mem::take(&mut self.vector.gesture);
        match &mut gesture {
            Gesture::Pen => self.pen_drag(editor, pos, modifiers),
            Gesture::Curve => self.curve_drag(editor, pos),
            Gesture::Node(drag) => self.node_drag(editor, drag, pos, modifiers),
            Gesture::Width(drag) => self.width_drag(editor, drag, pos),
            Gesture::Anchors { start, keep } => {
                self.anchor_marquee(editor, *start, keep, pos);
            }
            Gesture::Pencil { format, points }
            | Gesture::Knife { format, points }
            | Gesture::Erase { format, points }
            | Gesture::Blob { format, points }
            | Gesture::PathBrush { format, points, .. }
            | Gesture::Lasso { format, points } => {
                let p = self.point_in(&editor.doc, *format, pos);
                let step = f64::from(1.0 / self.zoom);
                if points.last().is_none_or(|last| last.distance(p) >= step) {
                    points.push(p);
                }
            }
            Gesture::Build { .. } => self.build_point(editor, &mut gesture, pos),
            Gesture::Gradient { format, start } => {
                self.gradient_to(editor, *format, *start, pos, modifiers);
            }
            Gesture::FreeformPoint { format, index } => {
                self.drag_freeform(editor, *format, *index, pos);
            }
            Gesture::GradientHandle {
                format, hold, base, ..
            } => {
                self.drag_gradient_handle(editor, *format, *hold, base, pos, modifiers);
            }
            Gesture::Line { .. } | Gesture::Shape { .. } | Gesture::Idle => {}
        }
        self.vector.gesture = gesture;
    }

    pub(super) fn end_vector(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        match std::mem::take(&mut self.vector.gesture) {
            Gesture::Pen => self.pen_release(editor),
            Gesture::Line { format, start } => {
                let Some((size, path)) = self.line(&editor.doc, format, start, pos, modifiers)
                else {
                    return;
                };
                editor.add_path(&path, drawn_props(size, false));
                editor.tool = Tool::Move;
            }
            Gesture::Pencil { format, points } => {
                let tolerance = f64::from(2.0 / self.zoom);
                let options = FitOptions {
                    tolerance,
                    close_distance: tolerance * 4.0,
                    ..FitOptions::default()
                };
                let size = editor.doc.format(format).map(|f| f.slide_size());
                if let (Some(path), Some(size)) = (fit(&points, options), size) {
                    let closed = path.subpaths.iter().all(|s| s.closed);
                    editor.add_path(&path, drawn_props(size, closed));
                }
            }
            Gesture::Shape { format, start } => {
                if let Some(path) = self.shape(editor, format, start, pos, modifiers) {
                    let size = editor.doc.format(format).map(|f| f.slide_size());
                    let props = match size {
                        Some(size) if is_line_shape(editor.tool) => drawn_props(size, false),
                        _ => Props::default(),
                    };
                    editor.add_path(&path, props);
                    editor.tool = Tool::Move;
                }
            }
            Gesture::PathBrush {
                format,
                erase,
                points,
            } => self.end_path_brush(editor, format, &points, erase),
            Gesture::Lasso { format, points } => {
                self.end_lasso(editor, format, &points, modifiers);
            }
            Gesture::Erase { format, points } => {
                editor.active = format;
                let points = points.iter().map(|p| (p.x as f32, p.y as f32));
                editor.erase_shapes(points.collect());
            }
            Gesture::Blob { format, points } => {
                editor.active = format;
                let points = points.iter().map(|p| (p.x as f32, p.y as f32));
                editor.blob(points.collect());
            }
            // Applied as it was dragged.
            Gesture::FreeformPoint { format, index } => {
                self.drag_freeform(editor, format, index, pos);
                editor.commit();
            }
            Gesture::GradientHandle {
                format,
                hold,
                base,
                was,
            } => {
                self.drag_gradient_handle(editor, format, hold, &base, pos, modifiers);
                if editor.gradient(format).is_some_and(|g| g.gradient == was) {
                    editor.cancel();
                } else {
                    editor.commit();
                }
            }
            Gesture::Gradient { format, start } => {
                self.gradient_to(editor, format, start, pos, modifiers);
                editor.commit();
            }
            Gesture::Build { format, points, .. } => {
                editor.active = format;
                editor.shape_build(points, modifiers.alt);
            }
            Gesture::Knife { format, mut points } => {
                if (modifiers.shift && points.len() > 1)
                    && let (Some(first), Some(last)) = (points.first(), points.last())
                {
                    points = vec![*first, *last];
                }
                let options = FitOptions {
                    tolerance: f64::from(1.5 / self.zoom),
                    close_distance: 0.0,
                    ..FitOptions::default()
                };
                if let Some(blade) = fit(&points, options) {
                    editor.active = format;
                    editor.knife(blade);
                }
            }
            Gesture::Width(mut drag) => {
                self.width_drag(editor, &mut drag, pos);
                editor.commit();
            }
            Gesture::Node(drag) => self.node_release(editor, *drag),
            Gesture::Curve | Gesture::Anchors { .. } | Gesture::Idle => {}
        }
    }

    /// The line tool's path for a drag, and the size of its format.
    fn line(
        &self,
        doc: &Document,
        format: FormatId,
        start: Pos2,
        end: Pos2,
        modifiers: Modifiers,
    ) -> Option<((f32, f32), Path)> {
        let size = doc.format(format)?.slide_size();
        let mut from = self.point_in(doc, format, start);
        let mut to = self.point_in(doc, format, end);
        if (end - start).length() < DRAG_START {
            let half = f64::from(150.0 * tandem_core::adapt::unit(size));
            to = Point::new(from.x + half, from.y);
            from.x -= half;
        } else if modifiers.shift {
            to = snap_45(from, to);
        }
        let line = Subpath::polyline([from, to], false);
        Some((size, Path::new(vec![line])))
    }

    /// The polygon or star for a drag.
    fn shape(
        &self,
        editor: &Editor,
        format: FormatId,
        start: Pos2,
        end: Pos2,
        modifiers: Modifiers,
    ) -> Option<Path> {
        let size = editor.doc.format(format)?.slide_size();
        let a = self.point_in(&editor.doc, format, start);
        let b = self.point_in(&editor.doc, format, end);
        if is_line_shape(editor.tool) {
            let clicked = (end - start).length() < DRAG_START;
            let half = f64::from(150.0 * tandem_core::adapt::unit(size));
            return line_shape(editor.tool, (a, b), clicked, half, modifiers, editor.shape);
        }
        let target = if (end - start).length() < DRAG_START {
            let half = f64::from(150.0 * tandem_core::adapt::unit(size));
            PathRect::new(a.x - half, a.y - half, a.x + half, a.y + half)
        } else {
            drag_rect(a, b, modifiers.shift, modifiers.alt)
        };
        if target.width() < 1.0 || target.height() < 1.0 {
            return None;
        }
        let settings = editor.shape;
        let shape = if editor.tool == Tool::Star {
            Shape::Star {
                center: Point::ZERO,
                outer: 100.0,
                inner: 100.0 * f64::from(settings.inner),
                points: settings.points,
                rotation_deg: 0.0,
                corner_radius: 0.0,
            }
        } else {
            Shape::Polygon {
                center: Point::ZERO,
                radius: 100.0,
                sides: settings.sides,
                rotation_deg: 0.0,
                corner_radius: 0.0,
            }
        };
        Some(shape.to_path().fit_to(target))
    }

    /// Keys that act on the path in progress or the picked anchors, taken
    /// before the shortcuts for layers see them.
    pub fn vector_keys(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        let key = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if self.vector.drawing.is_some() {
            let shift = ctx.input(|i| i.modifiers.shift);
            if key(Modifiers::NONE, Key::Enter) || key(Modifiers::NONE, Key::Escape) {
                self.finish_pen(editor);
                editor.commit();
            } else if key(Modifiers::NONE, Key::Delete)
                || key(Modifiers::NONE, Key::Backspace)
                || (!shift && key(Modifiers::COMMAND, Key::Z))
            {
                if let Some(drawing) = &mut self.vector.drawing {
                    drawing.pen.undo_last();
                    if !drawing.pen.is_active() {
                        self.vector.drawing = None;
                    }
                }
                self.drag = Drag::None;
                self.vector.gesture = Gesture::Idle;
            }
            return;
        }
        if let Some(curve) = &mut self.vector.curve {
            let shift = ctx.input(|i| i.modifiers.shift);
            if key(Modifiers::NONE, Key::Enter) || key(Modifiers::NONE, Key::Escape) {
                self.finish_curve(editor, false);
                editor.commit();
            } else if key(Modifiers::NONE, Key::Delete)
                || key(Modifiers::NONE, Key::Backspace)
                || (!shift && key(Modifiers::COMMAND, Key::Z))
            {
                curve.points.pop();
                if curve.points.is_empty() {
                    self.vector.curve = None;
                }
                self.drag = Drag::None;
                self.vector.gesture = Gesture::Idle;
            }
            return;
        }
        if self.drawing_shape() {
            for (arrow, up, right) in [
                (Key::ArrowUp, 1, 0),
                (Key::ArrowDown, -1, 0),
                (Key::ArrowRight, 0, 1),
                (Key::ArrowLeft, 0, -1),
            ] {
                if key(Modifiers::NONE, arrow) {
                    step_counts(editor.tool, &mut editor.shape, up, right);
                }
            }
            return;
        }
        if editor.tool == Tool::Width
            && !self.is_dragging()
            && self.vector.width_pick.is_some()
            && ctx.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace))
            && self.delete_width(editor)
        {
            key(Modifiers::NONE, Key::Delete);
            key(Modifiers::NONE, Key::Backspace);
            return;
        }
        if editor.tool != Tool::Node || self.vector.anchors.is_empty() || self.is_dragging() {
            return;
        }
        if key(Modifiers::NONE, Key::Escape) {
            self.vector.anchors.clear();
        }
        if key(Modifiers::NONE, Key::Delete) || key(Modifiers::NONE, Key::Backspace) {
            self.delete_anchors(editor);
        }
        let step = if ctx.input(|i| i.modifiers.shift) {
            10.0
        } else {
            1.0
        };
        for (k, dx, dy) in [
            (Key::ArrowLeft, -1.0, 0.0),
            (Key::ArrowRight, 1.0, 0.0),
            (Key::ArrowUp, 0.0, -1.0),
            (Key::ArrowDown, 0.0, 1.0),
        ] {
            if key(Modifiers::NONE, k) {
                self.nudge_anchors(editor, dx * step, dy * step);
            }
        }
    }

    pub(super) fn paint_vector(
        &self,
        painter: &egui::Painter,
        editor: &Editor,
        next_point: Option<Point>,
        accent: Color32,
    ) {
        self.paint_nodes(painter, editor, accent);
        self.paint_pen_points(painter, editor, accent);

        let pointer = painter.ctx().input(|i| i.pointer.interact_pos());
        let modifiers = painter.ctx().input(|i| i.modifiers);
        self.paint_curve(painter, editor, pointer, accent);
        self.paint_path_brush(painter, editor, accent);
        self.paint_lasso(painter, editor, accent);
        self.paint_widths(painter, editor, accent);
        if let Some(drawing) = &self.vector.drawing
            && let Some(board) = self.board(&editor.doc, drawing.format)
        {
            let path = drawing.pen.path();
            self.paint_path(painter, board, &path, accent);
            let anchors = drawing.pen.anchors();
            if let Some(last) = anchors.last() {
                self.paint_handles(painter, board, last, accent);
            }
            // The rubber band to where the next click would go.
            if !matches!(self.vector.gesture, Gesture::Pen)
                && let Some(pos) = pointer
            {
                let at =
                    next_point.unwrap_or_else(|| self.point_in(&editor.doc, drawing.format, pos));
                if let Some(segment) = drawing.pen.preview(at, self.pen_modifiers(modifiers)) {
                    self.paint_segment(painter, board, segment, Stroke::new(1.0, accent));
                }
            }
            for anchor in anchors {
                self.paint_anchor(painter, board, anchor.pos, false, accent);
            }
        }

        let Some(pos) = pointer else { return };
        self.paint_pen_target(painter, editor, pos, accent);
        self.paint_build_hover(painter, editor, pos, modifiers.alt, accent);
        match &self.vector.gesture {
            Gesture::Line { format, start } => {
                if let Some(board) = self.board(&editor.doc, *format)
                    && let Some((_, path)) = self.line(&editor.doc, *format, *start, pos, modifiers)
                {
                    self.paint_path(painter, board, &path, accent);
                }
            }
            Gesture::Pencil { format, points } | Gesture::Knife { format, points } => {
                if let Some(board) = self.board(&editor.doc, *format) {
                    let line = points
                        .iter()
                        .map(|p| self.point_on_screen(board, *p))
                        .collect();
                    painter.add(egui::Shape::line(line, Stroke::new(1.5, accent)));
                }
            }
            Gesture::Erase { format, points } => {
                if let Some(board) = self.board(&editor.doc, *format) {
                    let line: Vec<Pos2> = points
                        .iter()
                        .map(|p| self.point_on_screen(board, *p))
                        .collect();
                    let radius = editor.brush.size * self.zoom / 2.0;
                    let tint = Color32::from_white_alpha(90);
                    for &end in [line.first(), line.last()].into_iter().flatten() {
                        painter.circle_filled(end, radius, tint);
                    }
                    painter.add(egui::Shape::line(line, Stroke::new(radius * 2.0, tint)));
                }
            }
            Gesture::Blob { format, points } => {
                if let Some(board) = self.board(&editor.doc, *format) {
                    let line: Vec<Pos2> = points
                        .iter()
                        .map(|p| self.point_on_screen(board, *p))
                        .collect();
                    let radius = editor.brush.size * self.zoom / 2.0;
                    let [r, g, b] = editor.brush.blob;
                    let paint = Color32::from_rgb(r, g, b);
                    // Round ends and bends, as the finished shape has.
                    for &at in &line {
                        painter.circle_filled(at, radius, paint);
                    }
                    painter.add(egui::Shape::line(line, Stroke::new(radius * 2.0, paint)));
                }
            }
            Gesture::Gradient { start, .. } => {
                painter.line_segment([*start, pos], Stroke::new(1.5, accent));
                for end in [*start, pos] {
                    painter.circle(end, 4.0, Color32::WHITE, Stroke::new(1.5, accent));
                }
            }
            Gesture::Build {
                format,
                points,
                area,
            } => {
                if let Some(board) = self.board(&editor.doc, *format) {
                    let line = points
                        .iter()
                        .map(|&(x, y)| self.to_screen(board.min + vec2(x, y)))
                        .collect();
                    painter.add(egui::Shape::line(line, Stroke::new(1.0, accent)));
                    self.hatch(painter, board, area, accent);
                    for segment in area.subpaths.iter().flat_map(|s| s.segments()) {
                        self.paint_segment(painter, board, segment, Stroke::new(2.0, accent));
                    }
                }
            }
            Gesture::Shape { format, start } => {
                if let Some(board) = self.board(&editor.doc, *format)
                    && let Some(path) = self.shape(editor, *format, *start, pos, modifiers)
                {
                    self.paint_path(painter, board, &path, accent);
                }
            }
            Gesture::Anchors { start, .. } => {
                let r = egui::Rect::from_two_pos(*start, pos);
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, accent), StrokeKind::Middle);
            }
            // Its trail is painted by `paint_path_brush`.
            Gesture::FreeformPoint { .. }
            | Gesture::GradientHandle { .. }
            | Gesture::Pen
            | Gesture::Curve
            | Gesture::PathBrush { .. }
            | Gesture::Width(_)
            | Gesture::Lasso { .. }
            | Gesture::Node(_)
            | Gesture::Idle => {}
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use egui::{Event, PointerButton};
    use tandem_core::vector_tools::AnchorKind;
    use tandem_core::{LayerKind, TextEngine};

    /// The canvas driven by synthetic input, without a window.
    pub(in crate::canvas) struct Window {
        ctx: egui::Context,
        pub(in crate::canvas) canvas: Canvas,
        pub(in crate::canvas) editor: Editor,
        time: f64,
    }

    impl Window {
        pub(in crate::canvas) fn new(tool: Tool) -> Self {
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx);
            let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
            editor.tool = tool;
            let mut window = Window {
                ctx,
                canvas: Canvas::default(),
                editor,
                time: 0.0,
            };
            window.canvas.snapping = false;
            window.frame(Vec::new());
            window.frame(Vec::new());
            window
        }

        pub(in crate::canvas) fn frame(&mut self, events: Vec<Event>) {
            self.frame_sized(vec2(1200.0, 800.0), events);
        }

        pub(in crate::canvas) fn frame_sized(&mut self, size: egui::Vec2, events: Vec<Event>) {
            self.time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let (canvas, editor) = (&mut self.canvas, &mut self.editor);
            let mut output = self.ctx.run_ui(input, |ui| {
                canvas.show(ui, editor);
            });
            output.textures_delta.clear();
        }

        /// Holds these keys down from the next frame on.
        pub(in crate::canvas) fn hold(&mut self, keys: Modifiers) {
            self.frame(vec![Event::ModifiersChanged(keys)]);
        }

        /// A screen position from pixels of the first format.
        pub(in crate::canvas) fn at(&self, x: f32, y: f32) -> Pos2 {
            let feed = self.editor.doc.formats[0].id;
            let board = self.canvas.board(&self.editor.doc, feed).unwrap();
            self.canvas.to_screen(board.min + vec2(x, y))
        }

        /// A press or release, saying which keys are held, as a real one does.
        fn button(&self, pos: Pos2, pressed: bool) -> Event {
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: self.ctx.input(|i| i.modifiers),
            }
        }

        /// Moves to a screen position and holds the button down there.
        pub(in crate::canvas) fn press(&mut self, at: Pos2) {
            self.frame(vec![Event::PointerMoved(at)]);
            let event = self.button(at, true);
            self.frame(vec![event]);
        }

        pub(in crate::canvas) fn release(&mut self, at: Pos2) {
            self.frame(vec![Event::PointerMoved(at)]);
            let event = self.button(at, false);
            self.frame(vec![event]);
        }

        pub(in crate::canvas) fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
            let (a, b) = (self.at(from.0, from.1), self.at(to.0, to.1));
            self.frame(vec![Event::PointerMoved(a)]);
            let event = self.button(a, true);
            self.frame(vec![event]);
            self.frame(vec![Event::PointerMoved(b)]);
            let event = self.button(b, false);
            self.frame(vec![event]);
        }

        fn click(&mut self, x: f32, y: f32) {
            // Far enough apart in time not to count as a double click.
            self.time += 1.0;
            self.drag((x, y), (x, y));
        }

        fn double_click(&mut self, x: f32, y: f32) {
            self.click(x, y);
            self.drag((x, y), (x, y));
        }

        pub(in crate::canvas) fn key(&mut self, key: Key) {
            let pressed = vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }];
            self.time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
                time: Some(self.time),
                events: pressed,
                ..Default::default()
            };
            let (canvas, editor) = (&mut self.canvas, &mut self.editor);
            let mut output = self.ctx.run_ui(input, |ui| {
                canvas.vector_keys(ui.ctx(), editor);
                canvas.show(ui, editor);
            });
            output.textures_delta.clear();
        }

        fn path(&self) -> Path {
            let layer = self.editor.doc.layers.last().expect("a layer");
            assert_eq!(layer.kind, LayerKind::Path);
            let feed = self.editor.doc.formats[0].id;
            self.editor.placed_path(layer.id, feed).unwrap()
        }
    }

    fn near(p: Point, x: f64, y: f64) -> bool {
        p.distance(Point::new(x, y)) < 6.0
    }

    #[test]
    fn the_pen_closes_a_path_on_its_first_point() {
        let mut w = Window::new(Tool::Pen);
        w.click(200.0, 200.0);
        w.click(600.0, 200.0);
        w.click(400.0, 600.0);
        assert!(w.editor.doc.layers.is_empty());
        w.click(200.0, 200.0);
        let path = w.path();
        assert!(path.subpaths[0].closed);
        assert_eq!(path.anchor_count(), 3);
        assert!(near(path.subpaths[0].anchors[1].pos, 600.0, 200.0));
        assert_eq!(w.editor.tool, Tool::Pen);
    }

    /// An open path of three points, left selected with the pen still on.
    fn a_bent_line() -> Window {
        let mut w = Window::new(Tool::Pen);
        for (x, y) in [(200.0, 200.0), (600.0, 200.0), (600.0, 600.0)] {
            w.click(x, y);
        }
        w.key(Key::Enter);
        assert!(!w.path().subpaths[0].closed);
        w
    }

    #[test]
    fn the_pen_carries_an_open_path_on_from_either_end_and_closes_it() {
        let mut w = a_bent_line();
        let layers = w.editor.doc.layers.len();
        w.editor.selection.clear();
        // From its first point, then on to a new one.
        w.click(200.0, 200.0);
        w.click(200.0, 600.0);
        w.key(Key::Enter);
        assert_eq!(w.editor.doc.layers.len(), layers);
        let part = w.path().subpaths[0].clone();
        assert_eq!(part.anchors.len(), 4);
        // The line keeps its direction: the new point is before the first.
        assert!(near(part.anchors[0].pos, 200.0, 600.0));
        assert!(near(part.anchors[3].pos, 600.0, 600.0));
        // From one end to the other closes it.
        w.click(600.0, 600.0);
        w.click(200.0, 600.0);
        assert_eq!(w.editor.doc.layers.len(), layers);
        assert!(w.path().subpaths[0].closed);
        assert_eq!(w.path().subpaths[0].anchors.len(), 4);
    }

    #[test]
    fn the_pen_adds_removes_and_converts_points_of_the_selected_path() {
        let mut w = a_bent_line();
        w.click(400.0, 200.0);
        assert_eq!(w.path().subpaths[0].anchors.len(), 4);
        w.click(400.0, 200.0);
        assert_eq!(w.path().subpaths[0].anchors.len(), 3);
        w.hold(Modifiers::ALT);
        w.click(600.0, 200.0);
        let corner = w.path().subpaths[0].anchors[1];
        assert_eq!(corner.kind, AnchorKind::Smooth);
        assert!(corner.handle_in.is_some() && corner.handle_out.is_some());
        w.click(600.0, 200.0);
        assert!(w.path().subpaths[0].anchors[1].handle_out.is_none());
        // Dragging pulls handles out, one each side.
        w.drag((600.0, 200.0), (700.0, 200.0));
        let a = w.path().subpaths[0].anchors[1];
        assert!(near(a.pos, 600.0, 200.0), "{a:?}");
        assert!(near(a.handle_out.unwrap(), 700.0, 200.0));
        assert!(near(a.handle_in.unwrap(), 500.0, 200.0));
        w.hold(Modifiers::NONE);
        w.editor.undo();
        assert!(w.path().subpaths[0].anchors[1].handle_out.is_none());
    }

    #[test]
    fn points_line_up_with_each_other_as_they_are_placed_and_moved() {
        let mut w = Window::new(Tool::Pen);
        w.canvas.snapping = true;
        w.click(200.0, 200.0);
        // A little off level, and off the middle of the format across.
        w.click(400.0, 208.0);
        w.click(546.0, 600.0);
        w.key(Key::Enter);
        let part = w.path().subpaths[0].clone();
        assert!(near(part.anchors[1].pos, 400.0, 200.0), "{part:?}");
        assert!((part.anchors[2].pos.x - 540.0).abs() < 0.5, "{part:?}");
        // Dragged nearly under the first point, a point lines up with it.
        w.editor.tool = Tool::Node;
        w.drag((400.0, 200.0), (208.0, 420.0));
        let moved = w.path().subpaths[0].anchors[1].pos;
        assert!((moved.x - 200.0).abs() < 0.5, "{moved:?}");
        // With snapping off it lands where it is let go.
        w.canvas.snapping = false;
        // Far enough apart in time not to count as a double click.
        w.time += 1.0;
        w.drag((200.0, moved.y as f32), (300.0, 420.0));
        w.time += 1.0;
        w.drag((300.0, 420.0), (209.0, 420.0));
        let free = w.path().subpaths[0].anchors[1].pos;
        assert!((free.x - 209.0).abs() < 2.0, "{free:?}");
    }

    #[test]
    fn enter_ends_an_open_path_and_dragging_makes_curves() {
        let mut w = Window::new(Tool::Pen);
        w.click(200.0, 400.0);
        w.drag((500.0, 400.0), (600.0, 500.0));
        w.click(800.0, 400.0);
        w.key(Key::Backspace);
        w.key(Key::Enter);
        let path = w.path();
        assert!(!path.subpaths[0].closed);
        assert_eq!(path.anchor_count(), 2);
        assert!(path.subpaths[0].anchors[1].handle_in.is_some());
    }

    #[test]
    fn points_move_are_added_and_deleted_with_the_node_tool() {
        let mut w = Window::new(Tool::Rect);
        w.drag((200.0, 200.0), (600.0, 600.0));
        w.editor.tool = Tool::Node;
        w.double_click(400.0, 400.0);
        assert_eq!(w.path().anchor_count(), 4);

        w.drag((200.0, 200.0), (100.0, 100.0));
        assert!(near(w.path().subpaths[0].anchors[0].pos, 100.0, 100.0));
        w.editor.undo();
        assert!(near(w.path().subpaths[0].anchors[0].pos, 200.0, 200.0));

        // On the bottom edge.
        w.double_click(400.0, 600.0);
        assert_eq!(w.path().anchor_count(), 5);
        w.key(Key::Delete);
        assert_eq!(w.path().anchor_count(), 4);
        assert_eq!(w.editor.doc.layers.len(), 1);
    }

    #[test]
    fn line_pencil_polygon_and_star_add_paths() {
        let mut w = Window::new(Tool::Line);
        w.drag((100.0, 100.0), (500.0, 100.0));
        assert_eq!(w.path().anchor_count(), 2);
        assert_eq!(w.editor.tool, Tool::Move);

        w.editor.tool = Tool::Polygon;
        w.drag((100.0, 200.0), (500.0, 600.0));
        assert_eq!(w.path().anchor_count(), 6);

        w.editor.tool = Tool::Star;
        w.drag((100.0, 700.0), (500.0, 1100.0));
        assert_eq!(w.path().anchor_count(), 10);

        w.editor.tool = Tool::Pencil;
        let points = [
            (600.0, 200.0),
            (700.0, 320.0),
            (800.0, 200.0),
            (900.0, 320.0),
        ];
        let first = w.at(points[0].0, points[0].1);
        w.time += 1.0;
        w.frame(vec![Event::PointerMoved(first)]);
        let event = w.button(first, true);
        w.frame(vec![event]);
        for (x, y) in points {
            let p = w.at(x, y);
            w.frame(vec![Event::PointerMoved(p)]);
        }
        let last = w.at(900.0, 320.0);
        let event = w.button(last, false);
        w.frame(vec![event]);
        assert_eq!(w.editor.doc.layers.len(), 4);
        let bounds = w.path().bounds().unwrap();
        assert!(near(Point::new(bounds.x0, bounds.y0), 600.0, 200.0));
    }

    #[test]
    fn the_align_buttons_line_up_picked_points() {
        let mut w = Window::new(Tool::Pen);
        for (x, y) in [(200.0, 200.0), (600.0, 300.0), (400.0, 600.0)] {
            w.click(x, y);
        }
        w.click(200.0, 200.0);
        w.editor.commit();
        w.editor.tool = Tool::Node;
        w.click(200.0, 200.0);
        assert!(
            !w.canvas
                .align_points(&mut w.editor, crate::editor::Align::Top)
        );
        let second = tandem_core::vector_tools::edit::AnchorRef {
            subpath: 0,
            anchor: 1,
        };
        w.canvas.vector.anchors.push(second);
        assert!(
            w.canvas
                .align_points(&mut w.editor, crate::editor::Align::Top)
        );
        let path = w.path();
        let at = |i: usize| path.subpaths[0].anchors[i].pos;
        assert!((at(0).y - at(1).y).abs() < 0.5, "{:?} {:?}", at(0), at(1));
        assert!((at(0).y - 200.0).abs() < 2.0 && (at(1).x - 600.0).abs() < 2.0);
        assert!((at(2).y - 600.0).abs() < 2.0);
    }

    #[test]
    fn cutting_at_a_picked_point_opens_the_path() {
        let mut w = Window::new(Tool::Pen);
        for (x, y) in [(200.0, 200.0), (600.0, 200.0), (600.0, 600.0)] {
            w.click(x, y);
        }
        w.click(200.0, 200.0);
        assert!(w.path().subpaths[0].closed);
        w.editor.commit();

        w.editor.tool = Tool::Node;
        w.click(600.0, 200.0);
        w.canvas.cut_points(&mut w.editor);
        let path = w.path();
        assert!(!path.subpaths[0].closed);
        assert_eq!(path.subpaths[0].anchors.len(), 4);
        w.editor.undo();
        assert!(w.path().subpaths[0].closed);
    }

    #[test]
    fn a_shape_builder_drag_merges_the_shapes_it_crosses() {
        let mut w = Window::new(Tool::Rect);
        w.drag((200.0, 300.0), (500.0, 600.0));
        w.editor.commit();
        let first = w.editor.selection[0];
        w.editor.tool = Tool::Rect;
        w.drag((350.0, 300.0), (650.0, 600.0));
        w.editor.commit();
        let second = w.editor.selection[0];
        w.editor.selection = vec![first, second];

        w.editor.tool = Tool::ShapeBuilder;
        w.time += 1.0;
        let points = [w.at(250.0, 450.0), w.at(420.0, 450.0), w.at(600.0, 450.0)];
        w.frame(vec![Event::PointerMoved(points[0])]);
        let event = w.button(points[0], true);
        w.frame(vec![event]);
        w.frame(vec![Event::PointerMoved(points[1])]);
        w.frame(vec![Event::PointerMoved(points[2])]);
        let event = w.button(points[2], false);
        w.frame(vec![event]);
        // Both squares were crossed from end to end, so one shape is left.
        assert_eq!(w.editor.doc.layers.len(), 1);
        assert_eq!(w.editor.selection, [w.editor.doc.layers[0].id]);
        w.editor.undo();
        assert_eq!(w.editor.doc.layers.len(), 2);
    }

    #[test]
    fn the_eraser_reaches_a_shape_under_a_bare_paint_layer() {
        let mut w = Window::new(Tool::Rect);
        w.drag((200.0, 300.0), (600.0, 700.0));
        w.editor.commit();
        let id = w.editor.selection[0];
        w.editor.add_paint_layer().unwrap();
        w.editor.selection.clear();
        w.editor.tool = Tool::Eraser;
        w.editor.brush.size = 60.0;
        w.time += 1.0;
        w.drag((400.0, 500.0), (700.0, 500.0));
        assert_eq!(w.editor.doc.layer(id).unwrap().kind, LayerKind::Path);
    }

    #[test]
    fn a_blob_brush_drag_paints_a_shape() {
        let mut w = Window::new(Tool::BlobBrush);
        w.drag((200.0, 300.0), (600.0, 300.0));
        assert_eq!(w.editor.doc.layers.len(), 1);
        assert_eq!(w.editor.doc.layers[0].kind, LayerKind::Path);
        assert!(w.editor.selection.is_empty());
    }

    #[test]
    fn the_eraser_takes_a_piece_out_of_a_selected_shape() {
        let mut w = Window::new(Tool::Rect);
        w.drag((200.0, 300.0), (600.0, 700.0));
        w.editor.commit();
        let id = w.editor.selection[0];
        w.editor.tool = Tool::Eraser;
        w.editor.brush.size = 60.0;
        w.time += 1.0;
        w.drag((400.0, 250.0), (400.0, 750.0));
        let feed = w.editor.doc.formats[0].id;
        let left = w.editor.doc.outline_in(id, feed).unwrap();
        assert!(!left.contains(Point::new(400.0, 500.0)));
        assert!(left.contains(Point::new(250.0, 500.0)));
        assert_eq!(w.editor.selection, [id]);
    }

    #[test]
    fn ctrl_borrows_the_move_tool_while_drawing() {
        let mut w = Window::new(Tool::Rect);
        w.drag((100.0, 100.0), (400.0, 400.0));
        let id = w.editor.selection[0];
        let feed = w.editor.doc.formats[0].id;
        let before = w.editor.rect(id, feed).unwrap();
        let layers = w.editor.doc.layers.len();

        w.editor.tool = Tool::Rect;
        w.frame(vec![Event::ModifiersChanged(Modifiers::COMMAND)]);
        w.drag((200.0, 200.0), (300.0, 250.0));
        let after = w.editor.rect(id, feed).unwrap();
        assert_eq!(w.editor.doc.layers.len(), layers, "nothing new is drawn");
        assert!(after.x > before.x && after.y > before.y);
        assert_eq!(w.editor.tool, Tool::Rect, "the tool stays in hand");
    }

    #[test]
    fn alt_click_with_the_brush_picks_up_a_colour() {
        let mut w = Window::new(Tool::Rect);
        w.drag((100.0, 100.0), (400.0, 400.0));
        let feed = w.editor.doc.formats[0].id;
        let fill = w
            .editor
            .doc
            .layer(w.editor.selection[0])
            .unwrap()
            .props(feed)
            .fill;
        let layers = w.editor.doc.layers.len();

        w.editor.tool = Tool::Brush;
        w.editor.brush.color = [1, 2, 3];
        w.frame(vec![Event::ModifiersChanged(Modifiers::ALT)]);
        w.drag((200.0, 200.0), (200.0, 200.0));
        assert_eq!(w.editor.brush.color, [fill[0], fill[1], fill[2]]);
        assert_eq!(w.editor.doc.layers.len(), layers, "nothing is painted");
    }

    #[test]
    fn ctrl_space_borrows_the_zoom_tool() {
        let mut w = Window::new(Tool::Rect);
        let layers = w.editor.doc.layers.len();
        let zoom = w.canvas.zoom;
        w.canvas.space_held = true;
        w.frame(vec![Event::ModifiersChanged(Modifiers::COMMAND)]);
        w.drag((100.0, 100.0), (100.0, 100.0));
        assert!(w.canvas.zoom > zoom);
        assert_eq!(w.editor.doc.layers.len(), layers, "nothing is drawn");
        assert_eq!(w.editor.tool, Tool::Rect);
    }

    #[test]
    fn space_moves_a_shape_while_it_is_drawn() {
        let mut w = Window::new(Tool::Rect);
        w.canvas.snapping = false;
        let at = [
            (100.0, 100.0),
            (200.0, 200.0),
            (250.0, 260.0),
            (300.0, 300.0),
        ];
        let [from, on, moved, to] = at.map(|(x, y)| w.at(x, y));
        w.press(from);
        w.frame(vec![Event::PointerMoved(on)]);
        w.canvas.space_held = true;
        w.frame(vec![Event::PointerMoved(moved)]);
        w.canvas.space_held = false;
        w.frame(vec![Event::PointerMoved(to)]);
        let event = w.button(to, false);
        w.frame(vec![event]);
        let layer = w.editor.doc.layers.last().unwrap();
        let rect = w.editor.rect(layer.id, w.editor.active).unwrap();
        assert_eq!(
            (rect.x, rect.y, rect.w, rect.h),
            (150.0, 160.0, 150.0, 140.0)
        );
    }

    #[test]
    fn an_empty_design_stays_fitted_when_the_window_changes_size() {
        let mut w = Window::new(Tool::Move);
        let wide = w.canvas.zoom;
        w.frame_sized(vec2(700.0, 500.0), Vec::new());
        assert!(w.canvas.zoom < wide, "{} then {}", wide, w.canvas.zoom);
    }

    #[test]
    fn a_design_with_layers_keeps_its_view_when_the_window_changes_size() {
        let mut w = Window::new(Tool::Rect);
        w.drag((200.0, 300.0), (600.0, 700.0));
        let before = w.canvas.zoom;
        w.frame_sized(vec2(700.0, 500.0), Vec::new());
        assert_eq!(w.canvas.zoom, before);
    }
}
