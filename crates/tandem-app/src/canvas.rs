//! The canvas: every format side by side, with pointer tools and overlays.

use std::collections::HashMap;

use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Key, Modifiers, PointerButton, Pos2, Rect, Sense,
    Shape, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2, pos2, vec2,
};
use tandem_core::presets::story_safe_area;
use tandem_core::render::render;
use tandem_core::{
    Command, Document, FormatId, LayerId, LayerKind, Props, Rect as DocRect, Scope, Value,
};

use crate::editor::{Editor, Tool};
use crate::theme;

const MIN_ZOOM: f32 = 0.02;
const MAX_ZOOM: f32 = 64.0;
/// Space between formats, in document pixels, and at least on screen.
const GAP: f32 = 120.0;
const MIN_GAP_ON_SCREEN: f32 = 32.0;
const HANDLE_REACH: f32 = 7.0;
const SNAP_REACH: f32 = 6.0;
const DRAG_START: f32 = 3.0;

/// Handles as directions from the centre.
const HANDLES: [(i8, i8); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
];

enum Drag {
    None,
    Pan,
    Move {
        format: FormatId,
        start: Pos2,
        base: Box<Document>,
        originals: Vec<(LayerId, DocRect, DocRect)>,
        moved: bool,
        duplicated: bool,
        /// A plain click on one layer of a multiple selection selects it alone.
        click_selects: Option<LayerId>,
    },
    Resize {
        format: FormatId,
        start: Pos2,
        base: Box<Document>,
        id: LayerId,
        handle: (i8, i8),
        shown: DocRect,
        placed: DocRect,
    },
    Marquee {
        start: Pos2,
        keep: Vec<LayerId>,
    },
    Create {
        format: FormatId,
        start: Pos2,
    },
    NewFormat {
        start: Pos2,
    },
    ZoomBox {
        start: Pos2,
    },
}

struct TextEditing {
    layer: LayerId,
    first_frame: bool,
}

struct Cached {
    key: (u64, u32, u32, u32, u32, u32),
    texture: TextureHandle,
}

/// A snapping line, in the coordinates of one format.
struct Guide {
    format: FormatId,
    vertical: bool,
    at: f32,
}

pub struct Canvas {
    /// Screen points per document pixel.
    pub zoom: f32,
    /// The board position shown in the middle of the canvas.
    center: Vec2,
    pub fit_requested: bool,
    pub zoom_to: Option<f32>,
    pub fit_selection_requested: bool,
    pub show_safe_zones: bool,
    pub snapping: bool,
    pub space_held: bool,
    drag: Drag,
    last_pan: Option<Pos2>,
    editing: Option<TextEditing>,
    textures: HashMap<FormatId, Cached>,
    guides: Vec<Guide>,
    area: Rect,
}

impl Default for Canvas {
    fn default() -> Self {
        Canvas {
            zoom: 0.3,
            center: Vec2::ZERO,
            fit_requested: true,
            zoom_to: None,
            fit_selection_requested: false,
            show_safe_zones: true,
            snapping: true,
            space_held: false,
            drag: Drag::None,
            last_pan: None,
            editing: None,
            textures: HashMap::new(),
            guides: Vec::new(),
            area: Rect::ZERO,
        }
    }
}

impl Canvas {
    pub fn is_editing_text(&self) -> bool {
        self.editing.is_some()
    }

    pub fn is_dragging(&self) -> bool {
        !matches!(self.drag, Drag::None)
    }

    pub fn finish_text_editing(&mut self, editor: &mut Editor) {
        if self.editing.take().is_some() {
            editor.commit();
        }
    }

    /// Drops state that belongs to a previous document.
    pub fn reset(&mut self) {
        self.drag = Drag::None;
        self.editing = None;
        self.textures.clear();
        self.fit_requested = true;
    }

    // ----- coordinates ---------------------------------------------------

    /// Where each format sits, in board coordinates: one row, centred on a
    /// common midline.
    fn boards(&self, doc: &Document) -> Vec<(FormatId, Rect)> {
        let gap = GAP.max(MIN_GAP_ON_SCREEN / self.zoom);
        let mut x = 0.0;
        doc.formats
            .iter()
            .map(|f| {
                let (w, h) = f.size();
                let rect = Rect::from_min_size(pos2(x, -h / 2.0), vec2(w, h));
                x += w + gap;
                (f.id, rect)
            })
            .collect()
    }

    fn to_screen(&self, board: Pos2) -> Pos2 {
        self.area.center() + (board.to_vec2() - self.center) * self.zoom
    }

    fn to_board(&self, screen: Pos2) -> Pos2 {
        (self.center + (screen - self.area.center()) / self.zoom).to_pos2()
    }

