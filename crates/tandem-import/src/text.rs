//! Turns imported text into the app's text box.

use design_import as di;
use tandem_core::props::{TextAlign, WarpStyle};
use tandem_core::vector_tools::effects::Warp;
use tandem_core::{Props, TextEngine};

/// The text box that shows one piece of imported text, in the layer's local
/// coordinates.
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
        // The app has one style per text layer: take the most used one.
        let run = text
            .runs
            .iter()
            .max_by_key(|r| r.end.saturating_sub(r.start))?;
        let style = &run.style;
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
        let mut block = match text.frame {
            di::TextFrame::Area { width, height: _ } => Block {
                props,
                size,
                x: 0.0,
                y: 0.0,
                width: width as f32,
            },
            di::TextFrame::Point => {
                // Wide enough that no line wraps, anchored as the source was.
                let width = measure(engine, &props, size) + size * 0.3;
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

/// Splits point text that mixes styles, which one layer cannot hold, into
/// pieces of one style each, placed as they were. Each piece comes with its
/// offset from the text's origin. `None` when there is nothing to split.
pub(crate) fn split_styles(
    engine: &mut TextEngine,
    text: &di::Text,
) -> Option<Vec<(di::Text, f64, f64)>> {
    // Wrapped text would need the source program's line breaks, and pieces of
    // warped text would each bend on their own.
    if !matches!(text.frame, di::TextFrame::Point) || text.warp.is_some() {
        return None;
    }
    let first = &text.runs.first()?.style;
    if text.runs.iter().all(|r| looks_like(&r.style, first)) {
        return None;
    }
    let piece = |content: &str, style: &di::TextStyle, align, line_height| di::Text {
        content: content.to_string(),
        runs: vec![di::TextRun {
            start: 0,
            end: content.len(),
            style: style.clone(),
        }],
        align,
        frame: di::TextFrame::Point,
        line_height,
        warp: None,
    };

    let mut pieces: Vec<(di::Text, f64, f64)> = Vec::new();
    // Where the last piece can still take another line of its style.
    let mut open = false;
    let (mut start, mut baseline, mut size) = (0, 0.0, first.size);
    for (number, line) in text.content.split('\n').enumerate() {
        let end = start + line.len();
        // The line's stretches of one look.
        let mut parts: Vec<(usize, usize, &di::TextStyle)> = Vec::new();
        for run in &text.runs {
            let (from, to) = (run.start.max(start), run.end.min(end));
            if from >= to {
                continue;
            }
            match parts.last_mut() {
                Some(last) if looks_like(last.2, &run.style) => last.1 = to,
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
                            && looks_like(&last.runs[0].style, style)
                            && last.line_height == Some(leading) =>
                    {
                        last.content.push('\n');
                        last.content.push_str(words);
                        last.runs[0].end = last.content.len();
                    }
                    _ if !words.trim().is_empty() => {
                        let own = piece(words, style, text.align, Some(leading));
                        pieces.push((own, 0.0, baseline));
                        open = true;
                    }
                    _ => open = false,
                }
            }
            _ => {
                open = false;
                let widths: Vec<f64> = parts
                    .iter()
                    .map(|&(from, to, style)| {
                        advance(
                            engine,
                            &piece(&text.content[from..to], style, text.align, None),
                        )
                    })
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
                        let lead = advance(engine, &piece(spaces, style, text.align, None));
                        let own = piece(
                            trimmed.trim_end(),
                            style,
                            di::TextAlign::Left,
                            Some(leading),
                        );
                        pieces.push((own, x + lead, baseline));
                    }
                    x += width;
                }
            }
        }
    }
    Some(pieces)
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
}

/// How far a line of one style moves the pen.
fn advance(engine: &mut TextEngine, text: &di::Text) -> f64 {
    let style = &text.runs[0].style;
    let size = style.size as f32;
    let props = Props {
        text: text.content.clone(),
        font_family: family(engine, &style.font_family),
        bold: style.weight >= 600,
        italic: style.italic,
        underline: style.underline,
        strikethrough: style.strikethrough,
        tracking: tracking(style),
        ..Props::default()
    };
    engine
        .glyphs(&props, size)
        .iter()
        .map(|(width, _)| f64::from(*width))
        .sum()
}

/// Thousandths of the font size, so it follows the text when resized.
fn tracking(style: &di::TextStyle) -> f32 {
    (style.letter_spacing / style.size * 1000.0).clamp(-500.0, 2000.0) as f32
}

/// The installed family with this name, so that spelling differences such as
/// case or spaces do not make the app fall back to another font.
fn family(engine: &TextEngine, wanted: &str) -> String {
    let plain = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let key = plain(wanted);
    engine
        .families()
        .iter()
        .find(|f| plain(f) == key)
        .cloned()
        .unwrap_or_else(|| wanted.to_string())
}

pub(crate) fn has_family(engine: &TextEngine, name: &str) -> bool {
    engine.families().iter().any(|f| f == name)
}

fn measure(engine: &mut TextEngine, props: &Props, size: f32) -> f32 {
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
    let probe = Props {
        text: "H".into(),
        align: TextAlign::Left,
        ..props.clone()
    };
    engine
        .path(&probe, size, 1_000_000.0)
        .map_or(size * 0.9, |p| p.bounds().bottom())
}
