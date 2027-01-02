//! Turns a laid out template into the app's document.

use std::collections::HashMap;

use tandem_core::carousel::{SLIDE_WIDTH, slides_in};
use tandem_core::{Asset, Document, LayerKind, Props, Rect, TextAlign};

use crate::adapt::{Laid, Placed};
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
        let home = &laid[0].placed[i];
        // Every placement is set below, so nothing else may be rearranged.
        let layer = doc.add_layer_here(
            kind,
            ids[0],
            Rect::new(home.x, home.y, home.w, home.h),
            props,
        );
        let layer = doc.layer_mut(layer).expect("just added");
        layer.name = l.name.clone();
        for (id, format) in ids.iter().zip(laid) {
            let p = &format.placed[i];
            let placement = layer
                .placements
                .get_mut(id)
                .expect("placed in every format");
            // Not marked custom: edits in "All formats" must keep reaching them.
            placement.rect = Rect::new(round(p.x), round(p.y), round(p.w), round(p.h));
            placement.scale = p.scale;
            if !p.visible {
                placement.overrides.visible = Some(false);
            }
        }
    }
    doc
}

/// A carousel, drawn as authored in the first format. The others are added the
/// way the app adds a size: slide by slide where they hold slides, and as the
/// cover where they hold one.
pub fn carousel(t: &Template, formats: &[layout_adapt::Format], photos: &Photos) -> Document {
    let mut feed = formats[0].clone();
    feed.width *= t.slides as f32;
    let placed = t
        .layers
        .iter()
        .map(|l| Placed {
            x: l.x,
            y: l.y,
            w: l.w,
            h: l.h,
            scale: 1.0,
            visible: true,
        })
        .collect();
    let mut doc = build(t, &[feed], &[Laid { placed }], photos);
    for f in &formats[1..] {
        let (width, height) = (f.width as u32, f.height as u32);
        let holds = slides_in(width * 2, height) == 2 && width == SLIDE_WIDTH;
        let width = if holds { width * t.slides } else { width };
        doc.add_format(&f.name, width, height);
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
