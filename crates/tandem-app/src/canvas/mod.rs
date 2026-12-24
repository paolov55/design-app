//! The canvas: every format side by side, with pointer tools and overlays.

use std::collections::HashMap;

use eframe::egui::{self, CursorIcon, Pos2, Rect, Sense, TextureHandle, Vec2, pos2, vec2};
use tandem_core::{Document, FormatId, LayerId, LayerKind, Rect as DocRect, turn};

use crate::editor::{Editor, Tool};
use crate::theme;

mod geometry;
mod nodes;
mod paint;
mod pen;
mod pointer;
mod rulers;
mod smart;
mod text_edit;
mod vector;

use geometry::*;
use pointer::handle_cursor;

pub(super) const MIN_ZOOM: f32 = 0.02;
pub(super) const MAX_ZOOM: f32 = 64.0;
/// Space between formats, in document pixels, and at least on screen.
pub(super) const GAP: f32 = 120.0;
pub(super) const MIN_GAP_ON_SCREEN: f32 = 32.0;
pub(super) const HANDLE_REACH: f32 = 7.0;
pub(super) const SNAP_REACH: f32 = 6.0;
const ROTATE_REACH: f32 = 24.0;
pub(super) const DRAG_START: f32 = 3.0;

/// Handles as directions from the centre.
pub(super) const HANDLES: [(i8, i8); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
];

pub(super) enum Drag {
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
    /// Turning a layer about `center` (screen), from the pointer angle `from`.
    Rotate {
        base: Box<Document>,
        id: LayerId,
        center: Pos2,
        from: f32,
        initial: f32,
    },
    /// Drawing or editing a path; the details are in `VectorState`.
    Vector,
    /// Placing a ruler guide.
    Guide(Box<rulers::GuideDrag>),
}

pub(super) struct TextEditing {
    pub(super) layer: LayerId,
    pub(super) first_frame: bool,
}

pub(super) struct Cached {
    pub(super) key: (u64, u32, u32, u32, u32, u32),
    pub(super) texture: TextureHandle,
}

