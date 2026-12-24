//! Turns imported text into the app's text box.

use design_import as di;
use tandem_core::props::TextAlign;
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
            align,
            // Thousandths of the font size, so it follows the text when resized.
            tracking: (style.letter_spacing / style.size * 1000.0).clamp(-500.0, 2000.0) as f32,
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
        let block = match text.frame {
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
        Some(block)
    }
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
