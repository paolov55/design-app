//! Text layout and glyph outlines.

use std::sync::Arc;

use cosmic_text::{
    Align, Attrs, Buffer, CacheKeyFlags, Color, Command, Family, FeatureTag, FontFeatures,
    FontSystem, Metrics, Shaping, Style, SwashCache, Weight, fontdb,
};
use tiny_skia::{Path, PathBuilder};

use vector_tools::effects::warp_within;

use crate::props::{Props, Rgba, TextAlign, WarpStyle};
use crate::runs::{self, CharStyle};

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
        // Hinting would make outlines change shape with the zoom level.
        let base = Attrs::new()
            .family(Family::Name(&props.font_family))
            .cache_key_flags(CacheKeyFlags::DISABLE_HINTING);
        let tracking = props.tracking.clamp(-500.0, 2000.0);
        let base = if tracking == 0.0 {
            base
        } else {
            // Spaced letters must not be joined into one shape.
            let mut features = FontFeatures::new();
            features
                .disable(FeatureTag::STANDARD_LIGATURES)
                .disable(FeatureTag::CONTEXTUAL_LIGATURES);
            base.letter_spacing(tracking / 1000.0)
                .font_features(features)
        };
        let mut segments = runs::segments(&props.runs, &props.text);
        if segments.is_empty() {
            segments.push(("", CharStyle::default()));
        }
        let mut spans: Vec<(&str, Attrs)> = segments
            .iter()
            .enumerate()
            .map(|(i, &(text, style))| {
                let bold = style.bold.unwrap_or(props.bold);
                let italic = style.italic.unwrap_or(props.italic);
                let attrs = base
                    .clone()
                    .weight(if bold { Weight::BOLD } else { Weight::NORMAL })
                    .style(if italic { Style::Italic } else { Style::Normal })
                    .metadata(i);
                let attrs = match style.fill {
                    Some([r, g, b, a]) => attrs.color(Color::rgba(r, g, b, a)),
                    None => attrs,
                };
                (text, attrs)
            })
            .collect();
        let align = match props.align {
            TextAlign::Left => Align::Left,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::Right,
        };
        self.shape(&mut buffer, &spans, align);
        let lighter = self.nearest_weights(&buffer, &props.font_family, &spans);
        if !lighter.is_empty() {
            for (i, weight) in lighter {
                spans[i].1 = spans[i].1.clone().weight(weight);
            }
            self.shape(&mut buffer, &spans, align);
        }
        buffer
    }

    fn shape(&mut self, buffer: &mut Buffer, spans: &[(&str, Attrs)], align: Align) {
        match spans {
            [(text, attrs)] => buffer.set_text(text, attrs, Shaping::Advanced, Some(align)),
            _ => buffer.set_rich_text(
                spans.iter().map(|(text, attrs)| (*text, attrs.clone())),
                &spans[0].1,
                Shaping::Advanced,
                Some(align),
            ),
        }
        buffer.shape_until_scroll(&mut self.fonts, false);
    }

    /// The weight to ask for instead for each span whose `family` has no face of
    /// the weight wanted, which would otherwise set it in another font
    /// altogether. None for a span `buffer` already sets in the family, or if it
    /// is not installed. An italic that is missing needs no help: the font is
    /// slanted instead.
    fn nearest_weights(
        &self,
        buffer: &Buffer,
        family: &str,
        spans: &[(&str, Attrs)],
    ) -> Vec<(usize, Weight)> {
        let db = self.fonts.db();
        let of_family =
            |face: &fontdb::FaceInfo| face.families.iter().any(|(name, _)| name == family);
        let mut found = vec![false; spans.len()];
        for glyph in buffer.layout_runs().flat_map(|run| run.glyphs) {
            if let Some(found) = found.get_mut(glyph.metadata) {
                *found |= db.face(glyph.font_id).is_some_and(of_family);
            }
        }
        spans
            .iter()
            .zip(found)
            .enumerate()
            .filter(|(_, (_, found))| !found)
            .filter_map(|(i, ((_, wanted), _))| {
                let nearest = db
                    .faces()
                    .filter(|face| of_family(face))
                    .min_by_key(|face| {
                        (
                            face.style != wanted.style,
                            face.weight.0.abs_diff(wanted.weight.0),
                        )
                    })?;
                (nearest.weight != wanted.weight).then_some((i, nearest.weight))
            })
            .collect()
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
        let glyphs = self.coloured_glyphs(props, size);
        glyphs.into_iter().map(|g| (g.0, g.1)).collect()
    }

    /// Like `glyphs`, with the colour of each one that has its own.
    pub(crate) fn coloured_glyphs(
        &mut self,
        props: &Props,
        size: f32,
    ) -> Vec<(f32, Option<Path>, Option<Rgba>)> {
        let mut line = props.clone();
        // One space for each line break keeps the runs on their characters.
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
                glyphs.push((glyph.w, path.finish(), glyph.color_opt.map(rgba)));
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
        warped(&path, props.warp, path.bounds())
    }

    /// `path` cut by colour: the letters that follow the layer's fill have
    /// none, the others the colour of their run.
    pub fn coloured_paths(
        &mut self,
        props: &Props,
        size: f32,
        width: f32,
    ) -> Vec<(Option<Rgba>, Path)> {
        if props.runs.iter().all(|r| r.fill.is_none()) {
            let whole = self.path(props, size, width);
            return whole.map(|p| (None, p)).into_iter().collect();
        }
        let buffer = self.layout(props, size, width);
        let mut groups: Vec<(Option<Rgba>, PathBuilder)> = Vec::new();
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
                let x = glyph.x + glyph.font_size * glyph.x_offset;
                let y = run.line_y + glyph.y - glyph.font_size * glyph.y_offset;
                let Some(commands) = self.swash.get_outline_commands(&mut self.fonts, key) else {
                    continue;
                };
                let colour = glyph.color_opt.map(rgba);
                let i = groups
                    .iter()
                    .position(|g| g.0 == colour)
                    .unwrap_or_else(|| {
                        groups.push((colour, PathBuilder::new()));
                        groups.len() - 1
                    });
                add_outline(&mut groups[i].1, commands, x, y);
            }
        }
        let groups: Vec<_> = groups
            .into_iter()
            .filter_map(|(colour, path)| Some((colour, path.finish()?)))
            .collect();
        if !props.is_warped() {
            return groups;
        }
        // Every colour bends as part of the whole text.
        let bounds = self.path_bounds(&groups);
        groups
            .into_iter()
            .filter_map(|(colour, path)| Some((colour, warped(&path, props.warp, bounds)?)))
            .collect()
    }

    fn path_bounds(&self, groups: &[(Option<Rgba>, Path)]) -> tiny_skia::Rect {
        let mut all = groups.iter().map(|g| g.1.bounds());
        let first = all.next();
        all.fold(first, |a, b| {
            let a = a?;
            tiny_skia::Rect::from_ltrb(
                a.left().min(b.left()),
                a.top().min(b.top()),
                a.right().max(b.right()),
                a.bottom().max(b.bottom()),
            )
        })
        .unwrap_or_else(|| tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0).expect("a unit box"))
    }
}