/// A snapping line, in the coordinates of one format.
pub(super) struct Guide {
    pub(super) format: FormatId,
    pub(super) vertical: bool,
    pub(super) at: f32,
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
    pub show_rulers: bool,
    pub show_guides: bool,
    pub lock_guides: bool,
    pub show_grid: bool,
    pub space_held: bool,
    drag: Drag,
    last_pan: Option<Pos2>,
    editing: Option<TextEditing>,
    textures: HashMap<FormatId, Cached>,
    guides: Vec<Guide>,
    /// Gaps shown while dragging.
    measures: Vec<smart::Measure>,
    /// Where the shape being drawn starts and ends, once snapped.
    drawing: Option<(Pos2, Pos2)>,
    area: Rect,
    vector: vector::VectorState,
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
            show_rulers: false,
            show_guides: true,
            lock_guides: false,
            show_grid: true,
            space_held: false,
            drag: Drag::None,
            last_pan: None,
            editing: None,
            textures: HashMap::new(),
            guides: Vec::new(),
            measures: Vec::new(),
            drawing: None,
            area: Rect::ZERO,
            vector: vector::VectorState::default(),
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
        self.vector = vector::VectorState::default();
        self.textures.clear();
        self.fit_requested = true;
    }

    // ----- coordinates ---------------------------------------------------

    /// Where each format sits, in board coordinates: one row, centred on a
    /// common midline.
    pub(super) fn boards(&self, doc: &Document) -> Vec<(FormatId, Rect)> {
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

    pub(super) fn to_screen(&self, board: Pos2) -> Pos2 {
        self.area.center() + (board.to_vec2() - self.center) * self.zoom
    }

    pub(super) fn to_board(&self, screen: Pos2) -> Pos2 {
        (self.center + (screen - self.area.center()) / self.zoom).to_pos2()
    }

    pub(super) fn board(&self, doc: &Document, format: FormatId) -> Option<Rect> {
        self.boards(doc)
            .into_iter()
            .find(|(id, _)| *id == format)
            .map(|(_, r)| r)
    }

    pub(super) fn format_at(&self, doc: &Document, screen: Pos2) -> Option<(FormatId, f32, f32)> {
        let p = self.to_board(screen);
        self.boards(doc)
            .into_iter()
            .find(|(_, r)| r.contains(p))
            .map(|(id, r)| (id, p.x - r.min.x, p.y - r.min.y))
    }

    /// Position in the pixels of a given format, also outside of it.
    pub(super) fn in_format(&self, doc: &Document, format: FormatId, screen: Pos2) -> (f32, f32) {
        let origin = self.board(doc, format).map_or(Pos2::ZERO, |r| r.min);
        let p = self.to_board(screen) - origin;
        (p.x, p.y)
    }

    pub(super) fn screen_rect(&self, board: Rect, r: DocRect) -> Rect {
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

    pub(super) fn fit(&mut self, target: Rect) {
        let room = self.area.size() - vec2(96.0, 128.0);
        self.zoom = (room.x / target.width())
            .min(room.y / target.height())
            .clamp(MIN_ZOOM, MAX_ZOOM);
        self.center = target.center().to_vec2();
    }

    pub(super) fn fit_all(&mut self, doc: &Document) {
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
        editor.reach = HANDLE_REACH / self.zoom;
        self.settle_vector(editor);
        self.pointer(ui, &response, editor);
        self.set_cursor(ui, &response, editor);

        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, theme::CANVAS);
        self.paint_formats(ui.ctx(), &painter, editor);
        self.paint_overlays(&painter, &response, editor);
        self.paint_rulers(&painter, editor);
        self.text_editor(ui.ctx(), editor);
    }

    pub(super) fn navigate(&mut self, ui: &egui::Ui, response: &egui::Response) {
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

    pub(super) fn set_cursor(&self, ui: &egui::Ui, response: &egui::Response, editor: &mut Editor) {
        if !response.contains_pointer() && !self.is_dragging() {
            return;
        }
        let hover = ui.input(|i| i.pointer.hover_pos());
        if let Some(icon) = hover.and_then(|p| self.guide_cursor(&editor.doc, p, editor.tool)) {
            ui.ctx().set_cursor_icon(icon);
            return;
        }
        let icon = match &self.drag {
            Drag::Pan => CursorIcon::Grabbing,
            Drag::Resize { handle, id, .. } => {
                handle_cursor(*handle, editor.rotation(*id, editor.active))
            }
            Drag::Rotate { .. } => CursorIcon::Grabbing,
            Drag::Move { moved: true, .. } => CursorIcon::Move,
            _ if self.space_held || editor.tool == Tool::Hand => CursorIcon::Grab,
            _ => match editor.tool {
                Tool::Move => match hover.and_then(|p| self.handle_at(editor, p)) {
                    Some(handle) => {
                        let degrees = editor
                            .selection
                            .first()
                            .map_or(0.0, |id| editor.rotation(*id, editor.active));
                        handle_cursor(handle, degrees)
                    }
                    None if hover.is_some_and(|p| self.rotate_zone(editor, p).is_some()) => {
                        CursorIcon::Grab
                    }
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
    pub(super) fn resizable(&self, editor: &mut Editor) -> Option<(LayerId, LayerKind, DocRect)> {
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

    /// The corners of a box on screen, clockwise from the top left, turned
    /// about its centre.
    pub(super) fn quad(r: Rect, degrees: f32) -> [Pos2; 4] {
        [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
        ]
        .map(|p| turned(p, r.center(), degrees))
    }

    pub(super) fn handle_points(
        r: Rect,
        degrees: f32,
        kind: LayerKind,
    ) -> impl Iterator<Item = ((i8, i8), Pos2)> {
        HANDLES
            .into_iter()
            // Text height follows the content.
            .filter(move |(hx, hy)| !(kind == LayerKind::Text && *hx == 0 && *hy != 0))
            .map(move |(hx, hy)| {
                let p = pos2(
                    r.center().x + hx as f32 * r.width() / 2.0,
                    r.center().y + hy as f32 * r.height() / 2.0,
                );
                ((hx, hy), turned(p, r.center(), degrees))
            })
    }

    pub(super) fn handle_at(&self, editor: &mut Editor, pos: Pos2) -> Option<(i8, i8)> {
        if editor.tool != Tool::Move {
            return None;
        }
        let (id, kind, rect) = self.resizable(editor)?;
        let board = self.board(&editor.doc, editor.active)?;
        let screen = self.screen_rect(board, rect);
        Self::handle_points(screen, editor.rotation(id, editor.active), kind)
            .map(|(h, p)| (h, p.distance(pos)))
            .filter(|(_, d)| *d <= HANDLE_REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    }

    /// Whether the pointer is just outside a corner of the selected layer,
    /// where dragging turns it. Returns the layer and its centre on screen.
    pub(super) fn rotate_zone(&self, editor: &mut Editor, pos: Pos2) -> Option<(LayerId, Pos2)> {
        if editor.tool != Tool::Move || self.handle_at(editor, pos).is_some() {
            return None;
        }
        let (id, _, rect) = self.resizable(editor)?;
        let board = self.board(&editor.doc, editor.active)?;
        let screen = self.screen_rect(board, rect);
        let degrees = editor.rotation(id, editor.active);
        // Upright frame of the box, to tell inside from outside.
        let local = turned(pos, screen.center(), -degrees);
        let near = Self::quad(screen, degrees)
            .iter()
            .any(|corner| corner.distance(pos) <= ROTATE_REACH);
        (near && !screen.contains(local)).then_some((id, screen.center()))
    }

    pub(super) fn label_at(&self, doc: &Document, pos: Pos2) -> Option<FormatId> {
        self.boards(doc).into_iter().find_map(|(id, board)| {
            let top = self.to_screen(board.min);
            let width = (board.width() * self.zoom).max(120.0);
            Rect::from_min_size(top - vec2(0.0, 24.0), vec2(width, 22.0))
                .contains(pos)
                .then_some(id)
        })
    }
}

/// `p` turned clockwise about `center`, on screen.
pub(super) fn turned(p: Pos2, center: Pos2, degrees: f32) -> Pos2 {
    let (x, y) = turn((p.x, p.y), (center.x, center.y), degrees);
    pos2(x, y)
}

/// The direction of `p` seen from `center`, in degrees clockwise.
pub(super) fn angle_from(center: Pos2, p: Pos2) -> f32 {
    (p.y - center.y).atan2(p.x - center.x).to_degrees()
}
