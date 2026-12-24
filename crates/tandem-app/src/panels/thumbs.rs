//! The small picture of each layer in the Layers panel.

use std::collections::HashMap;

use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, pos2, vec2};
use tandem_core::render::{Part, layer_rect, render_layer};
use tandem_core::{FormatId, LayerId, LayerKind, Props, TextEngine, photo};

use crate::editor::Editor;

/// What a picture was drawn from. Moving a layer changes none of it.
#[derive(PartialEq)]
struct Key {
    props: Props,
    size: (f32, f32, f32, f32),
    /// Which picture file, so that another design's is not mistaken for it.
    asset: Option<(usize, usize)>,
    /// Also redrawn when a filter finishes in the background.
    photos: u64,
    pixels: f32,
}

struct Made {
    key: Key,
    texture: Option<TextureHandle>,
}

#[derive(Default)]
pub(super) struct Thumbs {
    made: HashMap<LayerId, Made>,
}

/// Whether the panel shows a picture of this kind of layer. Text and
/// adjustments read better as their icons, as in other editors.
pub(super) fn has_picture(kind: LayerKind) -> bool {
    matches!(
        kind,
        LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path | LayerKind::Image
    )
}

impl Thumbs {
    /// Draws the picture of a layer inside `into`. Returns false when there is
    /// nothing to show.
    pub(super) fn paint(
        &mut self,
        ui: &egui::Ui,
        into: Rect,
        editor: &mut Editor,
        id: LayerId,
        format: FormatId,
    ) -> bool {
        let pixels = into.width() * ui.ctx().pixels_per_point();
        let Some(layer) = editor.doc.layer(id) else {
            return false;
        };
        // A hidden or faded layer still shows what it is.
        let mut alone = layer.clone();
        alone.shared.visible = true;
        alone.shared.opacity = 1.0;
        for placement in alone.placements.values_mut() {
            placement.overrides.visible = None;
            placement.overrides.opacity = None;
        }
        let props = alone.props(format);
        let (Some(rect), Some(placement)) = (
            layer_rect(&mut editor.text, &alone, format),
            alone.placements.get(&format),
        ) else {
            return false;
        };
        let asset = props.asset.and_then(|a| editor.doc.asset(a));
        let key = Key {
            size: (rect.w, rect.h, placement.scale, placement.rotation),
            asset: asset.map(|a| (std::ptr::from_ref(a) as usize, a.data.len())),
            photos: photo::generation(),
            pixels,
            props,
        };
        if self.made.get(&id).is_none_or(|made| made.key != key) {
            let area = rect.turned_bounds(placement.rotation);
            let texture = draw(editor, &alone, format, area, pixels).map(|image| {
                ui.ctx()
                    .load_texture(format!("layer-{id}"), image, TextureOptions::LINEAR)
            });
            self.made.insert(id, Made { key, texture });
        }
        let Some(texture) = self.made.get(&id).and_then(|m| m.texture.as_ref()) else {
            return false;
        };
        let size = texture.resolution_vec2() / ui.ctx().pixels_per_point();
        let at = Rect::from_center_size(into.center(), size.min(into.size()));
        // A checkerboard, so that white and see-through parts can be told apart.
        let painter = ui.painter();
        painter.rect_filled(at, 0.0, Color32::from_gray(0xD8));
        let square = 4.0;
        let mut y = at.top();
        let mut row = 0;
        while y < at.bottom() {
            let mut x = at.left() + if row % 2 == 0 { square } else { 0.0 };
            while x < at.right() {
                let cell = Rect::from_min_size(pos2(x, y), vec2(square, square));
                painter.rect_filled(cell.intersect(at), 0.0, Color32::from_gray(0xA8));
                x += square * 2.0;
            }
            y += square;
            row += 1;
        }
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), at, whole, Color32::WHITE);
        true
    }
}

/// The layer alone, fitted into a square of `pixels`.
fn draw(
    editor: &mut Editor,
    layer: &tandem_core::Layer,
    format: FormatId,
    area: tandem_core::Rect,
    pixels: f32,
) -> Option<egui::ColorImage> {
    let longest = area.w.max(area.h);
    if longest.is_nan() || longest <= 0.0 {
        return None;
    }
    let factor = pixels / longest;
    let w = (area.w * factor).round().clamp(1.0, pixels.ceil()) as u32;
    let h = (area.h * factor).round().clamp(1.0, pixels.ceil()) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    let view = tiny_skia::Transform::from_row(
        factor,
        0.0,
        0.0,
        factor,
        -area.x * factor,
        -area.y * factor,
    );
    let text: &mut TextEngine = &mut editor.text;
    // A slow filter must not hold up the window.
    photo::deferred(|| {
        render_layer(
            &editor.doc,
            layer,
            format,
            Part::Shape,
            text,
            &mut pixmap.as_mut(),
            view,
        );
    });
    Some(egui::ColorImage::from_rgba_premultiplied(
        [w as usize, h as usize],
        pixmap.data(),
    ))
}
