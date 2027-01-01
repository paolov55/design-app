//! The node tool: picking, moving, adding and removing the anchors of a path.

use eframe::egui::{self, Color32, Modifiers, Pos2, Stroke, StrokeKind, vec2};
use tandem_core::vector_tools::edit::{
    self, AnchorRef, HandleSide, Hit, anchors_in_rect, hit_test,
};
use tandem_core::vector_tools::kurbo::PathSeg;
use tandem_core::vector_tools::pen::snap_45;
use tandem_core::vector_tools::{Anchor, AnchorKind, Path, Point, Rect as PathRect, Vec2};
use tandem_core::{Command, Document, FormatId, LayerId, LayerKind};

use crate::editor::{Align, Editor, Tool};

use super::vector::Gesture;
use super::*;

/// Corner to smooth, or back to a sharp corner.
fn toggle_corner(path: &mut Path, r: AnchorRef) -> bool {
    let corner = path.anchor(r.subpath, r.anchor).is_ok_and(|a| {
        a.kind == AnchorKind::Corner && a.handle_in.is_none() && a.handle_out.is_none()
    });
    if corner {
        edit::set_kind(path, r, AnchorKind::Smooth).is_ok()
    } else {
        edit::remove_handles(path, r).is_ok()
    }
}

/// A drag that reshapes a path. Each frame starts again from `base`.
pub(super) struct NodeDrag {
    format: FormatId,
    layer: LayerId,
    base: Document,
    /// The path as it was when pressed, in format pixels.
    path: Path,
    start: Pos2,
    grab: Grab,
    moved: bool,
}

#[derive(Clone, Copy)]
enum Grab {
    /// Alt on a point: a drag pulls new handles out of it, a click takes them
    /// away or rounds a corner.
    Convert(AnchorRef),
    Handle(AnchorRef, HandleSide),
    /// The picked anchors, held by the point that was pressed.
    Anchors(Point),
    Segment {
        subpath: usize,
        segment: usize,
        t: f64,
    },
}

impl Canvas {
    /// The selected path, if the node tool can work on it in `format`.
    fn edited(&self, editor: &Editor, format: FormatId) -> Option<(LayerId, Path)> {
        let [id] = editor.selection[..] else {
            return None;
        };
        let layer = editor.doc.layer(id)?;
        if layer.locked || !layer.props(format).visible {
            return None;
        }
        Some((id, editor.shown_path(id, format)?))
    }

    fn reach(&self) -> f64 {
        f64::from(HANDLE_REACH / self.zoom)
    }

    fn all_anchors(path: &Path) -> Vec<AnchorRef> {
        path.subpaths
            .iter()
            .enumerate()
            .flat_map(|(subpath, s)| {
                (0..s.anchors.len()).map(move |anchor| AnchorRef { subpath, anchor })
            })
            .collect()
    }

    pub(super) fn node_press(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let under = self.format_at(&editor.doc, pos);
        // Handles may stick out of the format, so fall back to the active one.
        let format = under.map_or(editor.active, |u| u.0);
        let at = self.point_in(&editor.doc, format, pos);

        if let Some((layer, path)) = self.edited(editor, format) {
            let grab = match hit_test(&path, at, self.reach(), &self.vector.anchors) {
                Some(Hit::Handle(r, side)) => Some(Grab::Handle(r, side)),
                Some(Hit::Anchor(r)) if modifiers.alt => {
                    self.vector.anchors = vec![r];
                    Some(Grab::Convert(r))
                }
                Some(Hit::Anchor(r)) => {
                    let picked = self.vector.anchors.iter().position(|a| *a == r);
                    match picked {
                        Some(i) if modifiers.shift => {
                            self.vector.anchors.remove(i);
                            return;
                        }
                        Some(_) => {}
                        None if modifiers.shift => self.vector.anchors.push(r),
                        None => self.vector.anchors = vec![r],
                    }
                    Some(Grab::Anchors(at))
                }
                Some(Hit::Segment {
                    subpath,
                    segment,
                    t,
                    ..
                }) => Some(Grab::Segment {
                    subpath,
                    segment,
                    t,
                }),
                // Inside the shape the whole path moves.
                Some(Hit::Fill) => {
                    self.vector.anchors = Self::all_anchors(&path);
                    Some(Grab::Anchors(at))
                }
                None => None,
            };
            if let Some(grab) = grab {
                editor.active = format;
                self.vector.picked_in = Some(layer);
                self.vector.gesture = Gesture::Node(Box::new(NodeDrag {
                    format,
                    layer,
                    base: editor.doc.clone(),
                    path,
                    start: pos,
                    grab,
                    moved: false,
                }));
                self.drag = Drag::Vector;
                return;
            }
        }

        // Nothing of the edited path: pick another layer or draw a marquee.
        if let Some((format, x, y)) = under {
            editor.active = format;
            if let Some(id) = editor.hit(format, x, y) {
                editor.selection = vec![id];
                self.vector.anchors.clear();
                self.vector.picked_in = Some(id);
                let kind = editor.doc.layer(id).map(|l| l.kind);
                if matches!(kind, Some(LayerKind::Rect | LayerKind::Ellipse)) {
                    editor.say("Double-click to turn this shape into a path.");
                }
                return;
            }
        }
        if self.edited(editor, editor.active).is_some() {
            let keep = if modifiers.shift {
                self.vector.anchors.clone()
            } else {
                Vec::new()
            };
            self.vector.anchors = keep.clone();
            self.vector.gesture = Gesture::Anchors { start: pos, keep };
            self.drag = Drag::Vector;
        } else {
            editor.selection.clear();
        }
    }

