//! Text layout and glyph outlines.

use std::sync::Arc;

use cosmic_text::{
    Align, Attrs, Buffer, CacheKeyFlags, Command, Family, FeatureTag, FontFeatures, FontSystem,
    LayoutGlyph, LayoutRun, Metrics, Shaping, Style, SwashCache, Weight, fontdb,
};
use tiny_skia::{Path, PathBuilder, PathSegment, Point};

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
        if let Some(weight) = self.nearest_weight(&buffer, &props.font_family, &attrs) {
            let attrs = attrs.weight(weight);
            buffer.set_text(&props.text, &attrs, Shaping::Advanced, Some(align));
            buffer.shape_until_scroll(&mut self.fonts, false);
        }
        buffer
    }

    /// The weight to ask for instead when `family` has no face of the weight
    /// wanted, which would otherwise set the text in another font altogether.
    /// Nothing if `buffer` already uses the family or it is not installed. An
    /// italic that is missing needs no help: the font is slanted instead.
    fn nearest_weight(&self, buffer: &Buffer, family: &str, wanted: &Attrs) -> Option<Weight> {
        let db = self.fonts.db();
        let of_family =
            |face: &fontdb::FaceInfo| face.families.iter().any(|(name, _)| name == family);
        let mut glyphs = buffer.layout_runs().flat_map(|run| run.glyphs);
        if glyphs.any(|g| db.face(g.font_id).is_some_and(of_family)) {
            return None;
        }
        db.faces()
            .filter(|face| of_family(face))
            .min_by_key(|face| {
                (
                    face.style != wanted.style,
                    face.weight.0.abs_diff(wanted.weight.0),
                )
            })
            .map(|face| face.weight)
    }

    /// Height of the wrapped text. `size` is the font size in pixels.
    pub fn height(&mut self, props: &Props, size: f32, width: f32) -> f32 {
        let buffer = self.layout(props, size, width);
        let line = buffer.metrics().line_height;
        let lines = buffer.layout_runs().count().max(1);
        lines as f32 * line
    }

    /// Adds the underline and strikethrough of one laid out line, from its
    /// first visible letter to its last, placed as the font asks.
    fn decorations(&mut self, run: &LayoutRun<'_>, props: &Props, bars: &mut Vec<Bar>) {
        let visible = |g: &&LayoutGlyph| {
            run.text
                .get(g.start..g.end)
                .is_some_and(|t| !t.trim().is_empty())
        };
        let Some(first) = run.glyphs.iter().find(visible) else {
            return;
        };
        let left = run.glyphs.iter().filter(visible).map(|g| g.x);
        let right = run.glyphs.iter().filter(visible).map(|g| g.x + g.w);
        let left = left.fold(f32::INFINITY, f32::min);
        let width = right.fold(f32::NEG_INFINITY, f32::max) - left;
        let size = first.font_size;
        let font = self.fonts.get_font(first.font_id, first.font_weight);
        let metrics = font.as_ref().map(|f| f.metrics());
        let scale = metrics.map_or(0.0, |m| size / f32::from(m.units_per_em.max(1)));
        let mut add = |wanted: bool, line: Option<(f32, f32)>, fallback: f32| {
            if !wanted || width <= 0.0 {
                return;
            }
            // The offset is from the baseline up to the top of the line.
            let (offset, height) = line
                .filter(|(_, thickness)| *thickness > 0.0)
                .map_or((fallback * size, size / 16.0), |(offset, thickness)| {
                    (offset * scale, thickness * scale)
                });
            bars.push(Bar {
                x: left,
                top: run.line_y - offset,
                width,
                height: height.max(1.0),
            });
        };
        let under = metrics
            .and_then(|m| m.underline)
            .map(|d| (d.offset, d.thickness));
        let through = metrics
            .and_then(|m| m.strikeout)
            .map(|d| (d.offset, d.thickness));
        add(props.underline, under, -0.1);
        add(props.strikethrough, through, 0.3);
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
        let mut lines = Vec::new();
        if props.underline || props.strikethrough {
            for run in buffer.layout_runs() {
                self.decorations(&run, props, &mut lines);
            }
        }
        if !lines.is_empty() {
            // Wound like the letters, so that where the two cross stays filled.
            let letters = path.finish();
            let backwards = letters.as_ref().is_some_and(|p| turning(p) < 0.0);
            path = letters.map_or_else(PathBuilder::new, |letters| {
                let mut builder = PathBuilder::new();
                builder.push_path(&letters);
                builder
            });
            for line in lines {
                line.add_to(&mut path, backwards);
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

/// An underline or strikethrough.
struct Bar {
    x: f32,
    top: f32,
    width: f32,
    height: f32,
}

impl Bar {
    /// Points along the long sides, so that warped text bends its lines too.
    fn add_to(&self, path: &mut PathBuilder, backwards: bool) {
        let steps = (self.width / (self.height * 4.0).max(4.0))
            .ceil()
            .clamp(1.0, 64.0);
        let at = |i: f32| self.x + self.width * i / steps;
        let bottom = self.top + self.height;
        let along = (0..=steps as u32).map(|i| (at(i as f32), self.top));
        let back = (0..=steps as u32).rev().map(|i| (at(i as f32), bottom));
        let mut points: Vec<_> = along.chain(back).collect();
        if backwards {
            points.reverse();
        }
        let mut points = points.into_iter();
        if let Some((x, y)) = points.next() {
            path.move_to(x, y);
            points.for_each(|(x, y)| path.line_to(x, y));
            path.close();
        }
    }
}

/// Which way a path's contours mostly run: the sign of the area they enclose,
/// taken through their control points.
fn turning(path: &Path) -> f32 {
    let mut area = 0.0;
    let (mut start, mut at) = (Point::zero(), Point::zero());
    let cross = |a: Point, b: Point| a.x * b.y - b.x * a.y;
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => (start, at) = (p, p),
            PathSegment::LineTo(p) => {
                area += cross(at, p);
                at = p;
            }
            PathSegment::QuadTo(c, p) => {
                area += cross(at, c) + cross(c, p);
                at = p;
            }
            PathSegment::CubicTo(a, b, p) => {
                area += cross(at, a) + cross(a, b) + cross(b, p);
                at = p;
            }
            PathSegment::Close => {
                area += cross(at, start);
                at = start;
            }
        }
    }
    area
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_run_under_and_through_the_letters_and_fill_where_they_cross() {
        let mut engine = TextEngine::bundled_only();
        // Poppins outlines and Anton's wind the same way or not; both must fill.
        for family in ["Poppins", "Inter", "Anton"] {
            let props = Props {
                text: "I   I    ".into(),
                font_family: family.into(),
                ..Props::default()
            };
            let mut ink = |underline, strikethrough| {
                let props = Props {
                    underline,
                    strikethrough,
                    ..props.clone()
                };
                let path = engine.path(&props, 100.0, 4000.0).expect("outlines");
                let mut pixels = tiny_skia::Pixmap::new(400, 200).unwrap();
                let paint = tiny_skia::Paint::default();
                pixels.fill_path(
                    &path,
                    &paint,
                    tiny_skia::FillRule::Winding,
                    tiny_skia::Transform::identity(),
                    None,
                );
                let inked = pixels.pixels().iter().filter(|p| p.alpha() > 127).count();
                (path.bounds(), inked)
            };
            let (plain, letters) = ink(false, false);
            let (under, underlined) = ink(true, false);
            let (through, struck) = ink(false, true);
            assert!(under.bottom() > plain.bottom() + 3.0, "{family}");
            // The line stops with the letters, not with the spaces after them.
            assert!(under.right() < plain.right() + 10.0, "{family}");
            assert!(underlined > letters + 200, "{family}");
            // Across the letters nothing is lost, and the gaps are filled.
            assert_eq!(through.bottom(), plain.bottom(), "{family}");
            assert!(struck > letters + 100, "{family}: {struck} {letters}");
        }
    }

    #[test]
    fn a_font_without_bold_or_italic_stays_itself() {
        let mut engine = TextEngine::bundled_only();
        let mut shape = |family: &str, bold: bool, italic: bool| {
            let props = Props {
                text: "Winter Blend".into(),
                font_family: family.into(),
                bold,
                italic,
                ..Props::default()
            };
            engine
                .path(&props, 100.0, 4000.0)
                .expect("outlines")
                .bounds()
        };
        // Anton has one weight and no italic, so it is only slanted.
        assert_eq!(shape("Anton", true, false), shape("Anton", false, false));
        assert_eq!(shape("Anton", true, true), shape("Anton", false, true));
        assert_ne!(shape("Anton", false, true), shape("Anton", false, false));
        // An italic but no bold italic.
        assert_eq!(
            shape("DM Serif Display", true, true),
            shape("DM Serif Display", false, true)
        );
        assert_ne!(shape("Anton", false, false), shape("Poppins", false, false));
        // A family that has them keeps using them.
        assert_ne!(
            shape("Poppins", true, false),
            shape("Poppins", false, false)
        );
    }
}
