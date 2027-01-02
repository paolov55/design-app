//! The canvas: every format side by side, with pointer tools and overlays.

use std::collections::HashMap;

use eframe::egui::{self, CursorIcon, Pos2, Rect, Sense, TextureHandle, Vec2, pos2, vec2};
use tandem_core::{Document, FormatId, LayerId, LayerKind, Rect as DocRect, turn};

use crate::editor::{Editor, Tool};
use crate::theme;
use tandem_i18n::tr;

mod area;
mod brush;
mod bucket;
mod comments;
mod corner_pins;
mod corners;
mod crop;
mod curvature;
mod free_distort;
mod freeform;
mod geometry;
mod gradient;
mod line_shapes;
mod many;
mod measure;
mod nodes;
mod outline_view;
mod paint;
mod path_brush;
mod pen;
mod pickers;
mod pivot_tools;
mod pointer;
mod rulers;
mod scissors;
mod slides;
mod smart;
mod text_edit;
mod typing;
mod vector;
mod width_tool;

use geometry::*;
use pointer::handle_cursor;
use text_edit::TextEditing;

pub(super) const MIN_ZOOM: f32 = 0.02;
pub(super) const MAX_ZOOM: f32 = 64.0;
/// Space between formats, in document pixels, and at least on screen.
pub(super) const GAP: f32 = 120.0;
pub(super) const MIN_GAP_ON_SCREEN: f32 = 32.0;
pub(super) const HANDLE_REACH: f32 = 7.0;
pub(super) const SNAP_REACH: f32 = 6.0;
const ROTATE_REACH: f32 = 24.0;
/// Room for the buttons that sit under an empty design.
const START_ROOM: f32 = 40.0;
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
        /// The design, layers and selection from before an Alt drag made its
        /// copy, to go back to if Alt is let go first.
        copied_from: Option<Box<pointer::BeforeCopy>>,
        /// A plain click on one layer of a multiple selection selects it alone.
        click_selects: Option<LayerId>,
        /// The drag began on the pixel selection, so only that part moves.
        lift: bool,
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
    /// Holding a comment's pin, at `moved` once dragged.
    Comment {
        id: u64,
        start: Pos2,
        moved: Option<(f32, f32)>,
    },
    /// Turning a layer about `center` (screen), from the pointer angle `from`.
    Rotate {
        base: Box<Document>,
        id: LayerId,
        center: Pos2,
        from: f32,
        initial: f32,
        start: Pos2,
        /// Without a drag this was a click, on whatever is there.
        moved: bool,
    },
    /// Turning or resizing the selection with the Rotate or Scale tool.
    Turn(Box<pivot_tools::Turning>),
    /// Drawing or editing a path; the details are in `VectorState`.
    Vector,
    /// Placing a ruler guide.
    Guide(Box<rulers::GuideDrag>),
    /// Resizing several layers at once.
    ResizeMany(Box<many::ManyDrag>),
    /// Rounding the corners of a box by one of its dots.
    Corner(Box<corners::CornerDrag>),
    /// Moving one corner of a shape on its own.
    Distort(Box<free_distort::DistortDrag>),
    /// Stretching the Measure tool's line.
    Measure,
    Crop {
        format: FormatId,
        id: LayerId,
        start: Pos2,
        /// The edge or corner of the crop frame being dragged; `None` while a
        /// new box is drawn.
        handle: Option<(i8, i8)>,
    },
    /// Drawing a selection on a picture; `points` are on screen.
    /// A corner of a picture being distorted.
    Pin {
        id: LayerId,
        index: usize,
    },
    /// The selection tool moving the outline of what is selected.
    Outline {
        format: FormatId,
        id: LayerId,
        start: Pos2,
        moved: bool,
    },
    Area {
        format: FormatId,
        id: LayerId,
        combine: tandem_core::raster_tools::Combine,
        points: Vec<Pos2>,
    },
    /// Painting on a picture; `points` are on screen. `step` is the edit being
    /// drawn, for the tools that show their stroke as it goes.
    Paint {
        format: FormatId,
        id: LayerId,
        points: Vec<Pos2>,
        step: Option<u64>,
    },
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

/// A point that stays on its format when the formats move apart or together.
#[derive(Clone, Copy)]
pub(super) struct Pin(Option<FormatId>, Vec2);