    pub(super) fn anchor_marquee(
        &mut self,
        editor: &Editor,
        start: Pos2,
        keep: &[AnchorRef],
        pos: Pos2,
    ) {
        let format = editor.active;
        let Some((_, path)) = self.edited(editor, format) else {
            return;
        };
        let a = self.point_in(&editor.doc, format, start);
        let b = self.point_in(&editor.doc, format, pos);
        let mut picked = keep.to_vec();
        for r in anchors_in_rect(&path, PathRect::from_points(a, b)) {
            if !picked.contains(&r) {
                picked.push(r);
            }
        }
        self.vector.anchors = picked;
    }

    pub(super) fn node_drag(
        &mut self,
        editor: &mut Editor,
        drag: &mut NodeDrag,
        pos: Pos2,
        modifiers: Modifiers,
    ) {
        if !drag.moved && (pos - drag.start).length() < DRAG_START {
            return;
        }
        drag.moved = true;
        let at = self.point_in(&drag.base, drag.format, pos);
        let from = self.point_in(&drag.base, drag.format, drag.start);
        let mut path = drag.path.clone();
        let result = match drag.grab {
            Grab::Convert(r) => match path.anchor(r.subpath, r.anchor) {
                Ok(a) => {
                    let to = if modifiers.shift {
                        snap_45(a.pos, at)
                    } else {
                        at
                    };
                    let _ = edit::remove_handles(&mut path, r);
                    let part = &mut path.subpaths[r.subpath];
                    let a = &mut part.anchors[r.anchor];
                    a.handle_out = Some(to);
                    a.handle_in = Some(a.pos - (to - a.pos));
                    a.kind = AnchorKind::Symmetric;
                    Ok(())
                }
                Err(error) => Err(error),
            },
            Grab::Handle(r, side) => {
                let to = match path.anchor(r.subpath, r.anchor) {
                    Ok(a) if modifiers.shift => snap_45(a.pos, at),
                    _ => at,
                };
                edit::move_handle(&mut path, r, side, to, modifiers.alt)
            }
            Grab::Anchors(held) => {
                let mut delta: Vec2 = at - held;
                if self.snapping && !modifiers.command && !modifiers.shift {
                    let (mut moving, mut fixed) = (Vec::new(), Vec::new());
                    for (subpath, part) in path.subpaths.iter().enumerate() {
                        for (anchor, a) in part.anchors.iter().enumerate() {
                            let r = AnchorRef { subpath, anchor };
                            if self.vector.anchors.contains(&r) {
                                moving.push(a.pos + delta);
                            } else {
                                fixed.push(a.pos);
                            }
                        }
                    }
                    let skip = [drag.layer];
                    let (nudge, guides) = self.line_up(editor, drag.format, &moving, &fixed, &skip);
                    delta += nudge;
                    self.guides.extend(guides);
                }
                if modifiers.shift {
                    if delta.x.abs() > delta.y.abs() {
                        delta.y = 0.0;
                    } else {
                        delta.x = 0.0;
                    }
                }
                edit::move_anchors(&mut path, &self.vector.anchors, delta);
                Ok(())
            }
            Grab::Segment {
                subpath,
                segment,
                t,
            } => edit::drag_segment(&mut path, subpath, segment, t, at - from),
        };
        if result.is_ok() {
            editor.replace(drag.base.clone());
            let path = editor.upright_path(drag.layer, drag.format, path);
            editor.run(Command::SetOutline {
                id: drag.layer,
                path: Box::new(path),
            });
        }
    }

