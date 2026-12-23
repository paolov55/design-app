//! Icons, rasterised once and tinted when drawn.

use std::collections::HashMap;

use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, pos2, vec2};
pub use tandem_icons::Icon;

#[derive(Default)]
pub struct Icons {
    textures: HashMap<(&'static str, u32), TextureHandle>,
}

impl Icons {
    fn texture(&mut self, ctx: &egui::Context, icon: Icon, size: f32) -> TextureHandle {
        let px = (size * ctx.pixels_per_point()).round().clamp(8.0, 256.0) as u32;
        self.textures
            .entry((icon.name(), px))
            .or_insert_with(|| {
                let rgba = icon.rgba(px);
                let image =
                    egui::ColorImage::from_rgba_unmultiplied([px as usize, px as usize], &rgba);
                ctx.load_texture(icon.name(), image, TextureOptions::LINEAR)
            })
            .clone()
    }

    /// Draws an icon centred in `rect`.
    pub fn paint(
        &mut self,
        painter: &egui::Painter,
        rect: Rect,
        icon: Icon,
        size: f32,
        tint: Color32,
    ) {
        let texture = self.texture(painter.ctx(), icon, size);
        let at = Rect::from_center_size(rect.center(), vec2(size, size));
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), at, uv, tint);
    }

    /// A square icon button with a tooltip.
    pub fn button(
        &mut self,
        ui: &mut egui::Ui,
        icon: Icon,
        side: f32,
        selected: bool,
        tooltip: &str,
    ) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(vec2(side, side), egui::Sense::click());
        let fill = if selected {
            crate::theme::SHARED
        } else if response.hovered() {
            crate::theme::ROW_ACTIVE
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 6.0, fill);
        let tint = if selected {
            Color32::WHITE
        } else {
            crate::theme::DIM
        };
        self.paint(ui.painter(), rect, icon, (side * 0.64).round(), tint);
        response.on_hover_text(tooltip)
    }
}
