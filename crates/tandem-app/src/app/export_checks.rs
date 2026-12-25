//! What to look at again before exporting: words and logos that a story app
//! would cover, and text that runs off the edge.

use design_export::slide_count;
use tandem_core::presets::safe_insets;
use tandem_core::render::layer_rect;
use tandem_core::{Document, Format, FormatId, Layer, LayerKind, Rect, TextEngine};
use tandem_i18n::trf;

use crate::ai::checks::{COVERED, OFF_EDGE, text_ink, text_problems};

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

/// The logos and small pictures of `format`, with where each one is.
fn logos(doc: &Document, format: &Format, engine: &mut TextEngine) -> Vec<(String, Rect)> {
    let (width, height) = format.size();
    let mut logos = Vec::new();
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
        logos.push((name.to_string(), area.turned_bounds(placement.rotation)));
    }
    logos
}

/// Logos of `format` that reach into the covered parts.
fn covered_logos(doc: &Document, format: &Format, engine: &mut TextEngine) -> Vec<String> {
    let (width, height) = format.size();
    let safe = safe_insets(&format.name, format.width, format.height);
    if safe.top <= 0.0 && safe.bottom <= 0.0 && safe.left <= 0.0 && safe.right <= 0.0 {
        return Vec::new();
    }
    let clear = Rect::new(
        safe.left,
        safe.top,
        width - safe.left - safe.right,
        height - safe.top - safe.bottom,
    );
    let mut names = Vec::new();
    for (name, area) in logos(doc, format, engine) {
        let covered = area.x < clear.x - SLACK
            || area.y < clear.y - SLACK
            || area.right() > clear.right() + SLACK
            || area.bottom() > clear.bottom() + SLACK;
        if covered && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Words and logos that the cuts between carousel slides would go through.
/// Pictures and shapes often run across slides on purpose, so they are left.
fn cut_by_slides(
    doc: &Document,
    format: &Format,
    slide_width: u32,
    engine: &mut TextEngine,
) -> Vec<String> {
    let count = slide_count(format.width, slide_width);
    if count < 2 {
        return Vec::new();
    }
    let mut things = Vec::new();
    for layer in &doc.layers {
        let props = layer.props(format.id);
        if layer.kind == LayerKind::Text
            && props.visible
            && props.opacity > 0.0
            && let Some(ink) = text_ink(engine, layer, format.id)
        {
            things.push((layer.name.clone(), ink));
        }
    }
    things.extend(logos(doc, format, engine));
    let mut lines = Vec::new();
    for (name, area) in things {
        for slide in 1..count {
            let cut = (slide * slide_width) as f32;
            if area.x < cut - SLACK && area.right() > cut + SLACK {
                let line = trf!(
                    "{name}: \"{name2}\" is cut between slides {slide} and {slide2}.",
                    name = format.name,
                    name2 = name,
                    slide,
                    slide2 = slide + 1
                );
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
    }
    lines
}

/// One line for each thing to look at, format by format.
pub(super) fn warnings(
    doc: &Document,
    skipped: &[FormatId],
    slide_width: Option<u32>,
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
                lines.push(trf!("{name}: \"{layer}\" runs off the edge.", name, layer));
            } else if problems.iter().any(|p| p == COVERED) {
                lines.push(trf!(
                    "{name}: \"{layer}\" would be covered by the app's controls.",
                    name,
                    layer
                ));
            }
        }
        if let Some(slide_width) = slide_width {
            lines.extend(cut_by_slides(doc, format, slide_width, engine));
        }
        for logo in covered_logos(doc, format, engine) {
            lines.push(trf!(
                "{name}: \"{logo}\" would be covered by the app's controls.",
                name,
                logo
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
        assert!(warnings(&doc, &[], None, &mut engine).is_empty());

        // The headline and a shape called a logo move to the very top.
        for layer in &mut doc.layers {
            if layer.name == "Headline" || layer.name == "Cup rim" {
                layer.placements.get_mut(&story).unwrap().rect.y = 20.0;
            }
            if layer.name == "Cup rim" {
                layer.name = "Brand Logo".into();
            }
        }
        let lines = warnings(&doc, &[], None, &mut engine);
        assert_eq!(
            lines,
            [
                "Story: \"Headline\" would be covered by the app's controls.",
                "Story: \"Brand Logo\" would be covered by the app's controls.",
            ]
        );
        assert!(warnings(&doc, &[story], None, &mut engine).is_empty());
    }

    #[test]
    fn words_across_a_slide_cut_are_named() {
        let mut doc = sample::document();
        let mut engine = TextEngine::bundled_only();
        let feed = doc.formats.iter().position(|f| f.name == "Feed").unwrap();
        let id = doc.formats[feed].id;
        doc.formats[feed].width = 2160;
        let headline = doc
            .layers
            .iter_mut()
            .find(|l| l.name == "Headline")
            .unwrap();
        let rect = &mut headline.placements.get_mut(&id).unwrap().rect;
        rect.x = 1080.0 - rect.w / 2.0;

        let cut = "Feed: \"Headline\" is cut between slides 1 and 2.".to_string();
        assert!(warnings(&doc, &[], Some(1080), &mut engine).contains(&cut));
        assert!(!warnings(&doc, &[], None, &mut engine).contains(&cut));
    }
}
