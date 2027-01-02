//! Turns imported text into the app's text box.

use design_import as di;
use tandem_core::outline;
use tandem_core::props::{OnPath, TextAlign, WarpStyle};
use tandem_core::vector_tools::effects::Warp;
use tandem_core::vector_tools::kurbo::Affine;
use tandem_core::vector_tools::text_path::distance_at;
use tandem_core::vector_tools::{Path, Point};
use tandem_core::{ListStyle, Props, Rect, StyleRun, TextEngine, TypeFeatures};

use crate::shapes::{affine, outline_of};

/// The text box that shows one piece of imported text, in the layer's local
/// coordinates.
/// The text's gradient, with coordinates that run over `block`'s box from
/// (0, 0) at one corner to `size` at the other.
pub(crate) fn gradient_over(
    gradient: &di::TextGradient,
    block: &Block,
    height: f32,
    size: (f64, f64),
) -> di::Paint {
    let (w, h) = (f64::from(block.width), f64::from(height));
    let (sx, sy) = (size.0 / w.max(1e-6), size.1 / h.max(1e-6));
    let to_box = if gradient.boxed {
        di::Transform {
            a: size.0,
            d: size.1,
            ..di::Transform::IDENTITY
        }
    } else {
        di::Transform {
            a: sx,
            d: sy,
            e: -f64::from(block.x) * sx,
            f: -f64::from(block.y) * sy,
            ..di::Transform::IDENTITY
        }
    };
    let mut paint = gradient.paint.clone();
    if let di::Paint::LinearGradient { transform, .. }
    | di::Paint::RadialGradient { transform, .. } = &mut paint
    {
        *transform = to_box.then_inner(transform);
    }
    paint
}

/// The box of the line that `path` describes and how the app lays text on it.
/// `to` takes the text's local units into the space the box is wanted in,
/// stretching lengths by `scale`.
pub(crate) fn along(
    path: &di::TextOnPath,
    to: Affine,
    scale: f64,
    align: TextAlign,
) -> Option<(Rect, OnPath)> {
    let line = Path::from_bez(&(to * affine(&path.transform) * outline_of(&path.geometry)));
    // The app follows one stretch of line.
    let first = line.subpaths.first()?.clone();
    let line = Path::new(vec![first.clone()]);
    let length = line.length();
    if !(length.is_finite() && length > 0.0) {
        return None;
    }
    let start = if path.relative {
        path.offset * length
    } else {
        path.offset * scale
    };
    let offset = if first.closed {
        // The app measures from the top of a closed line, or from its bottom
        // when flipped.
        let mut run = first;
        if path.flip {
            run.reverse();
        }
        let bounds = Path::new(vec![run.clone()]).bounds()?;
        let y = if path.flip { bounds.y1 } else { bounds.y0 };
        (start - distance_at(&run, Point::new(bounds.center().x, y))) / length
    } else {
        // It also shares out what the words leave of the line by their
        // alignment, which moves the anchor by the whole length times that.
        start / length
            - match align {
                TextAlign::Left => 0.0,
                TextAlign::Center => 0.5,
                TextAlign::Right => 1.0,
            }
    };
    let (unit, rect) = outline::split(&line)?;
    let on_path = OnPath {
        path: unit,
        offset: offset as f32,
        flip: path.flip,
    };
    Some((rect, on_path))
}

pub(crate) struct Block {
    /// Lengths in `props` are local units.
    pub props: Props,
    pub size: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
}

