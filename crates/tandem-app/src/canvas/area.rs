//! The selection tool: drag or click on a picture to choose part of it, and the
//! tint that shows what is chosen.

use eframe::egui::{
    Color32, ColorImage, Mesh, Modifiers, Painter, Pos2, Shape, Stroke, TextureOptions, pos2,
};
use tandem_core::raster_tools::{Combine, MaskShape, MaskSpec, Point};
use tandem_core::{FormatId, LayerId, LayerKind, photo, turn};

use crate::editor::Editor;
use crate::image_edits::AreaShape;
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
            editor.area = None;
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
            }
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
        if points
            .iter()
            .all(|p| (*p - points[0]).length() < DRAG_START)
        {
            // A click without dragging lets go of the selection.
            if combine == Combine::Replace {
                editor.area = None;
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
            if points.len() > 1 {
                let outline = outline(editor.area_shape, &points);
                painter.add(Shape::closed_line(
                    outline,
                    Stroke::new(1.0, Color32::WHITE),
                ));
            }
        }
        self.paint_shade(painter, editor);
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
        AreaShape::Lasso | AreaShape::Wand => points.to_vec(),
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
