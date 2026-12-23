/// Common sizes offered when adding a format: (name, width, height).
pub const PRESETS: &[(&str, u32, u32)] = &[
    ("Feed 4:5", 1080, 1350),
    ("Square 1:1", 1080, 1080),
    ("Story 9:16", 1080, 1920),
    ("Landscape 1.91:1", 1200, 628),
    ("YouTube thumbnail", 1280, 720),
    ("X post 16:9", 1600, 900),
    ("Pinterest 2:3", 1000, 1500),
    ("LinkedIn banner", 1584, 396),
];

/// Space covered by the app interface at the top and bottom of a story, as
/// fractions of the height. Only vertical 9:16 formats have it.
pub fn story_safe_area(width: u32, height: u32) -> Option<(f32, f32)> {
    let ratio = height as f32 / width.max(1) as f32;
    (ratio > 1.7).then_some((0.13, 0.18))
}