impl Block {
    pub fn new(engine: &mut TextEngine, text: &di::Text) -> Option<Block> {
        let listed = as_list(text);
        let (text, list) = match &listed {
            Some((text, list)) => (text, *list),
            None => (text, ListStyle::Off),
        };
        // The layer takes the style of most of the letters; other words get
        // runs of their own.
        let letters = |style: &di::TextStyle| -> usize {
            text.runs
                .iter()
                .filter(|r| looks_like(&r.style, style))
                .map(|r| r.end.saturating_sub(r.start))
                .sum()
        };
        let style = &text.runs.iter().max_by_key(|r| letters(&r.style))?.style;
        let size = style.size as f32;
        if size <= 0.0 || !size.is_finite() || text.content.trim().is_empty() {
            return None;
        }
        let align = match text.align {
            di::TextAlign::Center => TextAlign::Center,
            di::TextAlign::Right => TextAlign::Right,
            _ => TextAlign::Left,
        };
        let rgba = |c: di::Color| [c.r, c.g, c.b, c.a];
        let mut props = Props {
            text: text.content.replace("\r\n", "\n").replace('\r', "\n"),
            font_family: family(engine, &style.font_family),
            font_size: size,
            bold: style.weight >= 600,
            italic: style.italic,
            underline: style.underline,
            strikethrough: style.strikethrough,
            align,
            tracking: tracking(style),
            features: features(style),
            list,
            line_height: text
                .line_height
                .map_or(1.2, |h| (h as f32 / size).clamp(0.5, 4.0)),
            fill: style.color.map_or([0, 0, 0, 0], rgba),
            ..Props::default()
        };
        if let Some(stroke) = &style.stroke {
            props.stroke = rgba(stroke.color);
            // The app draws outlines outside the letters only.
            props.stroke_width = stroke.width as f32 / 2.0;
        }
        props.runs = word_styles(engine, text, style, holds_words(text));
        let mut block = match text.frame {
            di::TextFrame::Area { width, height } => {
                let width = width as f32;
                // How far down the box the lines start.
                let y = match text.anchor {
                    di::TextAnchor::Top => 0.0,
                    anchor => {
                        let spare = height as f32 - engine.height(&props, size, width);
                        match anchor {
                            di::TextAnchor::Middle => spare / 2.0,
                            _ => spare,
                        }
                    }
                };
                Block {
                    props,
                    size,
                    x: 0.0,
                    y,
                    width,
                }
            }
            di::TextFrame::Point => {
                // Wide enough that no line wraps, anchored as the source was.
                // Spaced letters each take their space, the last one too,
                // which the ink does not reach.
                let spaced = props.tracking.max(0.0) / 1000.0 * size;
                let width = measure(engine, &props, size) + size * 0.3 + spaced;
                let x = match align {
                    TextAlign::Left => 0.0,
                    TextAlign::Center => -width / 2.0,
                    TextAlign::Right => -width,
                };
                let y = -baseline(engine, &props, size);
                Block {
                    props,
                    size,
                    x,
                    y,
                    width,
                }
            }
        };
        // Set last, so that bending does not move where the box is put.
        if let Some(warp) = &text.warp {
            block.props.warp = WarpStyle {
                shape: warp_shape(warp.shape),
                bend: warp.bend as f32,
            };
        }
        Some(block)
    }
}

/// Hebrew, Arabic and their kin.
fn reads_leftwards(c: char) -> bool {
    matches!(c, '\u{0591}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFE}')
}

/// How far to move boxed lines so that their baselines land where PowerPoint
/// puts them: it splits the height of a line as the font splits its own, and
/// the app leaves as much room above the letters as below.
pub(crate) fn office_shift(engine: &mut TextEngine, block: &Block) -> f32 {
    let pieces = engine.pieces(&block.props, block.size, block.width);
    let Some(first) = pieces.first() else {
        return 0.0;
    };
    let share = engine.font_file(first.font).and_then(|file| {
        let face = ttf_parser::Face::parse(&file.data, file.index).ok()?;
        let (up, down) = (
            f32::from(face.ascender()),
            f32::from(face.descender()).abs(),
        );
        (up > 0.0).then_some(up / (up + down))
    });
    let line = block.props.line_height * first.size;
    // Lines left empty at the start have no piece, but do push it down.
    let text = &block.props.text;
    let blank = text.len() - text.trim_start().len();
    let above = text[..blank].matches('\n').count() as f32;
    let baseline = first.baseline - above * block.props.line_height * block.size;
    share.map_or(0.0, |share| line * share - baseline)
}

fn warp_shape(shape: di::WarpShape) -> Warp {
    match shape {
        di::WarpShape::Arc => Warp::Arc,
        di::WarpShape::ArcLower => Warp::ArcLower,
        di::WarpShape::ArcUpper => Warp::ArcUpper,
        di::WarpShape::Bulge => Warp::Bulge,
        di::WarpShape::Flag => Warp::Flag,
        di::WarpShape::Wave => Warp::Wave,
        di::WarpShape::Rise => Warp::Rise,
        di::WarpShape::Squeeze => Warp::Squeeze,
    }
}