    /// Starts an Alt press on a point, from the pen or the node tool.
    pub(super) fn begin_convert(
        &mut self,
        editor: &Editor,
        format: FormatId,
        layer: LayerId,
        path: Path,
        r: AnchorRef,
        pos: Pos2,
    ) {
        self.vector.anchors = vec![r];
        self.vector.picked_in = Some(layer);
        self.vector.gesture = Gesture::Node(Box::new(NodeDrag {
            format,
            layer,
            base: editor.doc.clone(),
            path,
            start: pos,
            grab: Grab::Convert(r),
            moved: false,
        }));
        self.drag = Drag::Vector;
    }

    /// The end of a drag on a path: a press that never moved may still mean
    /// something.
    pub(super) fn node_release(&mut self, editor: &mut Editor, drag: NodeDrag) {
        let Grab::Convert(r) = drag.grab else {
            return;
        };
        let mut path = drag.path;
        if !drag.moved && toggle_corner(&mut path, r) {
            editor.active = drag.format;
            Self::store(editor, drag.layer, path);
        }
    }

    /// Stores a changed path as one undo step.
    fn store(editor: &mut Editor, id: LayerId, path: Path) {
        let path = editor.upright_path(id, editor.active, path);
        editor.run_step([Command::SetOutline {
            id,
            path: Box::new(path),
        }]);
    }

    /// Removes the picked anchors, keeping the shape close; removes the layer
    /// when nothing is left of it.
    pub(super) fn delete_anchors(&mut self, editor: &mut Editor) {
        let Some((id, mut path)) = self.edited(editor, editor.active) else {
            return;
        };
        let mut picked = std::mem::take(&mut self.vector.anchors);
        // From the back, so the remaining references stay right.
        picked.sort_unstable_by(|a, b| b.cmp(a));
        picked.dedup();
        for r in picked {
            // An anchor may already be gone with its subpath.
            let _ = edit::remove_anchor(&mut path, r, true);
        }
        if path.is_empty() {
            editor.delete_selected();
        } else {
            Self::store(editor, id, path);
        }
    }

    /// Scissors: cuts the path at every picked point, as one undo step.
    pub(crate) fn cut_points(&mut self, editor: &mut Editor) {
        let picked = self.vector.anchors.clone();
        let edited = self.edited(editor, editor.active);
        let Some((id, mut path)) = edited.filter(|_| !picked.is_empty()) else {
            editor.say("Pick points with the Direct selection tool (A) first.");
            return;
        };
        // Cutting renumbers the points, so go by where they are.
        let places: Vec<Point> = picked
            .iter()
            .filter_map(|r| path.anchor(r.subpath, r.anchor).ok().map(|a| a.pos))
            .collect();
        let mut cuts = 0;
        for place in places {
            for r in Self::all_anchors(&path) {
                let here = path
                    .anchor(r.subpath, r.anchor)
                    .is_ok_and(|a| a.pos.distance(place) < 1e-6);
                if here && edit::cut_at_anchor(&mut path, r).is_ok() {
                    cuts += 1;
                    break;
                }
            }
        }
        if cuts == 0 {
            editor.say("The path already ends at that point.");
            return;
        }
        self.vector.anchors.clear();
        Self::store(editor, id, path);
        editor.say("Cut. Drag a point to pull the ends apart.");
    }

    /// With several points picked, the Align buttons line those up with each
    /// other instead of moving the layer. False when there are no such points.
    pub(crate) fn align_points(&mut self, editor: &mut Editor, how: Align) -> bool {
        if editor.tool != Tool::Node || self.vector.anchors.len() < 2 {
            return false;
        }
        let Some((id, mut path)) = self.edited(editor, editor.active) else {
            return false;
        };
        let picked: Vec<(AnchorRef, Point)> = (self.vector.anchors.iter())
            .filter_map(|&r| Some((r, path.anchor(r.subpath, r.anchor).ok()?.pos)))
            .collect();
        let range = |of: fn(Point) -> f64| {
            let values = picked.iter().map(|p| of(p.1));
            let start = (f64::INFINITY, f64::NEG_INFINITY);
            values.fold(start, |(low, high), v| (low.min(v), high.max(v)))
        };
        let ((left, right), (top, bottom)) = (range(|p| p.x), range(|p| p.y));
        for &(r, at) in &picked {
            let to = match how {
                Align::Left => Point::new(left, at.y),
                Align::HCenter => Point::new((left + right) / 2.0, at.y),
                Align::Right => Point::new(right, at.y),
                Align::Top => Point::new(at.x, top),
                Align::VCenter => Point::new(at.x, (top + bottom) / 2.0),
                Align::Bottom => Point::new(at.x, bottom),
            };
            edit::move_anchors(&mut path, &[r], to - at);
        }
        Self::store(editor, id, path);
        true
    }

    pub(super) fn nudge_anchors(&mut self, editor: &mut Editor, dx: f64, dy: f64) {
        let Some((id, mut path)) = self.edited(editor, editor.active) else {
            return;
        };
        edit::move_anchors(&mut path, &self.vector.anchors, Vec2::new(dx, dy));
        Self::store(editor, id, path);
    }

