//! The brush, eraser, clone stamp and healing tools: dragging on a picture adds
//! a stroke to its edits, stored in the picture's own pixels so that it lands on
//! the same things in every format.

use eframe::egui::{self, Color32, Modifiers, Painter, Pos2, Shape, Stroke, vec2};
use tandem_core::adjustment::MASK_SIDE;
use tandem_core::raster_tools::{self, Brush, Combine, MaskPart, MaskShape, MaskSpec, Point};
use tandem_core::render::photo_under;
use tandem_core::{FormatId, LayerId};

use crate::editor::{Editor, Tool};
use crate::image_edits::{CloneSource, HealKind};

use super::*;

/// How far the pointer moves, on screen, before a stroke takes another point.
const STEP: f32 = 2.0;

fn paints(tool: Tool) -> bool {
    matches!(tool, Tool::Brush | Tool::Eraser | Tool::Clone | Tool::Heal)
}

/// Whether the stroke shows on the picture while it is drawn. Healing and
/// smudging work on the whole stroke at once, and are too slow for that.
fn live(editor: &Editor) -> bool {
    match editor.tool {
        Tool::Brush | Tool::Eraser | Tool::Clone => true,
        Tool::Heal => matches!(
            editor.brush.heal,
            HealKind::Dodge
                | HealKind::Burn
                | HealKind::Sponge
                | HealKind::Blur
                | HealKind::Sharpen
                | HealKind::Liquify
        ),
        _ => false,
    }
}

impl Canvas {
    /// Whether the eraser works on shapes here: when shapes are selected, or
    /// nothing is and there is no picture to rub out under the pointer.
    pub(super) fn erases_shapes(&self, editor: &mut Editor, pos: Pos2) -> bool {
        if editor.selection.is_empty() {
            // A shape showing through the bare part of a paint layer counts too.
            let hit = self
                .format_at(&editor.doc, pos)
                .and_then(|(format, x, y)| editor.hit(format, x, y));
            let on_shape = hit
                .and_then(|id| editor.doc.layer(id))
                .is_some_and(|l| !matches!(l.kind, LayerKind::Image | LayerKind::Text));
            on_shape || self.picture_under(editor, pos).is_none()
        } else {
            !editor.reshapable_selection().is_empty()
        }
    }

    pub(super) fn begin_paint(&mut self, editor: &mut Editor, pos: Pos2, modifiers: Modifiers) {
        if let Some(id) = editor.painted_mask() {
            self.begin_mask(editor, id, pos);
            return;
        }
        // The brush makes its own layer where there is no picture to paint on.
        let found = self.picture_under(editor, pos).or_else(|| {
            if editor.tool != Tool::Brush {
                return None;
            }
            let (format, ..) = self.format_at(&editor.doc, pos)?;
            editor.add_paint_layer().map(|id| (format, id))
        });
        let Some((format, id)) = found else {
            editor.say("Paint on a picture.");
            return;
        };
        editor.selection = vec![id];
        let Some(pixel) = self.in_picture(editor, format, id, pos) else {
            return;
        };
        let at = self.in_format(&editor.doc, format, pos);
        if editor.copies() {
            if modifiers.alt {
                editor.clone_from = Some(CloneSource {
                    layer: id,
                    format,
                    at,
                    pixel,
                    offset: None,
                });
                editor.say("Now paint where the copy should go.");
                return;
            }
            let Some(source) = editor.clone_from.as_mut().filter(|c| c.layer == id) else {
                editor.say("Alt+click the part of this picture to copy first.");
                return;
            };
            // The first stroke fixes how far the copy is, for the ones after it.
            if source.offset.is_none() {
                source.offset = Some((
                    Point::new(source.pixel.x - pixel.x, source.pixel.y - pixel.y),
                    (source.at.0 - at.0, source.at.1 - at.1),
                ));
            }
        }
        let mut points = vec![pos];
        let step = if live(editor) {
            self.put_paint(editor, format, id, &points, None)
        } else {
            None
        };
        // A red eye is one click, not a stroke.
        if editor.tool == Tool::Heal && editor.brush.heal == HealKind::RedEye {
            self.put_paint(editor, format, id, &points, None);
            return;
        }
        points.reserve(64);
        self.drag = Drag::Paint {
            format,
            id,
            points,
            step,
        };
    }

