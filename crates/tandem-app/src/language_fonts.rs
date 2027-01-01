//! Fonts for the interface languages that the main typeface does not cover.

use std::sync::Arc;

use eframe::egui::{FontData, FontDefinitions};

/// Noto Sans and, for Arabic and Urdu, Vazirmatn, which draws each letter as one
/// glyph as egui's text cursors expect (all SIL OFL). The Chinese one is cut down to the
/// characters of GB 2312, which covers everyday simplified Chinese.
const FALLBACKS: [(&str, &[u8]); 4] = [
    (
        "noto-devanagari",
        include_bytes!("../../../assets/fonts/NotoSansDevanagari-Regular.ttf"),
    ),
    (
        "noto-bengali",
        include_bytes!("../../../assets/fonts/NotoSansBengali-Regular.ttf"),
    ),
    (
        "vazirmatn",
        include_bytes!("../../../assets/fonts/Vazirmatn-Regular.ttf"),
    ),
    (
        "noto-sc",
        include_bytes!("../../../assets/fonts/NotoSansSC-Subset.ttf"),
    ),
];

/// Puts them after every family's own fonts, so that they are only used for
/// what those cannot draw. All are always loaded: the language menu names each
/// language in its own script, and layer names can be in any of them.
pub fn add(fonts: &mut FontDefinitions) {
    for (name, data) in FALLBACKS {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(data)));
        for family in fonts.families.values_mut() {
            family.push(name.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, FontId};
    use tandem_i18n::Lang;

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        ctx
    }

    #[test]
    fn every_translation_can_be_drawn() {
        let ctx = context();
        for lang in Lang::ALL {
            let texts = lang.texts().values().map(String::as_str);
            for text in texts.chain([lang.name()]) {
                let font = FontId::proportional(12.0);
                let missing: String = ctx.fonts_mut(|f| {
                    text.chars()
                        .filter(|c| !c.is_control() && !f.has_glyph(&font, *c))
                        .collect()
                });
                assert!(
                    missing.is_empty(),
                    "{}: {missing:?} in {text:?}",
                    lang.code()
                );
            }
        }
    }

    /// A sign no bundled font has is drawn from the computer's fonts, which on
    /// Windows can mean a coloured emoji.
    #[test]
    fn every_sign_the_interface_writes_is_in_a_bundled_font() {
        let ctx = context();
        let font = FontId::proportional(12.0);
        let missing: String = "\u{2022}\u{2026}\u{203A}\u{2190}\u{2192}\u{2212}\u{25CF}\u{2714}\u{2716}\u{27F2}\u{27F3}"
            .chars()
            .filter(|c| ctx.fonts_mut(|f| !f.has_glyph(&font, *c)))
            .collect();
        assert_eq!(missing, "");
    }

    #[test]
    fn arabic_reads_from_the_right_and_keeps_latin_words_whole() {
        let ctx = context();
        // "حفظ PNG 10" : the Arabic word first, then a Latin one and a number.
        let text = "\u{62D}\u{641}\u{638} PNG 10";
        let galley = ctx.fonts_mut(|f| {
            f.layout_no_wrap(
                text.into(),
                FontId::proportional(12.0),
                egui::Color32::WHITE,
            )
        });
        let x = |chr: char| {
            let glyphs = &galley.rows[0].glyphs;
            glyphs
                .iter()
                .find(|g| g.chr == chr)
                .map(|g| g.pos.x)
                .unwrap()
        };
        assert_eq!(galley.rows[0].glyphs.len(), text.chars().count());
        // Reading from the right: the first letter is rightmost.
        assert!(x('\u{62D}') > x('\u{641}') && x('\u{641}') > x('\u{638}'));
        // "PNG 10" is to its left, itself from left to right.
        assert!(x('P') < x('N') && x('N') < x('G') && x('G') < x('1'));
        assert!(x('1') < x('0') && x('0') < x('\u{638}'));
    }

    /// Names that other crates hold and the app translates as it draws them. The
    /// check in `tandem-i18n` reads only the app's source, so it cannot see these.
    #[test]
    fn every_name_from_the_other_crates_is_translated() {
        let mut names = Vec::new();
        for tool in tandem_core::raster_tools::catalog() {
            names.extend([tool.label, tool.category]);
            names.extend(tool.params.iter().map(|p| p.label));
        }
        for info in tandem_templates::Library::new().list() {
            names.extend([info.title, info.about]);
        }
        names.extend(tandem_core::presets::PRESETS.iter().map(|p| p.0));
        names.extend(
            tandem_core::raster_tools::BlendMode::ALL
                .iter()
                .map(|mode| mode.label()),
        );
        for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::English) {
            let missing: Vec<_> = names
                .iter()
                .filter(|n| !lang.texts().contains_key(**n))
                .collect();
            assert!(missing.is_empty(), "{}: {missing:?}", lang.code());
        }
    }
}
