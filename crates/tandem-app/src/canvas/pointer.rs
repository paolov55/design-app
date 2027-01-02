//! Selecting, moving, resizing and drawing with the pointer.

use eframe::egui::{self, CursorIcon, Modifiers, PointerButton, Pos2, Rect};
use tandem_core::presets::story_safe_area;
use tandem_core::{Command, Document, FormatId, LayerId, LayerKind, Props, Rect as DocRect, turn};
use tandem_i18n::{tr, trf};

use crate::editor::{Editor, Tool};
use crate::image_edits::AreaShape;

use super::*;

/// The design, the dragged layers and the selection, as they were.
pub(super) type BeforeCopy = (Document, Vec<(LayerId, DocRect, DocRect)>, Vec<LayerId>);

/// Tools that Ctrl (Cmd on macOS) turns into the Move tool while it is held.
/// The others give the key a meaning of their own or already move things.
pub(super) fn borrows_move(tool: Tool) -> bool {
    !matches!(
        tool,
        Tool::Move
            | Tool::Image
            | Tool::Hand
            | Tool::Node
            | Tool::Pen
            | Tool::Curvature
            | Tool::Format
    )
}

impl Canvas {
    pub(super) fn pointer(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        editor: &mut Editor,
    ) {
        let (pos, pressed, down, middle, modifiers) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.button_pressed(PointerButton::Primary)
                    || i.pointer.button_pressed(PointerButton::Middle),
                i.pointer.button_down(PointerButton::Primary)
                    || i.pointer.button_down(PointerButton::Middle),
                i.pointer.button_pressed(PointerButton::Middle),
                i.modifiers,
            )
        });
        // The keys as they were when the button came up, which can be a
        // moment before they are as they are now.
        let released = ui.input(|i| {
            i.events.iter().rev().find_map(|event| match event {
                egui::Event::PointerButton {
                    pressed: false,
                    modifiers,
                    ..
                } => Some(*modifiers),
                _ => None,
            })
        });
        let Some(pos) = pos else { return };

        if !self.is_dragging() && self.text_pointer(ui, response, editor, pos) {
            return;
        }

        if response.secondary_clicked() && !self.is_dragging() {
            self.finish_text_editing(editor);
            editor.commit();
            self.select_for_menu(editor, pos);
        }

        if pressed && !self.is_dragging() && response.contains_pointer() {
            // Leave any text field before acting on the canvas.
            ui.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
            // Panning with the middle button leaves the typing as it is.
            if !middle {
                self.finish_text_editing(editor);
                editor.commit();
            }
            if !middle && let Some((_, x, _)) = self.format_at(&editor.doc, pos) {
                editor.clicked_slide(x);
            }
            if middle || !self.begin_guide(editor, pos) {
                self.begin(editor, pos, middle, modifiers);
            }
        }
        if self.is_dragging() {
            let keys = released.filter(|_| !down).unwrap_or(modifiers);
            self.update(editor, pos, keys);
            if !down {
                self.end(editor, pos, keys);
            }
            ui.ctx().request_repaint();
        }
        if response.double_clicked() {
            self.double_click_vector(editor, pos);
        }
        if response.double_clicked()
            && editor.tool == Tool::Move
            && let Some((format, x, y)) = self.format_at(&editor.doc, pos)
            && let Some(id) = editor.hit(format, x, y)
            && !editor.enter_group(Some(id))
            && editor
                .doc
                .layer(id)
                .is_some_and(|l| l.kind == LayerKind::Text)
        {
            self.edit_text_at(editor, id, pos);
        }
    }

    /// A right click acts on what is under it: a layer outside the selection
    /// replaces it, and bare canvas clears it.
    fn select_for_menu(&mut self, editor: &mut Editor, pos: Pos2) {
        self.under_menu.clear();
        // Painting and picture tools work on what is already selected.
        if matches!(
            editor.tool,
            Tool::Brush | Tool::Eraser | Tool::Clone | Tool::Heal | Tool::Area | Tool::Crop
        ) {
            return;
        }
        let Some((format, x, y)) = self.format_at(&editor.doc, pos) else {
            editor.selection.clear();
            return;
        };
        editor.active = format;
        editor.clicked_slide(x);
        self.under_menu = editor.layers_under(format, x, y);
        match editor.hit(format, x, y) {
            Some(id) if editor.selection.contains(&id) => {}
            Some(id) => editor.selection = editor.pick(id, false),
            None => editor.selection.clear(),
        }
    }

    pub(super) fn begin(
        &mut self,
        editor: &mut Editor,
        pos: Pos2,
        middle: bool,
        modifiers: Modifiers,
    ) {
        // Ctrl+Space (Cmd on macOS) borrows the Zoom tool, Alt zooms out.
        if !middle && self.space_held && modifiers.command {
            self.drag = Drag::ZoomBox { start: pos };
            return;
        }
        if middle || self.space_held || editor.tool == Tool::Hand {
            self.drag = Drag::Pan;
            return;
        }
        let under = self.format_at(&editor.doc, pos);
        // Ctrl (Cmd on macOS) borrows the Move tool, as in Photoshop.
        if modifiers.command && borrows_move(editor.tool) {
            self.drag_layers(editor, pos, under, modifiers, false);
            return;
        }
        if let Some((id, index)) = self.pin_at(editor, pos) {
            editor.commit();
            self.drag = Drag::Pin { id, index };
            return;
        }
        match editor.tool {
            Tool::Zoom => self.drag = Drag::ZoomBox { start: pos },
            Tool::Crop => self.begin_crop(editor, pos),
            Tool::Area => self.begin_area(editor, pos, modifiers),
            // Alt+click with the Brush picks up a colour, as in Photoshop.
            Tool::Brush if modifiers.alt => match under {
                Some((format, x, y)) => editor.pick_paint(format, x, y),
                None => editor.say("Alt+click a colour inside a format."),
            },
            Tool::Brush | Tool::Eraser | Tool::Clone | Tool::Heal => {
                // On shapes the eraser takes away parts of them, not pixels.
                if editor.tool == Tool::Eraser && self.erases_shapes(editor, pos) {
                    self.begin_vector(editor, pos, modifiers);
                } else {
                    self.begin_paint(editor, pos, modifiers);
                }
            }
            Tool::Format => self.drag = Drag::NewFormat { start: pos },
            // Clicking on text with the Text tool types into it, as elsewhere.
            Tool::Text => {
                if !self.click_into_text(editor, pos, under) {
                    self.begin_create(editor, pos, under);
                }
            }
            Tool::Rect | Tool::Ellipse => self.begin_create(editor, pos, under),
            Tool::MagicWand => self.magic_wand(editor, under, modifiers),
            Tool::PaintBucket => self.paint_bucket(editor, under, modifiers),
            Tool::Node
            | Tool::Lasso
            | Tool::Pen
            | Tool::Curvature
            | Tool::Line
            | Tool::Pencil
            | Tool::Smooth
            | Tool::PathEraser
            | Tool::Polygon
            | Tool::Star
            | Tool::Arc
            | Tool::Spiral
            | Tool::Grid
            | Tool::PolarGrid
            | Tool::Knife
            | Tool::ShapeBuilder
            | Tool::Width
            | Tool::BlobBrush
            | Tool::Gradient => self.begin_vector(editor, pos, modifiers),
            Tool::Eyedropper => match under {
                Some((format, x, y)) => editor.eyedrop(format, x, y, modifiers.alt),
                None => editor.say("Click a colour inside a format."),
            },
            Tool::Measure => self.begin_measure(editor, pos, under),
            Tool::Comment => self.begin_comment(editor, pos, under),
            Tool::Rotate | Tool::Scale | Tool::Reflect => self.begin_turn(editor, pos, under),
            Tool::Scissors => {
                let format = under.map_or(editor.active, |u| u.0);
                self.scissors(editor, format, pos);
            }
            Tool::Move | Tool::Image | Tool::Hand => self.begin_move(editor, pos, under, modifiers),
        }
    }

    fn begin_create(
        &mut self,
        editor: &mut Editor,
        pos: Pos2,
        under: Option<(FormatId, f32, f32)>,
    ) {
        if let Some((format, ..)) = under {
            editor.active = format;
            self.drag = Drag::Create { format, start: pos };
        } else {
            editor.say("Draw inside a format.");
        }
    }

    fn click_into_text(
        &mut self,
        editor: &mut Editor,
        pos: Pos2,
        under: Option<(FormatId, f32, f32)>,
    ) -> bool {
        let Some((format, x, y)) = under else {
            return false;
        };
        let Some(id) = editor.hit(format, x, y).filter(|id| {
            editor
                .doc
                .layer(*id)
                .is_some_and(|l| l.kind == LayerKind::Text && !l.locked)
        }) else {
            return false;
        };
        editor.active = format;
        self.edit_text_at(editor, id, pos);
        true
    }

    pub(super) fn begin_move(
        &mut self,
        editor: &mut Editor,
        pos: Pos2,
        under: Option<(FormatId, f32, f32)>,
        modifiers: Modifiers,
    ) {
        if modifiers.command && self.begin_distort(editor, pos) {
            return;
        }
        if let Some(handle) = self.handle_at(editor, pos)
            && let Some((id, _, shown)) = self.resizable(editor)
        {
            let format = editor.active;
            let placed = editor
                .doc
                .layer(id)
                .and_then(|l| l.placements.get(&format))
                .map(|p| p.rect);
            if let Some(placed) = placed {
                self.drag = Drag::Resize {
                    format,
                    start: pos,
                    base: Box::new(editor.doc.clone()),
                    id,
                    handle,
                    shown,
                    placed,
                };
                return;
            }
        }
        if self.begin_corner(editor, pos) || self.begin_many(editor, pos) {
            return;
        }
        if let Some((id, center)) = self.rotate_zone(editor, pos) {
            self.drag = Drag::Rotate {
                base: Box::new(editor.doc.clone()),
                id,
                center,
                from: angle_from(center, pos),
                initial: editor.rotation(id, editor.active),
                start: pos,
                moved: false,
            };
            return;
        }
        // Ctrl (Cmd on macOS) reaches the layer inside its groups.
        let deep = modifiers.command && !modifiers.shift;
        self.drag_layers(editor, pos, under, modifiers, deep);
    }

    /// Selects what is under the pointer and starts moving it, or starts a
    /// selection box on bare canvas.
    fn drag_layers(
        &mut self,
        editor: &mut Editor,
        pos: Pos2,
        under: Option<(FormatId, f32, f32)>,
        modifiers: Modifiers,
        deep: bool,
    ) {
        let additive = modifiers.shift;
        let Some((format, x, y)) = under else {
            if let Some(format) = self.label_at(&editor.doc, pos) {
                editor.active = format;
                editor.selection.clear();
            } else {
                let keep = if additive {
                    editor.selection.clone()
                } else {
                    Vec::new()
                };
                editor.selection = keep.clone();
                self.drag = Drag::Marquee { start: pos, keep };
            }
            return;
        };
        editor.active = format;
        let Some(id) = editor.hit(format, x, y) else {
            let keep = if additive {
                editor.selection.clone()
            } else {
                Vec::new()
            };
            editor.selection = keep.clone();
            self.drag = Drag::Marquee { start: pos, keep };
            return;
        };
        // As in Photoshop, dragging what is selected of a picture moves just that.
        let lift =
            !additive && editor.selection == [id] && self.on_selection(editor, format, id, (x, y));
        let picked = editor.pick(id, deep);
        let held = picked.iter().all(|p| editor.selection.contains(p));
        let mut click_selects = None;
        if additive {
            if held {
                editor.selection.retain(|s| !picked.contains(s));
                return;
            }
            editor.selection.retain(|s| !picked.contains(s));
            editor.selection.extend(picked);
        } else if held && !deep {
            click_selects = Some(id);
        } else {
            editor.selection = picked;
        }
        let originals = self.originals(editor, format);
        self.drag = Drag::Move {
            format,
            start: pos,
            base: Box::new(editor.doc.clone()),
            originals,
            moved: false,
            duplicated: false,
            copied_from: None,
            click_selects,
            lift,
        };
    }

    /// The format a selection box lies over the most.
    fn most_covered(&self, doc: &Document, marquee: Rect) -> Option<FormatId> {
        let covered = |board: Rect| {
            let on_screen =
                Rect::from_min_max(self.to_screen(board.min), self.to_screen(board.max));
            let shared = marquee.intersect(on_screen);
            shared.width().max(0.0) * shared.height().max(0.0)
        };
        (self.boards(doc).into_iter())
            .map(|(id, board)| (id, covered(board)))
            .filter(|(_, area)| *area > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    /// Selected layers with their stored and shown boxes.
    pub(super) fn originals(
        &self,
        editor: &mut Editor,
        format: FormatId,
    ) -> Vec<(LayerId, DocRect, DocRect)> {
        editor
            .selection
            .clone()
            .into_iter()
            .filter_map(|id| {
                let layer = editor.doc.layer(id)?;
                if layer.locked {
                    return None;
                }
                let placed = layer.placements.get(&format)?.rect;
                let shown = editor.bounds(id, format)?;
                Some((id, placed, shown))
            })
            .collect()
    }

    pub(super) fn update(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let zoom = self.zoom;
        let snap = self.snapping && !modifiers.command;
        self.guides.clear();
        self.measures.clear();
        self.drawing = None;
        let mut drag = std::mem::replace(&mut self.drag, Drag::None);
        self.hold_origin(editor, &mut drag, pos);
        match &mut drag {
            Drag::Pan => {
                // Uses the movement since the last frame.
                let delta = pos - self.last_pan.unwrap_or(pos);
                self.center -= delta / zoom;
                self.last_pan = Some(pos);
            }
            Drag::Move {
                format,
                start,
                base,
                originals,
                moved,
                duplicated,
                copied_from,
                lift,
                ..
            } => {
                let mut delta = (pos - *start) / zoom;
                if !*moved && (pos - *start).length() < DRAG_START {
                    self.drag = drag;
                    return;
                }
                *moved = true;
                // Alt takes a copy of the selection and leaves the picture whole.
                if std::mem::take(lift) && editor.lift_selection(!modifiers.alt) {
                    **base = editor.doc.clone();
                    *originals = self.originals(editor, *format);
                    *duplicated = true;
                }
                editor.replace((**base).clone());
                // Alt drags a copy and leaves the original in place.
                if modifiers.alt && !*duplicated {
                    let before = (
                        (**base).clone(),
                        originals.clone(),
                        editor.selection.clone(),
                    );
                    *copied_from = Some(Box::new(before));
                    let ids: Vec<LayerId> = originals.iter().map(|o| o.0).collect();
                    let ids = editor.in_stack_order(&ids);
                    let made = editor.run(Command::Duplicate {
                        ids: ids.clone(),
                        offset: 0.0,
                    });
                    editor.remember_copies(ids, made.clone());
                    editor.selection = made;
                    **base = editor.doc.clone();
                    *originals = self.originals(editor, *format);
                    *duplicated = true;
                } else if !modifiers.alt
                    && let Some(before) = copied_from.take()
                {
                    // Alt let go before the button: a move after all, as in
                    // Figma and Illustrator.
                    let (document, layers, selection) = *before;
                    editor.replace(document.clone());
                    **base = document;
                    *originals = layers;
                    editor.selection = selection;
                    *duplicated = false;
                }
                if modifiers.shift {
                    if delta.x.abs() > delta.y.abs() {
                        delta.y = 0.0;
                    } else {
                        delta.x = 0.0;
                    }
                }
                let bounds = originals.iter().map(|o| o.2).reduce(|a, b| a.union(&b));
                if let Some(bounds) = bounds {
                    delta = delta.round();
                    if snap {
                        let moved_box = bounds.translated(delta.x, delta.y);
                        let skip: Vec<LayerId> = originals.iter().map(|o| o.0).collect();
                        // Shift holds one axis still.
                        let axes = (
                            !modifiers.shift || delta.x != 0.0,
                            !modifiers.shift || delta.y != 0.0,
                        );
                        let (dx, dy) = self.snap_move(editor, *format, moved_box, &skip, axes);
                        delta += vec2(dx, dy);
                    }
                }
                let (dx, dy) = (delta.x, delta.y);
                let ids = originals.iter().map(|o| o.0).collect();
                editor.run(Command::MoveBy { ids, dx, dy });
            }
            Drag::Resize {
                format,
                start,
                base,
                id,
                handle,
                shown,
                placed,
            } => {
                if (pos - *start).length() < 1.0 {
                    self.drag = drag;
                    return;
                }
                editor.replace((**base).clone());
                let degrees = editor.rotation(*id, *format);
                // The pointer movement as the upright box sees it.
                let delta = (pos - *start) / zoom;
                let (dx, dy) = turn((delta.x, delta.y), (0.0, 0.0), -degrees);
                let delta = vec2(dx, dy).round();
                let layer = editor.doc.layer(*id);
                // Text on a path or in a shape resizes like a shape.
                let on_path = layer.is_some_and(|l| {
                    let props = l.props(*format);
                    props.is_on_path() || props.is_in_area()
                });
                let kind = layer.map(|l| l.kind);
                let text = kind == Some(LayerKind::Text) && !on_path;
                let keeps = text || kind == Some(LayerKind::Image);
                // Lines that sit lower in their box give it a height of its
                // own, which the sides change one at a time.
                let seated = text && layer.is_some_and(|l| l.props(*format).seat() > 0.0);
                let corner = handle.0 != 0 && handle.1 != 0;
                let keep_ratio = (keeps != modifiers.shift) && (corner || !seated);
                let mut new = resized(*shown, *handle, delta, keep_ratio, modifiers.alt);
                if snap && !keep_ratio && !modifiers.alt && degrees == 0.0 {
                    let (xs, ys) = self.snap_lines(editor, *format, &[*id]);
                    let reach = SNAP_REACH / zoom;
                    if handle.0 != 0 {
                        let edge = if handle.0 < 0 { new.x } else { new.right() };
                        if let Some((adjust, line)) = best_snap(&[edge], &xs, reach) {
                            if handle.0 < 0 {
                                new.x += adjust;
                                new.w = (new.w - adjust).max(1.0);
                            } else {
                                new.w = (new.w + adjust).max(1.0);
                            }
                            self.guides.push(Guide {
                                format: *format,
                                vertical: true,
                                at: line,
                            });
                        }
                    }
                    if handle.1 != 0 {
                        let edge = if handle.1 < 0 { new.y } else { new.bottom() };
                        if let Some((adjust, line)) = best_snap(&[edge], &ys, reach) {
                            if handle.1 < 0 {
                                new.y += adjust;
                                new.h = (new.h - adjust).max(1.0);
                            } else {
                                new.h = (new.h + adjust).max(1.0);
                            }
                            self.guides.push(Guide {
                                format: *format,
                                vertical: false,
                                at: line,
                            });
                        }
                    }
                }
                if text {
                    // Corners scale the lettering, sides change the wrap width.
                    let k = new.w / shown.w.max(1.0);
                    let tall = if seated { shown.h } else { placed.h };
                    let (y, h) = if corner && handle.1 < 0 {
                        (shown.bottom() - shown.h * k, tall * k)
                    } else if corner {
                        (shown.y, tall * k)
                    } else if !seated {
                        (shown.y, placed.h)
                    } else if handle.1 != 0 {
                        (new.y, new.h)
                    } else {
                        (placed.y, placed.h)
                    };
                    editor.run(Command::SetRect {
                        id: *id,
                        rect: DocRect::new(new.x, y, new.w, h),
                    });
                    if corner {
                        editor.run(Command::ScaleLengths { id: *id, factor: k });
                    }
                } else {
                    editor.run(Command::SetRect { id: *id, rect: new });
                }
                // The box turns about its centre, which just moved: put the
                // untouched side back where it was.
                if degrees != 0.0
                    && let Some(now) = editor.rect(*id, *format)
                    && let Some(stored) = editor
                        .doc
                        .layer(*id)
                        .and_then(|l| l.placements.get(format))
                        .map(|p| p.rect)
                {
                    let fixed = now.pinned(shown, degrees);
                    editor.run(Command::SetRect {
                        id: *id,
                        rect: stored.translated(fixed.x - now.x, fixed.y - now.y),
                    });
                }
            }
            Drag::Rotate {
                base,
                id,
                center,
                from,
                initial,
                start,
                moved,
            } => {
                if !*moved && (pos - *start).length() < DRAG_START {
                    self.drag = drag;
                    return;
                }
                *moved = true;
                editor.replace((**base).clone());
                let mut degrees = (*initial + angle_from(*center, pos) - *from).round();
                if modifiers.shift {
                    degrees = (degrees / 15.0).round() * 15.0;
                }
                editor.run(Command::SetRotation { id: *id, degrees });
            }
            Drag::Corner(corner) => self.update_corner(editor, corner, pos),
            Drag::Distort(distort) => self.update_distort(editor, distort, pos),
            Drag::Measure => self.update_measure(&editor.doc, pos, modifiers),
            // Once dragged, going back to the start is still a drag.
            Drag::Comment { id, start, moved } => {
                *moved = self.dragged_comment(editor, *id, *start, pos).or(*moved);
            }
            Drag::Turn(turning) => self.update_turn(editor, turning, pos, modifiers),
            Drag::Marquee { start, keep } => {
                let marquee = Rect::from_two_pos(*start, pos);
                // A box started beside the formats picks in the one it
                // covers, as it would across artboards elsewhere.
                let format = self
                    .format_at(&editor.doc, *start)
                    .map(|f| f.0)
                    .or_else(|| self.most_covered(&editor.doc, marquee))
                    .unwrap_or(editor.active);
                editor.active = format;
                if let Some(board) = self.board(&editor.doc, format) {
                    let mut selected = keep.clone();
                    let ids: Vec<LayerId> = editor.doc.layers.iter().map(|l| l.id).collect();
                    for id in ids {
                        let usable = editor.doc.layer(id).is_some_and(|l| {
                            !l.locked && l.props(format).visible && l.kind != LayerKind::Adjustment
                        });
                        let Some(r) = usable.then(|| editor.bounds(id, format)).flatten() else {
                            continue;
                        };
                        let r = self.screen_rect(board, r);
                        if marquee.area() > 4.0 && marquee.intersects(r) && !selected.contains(&id)
                        {
                            // A background that surrounds the marquee is not caught.
                            if !r.contains_rect(marquee) {
                                selected.push(id);
                            }
                        }
                    }
                    let mut whole = selected.clone();
                    for id in selected {
                        for member in editor.pick(id, false) {
                            if !whole.contains(&member) {
                                whole.push(member);
                            }
                        }
                    }
                    editor.selection = whole;
                }
            }
            Drag::Vector => self.update_vector(editor, pos, modifiers),
            Drag::Guide(guide) => self.update_guide(editor, guide, pos, snap),
            Drag::ResizeMany(many) => self.update_many(editor, many, pos, modifiers),
            Drag::Create { format, start } => {
                // A square or a shape drawn from its centre keeps its form.
                if snap && !modifiers.shift && !modifiers.alt && editor.tool != Tool::Text {
                    let from = self.snap_point(editor, *format, *start);
                    let to = self.snap_point(editor, *format, pos);
                    self.drawing = Some((from, to));
                }
            }
            Drag::Area {
                format,
                id,
                combine,
                points,
            } => {
                // The lasso and the brush keep the whole path; the other shapes only
                // where it began.
                if matches!(
                    editor.area_shape,
                    AreaShape::Lasso | AreaShape::Brush | AreaShape::Quick
                ) && points.last().is_none_or(|p| p.distance(pos) >= 3.0)
                {
                    points.push(pos);
                    if editor.area_shape != AreaShape::Lasso {
                        self.update_brush_area(editor, *format, *id, *combine, points);
                    }
                }
            }
            Drag::Paint {
                format,
                id,
                points,
                step,
            } => self.update_paint(editor, *format, *id, points, step, pos),
            Drag::Pin { id, index } => self.update_pin(editor, *id, *index, pos),
            Drag::Outline {
                format,
                id,
                start,
                moved,
            } => {
                *moved |= (pos - *start).length() >= DRAG_START;
                if *moved {
                    self.move_outline(editor, *format, *id, *start, pos);
                }
            }
            Drag::NewFormat { .. } | Drag::ZoomBox { .. } | Drag::Crop { .. } | Drag::None => {}
        }
        self.drag = drag;
    }

    /// As in Photoshop and Illustrator, holding Space while drawing moves where
    /// the box began along with the pointer.
    fn hold_origin(&mut self, editor: &Editor, drag: &mut Drag, pos: Pos2) {
        let boxed = matches!(editor.area_shape, AreaShape::Rectangle | AreaShape::Ellipse);
        let origin = match drag {
            Drag::Create { start, .. } | Drag::NewFormat { start } => start,
            Drag::Area { points, .. } if boxed => match points.first_mut() {
                Some(start) => start,
                None => return,
            },
            _ => return,
        };
        if self.space_held {
            *origin += pos - self.last_pan.unwrap_or(pos);
        }
        self.last_pan = Some(pos);
    }

    pub(super) fn end(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        self.guides.clear();
        self.measures.clear();
        self.drawing = None;
        self.last_pan = None;
        match drag {
            Drag::Comment { id, moved, .. } => self.end_comment(editor, id, moved),
            Drag::Move {
                moved: false,
                click_selects: Some(id),
                ..
            } => editor.selection = editor.pick(id, false),
            // A click beside a corner, where a drag would turn the layer,
            // is a click on whatever is there.
            Drag::Rotate { moved: false, .. } => {
                let under = self.format_at(&editor.doc, pos);
                let deep = modifiers.command && !modifiers.shift;
                self.drag_layers(editor, pos, under, modifiers, deep);
                return self.end(editor, pos, modifiers);
            }
            // A member dragged along its auto layout takes its new place.
            Drag::Move { moved: true, .. } => editor.settle_auto_layout(),
            Drag::Create { format, start } => self.create(editor, format, start, pos, modifiers),
            Drag::NewFormat { start } => {
                let size = (pos - start) / self.zoom;
                let (w, h) = if (pos - start).length() < DRAG_START {
                    (1080.0, 1080.0)
                } else {
                    (size.x.abs().max(16.0), size.y.abs().max(16.0))
                };
                let name = trf!("Format {formats}", formats = editor.doc.formats.len() + 1);
                let made = editor.run_step([Command::AddFormat {
                    name,
                    width: w.round() as u32,
                    height: h.round() as u32,
                }]);
                if let Some(id) = made.first() {
                    editor.active = *id;
                    editor.selection.clear();
                    self.fit_requested = true;
                }
                editor.tool = Tool::Move;
            }
            Drag::ZoomBox { start } => {
                let area = Rect::from_two_pos(start, pos);
                if area.width() < 8.0 || area.height() < 8.0 {
                    let factor = if modifiers.alt { 0.5 } else { 2.0 };
                    self.zoom_about(&editor.doc, factor, Some(pos));
                } else {
                    self.fit_screen(&editor.doc, area);
                }
            }
            Drag::Turn(turning) => self.end_turn(editor, *turning),
            Drag::Vector => self.end_vector(editor, pos, modifiers),
            Drag::Guide(guide) => self.end_guide(editor, &guide),
            Drag::Crop {
                format,
                id,
                start,
                handle,
            } => self.end_crop(editor, format, id, start, pos, handle),
            Drag::Area {
                format,
                id,
                combine,
                points,
            } => self.end_area(editor, format, id, combine, points, pos),
            // A click inside the selection lets go of it, as anywhere else.
            Drag::Outline { moved: false, .. } => editor.deselect_area(),
            Drag::Paint {
                format,
                id,
                points,
                step,
            } => self.end_paint(editor, format, id, points, step, pos),
            _ => {}
        }
        editor.commit();
    }

    pub(super) fn create(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        start: Pos2,
        end: Pos2,
        modifiers: Modifiers,
    ) {
        let tool = editor.tool;
        let clicked = (end - start).length() < DRAG_START;
        let snap = self.snapping && !modifiers.command && !modifiers.shift && !modifiers.alt;
        let (mut from, mut to) = (start, end);
        if snap && !clicked && tool != Tool::Text {
            from = self.snap_point(editor, format, start);
            to = self.snap_point(editor, format, end);
            self.guides.clear();
        }
        let a = self.in_format(&editor.doc, format, from);
        let b = self.in_format(&editor.doc, format, to);
        let Some((slide, slides, unit)) =
            (editor.doc.format(format)).map(|f| (f.slide_size().0, f.slides(), f.unit()))
        else {
            return;
        };
        let rect = if clicked {
            match tool {
                // A line of text starts on the slide that was clicked and
                // stays on it.
                Tool::Text => {
                    let clicked = (a.0 / slide).floor().clamp(0.0, slides as f32 - 1.0);
                    point_text(a, slide * (clicked + 1.0), unit)
                }
                _ => DocRect::new(
                    a.0 - 150.0 * unit,
                    a.1 - 150.0 * unit,
                    300.0 * unit,
                    300.0 * unit,
                ),
            }
        } else {
            drawn(a, b, modifiers.shift, modifiers.alt)
        };
        let rect = DocRect::new(
            rect.x.round(),
            rect.y.round(),
            rect.w.round().max(1.0),
            rect.h.round().max(1.0),
        );
        editor.active = format;
        let (kind, props) = match tool {
            Tool::Ellipse => (LayerKind::Ellipse, Props::default()),
            Tool::Text => (
                LayerKind::Text,
                Props {
                    text: tr("Your text").into(),
                    fill: editor.ink_for(rect),
                    font_size: (64.0 * unit).round(),
                    ..Props::default()
                },
            ),
            _ => (LayerKind::Rect, Props::default()),
        };
        if let Some(id) = editor.add_layer(kind, rect, props)
            && kind == LayerKind::Text
        {
            self.edit_text(editor, id);
        }
        editor.tool = Tool::Move;
    }

    /// Lines that moving edges and centres can stick to.
    pub(super) fn snap_lines(
        &self,
        editor: &mut Editor,
        format: FormatId,
        skip: &[LayerId],
    ) -> (Vec<f32>, Vec<f32>) {
        let (mut xs, mut ys) = self.content_lines(editor, format, skip);
        self.ruled_lines(editor, format, &mut xs, &mut ys);
        (xs, ys)
    }

    /// The lines of the format and of its layers.
    pub(super) fn content_lines(
        &self,
        editor: &mut Editor,
        format: FormatId,
        skip: &[LayerId],
    ) -> (Vec<f32>, Vec<f32>) {
        let Some((w, h)) = editor.doc.format(format).map(|f| f.size()) else {
            return (Vec::new(), Vec::new());
        };
        let mut xs = vec![0.0, w / 2.0, w];
        let mut ys = vec![0.0, h / 2.0, h];
        if self.show_safe_zones
            && let Some((top, bottom)) = story_safe_area(w as u32, h as u32)
        {
            ys.extend([(h * top).round(), (h * (1.0 - bottom)).round()]);
        }
        let ids: Vec<LayerId> = editor.doc.layers.iter().map(|l| l.id).collect();
        for id in ids {
            if skip.contains(&id)
                || !editor
                    .doc
                    .layer(id)
                    .is_some_and(|l| l.props(format).visible)
            {
                continue;
            }
            if let Some(r) = editor.bounds(id, format) {
                xs.extend([r.x, r.center().0, r.right()]);
                ys.extend([r.y, r.center().1, r.bottom()]);
            }
        }
        (xs, ys)
    }
}

pub(super) fn handle_cursor((hx, hy): (i8, i8), degrees: f32) -> CursorIcon {
    // Which way the handle faces on screen, to the nearest eighth of a turn.
    let facing = f32::from(hy).atan2(f32::from(hx)).to_degrees() + degrees;
    match (facing / 45.0).round().rem_euclid(4.0) as u8 {
        0 => CursorIcon::ResizeHorizontal,
        1 => CursorIcon::ResizeNwSe,
        2 => CursorIcon::ResizeVertical,
        _ => CursorIcon::ResizeNeSw,
    }
}
