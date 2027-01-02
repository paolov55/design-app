//! Colours and sizes from the interface spec.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke};

pub const CANVAS: Color32 = Color32::from_rgb(0x15, 0x17, 0x19);
pub const PANEL: Color32 = Color32::from_rgb(0x1C, 0x1F, 0x22);
pub const FIELD: Color32 = Color32::from_rgb(0x15, 0x17, 0x19);
/// Lines between panels: white at 8% over `PANEL`.
pub const BORDER: Color32 = Color32::from_rgb(0x2D, 0x30, 0x33);
/// The outline of a button or field: white at 14% over `PANEL`.
pub const OUTLINE: Color32 = Color32::from_rgb(0x3A, 0x3D, 0x40);
pub const ROW_ACTIVE: Color32 = Color32::from_rgb(0x2B, 0x30, 0x36);
pub const TEXT: Color32 = Color32::from_rgb(0xF5, 0xF6, 0xF7);
/// Text and icons that are there to be used but not to stand out.
pub const SOFT: Color32 = Color32::from_rgb(0xC9, 0xCE, 0xD3);
pub const DIM: Color32 = Color32::from_rgb(0xA3, 0xAA, 0xB1);
/// Kinwell teal: an edit reaches every format.
pub const SHARED: Color32 = Color32::from_rgb(0x08, 0xB8, 0xBF);
/// Kinwell orange: an edit stays in one format.
pub const LOCAL: Color32 = Color32::from_rgb(0xF2, 0x8A, 0x38);
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x15, 0x17, 0x19);
pub const SELECTED_ALL: Color32 = Color32::from_rgb(0x17, 0x3A, 0x3D);
pub const SELECTED_THIS: Color32 = Color32::from_rgb(0x40, 0x30, 0x24);
pub const GUIDE: Color32 = Color32::from_rgb(0xFF, 0x4F, 0xA3);
/// What went wrong, in a red that stays readable on the panels.
pub const ERROR: Color32 = Color32::from_rgb(0xFF, 0x7B, 0x72);

/// Urbanist for the interface and JetBrains Mono for figures. Inter stays
/// behind both for the letters they lack, such as Cyrillic and Greek.
fn fonts() -> FontDefinitions {
    macro_rules! font {
        ($file:literal) => {
            include_bytes!(concat!("../../../assets/fonts/", $file)).as_slice()
        };
    }
    let mut fonts = FontDefinitions::default();
    for (name, data) in [
        ("urbanist", font!("Urbanist-Medium.ttf")),
        ("urbanist-bold", font!("Urbanist-Bold.ttf")),
        ("jetbrains-mono", font!("JetBrainsMono-Regular.ttf")),
        ("inter", font!("Inter-Regular.ttf")),
        ("inter-semibold", font!("Inter-SemiBold.ttf")),
    ] {
        fonts.font_data.insert(
            name.into(),
            std::sync::Arc::new(FontData::from_static(data)),
        );
    }
    let fallbacks = fonts.families[&FontFamily::Proportional].clone();
    let family = |first: &[&str]| -> Vec<String> {
        let first = first.iter().map(|name| name.to_string());
        first.chain(fallbacks.iter().cloned()).collect()
    };
    let proportional = family(&["urbanist", "inter"]);
    let semibold = family(&["urbanist-bold", "inter-semibold"]);
    fonts
        .families
        .insert(FontFamily::Proportional, proportional);
    fonts
        .families
        .insert(FontFamily::Name("semibold".into()), semibold);
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .insert(0, "jetbrains-mono".into());
    crate::language_fonts::add(&mut fonts);
    fonts
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, OUTLINE);
        v.window_corner_radius = CornerRadius::same(16);
        v.menu_corner_radius = CornerRadius::same(12);
        v.extreme_bg_color = FIELD;
        v.text_edit_bg_color = Some(FIELD);
        v.selection.bg_fill = SHARED.linear_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.hyperlink_color = SHARED;
        v.error_fg_color = ERROR;
        v.warn_fg_color = LOCAL;
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(9);
            w.fg_stroke.color = TEXT;
        }
        v.widgets.inactive.bg_fill = OUTLINE;
        v.widgets.inactive.weak_bg_fill = ROW_ACTIVE;
        for w in [&mut v.widgets.hovered, &mut v.widgets.active] {
            w.bg_fill = OUTLINE;
            w.weak_bg_fill = OUTLINE;
            w.bg_stroke = Stroke::new(1.0, OUTLINE);
        }
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(9.0, 4.0);
        style.spacing.interact_size.y = 24.0;
        for (text_style, size) in [
            (egui::TextStyle::Body, 13.0),
            (egui::TextStyle::Button, 13.0),
            (egui::TextStyle::Small, 11.5),
            (egui::TextStyle::Monospace, 12.0),
        ] {
            if let Some(font) = style.text_styles.get_mut(&text_style) {
                font.size = size;
            }
        }
        // Headings, window titles among them, are bold as in the dialogs.
        style
            .text_styles
            .insert(egui::TextStyle::Heading, semibold(16.0));
        style.interaction.selectable_labels = false;
    });
    // Ctrl +/- zooms the canvas, not the interface.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
}

/// A small cross that closes or removes something, still big enough to hit.
pub fn cross() -> egui::Button<'static> {
    egui::Button::new("✖")
        .small()
        .min_size(egui::vec2(24.0, 24.0))
}

pub fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name("semibold".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(c: Color32) -> f32 {
        let linear = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    }

    /// WCAG's ratio between two colours, from 1 to 21.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn words_stand_out_from_what_is_behind_them() {
        let backs = [
            CANVAS,
            PANEL,
            FIELD,
            ROW_ACTIVE,
            SELECTED_ALL,
            SELECTED_THIS,
        ];
        for ink in [TEXT, SOFT, DIM, SHARED, LOCAL, ERROR] {
            for back in backs {
                assert!(contrast(ink, back) >= 4.5, "{ink:?} on {back:?}");
            }
        }
        for fill in [SHARED, LOCAL, TEXT] {
            assert!(contrast(ON_ACCENT, fill) >= 4.5, "on {fill:?}");
        }
    }
}
