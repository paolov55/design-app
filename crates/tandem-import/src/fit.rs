//! A PDF says where each line was and how wide, but not how it was set.
//!
//! A line in the middle of a button or of the page is taken to be centred, so
//! that other words put there stay in the middle. And set in a font that stands
//! in for a missing one, lines can come out much wider and run over their
//! neighbours, so the space between letters is changed to keep their widths.

use std::borrow::Cow;

use design_import as di;
use tandem_core::TextEngine;

use crate::text::{Block, has_family, measure};

/// The most the space between letters changes, in thousandths of the size.
const CLOSER: f32 = -120.0;
const WIDER: f32 = 150.0;

pub(crate) fn pdf_text<'a>(
    doc: Cow<'a, di::ImportedDocument>,
    engine: &mut TextEngine,
) -> Cow<'a, di::ImportedDocument> {
    if !matches!(doc.format, di::SourceFormat::Pdf | di::SourceFormat::Ai) {
        return doc;
    }
    let mut doc = doc.into_owned();
    let page = di::Rect::new(0.0, 0.0, doc.width, doc.height);
    centre(&mut doc.layers, page, &mut Vec::new());
    walk(&mut doc.layers, engine);
    Cow::Owned(doc)
}

/// Whether a line's transform only moves it.
fn level(t: &di::Transform) -> bool {
    t.a > 0.0 && t.b.abs() + t.c.abs() < 1e-6
}

/// Centres single lines that sit in the middle of a shape behind them, or of
/// the page. `shapes` are the ones painted so far on this page.
fn centre(layers: &mut [di::Layer], page: di::Rect, shapes: &mut Vec<di::Rect>) {
    for layer in layers {
        let (transform, bounds) = (layer.transform, layer.bounds);
        match &mut layer.kind {
            di::LayerKind::Group(group) => match &group.artboard {
                Some(board) => centre(&mut group.children, board.rect, &mut Vec::new()),
                None => centre(&mut group.children, page, shapes),
            },
            di::LayerKind::Shape(_) => shapes.extend(bounds),
            di::LayerKind::Text(text) => {
                let Some(line) = bounds else {
                    continue;
                };
                let single = matches!(text.frame, di::TextFrame::Point)
                    && text.align == di::TextAlign::Left
                    && text.path.is_none()
                    && !text.content.contains('\n');
                let size = text.runs.iter().map(|r| r.style.size).fold(0.0, f64::max);
                if single && level(&transform) && in_the_middle(line, size, page, shapes) {
                    text.align = di::TextAlign::Center;
                    layer.transform.e += line.width / 2.0;
                }
            }
            _ => {}
        }
    }
}

fn in_the_middle(line: di::Rect, size: f64, page: di::Rect, shapes: &[di::Rect]) -> bool {
    let middle = |r: di::Rect| r.x + r.width / 2.0;
    let off = |r: di::Rect| (middle(line) - middle(r)).abs();
    // The smallest shape the line is written on, if it is no larger than a
    // button or a banner.
    let button = shapes
        .iter()
        .filter(|s| {
            let slack = 0.3 * size;
            s.x <= line.x - 0.25 * size
                && s.x + s.width >= line.x + line.width + 0.25 * size
                && s.y <= line.y + slack
                && s.y + s.height >= line.y + line.height - slack
                && s.height <= 5.0 * size
                && s.width * s.height < 0.5 * page.width * page.height
        })
        .min_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)));
    match button {
        Some(button) => off(*button) <= f64::max(1.5, 0.02 * button.width),
        // A line about as wide as the page's text is there by chance.
        None => off(page) <= 1.5 && line.width < 0.7 * page.width,
    }
}

fn walk(layers: &mut [di::Layer], engine: &mut TextEngine) {
    for layer in layers {
        let (transform, bounds) = (layer.transform, layer.bounds);
        match &mut layer.kind {
            di::LayerKind::Group(group) => walk(&mut group.children, engine),
            di::LayerKind::Text(text) => {
                // A turned line's box does not say how long the line is.
                if let Some(bounds) = bounds
                    && level(&transform)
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
