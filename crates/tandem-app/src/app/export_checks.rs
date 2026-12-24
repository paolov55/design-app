//! What to look at again before exporting: words and logos that a story app
//! would cover, and text that runs off the edge.

use tandem_core::presets::safe_insets;
use tandem_core::render::layer_rect;
use tandem_core::{Document, Format, FormatId, Layer, LayerKind, Rect, TextEngine};

use crate::ai::checks::{COVERED, OFF_EDGE, text_problems};

/// Slack for rounding, in pixels.
const SLACK: f32 = 1.0;
/// A picture smaller than this share of the format may well be a logo; larger
/// ones are photos and backgrounds, which are meant to reach the edges.
const LOGO_AREA: f32 = 0.08;

/// The name a logo goes by: its own, or that of a group it is in.
fn logo_name<'a>(doc: &'a Document, layer: &'a Layer) -> Option<&'a str> {
    let says_logo = |name: &str| name.to_lowercase().contains("logo");
    let mut group = layer.group;
    // Outermost last, so a logo built from parts is reported once, by its group.
    let mut found = None;
    while let Some(g) = group.and_then(|id| doc.group(id)) {
        if says_logo(&g.name) {
            found = Some(g.name.as_str());
        }
        group = g.parent;
    }
    found.or_else(|| says_logo(&layer.name).then_some(layer.name.as_str()))
}

/// Logos and small pictures of `format` that reach into the covered parts.
fn covered_logos(doc: &Document, format: &Format, engine: &mut TextEngine) -> Vec<String> {
    let (width, height) = format.size();
    let safe = safe_insets(&format.name, format.width, format.height);
    if safe.top <= 0.0 && safe.bottom <= 0.0 && safe.left <= 0.0 && safe.right <= 0.0 {
        return Vec::new();
    }
    let mut names = Vec::new();
    for layer in &doc.layers {
        let Some(placement) = layer.placements.get(&format.id) else {
            continue;
        };
        let props = layer.props(format.id);
        // Words are checked by the letters they cover, not their box.
        if layer.kind == LayerKind::Text || !props.visible || props.opacity <= 0.0 {
            continue;
        }
        let Some(area) = layer_rect(engine, layer, format.id) else {
            continue;
        };
        let name = match logo_name(doc, layer) {
            Some(name) => name,
            None if layer.kind == LayerKind::Image
                && area.w * area.h < LOGO_AREA * width * height =>
            {
                layer.name.as_str()
            }
            None => continue,
        };
        let area = area.turned_bounds(placement.rotation);
        let clear = Rect::new(
            safe.left,
            safe.top,
            width - safe.left - safe.right,
            height - safe.top - safe.bottom,
        );
        let covered = area.x < clear.x - SLACK
            || area.y < clear.y - SLACK
            || area.right() > clear.right() + SLACK
            || area.bottom() > clear.bottom() + SLACK;
        if covered && !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// One line for each thing to look at, format by format.
pub(super) fn warnings(
    doc: &Document,
    skipped: &[FormatId],
    engine: &mut TextEngine,
) -> Vec<String> {
    let texts = text_problems(doc, engine);
    let mut lines = Vec::new();
    for format in &doc.formats {
        if skipped.contains(&format.id) {
            continue;
        }
        let name = &format.name;
        for layer in &doc.layers {
            let Some(problems) = texts.get(&(layer.id, format.id)) else {
                continue;
            };
            let layer = &layer.name;
            if problems.iter().any(|p| p == OFF_EDGE) {
                lines.push(format!("{name}: \"{layer}\" runs off the edge."));
            } else if problems.iter().any(|p| p == COVERED) {
                lines.push(format!(
                    "{name}: \"{layer}\" would be covered by the app's controls."
                ));
            }
        }
        for logo in covered_logos(doc, format, engine) {
            lines.push(format!(
                "{name}: \"{logo}\" would be covered by the app's controls."
            ));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    #[test]
    fn words_and_logos_in_the_covered_parts_of_a_story_are_named() {
        let mut doc = sample::document();
        let mut engine = TextEngine::bundled_only();
        let story = doc.formats.iter().find(|f| f.name == "Story").unwrap().id;
        assert!(warnings(&doc, &[], &mut engine).is_empty());

        // The headline and a shape called a logo move to the very top.
        for layer in &mut doc.layers {
            if layer.name == "Headline" || layer.name == "Cup rim" {
                layer.placements.get_mut(&story).unwrap().rect.y = 20.0;
            }
            if layer.name == "Cup rim" {
                layer.name = "Brand Logo".into();
            }
        }
        let lines = warnings(&doc, &[], &mut engine);
        assert_eq!(
            lines,
            [
                "Story: \"Headline\" would be covered by the app's controls.",
                "Story: \"Brand Logo\" would be covered by the app's controls.",
            ]
        );
        assert!(warnings(&doc, &[story], &mut engine).is_empty());
    }
}
