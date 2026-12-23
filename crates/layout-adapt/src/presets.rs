//! Common social formats.
//!
//! Sizes and safe areas were checked on 2026-12-23 against third-party guides
//! that summarise the platforms' documentation; the platforms change them often.
//! Sources are listed in the README. An inset of zero means the platform does not
//! cover the image with UI.

use crate::geom::Insets;
use crate::model::Format;

macro_rules! presets {
    ($($(#[$doc:meta])* $fn_name:ident => ($id:literal, $name:literal, $w:literal, $h:literal, $t:expr, $r:expr, $b:expr, $l:expr);)*) => {
        $(
            $(#[$doc])*
            pub fn $fn_name() -> Format {
                Format::new($id, $name, $w as f32, $h as f32).with_safe(Insets::new($t, $r, $b, $l))
            }
        )*
        /// Every preset, in menu order.
        pub fn all() -> Vec<Format> {
            vec![$($fn_name()),*]
        }
    };
}

presets! {
    instagram_post => ("instagram-post", "Instagram Post 4:5", 1080, 1350, 0.0, 0.0, 0.0, 0.0);
    /// Matches the 3:4 profile grid.
    instagram_post_tall => ("instagram-post-3x4", "Instagram Post 3:4", 1080, 1440, 0.0, 0.0, 0.0, 0.0);
    instagram_square => ("instagram-square", "Instagram Square", 1080, 1080, 0.0, 0.0, 0.0, 0.0);
    instagram_landscape => ("instagram-landscape", "Instagram Landscape", 1080, 566, 0.0, 0.0, 0.0, 0.0);
    /// Organic story: header on top, reply bar at the bottom.
    instagram_story => ("instagram-story", "Instagram Story", 1080, 1920, 250.0, 65.0, 340.0, 65.0);
    /// Also Reels. Meta asks for 14% top, 35% bottom and 6% on each side.
    meta_story_ad => ("meta-story-ad", "Meta Story / Reels Ad", 1080, 1920, 269.0, 65.0, 672.0, 65.0);
    /// The right inset covers the column of action buttons.
    tiktok => ("tiktok", "TikTok", 1080, 1920, 240.0, 180.0, 660.0, 120.0);
    whatsapp_status => ("whatsapp-status", "WhatsApp Status", 1080, 1920, 250.0, 65.0, 340.0, 65.0);
    facebook_post => ("facebook-post", "Facebook Post", 1200, 630, 0.0, 0.0, 0.0, 0.0);
    /// Mobile crops the sides, leaving about 640 px in the middle.
    facebook_cover => ("facebook-cover", "Facebook Cover", 851, 315, 0.0, 105.0, 0.0, 105.0);
    linkedin_post => ("linkedin-post", "LinkedIn Post", 1200, 627, 0.0, 0.0, 0.0, 0.0);
    linkedin_cover => ("linkedin-cover", "LinkedIn Cover", 1584, 396, 0.0, 0.0, 0.0, 0.0);
    x_post => ("x-post", "X Post", 1200, 675, 0.0, 0.0, 0.0, 0.0);
    x_header => ("x-header", "X Header", 1500, 500, 0.0, 0.0, 0.0, 0.0);
    threads_post => ("threads-post", "Threads Post", 1080, 1350, 0.0, 0.0, 0.0, 0.0);
    pinterest_pin => ("pinterest-pin", "Pinterest Pin", 1000, 1500, 0.0, 0.0, 0.0, 0.0);
    youtube_thumbnail => ("youtube-thumbnail", "YouTube Thumbnail", 1280, 720, 0.0, 0.0, 0.0, 0.0);
    /// Only the central 1546 x 423 is visible on every device.
    youtube_banner => ("youtube-banner", "YouTube Banner", 2560, 1440, 508.5, 507.0, 508.5, 507.0);
    presentation => ("presentation-16x9", "Presentation 16:9", 1920, 1080, 0.0, 0.0, 0.0, 0.0);
}

pub fn by_id(id: &str) -> Option<Format> {
    all().into_iter().find(|f| f.id == id)
}
