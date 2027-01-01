//! The selection tool: drag or click on a picture to choose part of it, and the
//! tint that shows what is chosen.

use std::sync::Arc;

use eframe::egui::{
    Color32, ColorImage, Mesh, Modifiers, Painter, Pos2, Shape, Stroke, TextureOptions, pos2,
};
use tandem_core::raster_tools::{self, Brush, Combine, MaskShape, MaskSpec, Point};
use tandem_core::{FormatId, LayerId, LayerKind, photo, turn};

use crate::editor::{Editor, Tool};
use crate::image_edits::{Area, AreaShape};
use crate::theme;

use super::*;

/// Corners used to draw an ellipse as a polygon, so it can turn with the picture.
const ROUND: usize = 72;

/// The tint over a selection, and what it was made from.
pub(super) struct Shade {
    key: (u64, FormatId, LayerId, u32, u32),
    texture: TextureHandle,
}

impl Canvas {
    pub(super) fn begin_area(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        let Some((format, id)) = self.picture_under(editor, pos) else {
            editor.deselect_area();
            editor.say("Drag over a picture to select part of it.");
            return;
        };
        editor.selection = vec![id];
        let combine = combine_of(modifiers);
        if editor.area_shape == AreaShape::Wand {
            if let Some(at) = self.in_picture(editor, format, id, pos) {
                let wand = MaskShape::MagicWand {
                    x: at.x,
                    y: at.y,
                    tolerance: editor.tolerance,
                    contiguous: editor.contiguous,
                };
                editor.select_area(id, wand, combine);
                editor.settle_area();
            }
            return;
        }
        if editor.area_shape == AreaShape::ColorRange {
            if let Some(at) = self.in_picture(editor, format, id, pos)
                && let Some(color) = colour_at(editor, id, format, at)
            {
                let range = MaskShape::ColorRange {
                    color,
                    fuzziness: editor.fuzziness,
                };
                editor.select_area(id, range, combine);
            }
            return;
        }
        self.area_before = editor.area.clone();
        // As in Photoshop, dragging inside a selection with a marquee or the
        // lasso moves its outline.
        let outlines = matches!(
            editor.area_shape,
            AreaShape::Rectangle | AreaShape::Ellipse | AreaShape::Lasso
        );
        let point = self.in_format(&editor.doc, format, pos);
        if outlines && combine == Combine::Replace && self.on_selection(editor, format, id, point) {
            self.drag = Drag::Outline {
                format,
                id,
                start: pos,
                moved: false,
            };
            return;
        }
        self.drag = Drag::Area {
            format,
            id,
            combine,
            points: vec![pos],
        };
    }

    /// The picture a tool that works on pictures would use at `pos`, and its
    /// format, which becomes the active one.
    pub(super) fn picture_under(
        &self,
        editor: &mut Editor,
        pos: Pos2,
    ) -> Option<(FormatId, LayerId)> {
        let (format, x, y) = self.format_at(&editor.doc, pos)?;
        editor.active = format;
        let is_image = |editor: &Editor, id: LayerId| {
            editor
                .doc
                .layer(id)
                .is_some_and(|l| l.kind == LayerKind::Image && !l.locked)
        };
        // The selected picture wins, even under something else.
        let selected = editor.selection.first().copied().filter(|id| {
            let degrees = editor.rotation(*id, format);
            is_image(editor, *id)
                && editor.rect(*id, format).is_some_and(|r| {
                    let (x, y) = turn((x, y), r.center(), -degrees);
                    r.contains(x, y)
                })
        });
        selected
            .or_else(|| {
                editor
                    .hit_to_paint(format, x, y)
                    .filter(|id| is_image(editor, *id))
            })
            .map(|id| (format, id))
    }

    pub(super) fn end_area(
        &mut self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        combine: Combine,
        mut points: Vec<Pos2>,
        end: Pos2,
    ) {
        points.push(end);
        if matches!(editor.area_shape, AreaShape::Brush | AreaShape::Quick) {
            editor.area = self.area_before.take();
            self.brush_area(editor, format, id, combine, &points);
            editor.settle_area();
            return;
        }
        if points
            .iter()
            .all(|p| (*p - points[0]).length() < DRAG_START)
        {
            // A click without dragging lets go of the selection.
            if combine == Combine::Replace {
                editor.deselect_area();
            }
            return;
        }
        let outline = outline(editor.area_shape, &points);
        let points: Option<Vec<Point>> = outline
            .into_iter()
            .map(|p| self.in_picture(editor, format, id, p))
            .collect();
        if let Some(points) = points {
            editor.select_area(id, MaskShape::Polygon { points }, combine);
        }
    }

