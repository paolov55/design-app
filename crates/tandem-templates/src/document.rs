//! Turns a laid out template into the app's document.

use std::collections::HashMap;

use tandem_core::{Asset, Document, LayerKind, Props, Rect, TextAlign};

use crate::adapt::Laid;
use crate::model::{Align, Kind, Template};
use crate::photos::Photos;

/// `laid` holds one entry per format in `adapt::formats` order; the first is the
/// format the template was authored in and becomes every layer's home.
pub fn build(
    t: &Template,
    formats: &[layout_adapt::Format],
    laid: &[Laid],
    photos: &Photos,
) -> Document {
    let mut doc = Document::default();
    doc.background = t.background;
    let ids: Vec<u64> = formats
        .iter()
        .map(|f| doc.add_format(&f.name, f.width as u32, f.height as u32))
        .collect();
    let mut assets: HashMap<String, u64> = HashMap::new();

    for (i, l) in t.layers.iter().enumerate() {
        let s = &l.style;
        let mut props = Props {
            fill: s.fill,
            stroke: s.stroke,
            stroke_width: s.stroke_width,
            corner_radius: s.corner_radius,
            opacity: s.opacity,
            font_family: s.font.family().into(),
            font_size: s.font_size,
            bold: s.bold,
            italic: s.italic,
            line_height: s.line_height,
            align: match s.align {
                Align::Left => TextAlign::Left,
                Align::Center => TextAlign::Center,
                Align::Right => TextAlign::Right,
            },
            ..Props::default()
        };
        let kind = match &l.kind {
            Kind::Rect => LayerKind::Rect,
            Kind::Ellipse => LayerKind::Ellipse,
            Kind::Text(content) => {
                props.text = content.clone();
                LayerKind::Text
            }
            Kind::Image { asset, focal } => {
                props.asset = Some(add_photo(&mut doc, &mut assets, photos, asset, *focal));
                LayerKind::Image
            }
        };
        // Formats that show the photo cropped differently.
        let crops: Vec<Option<u64>> = laid
            .iter()
            .map(|f| match (&l.kind, f.placed[i].focal) {
                (Kind::Image { asset, .. }, Some(focal)) => {
                    Some(add_photo(&mut doc, &mut assets, photos, asset, focal))
                }
                _ => None,
            })
            .collect();
        let home = &laid[0].placed[i];
        let layer = doc.add_layer(
            kind,
            ids[0],
            Rect::new(home.x, home.y, home.w, home.h),
            props,
        );
        let layer = doc.layer_mut(layer).expect("just added");
        layer.name = l.name.clone();
        for ((id, format), crop) in ids.iter().zip(laid).zip(crops) {
            let p = &format.placed[i];
            let placement = layer
                .placements
                .get_mut(id)
                .expect("placed in every format");
            // Not marked custom: edits in "All formats" must keep reaching them.
            placement.rect = Rect::new(round(p.x), round(p.y), round(p.w), round(p.h));
            placement.scale = p.scale;
            if let Some(asset) = crop {
                placement.overrides.asset = Some(Some(asset));
            }
            if !p.visible {
                placement.overrides.visible = Some(false);
            }
        }
    }
    doc
}

/// Embeds each crop of a photo once.
fn add_photo(
    doc: &mut Document,
    added: &mut HashMap<String, u64>,
    photos: &Photos,
    name: &str,
    focal: (f32, f32),
) -> u64 {
    let key = format!("{name}@{},{}", focal.0, focal.1);
    *added.entry(key).or_insert_with(|| {
        let data = photos.get(name, focal).data.clone();
        doc.add_asset(Asset::decode(&format!("{name}.jpg"), data).expect("photo decodes"))
    })
}

fn round(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}
