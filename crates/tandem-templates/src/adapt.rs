//! Lays a template out in each format with the `layout-adapt` engine, then
//! applies the template's hand tweaks.

use layout_adapt::*;

use crate::model::{self, Kind, Template};
use crate::photos::Photos;
use crate::text::{Shaper, style_key};

/// The formats every starter template ships with. The first is the one the
/// templates are authored in. Names match the app's own presets.
pub fn formats() -> Vec<Format> {
    let format = |id: &str, name: &str, w: f32, h: f32| Format::new(id, name, w, h);
    vec![
        format("feed", "Feed", 1080.0, 1350.0),
        // The app draws story guides at 14% from the top and 20% from the bottom.
        format("story", "Story", 1080.0, 1920.0).with_safe(Insets::new(269.0, 65.0, 384.0, 65.0)),
        format("square", "Square", 1080.0, 1080.0),
        format("link", "Link preview", 1200.0, 628.0),
        format("pin", "Pin", 1000.0, 1500.0),
    ]
}

/// Extra, more extreme shapes used only to look for layout problems.
pub fn stress_formats() -> Vec<Format> {
    vec![
        presets::youtube_thumbnail(),
        presets::linkedin_cover(),
        presets::tiktok(),
    ]
}

#[derive(Clone, Debug)]
pub struct Placed {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    pub visible: bool,
    /// Set when this format crops the photo differently.
    pub focal: Option<(f32, f32)>,
}

pub struct Laid {
    /// One per layer, in layer order.
    pub placed: Vec<Placed>,
}

pub fn design(t: &Template, photos: &Photos) -> Design {
    let elements = t
        .layers
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let s = &l.style;
            let kind = match &l.kind {
                Kind::Rect | Kind::Ellipse => ElementKind::Shape,
                // The photo is already cropped around its subject.
                Kind::Image { asset, focal } => ElementKind::Image(ImageSpec {
                    fit: ImageFit::Cover,
                    focal: (0.5, 0.5),
                    natural_size: Some(photos.get(asset, *focal).size),
                }),
                Kind::Text(content) => {
                    let mut spec = TextSpec::new(content.clone(), s.font_size);
                    spec.line_height = s.line_height;
                    spec.align = match s.align {
                        model::Align::Left => TextAlign::Left,
                        model::Align::Center => TextAlign::Center,
                        model::Align::Right => TextAlign::Right,
                    };
                    spec.style_key = style_key(s);
                    ElementKind::Text(spec)
                }
            };
            let mut e = Element::new(
                format!("{i:02}-{}", l.name),
                Rect::new(l.x, l.y, l.w, l.h),
                kind,
            )
            .role(l.role);
            e.group = l.group.clone();
            e
        })
        .collect();
    Design {
        format: formats().remove(0),
        elements,
    }
}

/// `manual = false` shows what the engine does on its own.
pub fn lay_out(t: &Template, d: &Design, target: &Format, shaper: &Shaper, manual: bool) -> Laid {
    let a = adapt_with(
        d,
        target,
        Options {
            measurer: shaper,
            overrides: None,
        },
    );
    let placed = t
        .layers
        .iter()
        .zip(&a.placements)
        .map(|(l, p)| {
            let mut out = Placed {
                x: p.rect.x,
                y: p.rect.y,
                w: p.rect.w,
                h: p.rect.h,
                scale: p.scale,
                visible: p.visible,
                focal: None,
            };
            if let (Kind::Text(_), Some(f)) = (&l.kind, p.font_size) {
                out.scale = f / l.style.font_size;
            }
            let tweak = t
                .tweaks
                .iter()
                .find(|k| manual && k.format == target.id && k.layer == l.name);
            if let Some(k) = tweak {
                (out.x, out.y, out.w, out.h) = k.rect;
                out.focal = k.focal;
                if let Some(f) = k.font_size {
                    out.scale = f / l.style.font_size;
                }
            }
            // A text box is as tall as its lines.
            if let Kind::Text(content) = &l.kind {
                let size = l.style.font_size * out.scale;
                out.h = shaper.text_height(content, &l.style, size, out.w + 0.5);
            }
            out
        })
        .collect();
    Laid { placed }
}
