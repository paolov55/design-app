//! Text layout and glyph outlines.

use std::sync::Arc;

use cosmic_text::{
    Align, Attrs, Buffer, CacheKeyFlags, Command, Family, FeatureTag, FontFeatures, FontSystem,
    Metrics, Shaping, Style, SwashCache, Weight, fontdb,
};
use tiny_skia::{Path, PathBuilder};

use vector_tools::effects::warp;

use crate::props::{Props, TextAlign, WarpStyle};

mod caret;
mod pieces;
pub use caret::{CaretLine, line_of, offset_at};
pub use pieces::{FAKE_ITALIC_DEGREES, FontFile, FontId, TextPiece};

/// Bundled with the app, so designs look the same on Windows and macOS.
pub const DEFAULT_FAMILY: &str = "Poppins";

const BUNDLED: [&[u8]; 13] = [
    include_bytes!("../../../assets/fonts/Poppins-Regular.ttf"),
    include_bytes!("../../../assets/fonts/Poppins-Bold.ttf"),
    include_bytes!("../../../assets/fonts/Poppins-Italic.ttf"),
    include_bytes!("../../../assets/fonts/Poppins-BoldItalic.ttf"),
    include_bytes!("../../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../../../assets/fonts/Inter-Italic.ttf"),
    include_bytes!("../../../assets/fonts/Inter-BoldItalic.ttf"),
    include_bytes!("../../../assets/fonts/Poppins-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/Anton-Regular.ttf"),
    include_bytes!("../../../assets/fonts/DMSerifDisplay-Regular.ttf"),
    include_bytes!("../../../assets/fonts/DMSerifDisplay-Italic.ttf"),
];

pub struct TextEngine {
    fonts: FontSystem,
    swash: SwashCache,
    families: Vec<String>,
}

fn bundled() -> impl Iterator<Item = fontdb::Source> {
    BUNDLED
        .into_iter()
        .map(|data| fontdb::Source::Binary(Arc::new(data)))
}

impl TextEngine {
    /// Bundled fonts plus the fonts installed on this computer.
    pub fn new() -> Self {
        Self::from_font_system(FontSystem::new_with_fonts(bundled()))
    }

    /// Bundled fonts only, so tests do not depend on the machine.
    pub fn bundled_only() -> Self {
        let mut db = fontdb::Database::new();
        for source in bundled() {
            db.load_font_source(source);
        }
        Self::from_font_system(FontSystem::new_with_locale_and_db("en-US".into(), db))
    }

    fn from_font_system(fonts: FontSystem) -> Self {
        let mut families: Vec<String> = fonts
            .db()
            .faces()
            .filter_map(|f| f.families.first().map(|(name, _)| name.clone()))
            .collect();
        families.sort_by_key(|f| f.to_lowercase());
        families.dedup();
        TextEngine {
            fonts,
            swash: SwashCache::new(),
            families,
        }
    }

    pub fn families(&self) -> &[String] {
        &self.families
    }

    fn layout(&mut self, props: &Props, size: f32, width: f32) -> Buffer {
        let size = size.clamp(1.0, 4000.0);
        let line = (size * props.line_height.clamp(0.5, 4.0)).max(1.0);
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(size, line));
        buffer.set_size(Some(width.max(1.0)), None);
        let attrs = Attrs::new()
            .family(Family::Name(&props.font_family))
            .weight(if props.bold {
                Weight::BOLD
            } else {
                Weight::NORMAL
            })
            .style(if props.italic {
                Style::Italic
            } else {
                Style::Normal
            })
            // Hinting would make outlines change shape with the zoom level.
            .cache_key_flags(CacheKeyFlags::DISABLE_HINTING);
        let tracking = props.tracking.clamp(-500.0, 2000.0);
        let attrs = if tracking == 0.0 {
            attrs
        } else {
            // Spaced letters must not be joined into one shape.
            let mut features = FontFeatures::new();
            features
                .disable(FeatureTag::STANDARD_LIGATURES)
                .disable(FeatureTag::CONTEXTUAL_LIGATURES);
            attrs
                .letter_spacing(tracking / 1000.0)
                .font_features(features)
        };
        let align = match props.align {
            TextAlign::Left => Align::Left,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::Right,
        };
        buffer.set_text(&props.text, &attrs, Shaping::Advanced, Some(align));
        buffer.shape_until_scroll(&mut self.fonts, false);
        buffer
    }

    /// Height of the wrapped text. `size` is the font size in pixels.
    pub fn height(&mut self, props: &Props, size: f32, width: f32) -> f32 {
        let buffer = self.layout(props, size, width);
        let line = buffer.metrics().line_height;
        let lines = buffer.layout_runs().count().max(1);
        lines as f32 * line
    }

    /// The text as one line of separate glyphs: each one's advance width and
    /// its outline from the left end of its baseline.
    pub fn glyphs(&mut self, props: &Props, size: f32) -> Vec<(f32, Option<Path>)> {
        let mut line = props.clone();
        line.text = props.text.replace(['\r', '\n'], " ");
        line.align = TextAlign::Left;
        let buffer = self.layout(&line, size, 1.0e6);
        let mut glyphs = Vec::new();
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
                let x = glyph.font_size * glyph.x_offset;
                let y = glyph.y - glyph.font_size * glyph.y_offset;
                let mut path = PathBuilder::new();
                if let Some(commands) = self.swash.get_outline_commands(&mut self.fonts, key) {
                    add_outline(&mut path, commands, x, y);
                }
                glyphs.push((glyph.w, path.finish()));
            }
        }
        glyphs
    }

    /// Outline of the text, warped if the layer asks, relative to the top left
    /// corner of its box.
    pub fn path(&mut self, props: &Props, size: f32, width: f32) -> Option<Path> {
        let buffer = self.layout(props, size, width);
        let mut path = PathBuilder::new();
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
                let x = glyph.x + glyph.font_size * glyph.x_offset;
                let y = run.line_y + glyph.y - glyph.font_size * glyph.y_offset;
                let Some(commands) = self.swash.get_outline_commands(&mut self.fonts, key) else {
                    continue;
                };
                add_outline(&mut path, commands, x, y);
            }
        }
        let path = path.finish()?;
        if !props.is_warped() {
            return Some(path);
        }
        let straight = crate::textpath::editable(&path);
        let WarpStyle { shape, bend } = props.warp;
        crate::render::skia_path(&warp(&straight, shape, f64::from(bend)))
    }
}

/// Adds a glyph outline with its origin at `x`, `y`.
fn add_outline(path: &mut PathBuilder, commands: &[Command], x: f32, y: f32) {
    // Font outlines point up, the canvas points down.
    for command in commands {
        match *command {
            Command::MoveTo(p) => path.move_to(x + p.x, y - p.y),
            Command::LineTo(p) => path.line_to(x + p.x, y - p.y),
            Command::QuadTo(c, p) => path.quad_to(x + c.x, y - c.y, x + p.x, y - p.y),
            Command::CurveTo(a, b, p) => {
                path.cubic_to(x + a.x, y - a.y, x + b.x, y - b.y, x + p.x, y - p.y)
            }
            Command::Close => path.close(),
        }
    }
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}
