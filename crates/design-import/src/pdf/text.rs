//! Joins positioned glyphs back into lines and paragraphs.
//!
//! A PDF stores where each letter goes, not the text a designer typed.

use crate::bidi;
use std::collections::HashMap;
use std::rc::Rc;
use tandem_i18n::tr;

use hayro_interpret::font::{Glyph, OutlineGlyph, PositionedGlyph};
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::kurbo::{Point, Vec2};

use super::device::Builder;
use super::paint::transform;
use crate::fonts;
use crate::types::{
    BlendMode, Color, LayerKind, Paint, Rect, Text, TextAlign, TextFrame, TextGradient, TextRun,
    TextStroke, TextStyle,
};

#[derive(PartialEq)]
pub(super) struct Face {
    family: String,
    postscript_name: Option<String>,
    weight: u16,
    italic: bool,
}

impl Face {
    pub fn unknown() -> Rc<Face> {
        Rc::new(Face {
            family: "Arial".into(),
            postscript_name: None,
            weight: 400,
            italic: false,
        })
    }
}

/// Fonts already looked at.
#[derive(Default)]
pub(super) struct Faces {
    /// Names found for fonts that do not report their own.
    pub names: HashMap<u128, String>,
    seen: HashMap<u128, Rc<Face>>,
}

impl Faces {
    pub fn of(&mut self, glyph: &OutlineGlyph) -> Rc<Face> {
        let key = glyph.identifier().font_key();
        if let Some(face) = self.seen.get(&key) {
            return face.clone();
        }
        let data = glyph.font_data();
        let name = data
            .as_ref()
            .and_then(|d| d.postscript_name.clone())
            .or_else(|| self.names.get(&key).cloned())
            .unwrap_or_default();
        // Embedded subsets are named like "ABCDEF+Montserrat-Bold", and fonts
        // left out of the file sometimes like "Arial,Bold".
        let name = match name.split_once('+') {
            Some((tag, rest)) if tag.len() == 6 => rest.to_string(),
            _ => name,
        }
        .replace(',', "-");
        let face = if name.is_empty() {
            Face::unknown()
        } else {
            let mut parsed = fonts::parse(&name);
            // The standard PDF fonts, under the names of their usual stand-ins.
            let standard = match parsed.family.as_str() {
                "Helvetica" => Some("Arial"),
                "Times" => Some("Times New Roman"),
                "Courier" => Some("Courier New"),
                _ => None,
            };
            if data.is_none()
                && let Some(family) = standard
            {
                parsed.family = family.into();
                parsed.postscript_name = None;
            }
            let data_weight = data.as_ref().and_then(|d| d.weight);
            let data_italic = data.as_ref().is_some_and(|d| d.is_italic);
            Rc::new(Face {
                family: parsed.family,
                postscript_name: parsed.postscript_name,
                weight: parsed
                    .weight
                    .or_else(|| data_weight.map(|w| w.clamp(100, 900) as u16))
                    .unwrap_or(400),
                italic: parsed.italic.unwrap_or(data_italic),
            })
        };
        self.seen.insert(key, face.clone());
        face
    }
}

pub(super) trait GlyphExt {
    /// The characters this glyph stands for.
    fn as_unicode_text(&self) -> Option<String>;
    fn outline_glyph(&self) -> Option<&OutlineGlyph>;
}

impl GlyphExt for PositionedGlyph<'_> {
    fn as_unicode_text(&self) -> Option<String> {
        let text = match Glyph::as_unicode(self)? {
            BfString::Char(c) => c.to_string(),
            BfString::String(s) => s,
        };
        // Control characters and private use codes say nothing.
        let readable = !text.is_empty()
            && text
                .chars()
                .all(|c| !c.is_control() && !('\u{E000}'..='\u{F8FF}').contains(&c));
        readable.then_some(text)
    }

    fn outline_glyph(&self) -> Option<&OutlineGlyph> {
        match &**self {
            Glyph::Outline(glyph) => Some(glyph),
            Glyph::Type3(_) => None,
        }
    }
}