fn rgba(c: Color) -> Rgba {
    [c.r(), c.g(), c.b(), c.a()]
}

/// `path` bent as if it were part of a shape filling `bounds`.
fn warped(path: &Path, style: WarpStyle, bounds: tiny_skia::Rect) -> Option<Path> {
    let straight = crate::textpath::editable(path);
    let (x0, y0) = (f64::from(bounds.left()), f64::from(bounds.top()));
    let (x1, y1) = (f64::from(bounds.right()), f64::from(bounds.bottom()));
    let area = vector_tools::kurbo::Rect::new(x0, y0, x1, y1);
    let WarpStyle { shape, bend } = style;
    crate::render::skia_path(&warp_within(&straight, shape, f64::from(bend), area))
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

    #[test]
    fn a_bold_word_changes_only_that_word() {
        let mut engine = TextEngine::bundled_only();
        let mut width = |family: &str, start: u32, end: u32| {
            let props = Props {
                text: "one two".into(),
                font_family: family.into(),
                runs: vec![crate::StyleRun {
                    start,
                    end,
                    bold: Some(true),
                    ..Default::default()
                }],
                ..Props::default()
            };
            let glyphs = engine.glyphs(&props, 100.0);
            glyphs.iter().map(|g| g.0).collect::<Vec<f32>>()
        };
        let plain = width("Poppins", 0, 0);
        let styled = width("Poppins", 4, 7);
        assert_eq!(styled[..3], plain[..3]);
        assert_ne!(styled[4..], plain[4..]);
        // A font with no bold keeps the word in itself.
        assert_eq!(width("Anton", 4, 7), width("Anton", 0, 0));
    }
}