    fn board(&self, doc: &Document, format: FormatId) -> Option<Rect> {
        self.boards(doc)
            .into_iter()
            .find(|(id, _)| *id == format)
            .map(|(_, r)| r)
    }

    fn format_at(&self, doc: &Document, screen: Pos2) -> Option<(FormatId, f32, f32)> {
        let p = self.to_board(screen);
        self.boards(doc)
            .into_iter()
            .find(|(_, r)| r.contains(p))
            .map(|(id, r)| (id, p.x - r.min.x, p.y - r.min.y))
    }

    /// Position in the pixels of a given format, also outside of it.
    fn in_format(&self, doc: &Document, format: FormatId, screen: Pos2) -> (f32, f32) {
        let origin = self.board(doc, format).map_or(Pos2::ZERO, |r| r.min);
        let p = self.to_board(screen) - origin;
        (p.x, p.y)
    }

    fn screen_rect(&self, board: Rect, r: DocRect) -> Rect {
        Rect::from_min_max(
            self.to_screen(board.min + vec2(r.x, r.y)),
            self.to_screen(board.min + vec2(r.right(), r.bottom())),
        )
    }

    /// The format under a screen position, and the position inside it.
    pub fn drop_target(&self, doc: &Document, screen: Pos2) -> Option<(FormatId, f32, f32)> {
        self.format_at(doc, screen)
    }

    pub fn zoom_about(&mut self, factor: f32, anchor: Option<Pos2>) {
        let anchor = anchor.unwrap_or(self.area.center());
        let held = self.to_board(anchor);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.center = held.to_vec2() - (anchor - self.area.center()) / self.zoom;
    }

    fn fit(&mut self, target: Rect) {
        let room = self.area.size() - vec2(96.0, 128.0);
        self.zoom = (room.x / target.width())
            .min(room.y / target.height())
            .clamp(MIN_ZOOM, MAX_ZOOM);
        self.center = target.center().to_vec2();
    }

    fn fit_all(&mut self, doc: &Document) {
        // The gap depends on the zoom, so settle it in two passes.
        for _ in 0..2 {
            let all = self
                .boards(doc)
                .into_iter()
                .map(|(_, r)| r)
                .reduce(|a, b| a.union(b));
            if let Some(all) = all {
                self.fit(all);
            }
        }
    }

    // ----- frame ---------------------------------------------------------

