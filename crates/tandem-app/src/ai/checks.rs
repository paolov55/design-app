//! Text that does not fit, found without drawing, so the AI does not have to
//! look at every format to notice.

use std::collections::BTreeMap;

use tandem_core::carousel::SLIDE_WIDTH;
use tandem_core::presets::safe_insets;
use tandem_core::render::{layer_rect, lines_rect};
use tandem_core::runs;
use tandem_core::{Document, FormatId, Layer, LayerId, LayerKind, Rect, TextEngine};

/// Problems with each visible text, by layer and format.
pub type Problems = BTreeMap<(LayerId, FormatId), Vec<String>>;

/// What is said of text that leaves the format.
pub const OFF_EDGE: &str = "runs outside the format";
/// What is said of text where a social app draws its own buttons.
pub const COVERED: &str = "reaches the part the platform covers";

/// What is said of text that a carousel's cut goes through.
pub const CUT: &str = "is cut between two slides";

/// Slack for rounding, in pixels.
const SLACK: f32 = 1.0;

/// The box around the letters of a text layer in one format, or around its
/// text box when it is turned.
pub(crate) fn text_ink(engine: &mut TextEngine, layer: &Layer, format: FormatId) -> Option<Rect> {
    let placement = layer.placements.get(&format)?;
    let props = layer.props(format);
    if props.is_on_path() {
        return None;
    }
    let area = layer_rect(engine, layer, format)?;
    let size = props.font_size * placement.scale;
    let ink = engine.ink(&props, size, area.w)?;
    let lines = lines_rect(engine, layer, format)?;
    Some(if placement.rotation == 0.0 {
        Rect::new(
            area.x + ink.left(),
            lines.y + ink.top(),
            ink.width(),
            ink.height(),
        )
    } else {
        area.turned_bounds(placement.rotation)
    })
}

pub fn text_problems(doc: &Document, engine: &mut TextEngine) -> Problems {
    let mut found = Problems::new();
    for format in &doc.formats {
        let (width, height) = format.size();
        let safe = safe_insets(&format.name, format.width, format.height);
        // The texts of this format, with the area their letters cover.
        let mut texts: Vec<(LayerId, &str, Rect)> = Vec::new();
        for layer in &doc.layers {
            let Some(placement) = layer.placements.get(&format.id) else {
                continue;
            };
            let props = layer.props(format.id);
            if layer.kind != LayerKind::Text
                || props.is_on_path()
                || !props.visible
                || props.opacity <= 0.0
            {
                continue;
            }
            let Some(area) = layer_rect(engine, layer, format.id) else {
                continue;
            };
            let size = props.font_size * placement.scale;
            let Some(ink) = text_ink(engine, layer, format.id) else {
                continue;
            };
            let mut problems = Vec::new();
            if outside(ink, Rect::new(0.0, 0.0, width, height)) {
                problems.push(OFF_EDGE.to_string());
            } else if outside(
                ink,
                Rect::new(
                    safe.left,
                    safe.top,
                    width - safe.left - safe.right,
                    height - safe.top - safe.bottom,
                ),
            ) {
                problems.push(COVERED.to_string());
            }
            if cut(ink, format.slides()) {
                problems.push(CUT.to_string());
            }
            if engine.overflows(&props, size, area.w) {
                problems.push("has words that do not fit in its shape".to_string());
            }
            // Chinese and Japanese wrap between characters as a matter of course.
            // A shape has no one width.
            let broken = !props.is_in_area()
                && props
                    .text
                    .split_whitespace()
                    .filter(|word| word.chars().all(|c| u32::from(c) < 0x2E80))
                    .any(|word| {
                        let mut alone = props.clone();
                        alone.text = word.to_string();
                        // The word keeps the styles it has where it stands.
                        let from = word.as_ptr() as usize - props.text.as_ptr() as usize;
                        let from = props.text[..from].chars().count();
                        alone.runs = runs::slice(&props.runs, from, word.chars().count());
                        let wide: f32 = engine.glyphs(&alone, size).iter().map(|g| g.0).sum();
                        wide > area.w + SLACK
                    });
            if broken {
                problems.push("has a word wider than its box, which breaks it apart".to_string());
            }
            if !problems.is_empty() {
                found.insert((layer.id, format.id), problems);
            }
            texts.push((layer.id, &layer.name, ink));
        }
        for (i, (id, name, ink)) in texts.iter().enumerate() {
            for (other_id, other_name, other) in &texts[i + 1..] {
                if overlap(*ink, *other) {
                    let mut add = |id: LayerId, with: &str| {
                        found
                            .entry((id, format.id))
                            .or_default()
                            .push(format!("overlaps the text \"{with}\""));
                    };
                    add(*id, other_name);
                    add(*other_id, name);
                }
            }
        }
    }
    found
}

fn outside(inner: Rect, frame: Rect) -> bool {
    inner.x < frame.x - SLACK
        || inner.y < frame.y - SLACK
        || inner.right() > frame.right() + SLACK
        || inner.bottom() > frame.bottom() + SLACK
}

/// Whether one of the `slides - 1` cuts of a carousel goes through `ink`.
fn cut(ink: Rect, slides: u32) -> bool {
    let wide = SLIDE_WIDTH as f32;
    (1..slides).any(|n| {
        let at = n as f32 * wide;
        ink.x < at - SLACK && ink.right() > at + SLACK
    })
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.right().min(b.right()) - a.x.max(b.x) > SLACK
        && a.bottom().min(b.bottom()) - a.y.max(b.y) > SLACK
}