    /// Puts the selection's outline as far from where it was as the pointer
    /// is from where the drag began.
    pub(super) fn move_outline(
        &self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        start: Pos2,
        end: Pos2,
    ) {
        let (Some(a), Some(b)) = (
            self.in_picture(editor, format, id, start),
            self.in_picture(editor, format, id, end),
        ) else {
            return;
        };
        if let Some(area) = &self.area_before {
            editor.area = Some(Area {
                layer: id,
                mask: Arc::new(area.mask.moved(b.x - a.x, b.y - a.y)),
            });
        }
    }

    /// Shows what the stroke selects while it is still being painted.
    pub(super) fn update_brush_area(
        &self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        combine: Combine,
        points: &[Pos2],
    ) {
        editor.area.clone_from(&self.area_before);
        self.brush_area(editor, format, id, combine, points);
    }

    /// Selects what a painted stroke covers. It adds to the selection, or with
    /// Alt takes from it.
    fn brush_area(
        &self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        combine: Combine,
        points: &[Pos2],
    ) {
        let Some((pixels, size)) = self.picture_stroke(editor, format, id, points) else {
            return;
        };
        let brush = Brush {
            size,
            hardness: editor.brush.hardness,
            ..Brush::default()
        };
        let spots = pixels.iter().map(|p| (p.x, p.y));
        let stroke = raster_tools::Stroke::new(brush, spots);
        let combine = match combine {
            Combine::Replace => Combine::Add,
            other => other,
        };
        let shape = if editor.area_shape == AreaShape::Quick {
            let tolerance = editor.quick_tolerance;
            MaskShape::Quick { stroke, tolerance }
        } else {
            MaskShape::Brush { stroke }
        };
        editor.select_area(id, shape, combine);
    }

    /// Whether the point `(x, y)` of a format is on what is selected of
    /// picture `id`.
    pub(super) fn on_selection(
        &self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        (x, y): (f32, f32),
    ) -> bool {
        if editor.area_of(id).is_none() {
            return false;
        }
        let degrees = editor.rotation(id, format);
        let Some(rect) = editor.rect(id, format) else {
            return false;
        };
        let Some(layer) = editor.doc.layer(id).filter(|l| !l.locked) else {
            return false;
        };
        let props = layer.props(format);
        let (x, y) = turn((x, y), rect.center(), -degrees);
        let (u, v) = ((x - rect.x) / rect.w, (y - rect.y) / rect.h);
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return false;
        }
        let (Some(mask), Some(asset)) = (
            editor.area_of(id),
            props.asset.and_then(|a| editor.doc.asset(a)),
        ) else {
            return false;
        };
        let size = (rect.w.min(600.0), rect.h.min(600.0));
        photo::mask_view(asset, &props, mask, size.0, size.1).is_some_and(|(w, h, alpha)| {
            let (col, row) = ((u * w as f32) as usize, (v * h as f32) as usize);
            alpha.get(row * w as usize + col).is_some_and(|&a| a >= 128)
        })
    }

    /// The pixel of picture `id` under a screen position.
    pub(super) fn in_picture(
        &self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        screen: Pos2,
    ) -> Option<Point> {
        let p = self.in_format(&editor.doc, format, screen);
        let degrees = editor.rotation(id, format);
        let rect = editor.rect(id, format)?;
        let (x, y) = turn(p, rect.center(), -degrees);
        let props = editor.doc.layer(id)?.props(format);
        let asset = editor.doc.asset(props.asset?)?;
        Some(photo::source_point(
            asset,
            &props,
            rect.w / rect.h,
            (x - rect.x) / rect.w,
            (y - rect.y) / rect.h,
        ))
    }

    /// The outline being dragged, then the tint over what is selected.
    pub(super) fn paint_area(&mut self, painter: &Painter, editor: &mut Editor) {
        if let Drag::Area { points, .. } = &self.drag {
            let mut points = points.clone();
            points.extend(painter.ctx().input(|i| i.pointer.interact_pos()));
            if matches!(editor.area_shape, AreaShape::Brush | AreaShape::Quick) {
                let width = editor.brush.size * self.zoom;
                let tint = Color32::from_white_alpha(70);
                for &end in [points.first(), points.last()].into_iter().flatten() {
                    painter.circle_filled(end, width / 2.0, tint);
                }
                painter.add(Shape::line(points, Stroke::new(width, tint)));
            } else if points.len() > 1 {
                let outline = outline(editor.area_shape, &points);
                painter.add(Shape::closed_line(
                    outline,
                    Stroke::new(1.0, Color32::WHITE),
                ));
            }
        }
        self.paint_shade(painter, editor);
        if editor.tool == Tool::Area
            && matches!(editor.area_shape, AreaShape::Brush | AreaShape::Quick)
            && let Some(hover) = painter.ctx().input(|i| i.pointer.hover_pos())
            && self.area.contains(hover)
        {
            let radius = editor.brush.size * self.zoom / 2.0;
            let dark = Color32::from_black_alpha(160);
            painter.circle_stroke(hover, radius, Stroke::new(2.0, dark));
            painter.circle_stroke(hover, radius, Stroke::new(1.0, Color32::WHITE));
        }
    }

    fn paint_shade(&mut self, painter: &Painter, editor: &mut Editor) {
        let format = editor.active;
        let selected = editor
            .area
            .as_ref()
            .map(|a| a.layer)
            .filter(|id| editor.area_of(*id).is_some());
        let (Some(id), Some(board)) = (selected, self.board(&editor.doc, format)) else {
            return;
        };
        let Some(rect) = editor.rect(id, format) else {
            return;
        };
        let screen = self.screen_rect(board, rect);
        // One value of the tint per screen point is plenty.
        let size = (
            screen.width().clamp(1.0, 1600.0),
            screen.height().clamp(1.0, 1600.0),
        );
        let key = (
            editor.revision,
            format,
            id,
            size.0.round() as u32,
            size.1.round() as u32,
        );
        let fresh = self.shade.as_ref().is_some_and(|s| s.key == key);
        let changed = self.shaded.as_ref() != editor.area.as_ref().map(|a| &a.mask);
        if !fresh || changed {
            let Some(texture) = tint(painter, editor, format, id, size) else {
                return;
            };
            self.shaded = editor.area.as_ref().map(|a| a.mask.clone());
            self.shade = Some(Shade { key, texture });
        }
        let Some(shade) = &self.shade else {
            return;
        };
        let degrees = editor.rotation(id, format);
        let mut mesh = Mesh::with_texture(shade.texture.id());
        for (corner, uv) in [
            (screen.left_top(), pos2(0.0, 0.0)),
            (screen.right_top(), pos2(1.0, 0.0)),
            (screen.right_bottom(), pos2(1.0, 1.0)),
            (screen.left_bottom(), pos2(0.0, 1.0)),
        ] {
            mesh.vertices.push(eframe::egui::epaint::Vertex {
                pos: turned(corner, screen.center(), degrees),
                uv,
                color: Color32::WHITE,
            });
        }
        mesh.indices = vec![0, 1, 2, 0, 2, 3];
        painter.add(Shape::mesh(mesh));
    }
}

