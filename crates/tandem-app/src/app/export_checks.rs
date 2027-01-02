//! What to look at again before exporting: words and logos that a story app
//! would cover, text that runs off the edge, pictures enlarged until they blur,
//! and what was left unfinished (a missing font, an empty text, a `{{column}}`).

use std::collections::BTreeSet;

use design_export::slide_count;
use tandem_core::photo;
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
/// A picture drawn this many times larger than its pixels starts to look soft.
const ENLARGED: f32 = 1.25;

/// The first `{{column}}` still written in `text`.
fn placeholder(text: &str) -> Option<&str> {
    let start = text.find("{{")?;
    let length = text[start + 2..].find("}}")?;
    let name = &text[start + 2..start + 2 + length];
    (!name.trim().is_empty() && !name.contains('\n')).then(|| &text[start..start + length + 4])
}

/// What was left unfinished in the texts that are exported, once for the design.
fn unfinished(doc: &Document, skipped: &[FormatId], engine: &TextEngine) -> Vec<String> {
    let mut fonts = BTreeSet::new();
    let mut lines = Vec::new();
    for layer in doc.layers.iter().filter(|l| l.kind == LayerKind::Text) {
        let shown: Vec<_> = doc
            .formats
            .iter()
            .filter(|f| !skipped.contains(&f.id) && layer.placements.contains_key(&f.id))
            .map(|f| layer.props(f.id))
            .filter(|props| props.visible && props.opacity > 0.0)
            .collect();
        for props in &shown {
            let runs = props.runs.iter().filter_map(|run| run.font.as_ref());
            for family in std::iter::once(&props.font_family).chain(runs) {
                if !engine.families().contains(family) {
                    fonts.insert(family.clone());
                }
            }
        }
        let name = &layer.name;
        if let Some(text) = shown.iter().find_map(|p| placeholder(&p.text)) {
            lines.push(trf!("\"{layer}\" still says {text}.", layer = name, text));
        } else if shown.iter().any(|p| p.text.trim().is_empty()) {
            lines.push(trf!(
                "\"{layer}\" is a text with nothing in it.",
                layer = name
            ));
        }
    }
    let missing = fonts.into_iter().map(|font| {
        trf!(
            "{font} isn't on this computer, so another font takes its place.",
            font
        )
    });
    missing.chain(lines).collect()
}

/// Pictures that have too few pixels for the size they are drawn at, one line
/// for each with the formats where that happens.
fn blurry(doc: &Document, skipped: &[FormatId], engine: &mut TextEngine) -> Vec<String> {
    let mut lines = Vec::new();
    for layer in doc.layers.iter().filter(|l| l.kind == LayerKind::Image) {
        let (mut most, mut formats) = (0.0_f32, Vec::new());
        for format in &doc.formats {
            if skipped.contains(&format.id) || !layer.placements.contains_key(&format.id) {
                continue;
            }
            let props = layer.props(format.id);
            if !props.visible || props.opacity <= 0.0 {
                continue;
            }
            let Some(asset) = props.asset.and_then(|id| doc.asset(id)) else {
                continue;
            };
            let Some(area) = layer_rect(engine, layer, format.id) else {
                continue;
            };
            let (width, height) = format.size();
            let parked =
                area.x >= width || area.y >= height || area.right() <= 0.0 || area.bottom() <= 0.0;
            if parked || area.w <= 0.0 || area.h <= 0.0 {
                continue;
            }
            // The part of the picture the box shows, after any crop and zoom.
            let shown = photo::shown(
                asset.width(),
                asset.height(),
                &props.framing,
                props.focus,
                area.w / area.h,
            );
            let Some(crop) = shown.crop else {
                continue;
            };
            let enlarged = area.w / crop.w;
            if enlarged > ENLARGED {
                most = most.max(enlarged);
                formats.push(format.name.as_str());
            }
        }
        if !formats.is_empty() {
            lines.push(trf!(
                "\"{layer}\" may look blurry, as it is enlarged up to {percent}% in these formats: {formats}.",
                layer = layer.name,
                percent = (most * 100.0).round(),
                formats = tandem_i18n::join(&formats)
            ));
        }
    }
    lines
}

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
    // What is wrong in every format comes first: only a few lines are listed.
    let mut lines = unfinished(doc, skipped, engine);
    lines.extend(blurry(doc, skipped, engine));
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

    #[test]
    fn pictures_enlarged_past_their_pixels_are_named_once() {
        let mut doc = sample::document();
        let mut engine = TextEngine::bundled_only();
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 200, 100);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![0; 200 * 100 * 4]).unwrap();
        writer.finish().unwrap();
        let asset = doc.add_asset(tandem_core::Asset::decode("p.png", bytes).unwrap());
        let layer = doc.layers.iter_mut().find(|l| l.name == "Cup rim").unwrap();
        layer.kind = LayerKind::Image;
        layer.name = "Photo".into();
        layer.shared.asset = Some(asset);
        for placement in layer.placements.values_mut() {
            placement.rect = Rect::new(100.0, 600.0, 200.0, 100.0);
        }
        assert!(warnings(&doc, &[], None, &mut engine).is_empty());

        // Twice its pixels across in one format; a square box shows only the
        // middle of the picture, so it is enlarged three times in another.
        let [first, second] = [doc.formats[0].id, doc.formats[1].id];
        let layer = doc.layers.iter_mut().find(|l| l.name == "Photo").unwrap();
        layer.placements.get_mut(&first).unwrap().rect = Rect::new(100.0, 600.0, 400.0, 200.0);
        layer.placements.get_mut(&second).unwrap().rect = Rect::new(100.0, 600.0, 300.0, 300.0);
        let names = format!("{}, {}", doc.formats[0].name, doc.formats[1].name);
        assert_eq!(
            warnings(&doc, &[], None, &mut engine),
            [format!(
                "\"Photo\" may look blurry, as it is enlarged up to 300% in these formats: {names}."
            )]
        );
        assert!(warnings(&doc, &[first, second], None, &mut engine).is_empty());
    }

    #[test]
    fn unfinished_texts_and_missing_fonts_are_named() {
        let mut doc = sample::document();
        let mut engine = TextEngine::bundled_only();
        let headline = doc
            .layers
            .iter_mut()
            .find(|l| l.name == "Headline")
            .unwrap();
        headline.shared.text = "Only {{price}}".into();
        headline.shared.font_family = "Nowhere Sans".into();
        let lines = warnings(&doc, &[], None, &mut engine);
        assert_eq!(
            lines[..2],
            [
                "Nowhere Sans isn't on this computer, so another font takes its place.",
                "\"Headline\" still says {{price}}.",
            ]
        );
        assert_eq!(placeholder("{ {a} } {{ }} a}} {{b"), None);
    }
}
