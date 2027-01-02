//! Text layout and glyph outlines.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use cosmic_text::{
    Align, Attrs, Buffer, CacheKeyFlags, Color, Command, Family, FeatureTag, FontFeatures,
    FontSystem, LayoutGlyph, Metrics, Shaping, Style, SwashCache, Weight, fontdb,
};
use tiny_skia::{Path, PathBuilder, PathSegment, Point};

use vector_tools::effects::warp_within;

use crate::Rect;
use crate::props::{ListStyle, Props, Rgba, TextAlign, WarpStyle};
use crate::runs::{self, CharStyle};

mod area;
mod caret;
mod emoji;
mod list;
mod pieces;
pub use caret::{CaretLine, line_of, offset_at};
pub use emoji::ColourLetter;
pub use pieces::{FAKE_ITALIC_DEGREES, FontFile, FontId, TextPiece};

/// Bundled with the app, so designs look the same on Windows and macOS.
pub const DEFAULT_FAMILY: &str = "Poppins";

/// Fonts for the scripts the main families do not cover, by a short name: all
/// SIL OFL. The Chinese one is cut down to the characters of GB 2312. The app's
/// own interface draws with the same files.
pub const SCRIPT_FONTS: [(&str, &[u8]); 4] = [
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

/// One line of laid out text.
struct Run {
    glyphs: Vec<LayoutGlyph>,
    /// The words that the glyphs' offsets are into.
    text: Arc<str>,
    /// Where `text` starts in the whole text, in bytes.
    base: usize,
    line_top: f32,
    /// The baseline.
    line_y: f32,
    line_height: f32,
    /// The room a list keeps for its markers.
    indent: f32,
    /// A bullet or number, whose letters are no part of the text.
    marker: bool,
}

impl Run {
    /// A line with nothing on it where this one is.
    fn empty(&self) -> Run {
        Run {
            glyphs: Vec::new(),
            text: self.text.clone(),
            base: self.base,
            line_top: self.line_top,
            line_y: self.line_y,
            line_height: self.line_height,
            indent: self.indent,
            marker: self.marker,
        }
    }
}

/// How tall a small capital is beside a full one, where the font has none.
const SMALL_CAPITAL: f32 = 0.72;

/// `text` cut where small letters start and end, those written as capitals. A
/// letter whose capital takes other room in the text is left as it is, so that
/// places in the text stay where they were.
fn small_capitals(text: &str) -> Vec<(Cow<'_, str>, bool)> {
    let capital = |c: char| {
        let mut upper = c.to_uppercase();
        match (upper.next(), upper.next()) {
            (Some(u), None) if u != c && u.len_utf8() == c.len_utf8() => Some(u),
            _ => None,
        }
    };
    let mut parts = Vec::new();
    let mut start = 0;
    let mut small = false;
    let mut cut = |to: usize, from: usize, small: bool| {
        if to > from {
            let part = &text[from..to];
            let part = if small {
                Cow::Owned(part.chars().map(|c| capital(c).unwrap_or(c)).collect())
            } else {
                Cow::Borrowed(part)
            };
            parts.push((part, small));
        }
    };
    for (at, c) in text.char_indices() {
        let is_small = capital(c).is_some();
        if is_small != small {
            cut(at, start, small);
            (start, small) = (at, is_small);
        }
    }
    cut(text.len(), start, small);
    // A line with no words is still a line.
    if parts.is_empty() {
        parts.push((Cow::Borrowed(text), false));
    }
    parts
}

/// Where the fonts of one family come from.
#[derive(Debug, Default, PartialEq)]
pub struct FamilyFiles {
    /// The family comes with the app, so it needs no file.
    pub built_in: bool,
    /// Font files on this computer, each with the index of one face in it.
    pub files: Vec<(std::path::PathBuf, u32)>,
}

pub struct TextEngine {
    fonts: FontSystem,
    swash: SwashCache,
    families: Vec<String>,
    /// The font that emoji are set in, if the computer has one.
    emoji: Option<&'static str>,
    /// How each font looked at so far holds coloured letters, if it does.
    colour_fonts: HashMap<fontdb::ID, Option<bool>>,
}

fn bundled() -> impl Iterator<Item = fontdb::Source> {
    BUNDLED
        .into_iter()
        .chain(SCRIPT_FONTS.iter().map(|font| font.1))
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

    /// Another engine with the same fonts, to draw with on another thread.
    pub fn fork(&self) -> Self {
        let locale = self.fonts.locale().to_string();
        let fonts = FontSystem::new_with_locale_and_db(locale, self.fonts.db().clone());
        TextEngine {
            fonts,
            swash: SwashCache::new(),
            families: self.families.clone(),
            emoji: self.emoji,
            colour_fonts: HashMap::new(),
        }
    }

    /// An engine that draws everything but text.
    pub(crate) fn without_fonts() -> Self {
        let db = fontdb::Database::new();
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
            emoji: emoji::emoji_family(&families),
            colour_fonts: HashMap::new(),
            families,
        }
    }

    pub fn families(&self) -> &[String] {
        &self.families
    }

    /// Both are empty when `family` is not on this computer.
    pub fn family_files(&self, family: &str) -> FamilyFiles {
        let mut found = FamilyFiles::default();
        let faces = self.fonts.db().faces();
        for face in faces.filter(|f| f.families.iter().any(|(name, _)| name == family)) {
            match &face.source {
                fontdb::Source::Binary(_) => found.built_in = true,
                fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => {
                    if !found.files.iter().any(|(known, _)| known == path) {
                        found.files.push((path.clone(), face.index));
                    }
                }
            }
        }
        found.files.sort();
        found
    }

    /// Whether the plain face of `family` has the OpenType feature `tag`.
    pub fn has_feature(&mut self, family: &str, tag: [u8; 4]) -> bool {
        let face = self.fonts.db().query(&fontdb::Query {
            families: &[fontdb::Family::Name(family)],
            ..fontdb::Query::default()
        });
        let Some(font) = face.and_then(|id| self.fonts.get_font(id, Weight::NORMAL)) else {
            return false;
        };
        let tag = u32::from_be_bytes(tag);
        font.as_swash().features().any(|f| f.tag() == tag)
    }

    /// The lightest and heaviest weight of a family that is one variable
    /// font, or none if it comes in separate faces.
    pub fn weight_axis(&mut self, family: &str) -> Option<(u16, u16)> {
        let face = self.fonts.db().query(&fontdb::Query {
            families: &[fontdb::Family::Name(family)],
            ..fontdb::Query::default()
        })?;
        let font = self.fonts.get_font(face, Weight::NORMAL)?;
        let tag = u32::from_be_bytes(*b"wght");
        let axis = font.as_swash().variations().find(|v| v.tag() == tag)?;
        Some((axis.min_value() as u16, axis.max_value() as u16))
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
        let chosen = props.features;
        let mut features = FontFeatures::new();
        // Spaced letters must not be joined into one shape.
        if tracking != 0.0 || chosen.no_ligatures {
            features
                .disable(FeatureTag::STANDARD_LIGATURES)
                .disable(FeatureTag::CONTEXTUAL_LIGATURES);
        }
        if chosen.alternates {
            features.enable(FeatureTag::new(b"salt"));
        }
        if chosen.small_caps {
            features.enable(FeatureTag::SMALL_CAPS);
        }
        let base = if features == FontFeatures::new() {
            base
        } else {
            base.font_features(features)
        };
        let base = if tracking == 0.0 {
            base
        } else {
            base.letter_spacing(tracking / 1000.0)
        };
        let mut segments = runs::segments(&props.runs, &props.text);
        if segments.is_empty() {
            segments.push(("", CharStyle::default()));
        }
        // Once one word has its own size, every span says its own, so that each
        // line is as tall as its largest letters.
        let sized = segments.iter().any(|(_, style)| style.scale.is_some());
        // Small capitals a font lacks are made of its capitals, shrunk.
        let parts: Vec<(usize, Cow<str>, bool)> = segments
            .iter()
            .enumerate()
            .flat_map(|(i, (text, style))| {
                let family = style.font.as_deref().unwrap_or(&props.font_family);
                if chosen.small_caps && !self.has_feature(family, *b"smcp") {
                    small_capitals(text)
                        .into_iter()
                        .map(|(text, small)| (i, text, small))
                        .collect()
                } else {
                    vec![(i, Cow::Borrowed(*text), false)]
                }
            })
            .collect();
        let sized = sized || parts.iter().any(|part| part.2);
        // Emoji are asked of their own font, or a plain font that has a few
        // of them would draw those without colour.
        let emoji_font = self.emoji;
        let mut spans: Vec<(&str, Attrs)> = parts
            .iter()
            .flat_map(|(i, text, small)| {
                let cut = match emoji_font {
                    Some(_) => emoji::split_emoji(text),
                    None => vec![(text.as_ref(), false)],
                };
                cut.into_iter()
                    .map(move |(text, emoji)| (i, text, small, emoji))
            })
            .map(|(i, text, small, emoji)| {
                let (i, style) = (*i, &segments[*i].1);
                let bold = style.bold.unwrap_or(props.bold);
                let italic = style.italic.unwrap_or(props.italic);
                let attrs = base
                    .clone()
                    .weight(weight_of(props, bold))
                    .style(if italic { Style::Italic } else { Style::Normal })
                    .metadata(i);
                let attrs = match &style.font {
                    Some(font) => attrs.family(Family::Name(font)),
                    None => attrs,
                };
                let attrs = if sized {
                    let k = style.scale.unwrap_or(1.0).clamp(0.05, 20.0);
                    // A small capital leaves its line as tall as it was.
                    let letter = if *small { SMALL_CAPITAL } else { 1.0 };
                    attrs.metrics(Metrics::new(size * k * letter, (line * k).max(1.0)))
                } else {
                    attrs
                };
                let attrs = match style.fill {
                    Some([r, g, b, a]) => attrs.color(Color::rgba(r, g, b, a)),
                    None => attrs,
                };
                let attrs = match emoji_font.filter(|_| emoji) {
                    Some(font) => attrs
                        .family(Family::Name(font))
                        .weight(Weight::NORMAL)
                        .style(Style::Normal),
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
        let lighter = self.nearest_weights(&buffer, &spans);
        if !lighter.is_empty() {
            for (i, weight) in lighter {
                let emoji = self.emoji;
                for span in spans
                    .iter_mut()
                    .filter(|s| s.1.metadata == i && !of_emoji(&s.1, emoji))
                {
                    span.1 = span.1.clone().weight(weight);
                }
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

    /// The weight to ask for instead for each span whose family has no face of
    /// the weight wanted, which would otherwise set it in another font
    /// altogether. None for a span `buffer` already sets in the family, or if it
    /// is not installed. An italic that is missing needs no help: the font is
    /// slanted instead.
    fn nearest_weights(&self, buffer: &Buffer, spans: &[(&str, Attrs)]) -> Vec<(usize, Weight)> {
        let db = self.fonts.db();
        let of_family = |face: &fontdb::FaceInfo, wanted: &Attrs| {
            let Family::Name(family) = wanted.family else {
                return false;
            };
            face.families.iter().any(|(name, _)| name == family)
        };
        // Several spans can share a style, which their metadata names.
        let styles = spans.iter().map(|s| s.1.metadata + 1).max().unwrap_or(0);
        let wanted = |i: usize| {
            let own = |s: &&(&str, Attrs)| s.1.metadata == i && !of_emoji(&s.1, self.emoji);
            spans.iter().find(own).map(|s| &s.1)
        };
        let mut found = vec![false; styles];
        for glyph in buffer.layout_runs().flat_map(|run| run.glyphs) {
            if let Some(wanted) = wanted(glyph.metadata) {
                let face = db.face(glyph.font_id);
                found[glyph.metadata] |= face.is_some_and(|face| of_family(face, wanted));
            }
        }
        found
            .into_iter()
            .enumerate()
            .filter(|(_, found)| !found)
            .filter_map(|(i, _)| {
                let wanted = wanted(i)?;
                let nearest = db
                    .faces()
                    .filter(|face| of_family(face, wanted))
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

    /// The lines of a text as they are drawn: down its box, or inside the
    /// shape it flows in.
    fn lines(&mut self, props: &Props, size: f32, width: f32) -> Vec<Run> {
        let k = stretch_of(props);
        let mut lines = self.unstretched(&narrowed(props, k), size, width / k);
        if k != 1.0 {
            for run in &mut lines {
                run.indent *= k;
                for glyph in &mut run.glyphs {
                    glyph.x *= k;
                    glyph.w *= k;
                }
            }
        }
        lines
    }

    fn unstretched(&mut self, props: &Props, size: f32, width: f32) -> Vec<Run> {
        if props.is_in_area() || !props.around.is_empty() {
            return self.flow(props, size, width).runs;
        }
        if props.list != ListStyle::Off {
            return self.listed(props, size, width);
        }
        let buffer = self.layout(props, size, width);
        // Where each paragraph starts in the whole text.
        let mut paragraphs = Vec::new();
        let mut at = 0;
        for line in &buffer.lines {
            paragraphs.push((at, Arc::<str>::from(line.text())));
            at += line.text().len() + line.ending().as_str().len();
        }
        buffer
            .layout_runs()
            .filter_map(|run| {
                let (base, text) = paragraphs.get(run.line_i)?.clone();
                Some(Run {
                    glyphs: run.glyphs.to_vec(),
                    text,
                    base,
                    line_top: run.line_top,
                    line_y: run.line_y,
                    line_height: run.line_height,
                    indent: 0.0,
                    marker: false,
                })
            })
            .collect()
    }

    /// Height of the wrapped text. `size` is the font size in pixels. Text in a
    /// shape is as tall as the shape.
    pub fn height(&mut self, props: &Props, size: f32, width: f32) -> f32 {
        if props.is_in_area() {
            return width * props.area.ratio();
        }
        let k = stretch_of(props);
        let (props, width) = (&*narrowed(props, k), width / k);
        if !props.around.is_empty() {
            // Lines that moved down for an object leave room above them.
            let lines = self.flow(props, size, width).runs;
            let ends = lines.iter().map(|run| run.line_top + run.line_height);
            let line = (size * props.line_height.clamp(0.5, 4.0)).max(1.0);
            return ends.fold(line, f32::max);
        }
        if props.list != ListStyle::Off {
            let lines = self.listed(props, size, width);
            let words = lines.iter().filter(|run| !run.marker);
            return words.map(|run| run.line_height).sum();
        }
        let buffer = self.layout(props, size, width);
        let total: f32 = buffer.layout_runs().map(|run| run.line_height).sum();
        total.max(buffer.metrics().line_height)
    }

    /// The box a text takes up when `rect` is the one it was given: as tall
    /// as its lines when they stand at the top. Otherwise it keeps the height
    /// it was given, or grows to hold the lines where they then stand.
    pub fn boxed(&mut self, props: &Props, size: f32, rect: Rect) -> Rect {
        let lines = self.height(props, size, rect.w);
        let seat = props.seat();
        if seat == 0.0 {
            return Rect::new(rect.x, rect.y, rect.w, lines);
        }
        let h = rect.h.max(lines);
        Rect::new(rect.x, rect.y + (rect.h - h) * seat, rect.w, h)
    }

    /// Where the lines of a text in the box `rect` are: at its top, or further
    /// down as [`Props::valign`] says. As tall as the lines.
    pub fn seated(&mut self, props: &Props, size: f32, rect: Rect) -> Rect {
        let lines = self.height(props, size, rect.w);
        let down = (rect.h - lines) * props.seat();
        Rect::new(rect.x, rect.y + down, rect.w, lines)
    }

    /// Whether some of the words of a text in a shape found no room.
    pub fn overflows(&mut self, props: &Props, size: f32, width: f32) -> bool {
        props.is_in_area() && self.flow(props, size, width).overflows(&props.text)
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
        let line = one_line(props);
        let buffer = self.layout(&line, size, 1.0e6);
        let k = stretch_of(props);
        let mut glyphs = Vec::new();
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
                let x = glyph.font_size * glyph.x_offset * k;
                let y = glyph.y - glyph.font_size * glyph.y_offset;
                let mut path = PathBuilder::new();
                if !self.is_picture(glyph)
                    && let Some(commands) = self.swash.get_outline_commands(&mut self.fonts, key)
                {
                    add_outline(&mut path, commands, (x, y), k);
                }
                glyphs.push((glyph.w * k, path.finish(), glyph.color_opt.map(rgba)));
            }
        }
        glyphs
    }

    /// The picture letters of the text as one line, in step with `glyphs`,
    /// each placed from the left end of its baseline.
    pub(crate) fn glyph_pictures(
        &mut self,
        props: &Props,
        size: f32,
        zoom: f32,
    ) -> Vec<Option<ColourLetter>> {
        let line = one_line(props);
        let buffer = self.layout(&line, size, 1.0e6);
        let k = stretch_of(props);
        let mut letters = Vec::new();
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let x = glyph.font_size * glyph.x_offset * k;
                let y = glyph.y - glyph.font_size * glyph.y_offset;
                letters.push(self.picture(glyph, (x, y), k, zoom));
            }
        }
        letters
    }

    /// Outline of the text, warped if the layer asks, relative to the top left
    /// corner of its box.
    pub fn path(&mut self, props: &Props, size: f32, width: f32) -> Option<Path> {
        let k = stretch_of(props);
        let lines = self.lines(props, size, width);
        let mut path = PathBuilder::new();
        for run in &lines {
            for glyph in &run.glyphs {
                let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
                let x = glyph.x + glyph.font_size * glyph.x_offset * k;
                let y = run.line_y + glyph.y - glyph.font_size * glyph.y_offset;
                if self.is_picture(glyph) {
                    continue;
                }
                let Some(commands) = self.swash.get_outline_commands(&mut self.fonts, key) else {
                    continue;
                };
                add_outline(&mut path, commands, (x, y), k);
            }
        }
        let bars = self.bars(&lines, props);
        let path = with_bars(path.finish(), bars.iter().map(|b| &b.1))?;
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
        let k = stretch_of(props);
        let lines = self.lines(props, size, width);
        let mut groups: Vec<(Option<Rgba>, PathBuilder)> = Vec::new();
        for run in &lines {
            for glyph in &run.glyphs {
                let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
                let x = glyph.x + glyph.font_size * glyph.x_offset * k;
                let y = run.line_y + glyph.y - glyph.font_size * glyph.y_offset;
                if self.is_picture(glyph) {
                    continue;
                }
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
                add_outline(&mut groups[i].1, commands, (x, y), k);
            }
        }
        let bars = self.bars(&lines, props);
        let groups: Vec<_> = groups
            .into_iter()
            .filter_map(|(colour, path)| {
                let own = bars.iter().filter(|b| b.0 == colour).map(|b| &b.1);
                Some((colour, with_bars(path.finish(), own)?))
            })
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

    /// The underlines and strikethroughs of laid out text, each with the
    /// colour of the words it belongs to. A line of type is marked from its
    /// first visible letter to its last, each stretch of one size as its first
    /// letter's font asks.
    fn bars(&mut self, lines: &[Run], props: &Props) -> Vec<(Option<Rgba>, Bar)> {
        let marks = marks(props);
        let mut bars = Vec::new();
        if marks.iter().all(|m| *m == (false, false)) {
            return bars;
        }
        for run in lines.iter().filter(|run| !run.marker) {
            let visible = |g: &LayoutGlyph| {
                run.text
                    .get(g.start..g.end)
                    .is_some_and(|t| !t.trim().is_empty())
            };
            let first = run.glyphs.iter().position(visible);
            let last = run.glyphs.iter().rposition(visible);
            let (Some(first), Some(last)) = (first, last) else {
                continue;
            };
            let glyphs = &run.glyphs[first..=last];
            for through in [false, true] {
                let wanted = |g: &LayoutGlyph| {
                    let (under, struck) = marks.get(g.metadata).copied().unwrap_or_default();
                    if through { struck } else { under }
                };
                let alike = |a: &LayoutGlyph, b: &LayoutGlyph| {
                    wanted(a) == wanted(b)
                        && a.color_opt == b.color_opt
                        && a.font_size == b.font_size
                };
                for words in glyphs.chunk_by(alike).filter(|w| wanted(&w[0])) {
                    let size = words[0].font_size;
                    let font = self.fonts.get_font(words[0].font_id, words[0].font_weight);
                    let metrics = font.as_ref().map(|f| f.metrics());
                    let scale = metrics.map_or(0.0, |m| size / f32::from(m.units_per_em.max(1)));
                    let line = if through {
                        metrics.and_then(|m| m.strikeout)
                    } else {
                        metrics.and_then(|m| m.underline)
                    };
                    let fallback = if through { 0.3 } else { -0.1 };
                    // The offset is from the baseline up to the top of the line.
                    let (offset, height) = line
                        .map(|d| (d.offset, d.thickness))
                        .filter(|(_, thickness)| *thickness > 0.0)
                        .map_or((fallback * size, size / 16.0), |(offset, thickness)| {
                            (offset * scale, thickness * scale)
                        });
                    let left = words.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
                    let right = words.iter().map(|g| g.x + g.w);
                    let width = right.fold(f32::NEG_INFINITY, f32::max) - left;
                    if width > 0.0 {
                        let bar = Bar {
                            x: left,
                            top: run.line_y - offset,
                            width,
                            height: height.max(1.0),
                        };
                        bars.push((words[0].color_opt.map(rgba), bar));
                    }
                }
            }
        }
        bars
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

/// `props` with its words on one line, as text on a path is set.
fn one_line(props: &Props) -> Props {
    let mut line = props.clone();
    // One space for each line break keeps the runs on their characters.
    line.text = props.text.replace(['\r', '\n'], " ");
    line.align = TextAlign::Left;
    line
}

/// Whether a span asks for the emoji font.
fn of_emoji(attrs: &Attrs, emoji: Option<&str>) -> bool {
    emoji.is_some_and(|font| attrs.family == Family::Name(font))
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

/// Whether each segment of the text, as `layout` numbers them, is underlined
/// and struck through.
fn marks(props: &Props) -> Vec<(bool, bool)> {
    let mut marks: Vec<_> = runs::segments(&props.runs, &props.text)
        .into_iter()
        .map(|(_, style)| {
            (
                style.underline.unwrap_or(props.underline),
                style.strikethrough.unwrap_or(props.strikethrough),
            )
        })
        .collect();
    if marks.is_empty() {
        marks.push((props.underline, props.strikethrough));
    }
    marks
}

/// The letters with their lines, which are wound like them so that where the
/// two cross stays filled.
fn with_bars<'a>(letters: Option<Path>, bars: impl Iterator<Item = &'a Bar>) -> Option<Path> {
    let mut bars = bars.peekable();
    if bars.peek().is_none() {
        return letters;
    }
    let backwards = letters.as_ref().is_some_and(|p| turning(p) < 0.0);
    let mut path = PathBuilder::new();
    if let Some(letters) = letters {
        path.push_path(&letters);
    }
    bars.for_each(|bar| bar.add_to(&mut path, backwards));
    path.finish()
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
fn add_outline(path: &mut PathBuilder, commands: &[Command], (x, y): (f32, f32), k: f32) {
    // Font outlines point up, the canvas points down. `k` is how wide they are.
    for command in commands {
        match *command {
            Command::MoveTo(p) => path.move_to(x + p.x * k, y - p.y),
            Command::LineTo(p) => path.line_to(x + p.x * k, y - p.y),
            Command::QuadTo(c, p) => path.quad_to(x + c.x * k, y - c.y, x + p.x * k, y - p.y),
            Command::CurveTo(a, b, p) => path.cubic_to(
                x + a.x * k,
                y - a.y,
                x + b.x * k,
                y - b.y,
                x + p.x * k,
                y - p.y,
            ),
            Command::Close => path.close(),
        }
    }
}

/// The weight a text is set in, where `bold` says whether these words are.
fn weight_of(props: &Props, bold: bool) -> Weight {
    Weight(match props.weight {
        0 if bold => 700,
        0 => 400,
        own if bold => own.clamp(700, 1000),
        own => own.clamp(1, 1000),
    })
}

/// What letters are set by before being widened by `k`: what they flow round
/// is as much narrower, like the box.
fn narrowed(props: &Props, k: f32) -> Cow<'_, Props> {
    if k == 1.0 || props.around.is_empty() {
        return Cow::Borrowed(props);
    }
    let mut set = props.clone();
    set.around = props.around.narrowed(k);
    Cow::Owned(set)
}

/// Typed, pasted or received text as a layer holds it: every kind of line
/// break as `\n`, and without the control characters that other programs slip
/// in, which no font draws.
pub fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .map(|c| match c {
            '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => '\n',
            c => c,
        })
        .filter(|&c| matches!(c, '\n' | '\t') || !c.is_control() && c != '\u{feff}')
        .collect()
}

/// How wide the letters are set. Text in a shape is laid out by the shape, and
/// keeps its own width.
pub(crate) fn stretch_of(props: &Props) -> f32 {
    if props.is_in_area() || !props.stretch.is_finite() {
        1.0
    } else {
        props.stretch.clamp(0.5, 2.0)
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
    fn a_forked_engine_draws_the_same_letters() {
        let mut first = TextEngine::bundled_only();
        let mut second = first.fork();
        assert_eq!(first.families(), second.families());
        let props = Props {
            text: "Winter blend".into(),
            ..Props::default()
        };
        let drawn = |engine: &mut TextEngine| engine.coloured_paths(&props, 40.0, 400.0);
        let letters = drawn(&mut first);
        assert!(!letters.is_empty() && letters == drawn(&mut second));
    }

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
    fn lines_can_mark_single_words_in_their_own_colour() {
        let mut engine = TextEngine::bundled_only();
        let red = [200, 0, 0, 255];
        let props = Props {
            text: "de 99 por 49".into(),
            runs: vec![crate::StyleRun {
                start: 0,
                end: 5,
                strikethrough: Some(true),
                fill: Some(red),
                ..Default::default()
            }],
            ..Props::default()
        };
        let plain = Props {
            runs: vec![crate::StyleRun {
                strikethrough: None,
                ..props.runs[0].clone()
            }],
            ..props.clone()
        };
        let mut widths = |props: &Props| {
            let groups = engine.coloured_paths(props, 100.0, 4000.0);
            let width = |colour| {
                let group = groups.iter().find(|g| g.0 == colour).expect("a colour");
                group.1.bounds()
            };
            (width(Some(red)), width(None))
        };
        let (old, new) = widths(&props);
        let (old_plain, new_plain) = widths(&plain);
        // The line runs across the first two words only.
        assert_eq!(new, new_plain);
        assert!(old.width() >= old_plain.width());
        assert!(old.right() < new.left());
        let pieces = engine.pieces(&props, 100.0, 4000.0);
        let struck: Vec<_> = pieces.iter().map(|p| p.strikethrough).collect();
        assert_eq!(struck, [true, false]);
    }

    #[test]
    fn letters_can_be_widened_and_given_a_weight_between_regular_and_bold() {
        let mut text = TextEngine::bundled_only();
        let props = Props {
            text: "Sale this week".into(),
            font_family: "Poppins".into(),
            ..Props::default()
        };
        let mut ink = |props: &Props| text.path(props, 100.0, 4000.0).unwrap().bounds();
        let plain = ink(&props);
        let wide = ink(&Props {
            stretch: 1.5,
            ..props.clone()
        });
        assert!((wide.width() / plain.width() - 1.5).abs() < 0.02);
        assert!((wide.height() - plain.height()).abs() < 0.5);
        // Poppins has a face at 600, between its regular and its bold.
        let weight = |weight| Props {
            weight,
            ..props.clone()
        };
        let (semi, bold) = (ink(&weight(600)), ink(&weight(700)));
        assert!(plain.width() < semi.width() && semi.width() < bold.width());
        // A family with one face stays itself at any weight.
        let anton = Props {
            font_family: "Anton".into(),
            ..props.clone()
        };
        let thin = Props {
            weight: 200,
            ..anton.clone()
        };
        assert_eq!(ink(&thin), ink(&anton));
        // Wider letters wrap sooner, in the same box.
        let narrow = text.height(&props, 100.0, 800.0);
        let stretched = Props {
            stretch: 2.0,
            ..props.clone()
        };
        assert!(text.height(&stretched, 100.0, 800.0) > narrow);
        assert_eq!(text.weight_axis("Poppins"), None);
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

    #[test]
    fn a_word_takes_its_own_size_and_font() {
        let mut engine = TextEngine::bundled_only();
        let run = |font: Option<&str>, scale: Option<f32>| crate::StyleRun {
            start: 4,
            end: 7,
            font: font.map(str::to_string),
            scale,
            ..Default::default()
        };
        let mut props = Props {
            text: "one\ntwo".into(),
            ..Props::default()
        };
        let plain = engine.height(&props, 100.0, 4000.0);
        let plain_ink = engine.path(&props, 100.0, 4000.0).unwrap().bounds();
        // Only the line with the big word grows.
        props.runs = vec![run(None, Some(2.0))];
        let tall = engine.height(&props, 100.0, 4000.0);
        assert!((tall - plain * 1.5).abs() < 1.0, "{plain} {tall}");
        let pieces = engine.pieces(&props, 100.0, 4000.0);
        assert_eq!((pieces[0].size, pieces[1].size), (100.0, 200.0));
        props.runs = vec![run(Some("Anton"), None)];
        let other = engine.path(&props, 100.0, 4000.0).unwrap().bounds();
        assert_ne!(other, plain_ink);
        let pieces = engine.pieces(&props, 100.0, 4000.0);
        assert_ne!(pieces[0].font, pieces[1].font);
    }
}

#[cfg(test)]
mod feature_tests {
    use super::*;
    use crate::props::TypeFeatures;

    fn props(features: TypeFeatures) -> Props {
        Props {
            text: "Ação fina".into(),
            features,
            ..Props::default()
        }
    }

    #[test]
    fn small_capitals_keep_every_place_in_the_text() {
        let parts: Vec<(String, bool)> = small_capitals("Ação 2ª ß")
            .into_iter()
            .map(|(text, small)| (text.into_owned(), small))
            .collect();
        let part = |t: &str, small| (t.to_string(), small);
        // "ß" has no single capital and stays.
        assert_eq!(
            parts,
            [part("A", false), part("ÇÃO", true), part(" 2ª ß", false)]
        );

        let mut engine = TextEngine::bundled_only();
        let plain = props(TypeFeatures::default());
        let small = props(TypeFeatures {
            small_caps: true,
            ..TypeFeatures::default()
        });
        let before = engine.caret_lines(&plain, 100.0, 2000.0);
        let after = engine.caret_lines(&small, 100.0, 2000.0);
        let places = |l: &[CaretLine]| l[0].stops.iter().map(|s| s.0).collect::<Vec<_>>();
        assert_eq!(places(&before), places(&after));
        assert_eq!(before[0].height, after[0].height);
        assert_ne!(
            engine.path(&plain, 100.0, 2000.0).unwrap().bounds(),
            engine.path(&small, 100.0, 2000.0).unwrap().bounds()
        );
    }

    #[test]
    fn small_capitals_take_empty_text_and_blank_lines() {
        let mut engine = TextEngine::bundled_only();
        let mut words = props(TypeFeatures {
            small_caps: true,
            ..TypeFeatures::default()
        });
        words.text = String::new();
        assert!(engine.path(&words, 100.0, 2000.0).is_none());
        words.text = "One\n\nTwo".into();
        words.list = ListStyle::Bullets;
        assert!(engine.path(&words, 100.0, 2000.0).is_some());
    }

    #[test]
    fn ligatures_can_be_turned_off() {
        let mut engine = TextEngine::bundled_only();
        let count = |engine: &mut TextEngine, no_ligatures| {
            let mut p = props(TypeFeatures {
                no_ligatures,
                ..TypeFeatures::default()
            });
            p.text = "fi".into();
            p.font_family = "Inter".into();
            engine.glyphs(&p, 100.0).len()
        };
        assert_eq!(count(&mut engine, true), 2);
    }

    #[test]
    fn received_text_keeps_its_lines_and_loses_what_no_font_draws() {
        let received = "a\r\nb\u{2028}c\u{7}d\te\u{feff}\rf";
        assert_eq!(clean(received), "a\nb\ncd\te\nf");

        let mut doc = crate::Document::new_social();
        let home = doc.formats[0].id;
        let area = crate::Rect::new(0.0, 0.0, 400.0, 200.0);
        let words = Props {
            text: "um\r\ndois".into(),
            ..Props::default()
        };
        let id = doc.add_layer(crate::LayerKind::Text, home, area, words);
        assert_eq!(doc.layer(id).unwrap().props(home).text, "um\ndois");
    }

    #[test]
    fn a_tab_is_room_between_pieces() {
        let mut engine = TextEngine::bundled_only();
        let words = Props {
            text: "a\tb".into(),
            ..Props::default()
        };
        let pieces = engine.pieces(&words, 100.0, 4000.0);
        let said: Vec<&str> = pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(said, ["a", "b"]);
        assert!(pieces[1].x > pieces[0].x + pieces[0].width);
    }

    #[test]
    fn right_to_left_punctuation_is_placed_by_itself() {
        let mut engine = TextEngine::bundled_only();
        let words = Props {
            text: "مرحبا بكم!".into(),
            font_family: "Vazirmatn".into(),
            ..Props::default()
        };
        let mut pieces = engine.pieces(&words, 100.0, 4000.0);
        pieces.sort_by_key(|p| p.start);
        let said: Vec<(&str, bool, bool)> = pieces
            .iter()
            .map(|p| (p.text.as_str(), p.turned, p.outline.is_some()))
            .collect();
        let word = |text| (text, false, false);
        assert_eq!(
            said,
            [word("مرحبا"), word(" "), word("بكم"), ("!", true, true)]
        );
    }
}