    pub fn show(&mut self, ui: &mut egui::Ui, editor: &mut Editor) {
        let area = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(area, Sense::click_and_drag());
        self.area = area;
        if self.fit_requested && area.width() > 100.0 {
            self.fit_all(&editor.doc);
            self.fit_requested = false;
        }
        if let Some(zoom) = self.zoom_to.take() {
            self.zoom_about(zoom / self.zoom, None);
        }
        if std::mem::take(&mut self.fit_selection_requested) {
            let format = editor.active;
            if let (Some(bounds), Some(board)) = (
                editor.selection_bounds(format),
                self.board(&editor.doc, format),
            ) {
                let target = Rect::from_min_size(
                    board.min + vec2(bounds.x, bounds.y),
                    vec2(bounds.w.max(1.0), bounds.h.max(1.0)),
                );
                self.fit(target);
            }
        }

        self.navigate(ui, &response);
        self.pointer(ui, &response, editor);
        self.set_cursor(ui, &response, editor);

        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, theme::CANVAS);
        self.paint_formats(ui.ctx(), &painter, editor);
        self.paint_overlays(&painter, &response, editor);
        self.text_editor(ui.ctx(), editor);
    }

    fn navigate(&mut self, ui: &egui::Ui, response: &egui::Response) {
        if !response.contains_pointer() {
            return;
        }
        let (zoom, scroll, hover) = ui.input(|i| {
            (
                i.zoom_delta(),
                i.smooth_scroll_delta(),
                i.pointer.hover_pos(),
            )
        });
        if zoom != 1.0 {
            self.zoom_about(zoom, hover);
        }
        self.center -= scroll / self.zoom;
    }

    fn set_cursor(&self, ui: &egui::Ui, response: &egui::Response, editor: &mut Editor) {
        if !response.contains_pointer() && !self.is_dragging() {
            return;
        }
        let hover = ui.input(|i| i.pointer.hover_pos());
        let icon = match &self.drag {
            Drag::Pan => CursorIcon::Grabbing,
            Drag::Resize { handle, .. } => handle_cursor(*handle),
            Drag::Move { moved: true, .. } => CursorIcon::Move,
            _ if self.space_held || editor.tool == Tool::Hand => CursorIcon::Grab,
            _ => match editor.tool {
                Tool::Move => match hover.and_then(|p| self.handle_at(editor, p)) {
                    Some(handle) => handle_cursor(handle),
                    None => CursorIcon::Default,
                },
                Tool::Text => CursorIcon::Text,
                Tool::Zoom => {
                    if ui.input(|i| i.modifiers.alt) {
                        CursorIcon::ZoomOut
                    } else {
                        CursorIcon::ZoomIn
                    }
                }
                _ => CursorIcon::Crosshair,
            },
        };
        ui.ctx().set_cursor_icon(icon);
    }

    /// The box of the single selected layer in the active format, if it can be
    /// resized.
    fn resizable(&self, editor: &mut Editor) -> Option<(LayerId, LayerKind, DocRect)> {
        let [id] = editor.selection[..] else {
            return None;
        };
        let format = editor.active;
        let layer = editor.doc.layer(id)?;
        if layer.locked || !layer.props(format).visible {
            return None;
        }
        let kind = layer.kind;
        editor.rect(id, format).map(|r| (id, kind, r))
    }

    fn handle_points(r: Rect, kind: LayerKind) -> impl Iterator<Item = ((i8, i8), Pos2)> {
        HANDLES
            .into_iter()
            // Text height follows the content.
            .filter(move |(hx, hy)| !(kind == LayerKind::Text && *hx == 0 && *hy != 0))
            .map(move |(hx, hy)| {
                let p = pos2(
                    r.center().x + hx as f32 * r.width() / 2.0,
                    r.center().y + hy as f32 * r.height() / 2.0,
                );
                ((hx, hy), p)
            })
    }

    fn handle_at(&self, editor: &mut Editor, pos: Pos2) -> Option<(i8, i8)> {
        if editor.tool != Tool::Move {
            return None;
        }
        let (_, kind, rect) = self.resizable(editor)?;
        let board = self.board(&editor.doc, editor.active)?;
        let screen = self.screen_rect(board, rect);
        Self::handle_points(screen, kind)
            .map(|(h, p)| (h, p.distance(pos)))
            .filter(|(_, d)| *d <= HANDLE_REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    }

    fn label_at(&self, doc: &Document, pos: Pos2) -> Option<FormatId> {
        self.boards(doc).into_iter().find_map(|(id, board)| {
            let top = self.to_screen(board.min);
            let width = (board.width() * self.zoom).max(120.0);
            Rect::from_min_size(top - vec2(0.0, 24.0), vec2(width, 22.0))
                .contains(pos)
                .then_some(id)
        })
    }

    // ----- pointer -------------------------------------------------------

    fn pointer(&mut self, ui: &egui::Ui, response: &egui::Response, editor: &mut Editor) {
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
        let Some(pos) = pos else { return };

        if pressed && !self.is_dragging() && response.contains_pointer() {
            // Leave any text field before acting on the canvas.
            ui.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
            self.finish_text_editing(editor);
            editor.commit();
            self.begin(editor, pos, middle, modifiers);
        }
        if self.is_dragging() {
            self.update(editor, pos, modifiers);
            if !down {
                self.end(editor, pos, modifiers);
            }
            ui.ctx().request_repaint();
        }
        if response.double_clicked()
            && editor.tool == Tool::Move
            && let Some((format, x, y)) = self.format_at(&editor.doc, pos)
            && let Some(id) = editor.hit(format, x, y)
            && editor
                .doc
                .layer(id)
                .is_some_and(|l| l.kind == LayerKind::Text)
        {
            self.edit_text(editor, id);
        }
    }

    pub fn edit_text(&mut self, editor: &mut Editor, layer: LayerId) {
        editor.selection = vec![layer];
        self.editing = Some(TextEditing {
            layer,
            first_frame: true,
        });
    }

    fn begin(&mut self, editor: &mut Editor, pos: Pos2, middle: bool, modifiers: Modifiers) {
        if middle || self.space_held || editor.tool == Tool::Hand {
            self.drag = Drag::Pan;
            return;
        }
        let under = self.format_at(&editor.doc, pos);
        match editor.tool {
            Tool::Zoom => self.drag = Drag::ZoomBox { start: pos },
            Tool::Format => self.drag = Drag::NewFormat { start: pos },
            Tool::Rect | Tool::Ellipse | Tool::Text => {
                if let Some((format, ..)) = under {
                    editor.active = format;
                    self.drag = Drag::Create { format, start: pos };
                } else {
                    editor.say("Draw inside a format.");
                }
            }
            Tool::Move | Tool::Image | Tool::Hand => self.begin_move(editor, pos, under, modifiers),
        }
    }

    fn begin_move(
        &mut self,
        editor: &mut Editor,
        pos: Pos2,
        under: Option<(FormatId, f32, f32)>,
        modifiers: Modifiers,
    ) {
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
        let mut click_selects = None;
        if additive {
            if let Some(i) = editor.selection.iter().position(|s| *s == id) {
                editor.selection.remove(i);
                return;
            }
            editor.selection.push(id);
        } else if editor.selection.contains(&id) {
            click_selects = Some(id);
        } else {
            editor.selection = vec![id];
        }
        let originals = self.originals(editor, format);
        self.drag = Drag::Move {
            format,
            start: pos,
            base: Box::new(editor.doc.clone()),
            originals,
            moved: false,
            duplicated: false,
            click_selects,
        };
    }

    /// Selected layers with their stored and shown boxes.
    fn originals(&self, editor: &mut Editor, format: FormatId) -> Vec<(LayerId, DocRect, DocRect)> {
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
                let shown = editor.rect(id, format)?;
                Some((id, placed, shown))
            })
            .collect()
    }

    fn update(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let zoom = self.zoom;
        let snap = self.snapping && !modifiers.command;
        self.guides.clear();
        let mut drag = std::mem::replace(&mut self.drag, Drag::None);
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
                ..
            } => {
                let mut delta = (pos - *start) / zoom;
                if !*moved && (pos - *start).length() < DRAG_START {
                    self.drag = drag;
                    return;
                }
                *moved = true;
                editor.replace((**base).clone());
                // Alt drags a copy and leaves the original in place.
                if modifiers.alt && !*duplicated {
                    let ids: Vec<LayerId> = originals.iter().map(|o| o.0).collect();
                    editor.selection = editor.run(Command::Duplicate { ids, offset: 0.0 });
                    **base = editor.doc.clone();
                    *originals = self.originals(editor, *format);
                    *duplicated = true;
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
                        let (xs, ys) = self.snap_lines(editor, *format, &skip);
                        let reach = SNAP_REACH / zoom;
                        let own_x = [moved_box.x, moved_box.center().0, moved_box.right()];
                        let own_y = [moved_box.y, moved_box.center().1, moved_box.bottom()];
                        if let Some((adjust, line)) = best_snap(&own_x, &xs, reach) {
                            delta.x += adjust;
                            self.guides.push(Guide {
                                format: *format,
                                vertical: true,
                                at: line,
                            });
                        }
                        if let Some((adjust, line)) = best_snap(&own_y, &ys, reach) {
                            delta.y += adjust;
                            self.guides.push(Guide {
                                format: *format,
                                vertical: false,
                                at: line,
                            });
                        }
                    }
                }
                for (id, placed, _) in originals.iter() {
                    editor.run(Command::SetRect {
                        id: *id,
                        rect: placed.translated(delta.x, delta.y),
                    });
                }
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
                let delta = ((pos - *start) / zoom).round();
                let kind = editor.doc.layer(*id).map(|l| l.kind);
                let text = kind == Some(LayerKind::Text);
                let keeps = text || kind == Some(LayerKind::Image);
                let keep_ratio = keeps != modifiers.shift;
                let mut new = resized(*shown, *handle, delta, keep_ratio, modifiers.alt);
                if snap && !keep_ratio && !modifiers.alt {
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
                    let corner = handle.0 != 0 && handle.1 != 0;
                    let h = if corner { placed.h * k } else { placed.h };
                    let y = if corner && handle.1 < 0 {
                        shown.bottom() - shown.h * k
                    } else {
                        shown.y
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
            }
            Drag::Marquee { start, keep } => {
                let format = self
                    .format_at(&editor.doc, *start)
                    .map(|f| f.0)
                    .unwrap_or(editor.active);
                if let Some(board) = self.board(&editor.doc, format) {
                    let marquee = Rect::from_two_pos(*start, pos);
                    let mut selected = keep.clone();
                    let ids: Vec<LayerId> = editor.doc.layers.iter().map(|l| l.id).collect();
                    for id in ids {
                        let usable = editor
                            .doc
                            .layer(id)
                            .is_some_and(|l| !l.locked && l.props(format).visible);
                        let Some(r) = usable.then(|| editor.rect(id, format)).flatten() else {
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
                    editor.selection = selected;
                }
            }
            Drag::Create { .. } | Drag::NewFormat { .. } | Drag::ZoomBox { .. } | Drag::None => {}
        }
        self.drag = drag;
    }

    fn end(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        self.guides.clear();
        self.last_pan = None;
        match drag {
            Drag::Move {
                moved: false,
                click_selects: Some(id),
                ..
            } => editor.selection = vec![id],
            Drag::Create { format, start } => self.create(editor, format, start, pos, modifiers),
            Drag::NewFormat { start } => {
                let size = (pos - start) / self.zoom;
                let (w, h) = if (pos - start).length() < DRAG_START {
                    (1080.0, 1080.0)
                } else {
                    (size.x.abs().max(16.0), size.y.abs().max(16.0))
                };
                let name = format!("Format {}", editor.doc.formats.len() + 1);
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
                    self.zoom_about(factor, Some(pos));
                } else {
                    let target =
                        Rect::from_two_pos(self.to_board(area.min), self.to_board(area.max));
                    self.fit(target);
                }
            }
            _ => {}
        }
        editor.commit();
    }

    fn create(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        start: Pos2,
        end: Pos2,
        modifiers: Modifiers,
    ) {
        let tool = editor.tool;
        let a = self.in_format(&editor.doc, format, start);
        let b = self.in_format(&editor.doc, format, end);
        let Some(size) = editor.doc.format(format).map(|f| f.size()) else {
            return;
        };
        let unit = tandem_core::adapt::unit(size);
        let clicked = (end - start).length() < DRAG_START;
        let rect = if clicked {
            match tool {
                Tool::Text => DocRect::new(a.0, a.1 - 40.0 * unit, 600.0 * unit, 80.0 * unit),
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
        let (kind, props) = match tool {
            Tool::Ellipse => (LayerKind::Ellipse, Props::default()),
            Tool::Text => (
                LayerKind::Text,
                Props {
                    text: "Your text".into(),
                    fill: [20, 20, 20, 255],
                    font_size: (64.0 * unit).round(),
                    ..Props::default()
                },
            ),
            _ => (LayerKind::Rect, Props::default()),
        };
        editor.active = format;
        if let Some(id) = editor.add_layer(kind, rect, props)
            && kind == LayerKind::Text
        {
            self.edit_text(editor, id);
        }
        editor.tool = Tool::Move;
    }

    /// Lines that moving edges and centres can stick to.
    fn snap_lines(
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
            if let Some(r) = editor.rect(id, format) {
                xs.extend([r.x, r.center().0, r.right()]);
                ys.extend([r.y, r.center().1, r.bottom()]);
            }
        }
        (xs, ys)
    }

    // ----- painting ------------------------------------------------------

    fn paint_formats(&mut self, ctx: &egui::Context, painter: &egui::Painter, editor: &mut Editor) {
        let ppp = ctx.pixels_per_point();
        let scale = self.zoom * ppp;
        for (format, board) in self.boards(&editor.doc) {
            let screen = Rect::from_min_max(self.to_screen(board.min), self.to_screen(board.max));
            if !screen.intersects(self.area) {
                continue;
            }
            // Whole pixels, so that panning reuses the drawn image.
            let origin = (screen.min.to_vec2() * ppp).round();
            let size = vec2(board.width(), board.height()) * scale;
            let clip_min = (self.area.min.to_vec2() * ppp).floor();
            let clip_max = (self.area.max.to_vec2() * ppp).ceil();
            let x0 = origin.x.max(clip_min.x);
            let y0 = origin.y.max(clip_min.y);
            let x1 = (origin.x + size.x).ceil().min(clip_max.x);
            let y1 = (origin.y + size.y).ceil().min(clip_max.y);
            let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let (tx, ty) = (origin.x - x0, origin.y - y0);
            let key = (
                editor.revision,
                w,
                h,
                tx.to_bits(),
                ty.to_bits(),
                scale.to_bits(),
            );
            let fresh = self.textures.get(&format).is_some_and(|c| c.key == key);
            if !fresh {
                let Some(mut pixmap) = tiny_skia::Pixmap::new(w, h) else {
                    continue;
                };
                let view = tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, tx, ty);
                render(
                    &editor.doc,
                    format,
                    &mut editor.text,
                    &mut pixmap.as_mut(),
                    view,
                );
                let image = egui::ColorImage::from_rgba_premultiplied(
                    [w as usize, h as usize],
                    pixmap.data(),
                );
                match self.textures.get_mut(&format) {
                    Some(cached) => {
                        cached.texture.set(image, TextureOptions::NEAREST);
                        cached.key = key;
                    }
                    None => {
                        let texture = ctx.load_texture(
                            format!("format-{format}"),
                            image,
                            TextureOptions::NEAREST,
                        );
                        self.textures.insert(format, Cached { key, texture });
                    }
                }
            }
            if let Some(cached) = self.textures.get(&format) {
                let at = Rect::from_min_size(
                    pos2(x0 / ppp, y0 / ppp),
                    vec2(w as f32 / ppp, h as f32 / ppp),
                );
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.image(cached.texture.id(), at, uv, Color32::WHITE);
            }
        }
        let alive: Vec<FormatId> = editor.doc.formats.iter().map(|f| f.id).collect();
        self.textures.retain(|id, _| alive.contains(id));
    }

    fn paint_overlays(
        &mut self,
        painter: &egui::Painter,
        response: &egui::Response,
        editor: &mut Editor,
    ) {
        let accent = match editor.scope {
            Scope::All => theme::SHARED,
            Scope::Format => theme::LOCAL,
        };
        let formats: Vec<(FormatId, String, u32, u32, bool)> = editor
            .doc
            .formats
            .iter()
            .map(|f| {
                let overridden = editor.doc.layers.iter().any(|l| l.is_custom(f.id));
                (f.id, f.name.clone(), f.width, f.height, overridden)
            })
            .collect();
        for (format, board) in self.boards(&editor.doc) {
            let Some((_, name, w, h, overridden)) = formats.iter().find(|f| f.0 == format) else {
                continue;
            };
            let screen = Rect::from_min_max(self.to_screen(board.min), self.to_screen(board.max));
            let active = format == editor.active;
            let color = if active { accent } else { theme::TEXT };
            let named = painter.text(
                screen.left_top() - vec2(0.0, 6.0),
                Align2::LEFT_BOTTOM,
                name,
                theme::semibold(12.0),
                color,
            );
            let sized = painter.text(
                pos2(named.right() + 6.0, named.bottom()),
                Align2::LEFT_BOTTOM,
                format!("{w} × {h}"),
                FontId::proportional(12.0),
                theme::DIM,
            );
            if *overridden {
                let x = (screen.right() - 4.0).max(sized.right() + 8.0);
                painter.circle_filled(pos2(x, sized.center().y), 3.5, theme::LOCAL);
            }
            if self.show_safe_zones
                && let Some((top, bottom)) = story_safe_area(*w, *h)
            {
                let mut upper = screen;
                upper.set_bottom(screen.top() + screen.height() * top);
                let mut lower = screen;
                lower.set_top(screen.bottom() - screen.height() * bottom);
                for zone in [upper, lower] {
                    hatch(&painter.with_clip_rect(zone.intersect(self.area)), zone);
                }
            }
            if active && editor.scope == Scope::Format {
                painter.rect_stroke(screen, 0.0, Stroke::new(1.0, accent), StrokeKind::Outside);
            }
        }

        // Where the pointer would select.
        if editor.tool == Tool::Move && !self.is_dragging() && response.contains_pointer() {
            let hover = painter.ctx().input(|i| i.pointer.hover_pos());
            if let Some((format, x, y)) = hover.and_then(|p| self.format_at(&editor.doc, p))
                && let Some(id) = editor.hit(format, x, y)
                && !(editor.selection.contains(&id) && format == editor.active)
                && let (Some(r), Some(board)) =
                    (editor.rect(id, format), self.board(&editor.doc, format))
            {
                painter.rect_stroke(
                    self.screen_rect(board, r),
                    0.0,
                    Stroke::new(1.0, accent),
                    StrokeKind::Middle,
                );
            }
        }

        // Selection, and in All scope the same layers in the other formats.
        for (format, board) in self.boards(&editor.doc) {
            let active = format == editor.active;
            if !active && editor.scope != Scope::All {
                continue;
            }
            for id in editor.selection.clone() {
                let visible = editor
                    .doc
                    .layer(id)
                    .is_some_and(|l| l.props(format).visible);
                let Some(r) = visible.then(|| editor.rect(id, format)).flatten() else {
                    continue;
                };
                let r = self.screen_rect(board, r);
                if active {
                    painter.rect_stroke(r, 0.0, Stroke::new(1.5, accent), StrokeKind::Middle);
                } else {
                    let corners = [
                        r.left_top(),
                        r.right_top(),
                        r.right_bottom(),
                        r.left_bottom(),
                        r.left_top(),
                    ];
                    painter.extend(Shape::dashed_line(
                        &corners,
                        Stroke::new(1.0, accent),
                        4.0,
                        4.0,
                    ));
                }
            }
        }
        if editor.tool == Tool::Move
            && !self.is_editing_text()
            && let Some((_, kind, r)) = self.resizable(editor)
            && let Some(board) = self.board(&editor.doc, editor.active)
        {
            for (_, p) in Self::handle_points(self.screen_rect(board, r), kind) {
                let square = Rect::from_center_size(p, vec2(8.0, 8.0));
                painter.rect_filled(square, 1.0, Color32::WHITE);
                painter.rect_stroke(square, 1.0, Stroke::new(1.0, accent), StrokeKind::Middle);
            }
        }

        for guide in &self.guides {
            let Some(board) = self.board(&editor.doc, guide.format) else {
                continue;
            };
            let stroke = Stroke::new(1.0, theme::GUIDE);
            if guide.vertical {
                let x = self.to_screen(board.min + vec2(guide.at, 0.0)).x;
                let span = [
                    pos2(x, self.to_screen(board.min).y),
                    pos2(x, self.to_screen(board.max).y),
                ];
                painter.line_segment(span, stroke);
            } else {
                let y = self.to_screen(board.min + vec2(0.0, guide.at)).y;
                let span = [
                    pos2(self.to_screen(board.min).x, y),
                    pos2(self.to_screen(board.max).x, y),
                ];
                painter.line_segment(span, stroke);
            }
        }

        let pointer = painter.ctx().input(|i| i.pointer.interact_pos());
        if let Some(pos) = pointer {
            match &self.drag {
                Drag::Marquee { start, .. } | Drag::ZoomBox { start } => {
                    let r = Rect::from_two_pos(*start, pos);
                    painter.rect_filled(r, 0.0, theme::SHARED.linear_multiply(0.15));
                    painter.rect_stroke(
                        r,
                        0.0,
                        Stroke::new(1.0, theme::SHARED),
                        StrokeKind::Middle,
                    );
                }
                Drag::Create { start, .. } | Drag::NewFormat { start } => {
                    let shift_alt = painter.ctx().input(|i| i.modifiers);
                    let r = drawn(
                        (start.x, start.y),
                        (pos.x, pos.y),
                        shift_alt.shift,
                        shift_alt.alt,
                    );
                    let r = Rect::from_min_size(pos2(r.x, r.y), vec2(r.w, r.h));
                    if editor.tool == Tool::Ellipse {
                        painter.add(Shape::ellipse_stroke(
                            r.center(),
                            r.size() / 2.0,
                            Stroke::new(1.0, accent),
                        ));
                    } else {
                        painter.rect_stroke(r, 0.0, Stroke::new(1.0, accent), StrokeKind::Middle);
                    }
                    painter.text(
                        pos + vec2(12.0, 12.0),
                        Align2::LEFT_TOP,
                        format!(
                            "{:.0} × {:.0}",
                            r.width() / self.zoom,
                            r.height() / self.zoom
                        ),
                        FontId::proportional(11.0),
                        theme::TEXT,
                    );
                }
                _ => {}
            }
        }

        // The scope, stated where the eyes are.
        let label = match editor.scope {
            Scope::All => "All formats".to_string(),
            Scope::Format => format!("{} only", editor.format_name(editor.active)),
        };
        let galley = painter.layout_no_wrap(label, theme::semibold(12.0), theme::ON_ACCENT);
        let pill = Rect::from_center_size(
            pos2(self.area.center().x, self.area.top() + 24.0),
            galley.size() + vec2(28.0, 10.0),
        );
        painter.rect_filled(pill, pill.height() / 2.0, accent);
        painter.galley(
            pill.center() - galley.size() / 2.0,
            galley,
            theme::ON_ACCENT,
        );

        if editor.doc.layers.is_empty() {
            painter.text(
                pos2(self.area.center().x, self.area.bottom() - 24.0),
                Align2::CENTER_CENTER,
                "Press R, O or T to draw, or drop an image on a format. File > Open sample shows an example.",
                FontId::proportional(12.0),
                theme::DIM,
            );
        }
    }

    // ----- text ----------------------------------------------------------

    fn text_editor(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        let Some(editing) = &mut self.editing else {
            return;
        };
        let id = editing.layer;
        let first = std::mem::take(&mut editing.first_frame);
        let format = editor.active;
        let Some(layer) = editor.doc.layer(id) else {
            self.editing = None;
            return;
        };
        let mut text = layer.props(format).text;
        let (Some(rect), Some(board)) = (editor.rect(id, format), self.board(&editor.doc, format))
        else {
            self.editing = None;
            return;
        };
        let screen = self.screen_rect(board, rect);
        let width = screen.width().clamp(240.0, 480.0);
        let at = pos2(
            screen
                .left()
                .clamp(self.area.left() + 8.0, self.area.right() - width - 24.0),
            (screen.bottom() + 10.0).min(self.area.bottom() - 90.0),
        );
        let mut done = false;
        egui::Area::new(egui::Id::unique("canvas-text"))
            .fixed_pos(at)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    let output = egui::TextEdit::multiline(&mut text)
                        .id(egui::Id::unique(("canvas-text-field", id)))
                        .desired_width(width)
                        .desired_rows(2)
                        .show(ui);
                    if first {
                        // Typing replaces the text, as in other editors.
                        let mut state = output.state.clone();
                        let end = egui::text::CCursor::new(text.chars().count());
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::default(),
                                end,
                            )));
                        state.store(ui.ctx(), output.response.id);
                        output.response.request_focus();
                    } else if output.response.lost_focus() {
                        done = true;
                    }
                    if output.response.changed() {
                        editor.run(Command::Set {
                            id,
                            value: Value::Text(text.clone()),
                        });
                    }
                    ui.label(
                        egui::RichText::new("Esc to finish")
                            .small()
                            .color(theme::DIM),
                    );
                });
            });
        if done || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.finish_text_editing(editor);
        }
    }
}