/// One glyph in document coordinates.
pub(super) struct Placed {
    pub origin: Point,
    /// Unit vector along the baseline.
    pub along: Vec2,
    pub size: f64,
    /// Horizontal scale relative to the height.
    pub stretch: f64,
    pub advance: f64,
    pub letters: String,
    pub face: Rc<Face>,
    pub fill: Option<Color>,
    /// The gradient behind `fill`, in document coordinates.
    pub gradient: Option<Rc<Paint>>,
    pub stroke: Option<(Color, f64)>,
    pub blend: BlendMode,
    pub path: Vec<usize>,
}

impl Placed {
    fn looks_like(&self, other: &Placed) -> bool {
        self.face == other.face
            && self.fill == other.fill
            && self.gradient == other.gradient
            && self.stroke == other.stroke
            && (self.size - other.size).abs() < 0.02 * self.size
    }
}

struct Line {
    glyphs: Vec<Placed>,
    text: String,
    /// Byte position in `text` where each glyph starts.
    starts: Vec<usize>,
    /// Where the line starts on the left.
    origin: Point,
}

impl Line {
    /// Position of a point along and across the baseline of the line.
    fn measure(&self, p: Point) -> (f64, f64) {
        let first = &self.glyphs[0];
        let v = p - self.origin;
        (v.dot(first.along), first.along.cross(v))
    }

    fn end(&self) -> f64 {
        self.glyphs
            .iter()
            .map(|g| self.measure(g.origin).0 + g.advance)
            .fold(0.0, f64::max)
    }

    fn size(&self) -> f64 {
        self.glyphs.iter().map(|g| g.size).fold(0.0, f64::max)
    }

    /// Adds the glyph if it continues this line. Gives it back otherwise.
    fn take(&mut self, glyph: Placed) -> Option<Placed> {
        let last = &self.glyphs[self.glyphs.len() - 1];
        let size = last.size.max(glyph.size);
        if last.path != glyph.path
            || last.blend != glyph.blend
            || last.along.dot(glyph.along) < 0.9999
            || (last.size - glyph.size).abs() > 0.25 * size
        {
            return Some(glyph);
        }
        let (at, across) = self.measure(glyph.origin);
        let (previous, _) = self.measure(last.origin);
        // Fake bold and shadows draw a letter twice almost in the same place.
        if glyph.letters == last.letters
            && (at - previous).abs() < 0.08 * size
            && across.abs() < 0.08 * size
        {
            return None;
        }
        let gap = at - (previous + last.advance);
        if across.abs() > 0.2 * size || gap < -0.6 * size || gap > 1.5 * size {
            return Some(glyph);
        }
        if gap > 0.18 * size && !self.text.ends_with(' ') && glyph.letters != " " {
            self.text.push(' ');
        }
        self.starts.push(self.text.len());
        self.text.push_str(&glyph.letters);
        self.glyphs.push(glyph);
        None
    }

    /// Puts the spaces between words again, now that the space added between
    /// all letters is known: tracked letters are no words of their own.
    fn space_words(&mut self, spacing: f64) {
        let mut text = String::new();
        let mut starts = Vec::with_capacity(self.glyphs.len());
        let mut previous: Option<&Placed> = None;
        for glyph in &self.glyphs {
            if let Some(last) = previous {
                let gap = self.measure(glyph.origin).0 - self.measure(last.origin).0;
                let size = last.size.max(glyph.size);
                if gap - last.advance - spacing > 0.18 * size
                    && !text.ends_with(' ')
                    && glyph.letters != " "
                {
                    text.push(' ');
                }
            }
            starts.push(text.len());
            text.push_str(&glyph.letters);
            previous = Some(glyph);
        }
        (self.text, self.starts) = (text, starts);
    }

    fn new(glyph: Placed) -> Line {
        Line {
            text: glyph.letters.clone(),
            starts: vec![0],
            origin: glyph.origin,
            glyphs: vec![glyph],
        }
    }

    fn reads_leftwards(&self) -> bool {
        self.text.chars().any(bidi::is_right_to_left)
    }

