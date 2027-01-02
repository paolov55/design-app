use layout_adapt::{Insets, presets};
use tandem_i18n::{Lang, noop};

/// Common sizes offered when adding a format: (name, width, height).
pub const PRESETS: &[(&str, u32, u32)] = &[
    (noop("Feed"), 1080, 1350),
    (noop("Story"), 1080, 1920),
    (noop("Square"), 1080, 1080),
    (noop("Tall post"), 1080, 1440),
    (noop("Widescreen"), 1920, 1080),
    (noop("Link preview"), 1200, 628),
    (noop("Video thumbnail"), 1280, 720),
    (noop("Story ad"), 1080, 1920),
    (noop("TikTok"), 1080, 1920),
    (noop("WhatsApp status"), 1080, 1920),
    (noop("Facebook post"), 1200, 630),
    (noop("Facebook cover"), 851, 315),
    (noop("LinkedIn post"), 1200, 627),
    (noop("LinkedIn cover"), 1584, 396),
    (noop("X post"), 1200, 675),
    (noop("X header"), 1500, 500),
    (noop("Pinterest pin"), 1000, 1500),
    (noop("YouTube banner"), 2560, 1440),
];

/// The parts of a format that automatic layout keeps text and logos out of.
/// Presets with their own platform margins are recognised by name and size;
/// other vertical formats get the story margins that the canvas draws.
pub fn safe_insets(name: &str, width: u32, height: u32) -> Insets {
    // A format is named in the language it was made in.
    let is = |english: &str| Lang::ALL.iter().any(|l| l.translate(english) == name);
    let preset = if is("Story ad") {
        Some(presets::meta_story_ad())
    } else if is("TikTok") {
        Some(presets::tiktok())
    } else if is("Facebook cover") {
        Some(presets::facebook_cover())
    } else if is("YouTube banner") {
        Some(presets::youtube_banner())
    } else {
        None
    };
    if let Some(p) = preset
        && (p.width, p.height) == (width as f32, height as f32)
    {
        return p.safe;
    }
    match story_safe_area(width, height) {
        Some((top, bottom)) => {
            let side = 0.06 * width as f32;
            Insets::new(top * height as f32, side, bottom * height as f32, side)
        }
        None => Insets::ZERO,
    }
}

/// Space covered by the social app's own interface at the top and bottom of a
/// story, as fractions of the height. Only vertical 9:16 formats have it.
pub fn story_safe_area(width: u32, height: u32) -> Option<(f32, f32)> {
    let ratio = height as f32 / width.max(1) as f32;
    (ratio > 1.7).then_some((0.14, 0.20))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_sizes_match_the_layout_presets() {
        let known = layout_adapt::presets::all();
        for (name, w, h) in PRESETS {
            // "Widescreen" and friends go by other names over there.
            assert!(
                known
                    .iter()
                    .any(|p| (p.width - *w as f32).abs() <= 3.0
                        && (p.height - *h as f32).abs() <= 3.0),
                "{name} {w}x{h}"
            );
        }
    }

    #[test]
    fn vertical_formats_keep_copy_clear_of_the_app_controls() {
        assert_eq!(safe_insets("Feed", 1080, 1350), Insets::ZERO);
        assert!(safe_insets("Story", 1080, 1920).bottom > 300.0);
        assert!(safe_insets("TikTok", 1080, 1920).bottom > 600.0);
        let cover = safe_insets("Facebook cover", 851, 315);
        let translated = Lang::Portuguese.translate("Facebook cover");
        assert_ne!(translated, "Facebook cover");
        assert_eq!(safe_insets(translated, 851, 315), cover);
    }
}
