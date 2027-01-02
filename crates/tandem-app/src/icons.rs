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

    /// The Kinwell logo followed by "Design", as tall as `height`.
    pub fn wordmark(&mut self, ui: &mut egui::Ui, height: f32) -> egui::Response {
        let px = (height * ui.ctx().pixels_per_point())
            .round()
            .clamp(8.0, 512.0) as u32;
        let logo = self
            .textures
            .entry(("kinwell-logo", px))
            .or_insert_with(|| {
                let (w, h, rgba) = tandem_icons::raster::rgba_tall(tandem_icons::LOGO, px);
                let size = [w as usize, h as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
                ui.ctx()
                    .load_texture("kinwell-logo", image, TextureOptions::LINEAR)
            })
            .clone();
        let logo_width = logo.aspect_ratio() * height;
        let word = ui.painter().layout_no_wrap(
            "Design".into(),
            egui::FontId::proportional(height * 0.91),
            crate::theme::TEXT,
        );
        let gap = height * 0.3;
        let size = vec2(logo_width + gap + word.size().x, height.max(word.size().y));
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
        let at = Rect::from_min_size(
            pos2(rect.left(), rect.center().y - height / 2.0),
            vec2(logo_width, height),
        );
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(logo.id(), at, uv, Color32::WHITE);
        // The word stands on the same line as the letters of the logo.
        let baseline = at.bottom() - height * 0.08;
        let word_at = pos2(at.right() + gap, baseline - word.size().y * 0.78);
        ui.painter().galley(word_at, word, crate::theme::TEXT);
        response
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
        let mut uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        // Going back points the other way when reading does.
        if crate::mirror::rtl() && matches!(icon, Icon::Undo | Icon::Redo) {
            uv = Rect::from_min_max(pos2(1.0, 0.0), pos2(0.0, 1.0));
        }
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
            crate::theme::TEXT
        } else if response.hovered() {
            crate::theme::ROW_ACTIVE
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 10.0, fill);
        let tint = if selected {
            crate::theme::ON_ACCENT
        } else {
            crate::theme::SOFT
        };
        self.paint(ui.painter(), rect, icon, (side * 0.64).round(), tint);
        response.widget_info(|| {
            let role = egui::Role::Button;
            egui::WidgetInfo::selected(role, response.enabled(), selected, tooltip)
        });
        response.on_hover_text(tooltip)
    }
}