    /// Takes in `other` if the two are parts of one right-to-left line, whose
    /// words a file may write from right to left, each letter left to right.
    fn join(&mut self, other: Line) -> Option<Line> {
        let (a, b) = (&self.glyphs[0], &other.glyphs[0]);
        let size = a.size.max(b.size);
        if !(self.reads_leftwards() || other.reads_leftwards())
            || a.path != b.path
            || a.blend != b.blend
            || a.along.dot(b.along) < 0.9999
            || (a.size - b.size).abs() > 0.25 * size
        {
            return Some(other);
        }
        let (start, across) = self.measure(other.origin);
        let left = self
            .glyphs
            .iter()
            .map(|g| self.measure(g.origin).0)
            .fold(0.0, f64::min);
        let end = start + other.end();
        let gap = (start - self.end()).max(left - end);
        if across.abs() > 0.2 * size || !(-0.6 * size..=1.5 * size).contains(&gap) {
            return Some(other);
        }
        if start < 0.0 {
            self.origin = other.origin;
        }
        self.glyphs.extend(other.glyphs);
        // Only so that it is known which way it reads; it is written again below.
        self.text.push_str(&other.text);
        None
    }

    /// Writes a right-to-left line in the order it is read.
    fn read_leftwards(&mut self) {
        let mut placed: Vec<(f64, Placed)> = std::mem::take(&mut self.glyphs)
            .into_iter()
            .map(|g| {
                let v = g.origin - self.origin;
                (v.dot(g.along), g)
            })
            .collect();
        placed.sort_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, leftmost)) = placed.first() {
            self.origin = leftmost.origin;
        }
        // Marks go where their letter goes, after it.
        let marks = |g: &Placed| !g.letters.is_empty() && g.letters.chars().all(bidi::is_mark);
        let mut clusters: Vec<(String, Vec<Placed>)> = Vec::new();
        let mut loose: Vec<Placed> = Vec::new();
        let mut reached: Option<f64> = None;
        for (at, glyph) in placed {
            if marks(&glyph) {
                match clusters.last_mut() {
                    Some(cluster) => cluster.1.push(glyph),
                    None => loose.push(glyph),
                }
                continue;
            }
            let space = glyph.letters == " ";
            if let Some(end) = reached
                && at - end > 0.18 * glyph.size
                && !space
                && clusters.last().is_some_and(|c| c.0 != " ")
            {
                clusters.push((" ".into(), Vec::new()));
            }
            reached = Some(at + glyph.advance);
            let mut held = vec![glyph];
            held.append(&mut loose);
            clusters.push((held[0].letters.clone(), held));
        }
        if !loose.is_empty() {
            clusters.push((String::new(), loose));
        }
        bidi::logical(&mut clusters, |c| &c.0);
        let mut text = String::new();
        let mut starts = Vec::new();
        for (letters, glyphs) in clusters {
            if glyphs.is_empty() && !text.ends_with(' ') {
                text.push_str(&letters);
            }
            for glyph in glyphs {
                starts.push(text.len());
                text.push_str(&glyph.letters);
                self.glyphs.push(glyph);
            }
        }
        (self.text, self.starts) = (text, starts);
    }
}

/// Lines that read as one paragraph.
struct Block {
    lines: Vec<Line>,
    align: Option<TextAlign>,
    step: Option<f64>,
}

impl Block {
    /// Adds the line if it is the next one of this paragraph.
    fn take(&mut self, line: Line) -> Option<Line> {
        let previous = &self.lines[self.lines.len() - 1];
        let (a, b) = (&previous.glyphs[0], &line.glyphs[0]);
        let size = a.size;
        if a.path != b.path
            || a.blend != b.blend
            || a.face.family != b.face.family
            || a.along.dot(b.along) < 0.9999
            || (previous.size() - line.size()).abs() > 0.05 * size
        {
            return Some(line);
        }
        let (start, down) = previous.measure(b.origin);
        let steady = self
            .step
            .is_none_or(|step| (down - step).abs() < 0.08 * size);
        if !(0.8 * size..=2.2 * size).contains(&down) || !steady {
            return Some(line);
        }
        let (end, previous_end) = (start + line.end(), previous.end());
        // How far the two lines are from sharing a left edge, a middle or a
        // right edge.
        let misses = [
            (TextAlign::Left, start.abs()),
            (TextAlign::Center, (start + end - previous_end).abs() / 2.0),
            (TextAlign::Right, (end - previous_end).abs()),
        ]
        .into_iter()
        .filter(|(align, miss)| *miss < 0.3 * size && self.align.is_none_or(|a| a == *align));
        let misses: Vec<_> = misses.collect();
        let best = misses.iter().map(|m| m.1).reduce(f64::min);
        let Some(best) = best else {
            return Some(line);
        };
        // Lines of equal length fit every way, so a later one decides.
        let mut closest = misses.iter().filter(|m| m.1 < best + 0.05 * size);
        if let (Some(&(align, _)), None) = (closest.next(), closest.next()) {
            self.align = Some(align);
        }
        self.step = Some(down);
        self.lines.push(line);
        None
    }
}