/// The canvas, as a thing the keyboard can be on.
pub(crate) fn keys_id() -> egui::Id {
    egui::Id::unique("design-canvas")
}

pub struct Canvas {
    icons: crate::icons::Icons,
    /// Screen points per document pixel.
    pub zoom: f32,
    /// The board position shown in the middle of the canvas.
    center: Vec2,
    pub fit_requested: bool,
    pub zoom_to: Option<f32>,
    pub fit_selection_requested: bool,
    pub show_safe_zones: bool,
    pub show_comments: bool,
    pub snapping: bool,
    pub show_rulers: bool,
    pub show_guides: bool,
    pub lock_guides: bool,
    pub show_grid: bool,
    /// Draws the designs as wireframes.
    pub outline_view: bool,
    pub space_held: bool,
    /// The layers under the last right click, topmost first, for its menu.
    pub under_menu: Vec<LayerId>,
    drag: Drag,
    last_pan: Option<Pos2>,
    editing: Option<TextEditing>,
    textures: HashMap<FormatId, Cached>,
    /// How long a frame goes on redrawing formats besides the active one. The
    /// rest wait for the frames that follow, so that a drag does not stutter
    /// on a design with many formats.
    spare: std::time::Duration,
    guides: Vec<Guide>,
    /// Gaps shown while dragging.
    measures: Vec<smart::Measure>,
    /// The Measure tool's line.
    tape: Option<measure::Tape>,
    /// The card of the comment being written or read.
    pub(crate) comment: Option<comments::Card>,
    /// The Rotate and Scale tools' centre, once one was clicked or used.
    pivot: Option<pivot_tools::Pivot>,
    /// Where the shape being drawn starts and ends, once snapped.
    drawing: Option<(Pos2, Pos2)>,
    area: Rect,
    vector: vector::VectorState,
    /// The selection tint, and the mask it shows.
    shade: Option<area::Shade>,
    shaded: Option<std::sync::Arc<tandem_core::raster_tools::MaskSpec>>,
    /// The selection as it was before the stroke being painted over it.
    area_before: Option<crate::image_edits::Area>,
}

impl Default for Canvas {
    fn default() -> Self {
        Canvas {
            icons: Default::default(),
            zoom: 0.3,
            center: Vec2::ZERO,
            fit_requested: true,
            zoom_to: None,
            fit_selection_requested: false,
            under_menu: Vec::new(),
            show_safe_zones: true,
            show_comments: true,
            snapping: true,
            show_rulers: false,
            show_guides: true,
            lock_guides: false,
            show_grid: true,
            outline_view: false,
            space_held: false,
            drag: Drag::None,
            last_pan: None,
            editing: None,
            textures: HashMap::new(),
            spare: std::time::Duration::from_millis(12),
            guides: Vec::new(),
            measures: Vec::new(),
            tape: None,
            comment: None,
            pivot: None,
            drawing: None,
            area: Rect::ZERO,
            vector: vector::VectorState::default(),
            shade: None,
            shaded: None,
            area_before: None,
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
            editor.text_range = None;
            editor.commit();
            // The hint about how to finish has been followed.
            let hint = tandem_i18n::tr(text_edit::FINISH);
            if (editor.status.as_ref()).is_some_and(|(said, _)| said == hint) {
                editor.status = None;
            }
        }
    }

    /// Drops state that belongs to a previous document.
    pub fn reset(&mut self) {
        self.drag = Drag::None;
        self.editing = None;
        self.comment = None;
        self.vector = vector::VectorState::default();
        self.textures.clear();
        self.fit_requested = true;
    }

    /// How far in and where the canvas is looking; none while the design has
    /// yet to be fitted, so that it is fitted when shown again.
    pub fn view(&self) -> Option<(f32, Vec2)> {
        (!self.fit_requested).then_some((self.zoom, self.center))
    }

