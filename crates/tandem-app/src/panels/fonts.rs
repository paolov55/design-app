//! The font list, with a sample of each font beside its name.

use std::collections::HashMap;

use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, pos2, vec2};
use tandem_core::{Props, TextEngine};

use crate::theme;

/// Letters that tell fonts apart, with the accents Portuguese needs.
const SAMPLE: &str = "AaBbÇã";

#[derive(Default)]
pub(crate) struct Fonts {
    filter: String,
    samples: HashMap<String, Option<TextureHandle>>,
}

impl Fonts {
    /// A closed list showing `current`. Returns the family picked from it.
    pub(super) fn picker(
        &mut self,
        ui: &mut egui::Ui,
        salt: &str,
        width: f32,
        current: &str,
        text: &mut TextEngine,
    ) -> (egui::Response, Option<String>) {
        let mut picked = None;
        let combo = egui::ComboBox::from_id_salt(salt)
            .selected_text(current)
            .width(width)
            .height(360.0)
            .truncate()
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                ui.set_min_width(280.0);
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Search fonts"));
                let wanted = self.filter.to_lowercase();
                let matches: Vec<String> = text
                    .families()
                    .iter()
                    .filter(|f| f.to_lowercase().contains(&wanted))
                    .cloned()
                    .collect();
                for family in matches {
                    let row = ui.add_sized(
                        vec2(ui.available_width(), 24.0),
                        egui::Button::selectable(family == current, "").truncate(),
                    );
                    if ui.is_rect_visible(row.rect) {
                        self.paint_row(ui, row.rect, &family, text);
                    }
                    if row.clicked() {
                        picked = Some(family);
                        ui.close();
                    }
                }
            });
        (combo.response, picked)
    }

    /// The name in the app's own letters, so that any font can be read, and a
    /// sample in the font itself.
    fn paint_row(&mut self, ui: &egui::Ui, row: Rect, family: &str, text: &mut TextEngine) {
        let ppp = ui.ctx().pixels_per_point();
        let sample = self.samples.entry(family.to_string()).or_insert_with(|| {
            sample(text, family, 15.0 * ppp).map(|image| {
                ui.ctx()
                    .load_texture(format!("font-{family}"), image, TextureOptions::LINEAR)
            })
        });
        let mut right = row.right() - 6.0;
        if let Some(texture) = sample {
            let size = texture.resolution();
            let size = vec2(size[0] as f32, size[1] as f32) / ppp;
            let at = Rect::from_min_size(pos2(right - size.x, row.center().y - size.y / 2.0), size);
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(texture.id(), at, whole, Color32::WHITE);
            right = at.left() - 8.0;
        }
        let name = Rect::from_min_max(row.min, pos2(right, row.bottom()));
        ui.painter_at(name).text(
            pos2(row.left() + 6.0, row.center().y),
            egui::Align2::LEFT_CENTER,
            family,
            egui::TextStyle::Button.resolve(ui.style()),
            theme::TEXT,
        );
    }
}

/// `SAMPLE` set in `family` at `size` pixels, or nothing if it draws nothing.
fn sample(text: &mut TextEngine, family: &str, size: f32) -> Option<egui::ColorImage> {
    let props = Props {
        text: SAMPLE.into(),
        font_family: family.to_string(),
        ..Props::default()
    };
    let path = text.path(&props, size, 10_000.0)?;
    let bounds = path.bounds();
    // Some fonts are drawn far wider than their size suggests.
    let w = (bounds.right().ceil() + 1.0).clamp(1.0, size * 8.0) as u32;
    let h = (size * 1.5).ceil() as u32;
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    let mut paint = tiny_skia::Paint::default();
    let color = theme::TEXT;
    paint.set_color_rgba8(color.r(), color.g(), color.b(), 255);
    pixmap.fill_path(
        &path,
        &paint,
        tiny_skia::FillRule::Winding,
        tiny_skia::Transform::from_translate(0.0, size * 0.12),
        None,
    );
    Some(egui::ColorImage::from_rgba_premultiplied(
        [w as usize, h as usize],
        pixmap.data(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_bundled_font_has_its_own_sample() {
        let mut text = TextEngine::bundled_only();
        let families = text.families().to_vec();
        let samples: Vec<_> = families
            .iter()
            .map(|f| sample(&mut text, f, 30.0).expect("a sample"))
            .collect();
        assert!(samples.len() > 1);
        assert!(samples.iter().all(|s| s.pixels().iter().any(|p| p.a() > 0)));
        assert_ne!(samples[0].pixels(), samples[1].pixels());
    }
}