/// Splits point text that mixes sizes, fonts, outlines or spacing, which one
/// layer cannot hold, into pieces placed as they were. Each piece comes with its
/// offset from the text's origin. `None` when there is nothing to split.
pub(crate) fn split_styles(
    engine: &mut TextEngine,
    text: &di::Text,
) -> Option<Vec<(di::Text, f64, f64)>> {
    // Wrapped text would need the source program's line breaks, and pieces of
    // warped text would each bend on their own.
    if !matches!(text.frame, di::TextFrame::Point) || text.warp.is_some() || text.path.is_some() {
        return None;
    }
    let first = &text.runs.first()?.style;
    if first.rise == 0.0 && holds_all_styles(text) {
        return None;
    }
    // The stretch of the text from `from` to `to`, with its styles.
    let piece = |from: usize, to: usize, align, line_height| di::Text {
        content: text.content[from..to].to_string(),
        runs: text
            .runs
            .iter()
            .filter(|r| r.start.max(from) < r.end.min(to))
            .map(|r| di::TextRun {
                start: r.start.max(from) - from,
                end: r.end.min(to) - from,
                // A piece is placed at its height, so it is not raised again.
                style: di::TextStyle {
                    rise: 0.0,
                    ..r.style.clone()
                },
            })
            .collect(),
        align,
        frame: di::TextFrame::Point,
        line_height,
        warp: None,
        anchor: Default::default(),
        // Laid over the whole text, so a part of it cannot take it along.
        gradient: None,
        path: None,
    };

    let mut pieces: Vec<(di::Text, f64, f64)> = Vec::new();
    // Where the last piece can still take another line of its style.
    let mut open = false;
    let (mut start, mut baseline, mut size) = (0, 0.0, first.size);
    for (number, line) in text.content.split('\n').enumerate() {
        let end = start + line.len();
        // The line's stretches that one layer each can hold.
        let mut parts: Vec<(usize, usize, &di::TextStyle)> = Vec::new();
        for run in &text.runs {
            let (from, to) = (run.start.max(start), run.end.min(end));
            if from >= to {
                continue;
            }
            match parts.last_mut() {
                Some(last) if shares_layer(last.2, &run.style) => last.1 = to,
                _ => parts.push((from, to, &run.style)),
            }
        }
        start = end + 1;
        size = parts
            .iter()
            .map(|p| p.2.size)
            .reduce(f64::max)
            .unwrap_or(size);
        let leading = text.line_height.unwrap_or(size * 1.2);
        if number > 0 {
            baseline += leading;
        }
        match parts[..] {
            [] => open = false,
            [(from, to, style)] => {
                let words = &text.content[from..to];
                match pieces.last_mut() {
                    Some((last, _, _))
                        if open
                            && style.rise == 0.0
                            && shares_layer(&last.runs[0].style, style)
                            && last.line_height == Some(leading) =>
                    {
                        last.content.push('\n');
                        let at = last.content.len();
                        let line = piece(from, to, text.align, None);
                        last.content.push_str(&line.content);
                        last.runs.extend(line.runs.into_iter().map(|mut r| {
                            (r.start, r.end) = (r.start + at, r.end + at);
                            r
                        }));
                    }
                    _ if !words.trim().is_empty() => {
                        let own = piece(from, to, text.align, Some(leading));
                        pieces.push((own, 0.0, baseline - style.rise));
                        open = style.rise == 0.0;
                    }
                    _ => open = false,
                }
            }
            _ => {
                open = false;
                let widths: Vec<f64> = parts
                    .iter()
                    .map(|&(from, to, _)| advance(engine, &piece(from, to, text.align, None)))
                    .collect();
                let total: f64 = widths.iter().sum();
                let mut x = match text.align {
                    di::TextAlign::Center => -total / 2.0,
                    di::TextAlign::Right => -total,
                    _ => 0.0,
                };
                for (&(from, to, style), width) in parts.iter().zip(widths) {
                    let words = &text.content[from..to];
                    let trimmed = words.trim_start();
                    if !trimmed.is_empty() {
                        let spaces = &words[..words.len() - trimmed.len()];
                        let at = from + spaces.len();
                        let lead = advance(engine, &piece(from, at, text.align, None));
                        let end = at + trimmed.trim_end().len();
                        let own = piece(at, end, di::TextAlign::Left, Some(leading));
                        pieces.push((own, x + lead, baseline - style.rise));
                    }
                    x += width;
                }
            }
        }
    }
    Some(pieces)
}

/// Whether words of `text` can keep fonts of their own in one layer: boxed
/// text wraps as one, and a single line has nowhere to go out of step.
fn holds_words(text: &di::Text) -> bool {
    matches!(text.frame, di::TextFrame::Area { .. })
        || (text.path.is_none() && !text.content.contains(['\n', '\r']))
}

/// Whether one layer shows every style the text has.
pub(crate) fn holds_all_styles(text: &di::Text) -> bool {
    let words = holds_words(text);
    // A line of point text with two sizes is a layer for each, to be moved on
    // its own. Not one read from right to left, whose pieces would be laid out
    // the wrong way round.
    let sizes = matches!(text.frame, di::TextFrame::Area { .. })
        || (words && text.content.chars().any(reads_leftwards));
    let first = text.runs.first();
    first.is_none_or(|first| {
        text.runs.iter().all(|r| {
            let mut own = r.style.clone();
            // Boxed text holds these word by word.
            if sizes {
                own.size = first.style.size;
            }
            if words {
                own.font_family.clone_from(&first.style.font_family);
            }
            shares_layer(&own, &first.style)
        })
    })
}

