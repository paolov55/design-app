//! Form fields, drawn the way a viewer shows them.
//!
//! A field's look is kept apart from the page: each box on the page (a
//! "widget") carries a small drawing of itself. Those are read into the same
//! layers as the page. Comments are left out.

use hayro_interpret::hayro_syntax::content::TypedIter;
use hayro_interpret::hayro_syntax::object::{Array, Dict, Name, Object, Stream};
use hayro_interpret::hayro_syntax::page::{Page, Resources};
use hayro_interpret::kurbo::{Affine, Rect, Shape};
use hayro_interpret::{
    ClipPath, Context, Device, FillRule, InterpreterCache, InterpreterSettings, interpret,
};

/// Annotation flags: do not show.
const HIDDEN: u32 = 1 << 1;
const NO_VIEW: u32 = 1 << 5;

/// Draws the page's form fields. `place` puts the page where it goes on the
/// canvas. Returns whether a field could not be drawn.
pub(super) fn draw<'a>(
    page: &Page<'a>,
    place: Affine,
    area: Rect,
    cache: &InterpreterCache<'a>,
    settings: &InterpreterSettings,
    device: &mut impl Device<'a>,
) -> bool {
    let Some(list) = page.raw().get::<Array<'_>>(&b"Annots"[..]) else {
        return false;
    };
    let mut missed = false;
    for widget in list.iter::<Dict<'_>>().filter(is_widget) {
        let flags = widget.get::<u32>(&b"F"[..]).unwrap_or(0);
        if flags & (HIDDEN | NO_VIEW) != 0 {
            continue;
        }
        let Some(stream) = appearance(&widget) else {
            // Some writers leave the drawing to the viewer.
            missed |= widget.contains_key(&b"AP"[..]) || filled_in(&widget);
            continue;
        };
        let dict = stream.dict();
        let (Ok(content), Some(bbox), Some(rect)) = (
            stream.decoded_data(),
            dict.get::<[f64; 4]>(&b"BBox"[..]),
            widget.get::<[f64; 4]>(&b"Rect"[..]),
        ) else {
            missed = true;
            continue;
        };
        let matrix = Affine::new(
            dict.get::<[f64; 6]>(&b"Matrix"[..])
                .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        );
        let bbox = Rect::new(bbox[0], bbox[1], bbox[2], bbox[3]).abs();
        let rect = Rect::new(rect[0], rect[1], rect[2], rect[3]).abs();
        // The drawing is stretched to fill the field's box on the page.
        let drawn = matrix.transform_rect_bbox(bbox);
        if drawn.width() <= 0.0 || drawn.height() <= 0.0 {
            continue;
        }
        let (sx, sy) = (rect.width() / drawn.width(), rect.height() / drawn.height());
        let fit = Affine::new([
            sx,
            0.0,
            0.0,
            sy,
            rect.x0 - sx * drawn.x0,
            rect.y0 - sy * drawn.y0,
        ]);
        let start = place * fit * matrix;
        if !start.as_coeffs().iter().all(|c| c.is_finite()) {
            missed = true;
            continue;
        }
        let resources = dict.get::<Dict<'_>>(&b"Resources"[..]).map(Resources::new);
        let mut context = Context::new(start, area, cache, page.xref(), settings.clone());
        device.push_clip_path(&ClipPath {
            path: start * bbox.to_path(0.1),
            fill: FillRule::NonZero,
        });
        interpret(
            TypedIter::new(content.as_ref()),
            resources.as_ref().unwrap_or(page.resources()),
            &mut context,
            device,
        );
        device.pop_clip();
    }
    missed
}

/// The drawing of each form field on the page.
pub(super) fn appearances<'a>(page: &Page<'a>) -> impl Iterator<Item = Stream<'a>> {
    page.raw()
        .get::<Array<'_>>(&b"Annots"[..])
        .into_iter()
        .flat_map(|list| {
            list.iter::<Dict<'_>>()
                .filter(is_widget)
                .filter_map(|widget| appearance(&widget))
                .collect::<Vec<_>>()
        })
}

/// Whether the field holds something to show.
fn filled_in(widget: &Dict<'_>) -> bool {
    // A field with one box on the page may be that box; else the box's parent.
    let parent = widget.get::<Dict<'_>>(&b"Parent"[..]);
    let value = widget
        .get::<Object<'_>>(&b"V"[..])
        .or_else(|| parent?.get::<Object<'_>>(&b"V"[..]));
    match value {
        Some(Object::String(text)) => !text.as_bytes().is_empty(),
        Some(Object::Name(state)) => state.as_ref() != b"Off",
        Some(Object::Array(list)) => list.iter::<Object<'_>>().next().is_some(),
        _ => false,
    }
}

fn is_widget(annotation: &Dict<'_>) -> bool {
    annotation
        .get::<Name<'_>>(&b"Subtype"[..])
        .is_some_and(|kind| kind.as_ref() == b"Widget")
}

/// The drawing of a field in its present state (a ticked box, say).
fn appearance<'a>(widget: &Dict<'a>) -> Option<Stream<'a>> {
    match widget
        .get::<Dict<'_>>(&b"AP"[..])?
        .get::<Object<'_>>(&b"N"[..])?
    {
        Object::Stream(stream) => Some(stream),
        Object::Dict(states) => widget
            .get::<Name<'_>>(&b"AS"[..])
            .and_then(|state| states.get::<Stream<'_>>(state))
            .or_else(|| states.get::<Stream<'_>>(&b"Off"[..])),
        _ => None,
    }
}
