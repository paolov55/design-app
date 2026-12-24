//! Masks that are drawn by layers of their own, painted here into the plain
//! masks the rest of the import understands.

use std::borrow::Cow;

use design_import as di;
use tandem_core::TextEngine;

use crate::paint::{Painter, View};

/// The document with every such mask painted.
pub(crate) fn resolve<'a>(
    doc: &'a di::ImportedDocument,
    text: &mut TextEngine,
) -> Cow<'a, di::ImportedDocument> {
    fn any(layers: &[di::Layer]) -> bool {
        layers.iter().any(|l| {
            l.soft_mask.is_some() || matches!(&l.kind, di::LayerKind::Group(g) if any(&g.children))
        })
    }
    if !any(&doc.layers) {
        return Cow::Borrowed(doc);
    }
    let mut doc = doc.clone();
    let canvas = di::Rect::new(0.0, 0.0, doc.width, doc.height);
    walk(&mut doc.layers, canvas, text);
    Cow::Owned(doc)
}

fn walk(layers: &mut [di::Layer], canvas: di::Rect, text: &mut TextEngine) {
    for layer in layers {
        if let di::LayerKind::Group(group) = &mut layer.kind {
            walk(&mut group.children, canvas, text);
        }
        if let Some(soft) = layer.soft_mask.take() {
            layer.mask = Some(paint(*soft, canvas, text));
        }
    }
}

/// The mask at one value for each unit of the document.
fn paint(mut soft: di::SoftMask, canvas: di::Rect, text: &mut TextEngine) -> di::Mask {
    walk(&mut soft.layers, canvas, text);
    let r = soft.region;
    let (left, top) = (r.x.max(canvas.x).floor(), r.y.max(canvas.y).floor());
    let right = (r.x + r.width).min(canvas.x + canvas.width).ceil();
    let bottom = (r.y + r.height).min(canvas.y + canvas.height).ceil();
    let size = |length: f64| length.clamp(0.0, 8192.0) as u32;
    let (width, height) = (size(right - left), size(bottom - top));
    let data = tiny_skia::Pixmap::new(width, height).map(|mut pixmap| {
        let view = View {
            x: left,
            y: top,
            scale: 1.0,
        };
        Painter { text }.layers(&soft.layers, &mut pixmap, view);
        let value = |p: &tiny_skia::PremultipliedColorU8| {
            if soft.alpha {
                return p.alpha();
            }
            // Brightness, already faded by the opacity.
            let weighed =
                u32::from(p.red()) * 54 + u32::from(p.green()) * 183 + u32::from(p.blue()) * 19;
            ((weighed + 128) >> 8).min(255) as u8
        };
        pixmap.pixels().iter().map(value).collect::<Vec<_>>()
    });
    // Nothing of the mask is on the page: it hides everything.
    let (width, height) = if data.is_some() {
        (width, height)
    } else {
        (0, 0)
    };
    di::Mask {
        x: left as i32,
        y: top as i32,
        width,
        height,
        data: data.unwrap_or_default(),
        default_value: 0,
        enabled: true,
    }
}