/// The colour of the picture itself at `at`, in its own pixels.
fn colour_at(editor: &Editor, id: LayerId, format: FormatId, at: Point) -> Option<[u8; 3]> {
    let props = editor.doc.layer(id)?.props(format);
    let picture = photo::source(editor.doc.asset(props.asset?)?);
    if at.x < 0.0 || at.y < 0.0 || at.x >= picture.width as f32 || at.y >= picture.height as f32 {
        return None;
    }
    let [r, g, b, _] = picture.pixel(at.x as u32, at.y as u32);
    Some([r, g, b])
}

/// A texture that is coloured where the selection is, the more the stronger.
fn tint(
    painter: &Painter,
    editor: &Editor,
    format: FormatId,
    id: LayerId,
    size: (f32, f32),
) -> Option<TextureHandle> {
    let mask: &MaskSpec = editor.area_of(id)?;
    let props = editor.doc.layer(id)?.props(format);
    let asset = editor.doc.asset(props.asset?)?;
    let (w, h, alpha) = photo::mask_view(asset, &props, mask, size.0, size.1)?;
    let colour = theme::SHARED;
    let pixels = alpha
        .into_iter()
        .map(|a| Color32::from_rgba_unmultiplied(colour.r(), colour.g(), colour.b(), (a / 5) * 2))
        .collect();
    let image = ColorImage::new([w as usize, h as usize], pixels);
    Some(
        painter
            .ctx()
            .load_texture("selection", image, TextureOptions::LINEAR),
    )
}

fn combine_of(modifiers: Modifiers) -> Combine {
    match (modifiers.shift, modifiers.alt) {
        (true, true) => Combine::Intersect,
        (true, false) => Combine::Add,
        (false, true) => Combine::Subtract,
        (false, false) => Combine::Replace,
    }
}

/// The closed shape a drag through `points` draws, on screen.
fn outline(shape: AreaShape, points: &[Pos2]) -> Vec<Pos2> {
    let (Some(&a), Some(&b)) = (points.first(), points.last()) else {
        return Vec::new();
    };
    let area = eframe::egui::Rect::from_two_pos(a, b);
    match shape {
        AreaShape::Lasso
        | AreaShape::Wand
        | AreaShape::Brush
        | AreaShape::Quick
        | AreaShape::ColorRange => points.to_vec(),
        AreaShape::Rectangle => vec![
            area.left_top(),
            area.right_top(),
            area.right_bottom(),
            area.left_bottom(),
        ],
        AreaShape::Ellipse => (0..ROUND)
            .map(|i| {
                let t = i as f32 / ROUND as f32 * std::f32::consts::TAU;
                area.center() + vec2(t.cos() * area.width(), t.sin() * area.height()) / 2.0
            })
            .collect(),
    }
}