fn handle_cursor((hx, hy): (i8, i8)) -> CursorIcon {
    match (hx, hy) {
        (0, _) => CursorIcon::ResizeVertical,
        (_, 0) => CursorIcon::ResizeHorizontal,
        _ if hx == hy => CursorIcon::ResizeNwSe,
        _ => CursorIcon::ResizeNeSw,
    }
}

/// The box drawn by dragging from `a` to `b`.
fn drawn(a: (f32, f32), b: (f32, f32), square: bool, from_center: bool) -> DocRect {
    let (mut dx, mut dy) = (b.0 - a.0, b.1 - a.1);
    if square {
        let side = dx.abs().max(dy.abs());
        dx = side.copysign(dx);
        dy = side.copysign(dy);
    }
    if from_center {
        DocRect::from_corners((a.0 - dx, a.1 - dy), (a.0 + dx, a.1 + dy))
    } else {
        DocRect::from_corners(a, (a.0 + dx, a.1 + dy))
    }
}

/// `r` after dragging `handle` by `delta`.
fn resized(
    r: DocRect,
    handle: (i8, i8),
    delta: Vec2,
    keep_ratio: bool,
    from_center: bool,
) -> DocRect {
    let (hx, hy) = (handle.0 as f32, handle.1 as f32);
    let both = if from_center { 2.0 } else { 1.0 };
    let mut w = (r.w + delta.x * hx * both).max(1.0);
    let mut h = (r.h + delta.y * hy * both).max(1.0);
    if keep_ratio && r.w > 0.0 && r.h > 0.0 {
        let k = if handle.0 == 0 {
            h / r.h
        } else if handle.1 == 0 {
            w / r.w
        } else {
            (w / r.w).max(h / r.h)
        };
        w = r.w * k;
        h = r.h * k;
    }
    // The side opposite to the handle stays where it is.
    let place = |start: f32, old: f32, new: f32, dir: f32| {
        if from_center || dir == 0.0 {
            start + (old - new) / 2.0
        } else if dir < 0.0 {
            start + old - new
        } else {
            start
        }
    };
    DocRect::new(place(r.x, r.w, w, hx), place(r.y, r.h, h, hy), w, h)
}