    /// Starts a stroke on a layer's mask: the eraser hides what it covers (or
    /// keeps an adjustment off it), and the brush brings it back.
    fn begin_mask(&mut self, editor: &mut Editor, id: LayerId, pos: Pos2) {
        let Some((format, ..)) = self.format_at(&editor.doc, pos) else {
            return;
        };
        editor.active = format;
        let masked = (editor.doc.layer(id)).is_some_and(|l| l.props(format).mask.is_some());
        if editor.tool == Tool::Brush && !masked {
            editor.say("It applies everywhere in its box. The eraser keeps it off parts.");
            return;
        }
        let points = vec![pos];
        let step = self.put_mask(editor, format, id, &points, None);
        self.drag = Drag::Paint {
            format,
            id,
            points,
            step,
        };
    }

    /// Writes the stroke through `points` into the layer's mask. `step` is where
    /// among the mask's parts the stroke already is, while it is being drawn.
    fn put_mask(
        &self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        points: &[Pos2],
        step: Option<u64>,
    ) -> Option<u64> {
        // The mask of an adjustment is brushed on the picture under it, where there
        // is one, so that every format keeps it on the same thing.
        let layer = editor.doc.layer(id)?;
        let adjustment = layer.kind == LayerKind::Adjustment;
        let old = layer.props(format).mask;
        // A mask started another way, such as a fade, keeps to the box.
        let photo = adjustment
            .then(|| photo_under(&editor.doc, format, id))
            .flatten()
            .filter(|p| old.as_ref().is_none_or(|m| m.on_photo == Some(p.size)));
        let on_photo = photo.map(|p| p.size);
        let (spots, size) = if let Some(photo) = photo {
            let to_photo = |p: Pos2| {
                let (x, y) = self.in_format(&editor.doc, format, p);
                let mut at = tiny_skia::Point::from_xy(x, y);
                photo.from_format.map_point(&mut at);
                (at.x, at.y)
            };
            let spots: Vec<_> = points.iter().map(|&p| to_photo(p)).collect();
            let t = photo.from_format;
            (spots, editor.brush.size * t.sx.hypot(t.ky))
        } else if adjustment {
            // Without the picture the mask was brushed on, its pixels are
            // stretched over the box.
            let rect = editor.rect(id, format)?;
            let degrees = editor.rotation(id, format);
            // A mask runs 0 to `side` across the layer's box.
            let [wide, high] = (old.as_ref().and_then(|m| m.on_photo))
                .unwrap_or([MASK_SIDE; 2])
                .map(|v| v as f32);
            let spots: Vec<_> = points
                .iter()
                .map(|&p| {
                    let at = turn(
                        self.in_format(&editor.doc, format, p),
                        rect.center(),
                        -degrees,
                    );
                    (
                        (at.0 - rect.x) / rect.w.max(1.0) * wide,
                        (at.1 - rect.y) / rect.h.max(1.0) * high,
                    )
                })
                .collect();
            (spots, editor.brush.size / rect.w.max(1.0) * wide)
        } else {
            // A picture's mask is in the picture's own pixels.
            let (pixels, size) = self.picture_stroke(editor, format, id, points)?;
            (pixels.iter().map(|p| (p.x, p.y)).collect(), size)
        };
        let brush = Brush {
            size,
            hardness: editor.brush.hardness,
            opacity: editor.brush.opacity,
            ..Brush::default()
        };
        let stroke = raster_tools::Stroke::new(brush, spots);
        let mut mask = (editor.doc.layer(id)?.props(format).mask)
            .map_or_else(MaskSpec::default, |m| (*m).clone());
        let at = step.map_or(mask.parts.len(), |s| s as usize);
        mask.parts.truncate(at);
        if on_photo.is_some() {
            mask.on_photo = on_photo;
        }
        // On an inverted mask, taking away is adding to what gets inverted.
        let combine = if (editor.tool == Tool::Eraser) != mask.invert {
            Combine::Subtract
        } else {
            Combine::Add
        };
        mask.parts.push(MaskPart {
            combine,
            shape: MaskShape::Brush { stroke },
        });
        editor.set_mask(id, Some(mask));
        Some(at as u64)
    }