/// What the runs of `text` have that the layer's own `style` does not, as the
/// app's word styles.
fn word_styles(
    engine: &mut TextEngine,
    text: &di::Text,
    style: &di::TextStyle,
    boxed: bool,
) -> Vec<StyleRun> {
    let mut runs: Vec<StyleRun> = Vec::new();
    // Positions count characters of the text as the layer holds it.
    let count = |upto: usize| {
        text.content.get(..upto).map(|before| {
            let before = before.replace("\r\n", "\n");
            before.chars().count() as u32
        })
    };
    let rgba = |c: Option<di::Color>| c.map_or([0, 0, 0, 0], |c| [c.r, c.g, c.b, c.a]);
    for run in &text.runs {
        let own = &run.style;
        let bold = own.weight >= 600;
        let changed = StyleRun {
            bold: (bold != (style.weight >= 600)).then_some(bold),
            italic: (own.italic != style.italic).then_some(own.italic),
            underline: (own.underline != style.underline).then_some(own.underline),
            strikethrough: (own.strikethrough != style.strikethrough).then_some(own.strikethrough),
            fill: (own.color != style.color).then_some(rgba(own.color)),
            font: (boxed && own.font_family != style.font_family)
                .then(|| family(engine, &own.font_family)),
            scale: (boxed && own.size != style.size).then_some((own.size / style.size) as f32),
            ..StyleRun::default()
        };
        if changed == StyleRun::default() {
            continue;
        }
        let (Some(start), Some(end)) = (count(run.start), count(run.end)) else {
            continue;
        };
        if start < end {
            runs.push(StyleRun {
                start,
                end,
                ..changed
            });
        }
    }
    runs
}

/// Whether one layer can hold both styles, its words differing only in what the
/// app's word styles say.
fn shares_layer(a: &di::TextStyle, b: &di::TextStyle) -> bool {
    a.size == b.size
        && a.font_family == b.font_family
        && a.stroke == b.stroke
        && a.letter_spacing == b.letter_spacing
        && a.rise == b.rise
        && a.small_caps == b.small_caps
        && a.no_ligatures == b.no_ligatures
}

/// Whether two styles look the same in the app.
fn looks_like(a: &di::TextStyle, b: &di::TextStyle) -> bool {
    a.size == b.size
        && a.font_family == b.font_family
        && (a.weight >= 600) == (b.weight >= 600)
        && a.italic == b.italic
        && a.underline == b.underline
        && a.strikethrough == b.strikethrough
        && a.color == b.color
        && a.stroke == b.stroke
        && a.letter_spacing == b.letter_spacing
        && a.rise == b.rise
        && a.small_caps == b.small_caps
        && a.no_ligatures == b.no_ligatures
}

/// How far a line of one style moves the pen.
fn advance(engine: &mut TextEngine, text: &di::Text) -> f64 {
    // A stretch of no characters has no style, and moves nothing.
    let Some(style) = text.runs.first().map(|r| &r.style) else {
        return 0.0;
    };
    let size = style.size as f32;
    let props = Props {
        text: text.content.clone(),
        font_family: family(engine, &style.font_family),
        bold: style.weight >= 600,
        italic: style.italic,
        underline: style.underline,
        strikethrough: style.strikethrough,
        tracking: tracking(style),
        features: features(style),
        ..Props::default()
    };
    engine
        .glyphs(&props, size)
        .iter()
        .map(|(width, _)| f64::from(*width))
        .sum()
}

fn features(style: &di::TextStyle) -> TypeFeatures {
    TypeFeatures {
        small_caps: style.small_caps,
        no_ligatures: style.no_ligatures,
        ..TypeFeatures::default()
    }
}