/// The smallest adjustment that puts one of `own` on one of `lines`.
fn best_snap(own: &[f32], lines: &[f32], reach: f32) -> Option<(f32, f32)> {
    own.iter()
        .flat_map(|o| lines.iter().map(move |l| (l - o, *l)))
        .filter(|(d, _)| d.abs() <= reach)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

fn hatch(painter: &egui::Painter, zone: Rect) {
    painter.rect_filled(zone, 0.0, Color32::from_black_alpha(28));
    let stroke = Stroke::new(1.0, Color32::from_white_alpha(45));
    let visible = zone.intersect(painter.clip_rect());
    if !visible.is_positive() {
        return;
    }
    let step = 10.0;
    let mut x = visible.left() - visible.height();
    // Aligned to the zone, so the lines move with the artboard.
    x -= (x - zone.left()).rem_euclid(step);
    while x < visible.right() {
        painter.line_segment(
            [
                pos2(x, visible.bottom()),
                pos2(x + visible.height(), visible.top()),
            ],
            stroke,
        );
        x += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_a_corner_keeps_the_opposite_one() {
        let r = DocRect::new(10.0, 10.0, 100.0, 50.0);
        let out = resized(r, (-1, -1), vec2(-10.0, -5.0), false, false);
        assert_eq!(out, DocRect::new(0.0, 5.0, 110.0, 55.0));
        let locked = resized(r, (1, 1), vec2(100.0, 0.0), true, false);
        assert_eq!(locked, DocRect::new(10.0, 10.0, 200.0, 100.0));
    }

    #[test]
    fn snapping_picks_the_closest_line() {
        let hit = best_snap(&[98.0, 150.0], &[0.0, 100.0, 153.0], 6.0);
        assert_eq!(hit, Some((2.0, 100.0)));
        assert_eq!(best_snap(&[50.0], &[0.0, 100.0], 6.0), None);
    }
}