    /// Looks at another design the way it was left.
    pub fn show_again(&mut self, (zoom, center): (f32, Vec2)) {
        self.reset();
        self.zoom = zoom;
        self.center = center;
        self.fit_requested = false;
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

    /// Outlines the format that files dragged in from the desktop would go to.
    pub fn mark_drop_target(&self, ui: &egui::Ui, doc: &Document, screen: Pos2) {
        if let Some((format, ..)) = self.format_at(doc, screen)
            && let Some(board) = self.board(doc, format)
        {
            let rect = Rect::from_min_max(self.to_screen(board.min), self.to_screen(board.max));
            ui.painter().with_clip_rect(self.area).rect_stroke(
                rect,
                0.0,
                egui::Stroke::new(3.0, theme::SHARED),
                egui::StrokeKind::Outside,
            );
        }
    }

    /// A board position as an offset from the closest format. The gap between
    /// formats depends on the zoom, so only this stays true across a zoom.
    fn pin(&self, doc: &Document, p: Pos2) -> Pin {
        let away = |r: &Rect| (r.min.x - p.x).max(p.x - r.max.x).max(0.0);
        let closest = self
            .boards(doc)
            .into_iter()
            .min_by(|a, b| away(&a.1).total_cmp(&away(&b.1)));
        match closest {
            Some((format, r)) => Pin(Some(format), p - r.min),
            None => Pin(None, p.to_vec2()),
        }
    }

    fn unpin(&self, doc: &Document, pin: Pin) -> Pos2 {
        let origin = pin.0.and_then(|id| self.board(doc, id));
        origin.map_or(Pos2::ZERO, |r| r.min) + pin.1
    }

    pub fn zoom_about(&mut self, doc: &Document, factor: f32, anchor: Option<Pos2>) {
        let anchor = anchor.unwrap_or(self.area.center());
        let held = self.pin(doc, self.to_board(anchor));
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let held = self.unpin(doc, held);
        self.center = held.to_vec2() - (anchor - self.area.center()) / self.zoom;
    }

    pub(super) fn fit(&mut self, target: Rect) {
        self.fit_leaving(target, 0.0);
    }

    /// `fit` with `below` more points left free at the bottom.
    fn fit_leaving(&mut self, target: Rect, below: f32) {
        let room = self.area.size() - vec2(96.0, 128.0 + below);
        self.zoom = (room.x / target.width())
            .min(room.y / target.height())
            .clamp(MIN_ZOOM, MAX_ZOOM);
        self.center = target.center().to_vec2() + vec2(0.0, below / 2.0 / self.zoom);
    }

    /// Fits the box between two pinned corners. Fitting changes the zoom,
    /// which moves the formats, so it settles in two passes.
    pub(super) fn fit_pins(&mut self, doc: &Document, a: Pin, b: Pin) {
        for _ in 0..2 {
            let target = Rect::from_two_pos(self.unpin(doc, a), self.unpin(doc, b));
            self.fit(target);
        }
    }

    /// Fits the box dragged with the zoom tool, given in screen points.
    pub(super) fn fit_screen(&mut self, doc: &Document, area: Rect) {
        let a = self.pin(doc, self.to_board(area.min));
        let b = self.pin(doc, self.to_board(area.max));
        self.fit_pins(doc, a, b);
    }

    pub(super) fn fit_selection(&mut self, editor: &mut Editor) {
        let format = editor.active;
        if let Some(bounds) = editor.selection_bounds(format) {
            let corner = vec2(bounds.x, bounds.y);
            let size = vec2(bounds.w.max(1.0), bounds.h.max(1.0));
            let a = Pin(Some(format), corner);
            let b = Pin(Some(format), corner + size);
            self.fit_pins(&editor.doc, a, b);
        }
    }

    /// Moves to what undo or redo changed, if none of it is in view.
    fn bring_changes(&mut self, editor: &mut Editor) {
        let format = editor.active;
        let Some(ids) = editor.bring.take() else {
            return;
        };
        let Some(board) = self.board(&editor.doc, format) else {
            return;
        };
        let changed = (ids.into_iter())
            .filter_map(|id| editor.bounds(id, format))
            .reduce(|a, b| a.union(&b))
            .map_or(board, |r| {
                Rect::from_min_size(board.min + vec2(r.x, r.y), vec2(r.w, r.h))
            });
        let on_screen =
            Rect::from_min_max(self.to_screen(changed.min), self.to_screen(changed.max));
        if !self.area.intersects(on_screen) {
            self.center = changed.center().to_vec2();
        }
    }

    pub(super) fn fit_all(&mut self, doc: &Document) {
        // An empty design has the ways to begin under its formats.
        let below = if doc.layers.is_empty() {
            START_ROOM
        } else {
            0.0
        };
        // The gap depends on the zoom, so settle it in two passes.
        for _ in 0..2 {
            let all = self
                .boards(doc)
                .into_iter()
                .map(|(_, r)| r)
                .reduce(|a, b| a.union(b));
            if let Some(all) = all {
                self.fit_leaving(all, below);
            }
        }
    }

    // ----- frame ---------------------------------------------------------

    pub fn show(&mut self, ui: &mut egui::Ui, editor: &mut Editor) -> egui::Response {
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        // Its own id, so the keyboard handling can tell it from a button.
        let response = ui.interact(area, keys_id(), Sense::click_and_drag());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Canvas, true, tr("Design canvas"))
        });
        if response.has_focus() {
            // The arrows move the layers here, not the keyboard.
            let arrows = egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(keys_id(), arrows));
        }
        // An empty design has no view worth keeping, so it stays fitted when
        // the window changes size and the start hints stay clear of it.
        if editor.doc.layers.is_empty() && area.size() != self.area.size() {
            self.fit_requested = true;
        }
        self.area = area;
        if self.fit_requested && area.width() > 100.0 {
            self.fit_all(&editor.doc);
            self.fit_requested = false;
            // The status bar is already drawn with the old zoom.
            ui.ctx().request_repaint();
        }
        if let Some(zoom) = self.zoom_to.take() {
            self.zoom_about(&editor.doc, zoom / self.zoom, None);
        }
        if std::mem::take(&mut self.fit_selection_requested) {
            self.fit_selection(editor);
        }
        self.bring_changes(editor);

        self.navigate(ui, &response, &editor.doc);
        editor.reach = HANDLE_REACH / self.zoom;
        self.settle_vector(editor);
        self.settle_pins(editor);
        self.pointer(ui, &response, editor);
        self.set_cursor(ui, &response, editor);
        self.text_cursor(ui, editor);
        self.text_input(ui, editor);
        self.share_text_range(editor);

        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, theme::CANVAS);
        self.paint_formats(ui.ctx(), &painter, editor);
        self.paint_overlays(&painter, &response, editor);
        self.paint_crop(&painter, editor);
        self.paint_area(&painter, editor);
        self.paint_pins(&painter, editor);
        self.paint_brush(&painter, &response, editor);
        self.paint_rulers(&painter, editor);
        self.paint_text_editing(ui, &painter, editor);
        self.text_box(ui.ctx(), editor);
        self.paint_comments(&painter, editor);
        self.comment_card(ui.ctx(), editor);
        self.slide_row(ui.ctx(), editor);
        response
    }

    pub(super) fn navigate(&mut self, ui: &egui::Ui, response: &egui::Response, doc: &Document) {
        if !response.contains_pointer() {
            return;
        }
        let (mut zoom, mut scroll, hover, alt) = ui.input(|i| {
            (
                i.zoom_delta(),
                i.smooth_scroll_delta(),
                i.pointer.hover_pos(),
                i.modifiers.alt,
            )
        });
        // Alt and the wheel zoom too, as in Photoshop and Illustrator.
        if alt {
            zoom *= ((scroll.x + scroll.y) / 200.0).exp();
            scroll = egui::Vec2::ZERO;
        }
        if zoom != 1.0 {
            self.zoom_about(doc, zoom, hover);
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
            Drag::ResizeMany(many) => handle_cursor(many.handle, 0.0),
            Drag::Resize { handle, id, .. } => {
                handle_cursor(*handle, editor.rotation(*id, editor.active))
            }
            Drag::Rotate { .. } | Drag::Turn(_) | Drag::Corner(_) => CursorIcon::Grabbing,
            Drag::Crop {
                handle: Some(handle),
                id,
                ..
            } => handle_cursor(*handle, editor.rotation(*id, editor.active)),
            Drag::Move { moved: true, .. } => CursorIcon::Move,
            _ if self.space_held && ui.input(|i| i.modifiers.command) => {
                if ui.input(|i| i.modifiers.alt) {
                    CursorIcon::ZoomOut
                } else {
                    CursorIcon::ZoomIn
                }
            }
            _ if self.space_held || editor.tool == Tool::Hand => CursorIcon::Grab,
            _ if hover.is_some_and(|p| self.on_corner_dot(editor, p)) => CursorIcon::Grab,
            _ if hover.is_some_and(|p| self.pin_at(editor, p).is_some()) => CursorIcon::Grab,
            _ if ui.input(|i| i.modifiers.command) && pointer::borrows_move(editor.tool) => {
                CursorIcon::Move
            }
            _ => match editor.tool {
                Tool::Move => match hover.and_then(|p| self.handle_at(editor, p)) {
                    Some(handle) => {
                        let degrees = editor
                            .selection
                            .first()
                            .map_or(0.0, |id| editor.rotation(*id, editor.active));
                        handle_cursor(handle, degrees)
                    }
                    None if hover.is_some_and(|p| self.many_handle_at(editor, p).is_some()) => {
                        let handle = hover.and_then(|p| self.many_handle_at(editor, p));
                        handle.map_or(CursorIcon::Default, |h| handle_cursor(h, 0.0))
                    }
                    None if hover.is_some_and(|p| self.rotate_zone(editor, p).is_some()) => {
                        CursorIcon::Grab
                    }
                    None => CursorIcon::Default,
                },
                Tool::Text => CursorIcon::Text,
                Tool::Crop => match hover.and_then(|p| self.crop_handle_at(editor, p)) {
                    Some((id, handle)) => handle_cursor(handle, editor.rotation(id, editor.active)),
                    None => CursorIcon::Crosshair,
                },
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
        // Its own corners are dragged instead of the box's.
        if editor.distorting == Some(id) {
            return None;
        }
        let format = editor.active;
        let layer = editor.doc.layer(id)?;
        if layer.locked || !layer.props(format).visible {
            return None;
        }
        // Text on a path resizes like a shape: the box is the path, not the lines.
        // Text in a shape does too: its lines follow the box.
        let props = layer.props(format);
        let kind = if props.is_on_path() || props.is_in_area() {
            LayerKind::Path
        } else {
            layer.kind
        };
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

#[cfg(test)]
mod view_tests {
    use super::*;
    use tandem_core::{LayerKind, Props, TextEngine};

    /// Zoomed out so far that the gaps between formats are widened.
    fn zoomed_out() -> (Canvas, Editor) {
        let editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let canvas = Canvas {
            zoom: 0.1,
            area: Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0)),
            ..Canvas::default()
        };
        (canvas, editor)
    }

    #[test]
    fn a_design_never_fitted_has_no_view_to_keep() {
        let mut canvas = Canvas::default();
        assert_eq!(canvas.view(), None);
        canvas.show_again((0.5, vec2(10.0, 20.0)));
        assert_eq!(canvas.view(), Some((0.5, vec2(10.0, 20.0))));
        canvas.reset();
        assert_eq!(canvas.view(), None);
    }

    fn on_screen(canvas: &Canvas, editor: &Editor, at: Vec2) -> Pos2 {
        let board = canvas.board(&editor.doc, editor.doc.formats[1].id).unwrap();
        canvas.to_screen(board.min + at)
    }

    #[test]
    fn with_the_keyboard_on_the_canvas_the_arrows_are_the_designs() {
        let (mut canvas, mut editor) = zoomed_out();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                // A button beside it, which an arrow could move to.
                ui.horizontal(|ui| {
                    let _ = ui.button("Beside");
                    canvas.show(ui, &mut editor);
                });
            });
            output.textures_delta.clear();
        };
        frame(Vec::new());
        ctx.memory_mut(|m| m.request_focus(keys_id()));
        frame(Vec::new());
        frame(vec![egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(keys_id()));
        assert!(crate::app::focus::tabbing(&ctx));
        assert!(!crate::app::focus::walking(&ctx));
    }

    #[test]
    fn zooming_keeps_the_point_under_the_cursor() {
        let (mut canvas, editor) = zoomed_out();
        let anchor = on_screen(&canvas, &editor, vec2(500.0, 900.0));
        canvas.zoom_about(&editor.doc, 6.0, Some(anchor));
        let now = on_screen(&canvas, &editor, vec2(500.0, 900.0));
        assert!((now - anchor).length() < 0.5, "moved to {now:?}");
    }

    #[test]
    fn fitting_the_selection_centres_it() {
        let (mut canvas, mut editor) = zoomed_out();
        editor.active = editor.doc.formats[1].id;
        let rect = tandem_core::Rect::new(100.0, 1100.0, 800.0, 80.0);
        let id = editor.add_layer(LayerKind::Rect, rect, Props::default());
        editor.selection = vec![id.unwrap()];
        canvas.fit_selection(&mut editor);
        let shown = editor.selection_bounds(editor.active).unwrap();
        let centre = vec2(shown.center().0, shown.center().1);
        let now = on_screen(&canvas, &editor, centre);
        assert!((now - canvas.area.center()).length() < 0.5, "at {now:?}");
    }

    #[test]
    fn a_zoom_box_is_centred() {
        let (mut canvas, editor) = zoomed_out();
        let area = Rect::from_two_pos(
            on_screen(&canvas, &editor, vec2(200.0, 200.0)),
            on_screen(&canvas, &editor, vec2(600.0, 500.0)),
        );
        canvas.fit_screen(&editor.doc, area);
        let now = on_screen(&canvas, &editor, vec2(400.0, 350.0));
        assert!((now - canvas.area.center()).length() < 0.5, "at {now:?}");
    }

    /// A large layer with a small one on top of it, in the second format.
    fn small_on_large() -> (Canvas, Editor, LayerId, LayerId) {
        let (mut canvas, mut editor) = zoomed_out();
        canvas.zoom = 0.5;
        editor.active = editor.doc.formats[1].id;
        let mut add = |x, y, w, h| {
            let rect = tandem_core::Rect::new(x, y, w, h);
            editor.add_layer(LayerKind::Rect, rect, Props::default())
        };
        let large = add(100.0, 100.0, 800.0, 800.0).unwrap();
        let small = add(300.0, 300.0, 100.0, 100.0).unwrap();
        editor.commit();
        (canvas, editor, large, small)
    }

    fn drag(canvas: &mut Canvas, editor: &mut Editor, from: Pos2, to: Pos2) {
        let none = egui::Modifiers::NONE;
        canvas.begin(editor, from, false, none);
        canvas.update(editor, to, none);
        canvas.end(editor, to, none);
    }

    #[test]
    fn a_click_beside_a_corner_selects_what_is_there() {
        let (mut canvas, mut editor, large, small) = small_on_large();
        editor.selection = vec![small];
        // Ten points right of and below the small layer's corner.
        let beside = on_screen(&canvas, &editor, vec2(420.0, 420.0));
        drag(&mut canvas, &mut editor, beside, beside);
        assert_eq!(editor.selection, vec![large]);

        // Dragged from there, the layer still turns.
        editor.selection = vec![small];
        let to = beside + vec2(-40.0, 20.0);
        drag(&mut canvas, &mut editor, beside, to);
        assert_eq!(editor.selection, vec![small]);
        assert!(editor.rotation(small, editor.active) != 0.0);
    }

    #[test]
    fn a_box_started_beside_the_formats_picks_in_the_one_it_covers() {
        let (mut canvas, mut editor, _, small) = small_on_large();
        let above = on_screen(&canvas, &editor, vec2(330.0, -200.0));
        let onto = on_screen(&canvas, &editor, vec2(370.0, 320.0));
        assert!(canvas.format_at(&editor.doc, above).is_none());
        editor.active = editor.doc.formats[0].id;
        editor.selection.clear();
        drag(&mut canvas, &mut editor, above, onto);
        assert_eq!(editor.active, editor.doc.formats[1].id);
        assert!(editor.selection.contains(&small));
    }

    #[test]
    fn letting_go_of_alt_before_the_button_leaves_no_copy() {
        let (mut canvas, mut editor, _, small) = small_on_large();
        editor.selection = vec![small];
        let (none, alt) = (egui::Modifiers::NONE, egui::Modifiers::ALT);
        let from = on_screen(&canvas, &editor, vec2(350.0, 350.0));
        canvas.begin(&mut editor, from, false, none);
        canvas.update(&mut editor, from + vec2(60.0, 0.0), alt);
        assert_eq!(editor.doc.layers.len(), 3);
        canvas.update(&mut editor, from + vec2(80.0, 0.0), none);
        canvas.end(&mut editor, from + vec2(80.0, 0.0), none);
        assert_eq!(editor.doc.layers.len(), 2);
        assert_eq!(editor.selection, vec![small]);
        let x = editor.rect(small, editor.active).unwrap().x;
        assert!(x > 400.0, "not moved: {x}");
    }
}