/// The text without the markers typed at the start of its lines, and the kind
/// of list they make, so that the app keeps the list up as it is edited. Only
/// when every line with words has the next marker of one kind.
fn as_list(text: &di::Text) -> Option<(di::Text, ListStyle)> {
    if text.align != di::TextAlign::Left || text.path.is_some() || text.warp.is_some() {
        return None;
    }
    let mut at = 0;
    let mut markers: Vec<(usize, usize)> = Vec::new();
    let mut list = ListStyle::Off;
    for line in text.content.split('\n') {
        if !line.trim().is_empty() {
            let number = markers.len() + 1;
            let letter = char::from(b'a' + u8::try_from(markers.len()).ok()?.min(25));
            let kinds = [
                (ListStyle::Bullets, "• ".to_string()),
                (ListStyle::Dashes, "– ".to_string()),
                (ListStyle::Numbers, format!("{number}. ")),
                (ListStyle::Letters, format!("{letter}. ")),
            ];
            let (kind, marker) = kinds.iter().find(|(kind, marker)| {
                (list == ListStyle::Off || *kind == list)
                    && line.starts_with(marker.as_str())
                    && !line[marker.len()..].trim().is_empty()
            })?;
            list = *kind;
            markers.push((at, marker.len()));
        }
        at += line.len() + 1;
    }
    // One line that starts like this may be no list at all.
    if markers.len() < 2 || markers.len() > 26 && list == ListStyle::Letters {
        return None;
    }
    // Where a position of the old text is in the new one.
    let moved = |old: usize| {
        let gone: usize = markers
            .iter()
            .map(|&(start, length)| old.saturating_sub(start).min(length))
            .sum();
        old - gone
    };
    let mut out = text.clone();
    for &(start, length) in markers.iter().rev() {
        out.content.replace_range(start..start + length, "");
    }
    for run in &mut out.runs {
        (run.start, run.end) = (moved(run.start), moved(run.end));
    }
    out.runs.retain(|run| run.start < run.end);
    Some((out, list))
}

/// Thousandths of the font size, so it follows the text when resized.
fn tracking(style: &di::TextStyle) -> f32 {
    (style.letter_spacing / style.size * 1000.0).clamp(-500.0, 2000.0) as f32
}

/// The installed family with this name, so that spelling differences such as
/// case or spaces do not make the app fall back to another font.
pub(crate) fn family(engine: &TextEngine, wanted: &str) -> String {
    let plain = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let installed = |key: &str| engine.families().iter().find(|f| plain(f) == key);
    let key = plain(wanted);
    installed(&key)
        .or_else(|| {
            let twins = TWINS.iter().find(|twins| twins.contains(&key.as_str()))?;
            twins.iter().find_map(|twin| installed(twin))
        })
        .cloned()
        .unwrap_or_else(|| wanted.to_string())
}

/// Families drawn to the same widths, so text set in one keeps its lines in
/// another. PDF files often name the first of each, which not every computer
/// has. The first three also stand for the kinds web drawings ask for.
const TWINS: [&[&str]; 5] = [
    &["helvetica", "arial", "liberationsans", "arimo", "sansserif"],
    &[
        "times",
        "timesnewroman",
        "liberationserif",
        "tinos",
        "serif",
    ],
    &[
        "courier",
        "couriernew",
        "liberationmono",
        "cousine",
        "monospace",
    ],
    &["calibri", "carlito"],
    &["cambria", "caladea"],
];

pub(crate) fn has_family(engine: &TextEngine, name: &str) -> bool {
    engine.families().iter().any(|f| f == name)
}

/// How far right the longest line reaches.
pub(crate) fn measure(engine: &mut TextEngine, props: &Props, size: f32) -> f32 {
    let left = Props {
        align: TextAlign::Left,
        ..props.clone()
    };
    engine
        .path(&left, size, 1_000_000.0)
        .map_or(size, |p| p.bounds().right())
}

/// Distance from the top of a text box to the first baseline.
fn baseline(engine: &mut TextEngine, props: &Props, size: f32) -> f32 {
    // A larger word lowers the line it is on, so the whole first line is tried,
    // every letter made one that ends on the baseline.
    let sized = props
        .runs
        .iter()
        .any(|r| r.scale.is_some() || r.font.is_some());
    let text = if sized {
        let first = props.text.split('\n').next().unwrap_or_default();
        first.chars().map(|_| 'H').collect()
    } else {
        "H".into()
    };
    // Lines under or through the letters would count as part of them.
    let probe = Props {
        text,
        align: TextAlign::Left,
        underline: false,
        strikethrough: false,
        list: ListStyle::Off,
        ..props.clone()
    };
    engine
        .path(&probe, size, 1_000_000.0)
        .map_or(size * 0.9, |p| p.bounds().bottom())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_left_empty_at_the_start_does_not_move_boxed_text_up() {
        let mut engine = TextEngine::new();
        let mut shift = |text: &str| {
            let block = Block {
                props: Props {
                    text: text.to_string(),
                    font_size: 40.0,
                    line_height: 1.2,
                    ..Props::default()
                },
                size: 40.0,
                x: 0.0,
                y: 0.0,
                width: 600.0,
            };
            office_shift(&mut engine, &block)
        };
        assert!((shift("\n\nTitle") - shift("Title")).abs() < 0.5);
    }
}
