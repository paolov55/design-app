/// Common sizes offered when adding a format: (name, width, height).
pub const PRESETS: &[(&str, u32, u32)] = &[
    ("Feed", 1080, 1350),
    ("Story", 1080, 1920),
    ("Square", 1080, 1080),
    ("Tall post", 1080, 1440),
    ("Widescreen", 1920, 1080),
    ("Link preview", 1200, 628),
    ("Video thumbnail", 1280, 720),
];

/// Space covered by the social app's own interface at the top and bottom of a
/// story, as fractions of the height. Only vertical 9:16 formats have it.
pub fn story_safe_area(width: u32, height: u32) -> Option<(f32, f32)> {
    let ratio = height as f32 / width.max(1) as f32;
    (ratio > 1.7).then_some((0.14, 0.20))
}
