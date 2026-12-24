//! Colours and sizes from the interface spec.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke};

pub const CANVAS: Color32 = Color32::from_rgb(0x1E, 0x1F, 0x22);
pub const PANEL: Color32 = Color32::from_rgb(0x2B, 0x2D, 0x31);
pub const FIELD: Color32 = Color32::from_rgb(0x1E, 0x1F, 0x22);
pub const BORDER: Color32 = Color32::from_rgb(0x3A, 0x3D, 0x42);
pub const ROW_ACTIVE: Color32 = Color32::from_rgb(0x3A, 0x3D, 0x44);
pub const TEXT: Color32 = Color32::from_rgb(0xE6, 0xE7, 0xEA);
pub const DIM: Color32 = Color32::from_rgb(0x9A, 0x9D, 0xA5);
pub const SHARED: Color32 = Color32::from_rgb(0x4C, 0x8D, 0xFF);
pub const LOCAL: Color32 = Color32::from_rgb(0xFF, 0x9F, 0x43);
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);
pub const SELECTED_ALL: Color32 = Color32::from_rgb(0x2C, 0x42, 0x66);
pub const SELECTED_THIS: Color32 = Color32::from_rgb(0x4A, 0x3A, 0x2A);
pub const GUIDE: Color32 = Color32::from_rgb(0xFF, 0x4F, 0xA3);

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for (name, data) in [
        (
            "inter",
            include_bytes!("../../../assets/fonts/Inter-Regular.ttf").as_slice(),
        ),
        (
            "inter-semibold",
            include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf").as_slice(),
        ),
    ] {
        fonts.font_data.insert(
            name.into(),
            std::sync::Arc::new(FontData::from_static(data)),
        );
    }
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "inter".into());
    // Headings use the semibold face, with the same fallbacks.
    let mut strong = fonts.families[&FontFamily::Proportional].clone();
    strong.insert(0, "inter-semibold".into());
    fonts
        .families
        .insert(FontFamily::Name("semibold".into()), strong);
    crate::language_fonts::add(&mut fonts);
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.extreme_bg_color = FIELD;
        v.text_edit_bg_color = Some(FIELD);
        v.selection.bg_fill = SHARED.linear_multiply(0.45);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(5);
            w.fg_stroke.color = TEXT;
        }
        v.widgets.inactive.bg_fill = FIELD;
        v.widgets.inactive.weak_bg_fill = FIELD;
        v.widgets.hovered.bg_fill = ROW_ACTIVE;
        v.widgets.hovered.weak_bg_fill = ROW_ACTIVE;
        v.widgets.active.bg_fill = ROW_ACTIVE;
        v.widgets.active.weak_bg_fill = ROW_ACTIVE;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        style.spacing.interact_size.y = 24.0;
        for (text_style, size) in [
            (egui::TextStyle::Body, 12.5),
            (egui::TextStyle::Button, 12.5),
            (egui::TextStyle::Small, 11.0),
            (egui::TextStyle::Monospace, 12.0),
            (egui::TextStyle::Heading, 14.0),
        ] {
            if let Some(font) = style.text_styles.get_mut(&text_style) {
                font.size = size;
            }
        }
        style.interaction.selectable_labels = false;
    });
    // Ctrl +/- zooms the canvas, not the interface.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
}

pub fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name("semibold".into()))
}