pub(super) fn layout(builder: &mut Builder<'_, '_>, glyphs: Vec<Placed>) {
    let mut lines: Vec<Line> = Vec::new();
    for glyph in glyphs {
        let rest = match lines.last_mut() {
            Some(line) => line.take(glyph),
            None => Some(glyph),
        };
        if let Some(glyph) = rest {
            lines.push(Line::new(glyph));
        }
    }
    let mut joined: Vec<Line> = Vec::with_capacity(lines.len());
    for line in lines {
        let rest = match joined.last_mut() {
            Some(last) => last.join(line),
            None => Some(line),
        };
        joined.extend(rest);
    }
    for line in &mut joined {
        if line.reads_leftwards() {
            line.read_leftwards();
        }
    }
    let mut blocks: Vec<Block> = Vec::new();
    for line in joined {
        if line.text.trim().is_empty() {
            continue;
        }
        let rest = match blocks.last_mut() {
            Some(block) => block.take(line),
            None => Some(line),
        };
        if let Some(line) = rest {
            blocks.push(Block {
                lines: vec![line],
                align: None,
                step: None,
            });
        }
    }
    for block in blocks {
        emit(builder, block);
    }
}

fn median(mut values: Vec<f64>) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn emit(builder: &mut Builder<'_, '_>, mut block: Block) {
    let align = block.align.unwrap_or(TextAlign::Left);
    let first_line = &block.lines[0];
    let first = &first_line.glyphs[0];
    let (along, size) = (first.along, first.size);
    let down = Vec2::new(-along.y, along.x);
    // The anchor the alignment holds still.
    let anchor = first_line.origin
        + along
            * match align {
                TextAlign::Center => first_line.end() / 2.0,
                TextAlign::Right => first_line.end(),
                _ => 0.0,
            };
    // Extra space between letters, beyond what the font asks for.
    let gaps: Vec<f64> = block
        .lines
        .iter()
        // Joined letters are never spaced apart.
        .filter(|line| !line.reads_leftwards())
        .flat_map(|line| {
            line.glyphs.windows(2).map(|pair| {
                line.measure(pair[1].origin).0 - line.measure(pair[0].origin).0 - pair[0].advance
            })
        })
        .filter(|gap| gap.abs() < 0.15 * size.max(1.0) * 3.0)
        .collect();
    let spacing = median(gaps);
    let spacing = if spacing.abs() > 0.02 * size {
        spacing
    } else {
        0.0
    };
    if spacing > 0.0 {
        for line in block.lines.iter_mut().filter(|l| !l.reads_leftwards()) {
            line.space_words(spacing);
        }
    }
    let first_line = &block.lines[0];
    let first = &first_line.glyphs[0];
    if (first.stretch - 1.0).abs() > 0.03 {
        builder.report.approximated(
            "pdf.stretched-text",
            None,
            tr("Horizontally stretched text is shown unstretched."),
        );
    }

    let mut content = String::new();
    let mut runs: Vec<TextRun> = Vec::new();
    let style = |g: &Placed| TextStyle {
        font_family: g.face.family.clone(),
        postscript_name: g.face.postscript_name.clone(),
        size: (g.size * 100.0).round() / 100.0,
        weight: g.face.weight,
        italic: g.face.italic,
        color: g.fill,
        stroke: g.stroke.map(|(color, width)| TextStroke { color, width }),
        letter_spacing: spacing,
        underline: false,
        strikethrough: false,
        rise: 0.0,
        small_caps: false,
        no_ligatures: false,
    };
    let (mut left, mut right) = (f64::MAX, f64::MIN);
    for (number, line) in block.lines.iter().enumerate() {
        if number > 0 {
            content.push('\n');
        }
        let base = content.len();
        content.push_str(&line.text);
        let mut previous: Option<&Placed> = None;
        for (glyph, start) in line.glyphs.iter().zip(&line.starts) {
            if previous.is_none_or(|p| !p.looks_like(glyph)) {
                runs.push(TextRun {
                    start: base + start,
                    end: base + start,
                    style: style(glyph),
                });
            }
            previous = Some(glyph);
        }
        let begin = first_line.measure(line.origin).0;
        left = left.min(begin);
        right = right.max(begin + line.end());
    }
    // Runs cover the whole content, line breaks and inserted spaces included.
    for i in 0..runs.len() {
        runs[i].end = runs.get(i + 1).map_or(content.len(), |next| next.start);
    }
    if let Some(run) = runs.first_mut() {
        run.start = 0;
    }

    let flat = content.to_lowercase().replace(['\n', ' '], "");
    if flat.contains("savedwithoutpdfcontent") {
        builder.shared.placeholder = true;
    }

    let lines = block.lines.len() as f64;
    let height = block.step.unwrap_or(0.0) * (lines - 1.0);
    let corners = [
        (left, -0.8 * size),
        (right, -0.8 * size),
        (left, height + 0.25 * size),
        (right, height + 0.25 * size),
    ]
    .map(|(x, y)| first_line.origin + along * x + down * y);
    let bounds = corners
        .iter()
        .map(|p| Rect::new(p.x, p.y, 0.0, 0.0))
        .reduce(Rect::union)
        .unwrap_or_default();

    let name: String = content
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(40)
        .collect();
    let opacity_of = |c: Option<Color>| c.map(|c| c.a);
    let alpha = opacity_of(first.fill)
        .or_else(|| first.stroke.map(|(c, _)| c.a))
        .unwrap_or(255);
    // Opacity belongs to the layer.
    for run in &mut runs {
        if let Some(color) = &mut run.style.color
            && color.a == alpha
        {
            color.a = 255;
        }
        if let Some(stroke) = &mut run.style.stroke
            && stroke.color.a == alpha
        {
            stroke.color.a = 255;
        }
    }
    let place =
        hayro_interpret::kurbo::Affine::new([along.x, along.y, down.x, down.y, anchor.x, anchor.y]);
    // One gradient for every letter fills the block as it filled them.
    let mut letters = block.lines.iter().flat_map(|l| &l.glyphs);
    let gradient = first
        .gradient
        .as_ref()
        .filter(|g| letters.all(|l| l.gradient.as_ref() == Some(*g)));
    let gradient = gradient.map(|paint| {
        let back = transform(place.inverse());
        let mut paint = Paint::clone(paint);
        if let Paint::LinearGradient { transform, .. } | Paint::RadialGradient { transform, .. } =
            &mut paint
        {
            *transform = back.then_inner(transform);
        }
        TextGradient {
            paint,
            boxed: false,
        }
    });
    if gradient.is_none()
        && block
            .lines
            .iter()
            .any(|l| l.glyphs.iter().any(|g| g.gradient.is_some()))
    {
        builder.report.approximated(
            "pdf.gradient-text",
            None,
            tr("Gradient filled text uses one color."),
        );
    }
    let text = Text {
        content,
        runs,
        align,
        frame: TextFrame::Point,
        line_height: block.step,
        warp: None,
        anchor: Default::default(),
        gradient,
        path: None,
    };
    let (path, mode) = (first.path.clone(), first.blend);
    if let Some(mut layer) = builder.layer(name, LayerKind::Text(text), transform(place), bounds) {
        layer.opacity = f32::from(alpha) / 255.0;
        layer.blend_mode = mode;
        builder.push(path, layer);
    }
}
