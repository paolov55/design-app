//! A PDF says how wide each line was. Set in a font that stands in for a
//! missing one, lines can come out much wider and run over their neighbours,
//! so the space between letters is changed to keep their widths.

use std::borrow::Cow;

use design_import as di;
use tandem_core::TextEngine;

use crate::text::{Block, has_family, measure};

/// The most the space between letters changes, in thousandths of the size.
const CLOSER: f32 = -120.0;
const WIDER: f32 = 150.0;

pub(crate) fn widths<'a>(
    doc: Cow<'a, di::ImportedDocument>,
    engine: &mut TextEngine,
) -> Cow<'a, di::ImportedDocument> {
    if !matches!(doc.format, di::SourceFormat::Pdf | di::SourceFormat::Ai) {
        return doc;
    }
    let mut doc = doc.into_owned();
    walk(&mut doc.layers, engine);
    Cow::Owned(doc)
}

fn walk(layers: &mut [di::Layer], engine: &mut TextEngine) {
    for layer in layers {
        let (transform, bounds) = (layer.transform, layer.bounds);
        match &mut layer.kind {
            di::LayerKind::Group(group) => walk(&mut group.children, engine),
            di::LayerKind::Text(text) => {
                // A turned line's box does not say how long the line is.
                let level = transform.a > 0.0 && transform.b.abs() + transform.c.abs() < 1e-6;
                if let Some(bounds) = bounds
                    && level
                {
                    fit(text, (bounds.width / transform.a) as f32, engine);
                }
            }
            _ => {}
        }
    }
}

/// Makes the longest line of `text` about `wanted` wide, if a font it asks for
/// is missing.
fn fit(text: &mut di::Text, wanted: f32, engine: &mut TextEngine) {
    let plain =
        matches!(text.frame, di::TextFrame::Point) && text.path.is_none() && text.warp.is_none();
    let missing = text
        .runs
        .iter()
        .any(|run| !has_family(engine, &crate::text::family(engine, &run.style.font_family)));
    if !plain || !missing {
        return;
    }
    let letters = text.content.lines().map(|l| l.chars().count()).max();
    let Some(letters) = letters.filter(|n| *n > 1) else {
        return;
    };
    let Some(block) = Block::new(engine, text) else {
        return;
    };
    let width = measure(engine, &block.props, block.size);
    if (width - wanted).abs() <= 0.03 * wanted {
        return;
    }
    let each = (wanted - width) / (letters - 1) as f32;
    let change = f64::from((each / block.size * 1000.0).clamp(CLOSER, WIDER));
    for run in &mut text.runs {
        run.style.letter_spacing += change / 1000.0 * run.style.size;
    }
}