    pub(super) fn update_paint(
        &self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        points: &mut Vec<Pos2>,
        step: &mut Option<u64>,
        pos: Pos2,
    ) {
        if points.last().is_some_and(|p| p.distance(pos) < STEP) {
            return;
        }
        points.push(pos);
        if live(editor) {
            *step = self.put_paint(editor, format, id, points, *step);
        }
    }

    pub(super) fn end_paint(
        &self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        mut points: Vec<Pos2>,
        step: Option<u64>,
        end: Pos2,
    ) {
        if points.last() != Some(&end) {
            points.push(end);
        } else if live(editor) {
            return;
        }
        self.put_paint(editor, format, id, &points, step);
    }

    /// Writes the stroke through `points` into the picture's edits.
    fn put_paint(
        &self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        points: &[Pos2],
        step: Option<u64>,
    ) -> Option<u64> {
        if editor.painted_mask() == Some(id) {
            return self.put_mask(editor, format, id, points, step);
        }
        let (pixels, size) = self.picture_stroke(editor, format, id, points)?;
        let op = editor.stroke_edit(pixels, size)?;
        editor.put_stroke(id, step, op)
    }

    /// `points` and the brush's size, in the picture's own pixels.
    pub(super) fn picture_stroke(
        &self,
        editor: &mut Editor,
        format: FormatId,
        id: LayerId,
        points: &[Pos2],
    ) -> Option<(Vec<Point>, f32)> {
        let first = *points.first()?;
        // The brush's size is in pixels of the design; find what that is in the
        // picture's pixels here.
        let a = self.in_picture(editor, format, id, first)?;
        let b = self.in_picture(editor, format, id, first + vec2(self.zoom * 100.0, 0.0))?;
        let size = editor.brush.size * (b.x - a.x).hypot(b.y - a.y) / 100.0;
        let pixels = points
            .iter()
            .map(|p| self.in_picture(editor, format, id, *p))
            .collect::<Option<Vec<_>>>()?;
        Some((pixels, size))
    }

    /// The brush's outline under the pointer, the stroke being drawn when it
    /// does not show by itself, and the place being copied.
    pub(super) fn paint_brush(
        &self,
        painter: &Painter,
        response: &egui::Response,
        editor: &Editor,
    ) {
        if !paints(editor.tool) {
            return;
        }
        let radius = editor.brush.size * self.zoom / 2.0;
        if let Drag::Paint { points, .. } = &self.drag
            && !live(editor)
        {
            let tint = Color32::from_white_alpha(70);
            for &end in [points.first(), points.last()].into_iter().flatten() {
                painter.circle_filled(end, radius, tint);
            }
            painter.add(Shape::line(points.clone(), Stroke::new(radius * 2.0, tint)));
        }
        let Some(hover) = response.hover_pos() else {
            return;
        };
        painter.circle_stroke(
            hover,
            radius,
            Stroke::new(2.0, Color32::from_black_alpha(160)),
        );
        painter.circle_stroke(hover, radius, Stroke::new(1.0, Color32::WHITE));
        let Some(source) = editor.clone_from.filter(|_| editor.copies()) else {
            return;
        };
        let under = self.format_at(&editor.doc, hover);
        let mark = match source.offset {
            None => self
                .board(&editor.doc, source.format)
                .map(|board| self.to_screen(board.min + vec2(source.at.0, source.at.1))),
            Some((_, away)) => under
                .filter(|u| u.0 == source.format)
                .map(|_| hover + vec2(away.0, away.1) * self.zoom),
        };
        if let Some(mark) = mark {
            for (width, color) in [(3.0, Color32::BLACK), (1.0, Color32::WHITE)] {
                for arm in [vec2(7.0, 0.0), vec2(0.0, 7.0)] {
                    painter.line_segment([mark - arm, mark + arm], Stroke::new(width, color));
                }
            }
        }
    }
}