    /// Double-click: into point editing from the Move tool; with the node tool
    /// add an anchor, switch one between corner and smooth, or turn a shape
    /// into a path.
    pub(super) fn double_click_vector(&mut self, editor: &mut Editor, pos: Pos2) {
        let Some((format, x, y)) = self.format_at(&editor.doc, pos) else {
            return;
        };
        let kind = |editor: &Editor, id: LayerId| editor.doc.layer(id).map(|l| l.kind);
        if editor.tool == Tool::Move {
            if let Some(id) = editor.hit(format, x, y)
                && kind(editor, id) == Some(LayerKind::Path)
            {
                editor.selection = vec![id];
                editor.tool = Tool::Node;
            }
            return;
        }
        if editor.tool != Tool::Node {
            return;
        }
        let at = self.point_in(&editor.doc, format, pos);
        if let Some((id, mut path)) = self.edited(editor, format) {
            editor.active = format;
            match hit_test(&path, at, self.reach(), &[]) {
                Some(Hit::Anchor(r)) => {
                    if toggle_corner(&mut path, r) {
                        self.vector.anchors = vec![r];
                        Self::store(editor, id, path);
                    }
                    return;
                }
                Some(Hit::Segment {
                    subpath,
                    segment,
                    t,
                    ..
                }) => {
                    if let Ok(added) = edit::insert_anchor(&mut path, subpath, segment, t) {
                        self.vector.anchors = vec![added];
                        Self::store(editor, id, path);
                    }
                    return;
                }
                _ => {}
            }
        }
        if let Some(id) = editor.hit(format, x, y)
            && matches!(kind(editor, id), Some(LayerKind::Rect | LayerKind::Ellipse))
        {
            editor.active = format;
            editor.selection = vec![id];
            editor.run_step([Command::ConvertToPath { id }]);
        }
    }

    pub(super) fn paint_nodes(&self, painter: &egui::Painter, editor: &Editor, accent: Color32) {
        if editor.tool != Tool::Node {
            return;
        }
        let format = editor.active;
        let Some((_, path)) = self.edited(editor, format) else {
            return;
        };
        let Some(board) = self.board(&editor.doc, format) else {
            return;
        };
        self.paint_path(painter, board, &path, accent);
        for r in &self.vector.anchors {
            if let Ok(anchor) = path.anchor(r.subpath, r.anchor) {
                self.paint_handles(painter, board, anchor, accent);
            }
        }
        for (subpath, s) in path.subpaths.iter().enumerate() {
            for (index, anchor) in s.anchors.iter().enumerate() {
                let picked = self.vector.anchors.contains(&AnchorRef {
                    subpath,
                    anchor: index,
                });
                self.paint_anchor(painter, board, anchor.pos, picked, accent);
            }
        }
    }

    pub(super) fn paint_segment(
        &self,
        painter: &egui::Painter,
        board: egui::Rect,
        segment: PathSeg,
        stroke: Stroke,
    ) {
        let c = segment.to_cubic();
        let points = [c.p0, c.p1, c.p2, c.p3].map(|p| self.point_on_screen(board, p));
        painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
            points,
            false,
            Color32::TRANSPARENT,
            stroke,
        ));
    }

    pub(super) fn paint_path(
        &self,
        painter: &egui::Painter,
        board: egui::Rect,
        path: &Path,
        accent: Color32,
    ) {
        for subpath in &path.subpaths {
            for segment in subpath.segments() {
                self.paint_segment(painter, board, segment, Stroke::new(1.5, accent));
            }
        }
    }

    pub(super) fn paint_anchor(
        &self,
        painter: &egui::Painter,
        board: egui::Rect,
        at: Point,
        picked: bool,
        accent: Color32,
    ) {
        let square = egui::Rect::from_center_size(self.point_on_screen(board, at), vec2(7.0, 7.0));
        let fill = if picked { accent } else { Color32::WHITE };
        painter.rect_filled(square, 1.0, fill);
        painter.rect_stroke(square, 1.0, Stroke::new(1.0, accent), StrokeKind::Middle);
    }

    pub(super) fn paint_handles(
        &self,
        painter: &egui::Painter,
        board: egui::Rect,
        anchor: &Anchor,
        accent: Color32,
    ) {
        let from = self.point_on_screen(board, anchor.pos);
        for handle in [anchor.handle_in, anchor.handle_out].into_iter().flatten() {
            let to = self.point_on_screen(board, handle);
            painter.line_segment([from, to], Stroke::new(1.0, accent));
            painter.circle(to, 3.5, Color32::WHITE, Stroke::new(1.0, accent));
        }
    }
}
