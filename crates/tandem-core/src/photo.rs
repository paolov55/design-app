//! Image layers that are cropped, turned or edited. The processing is `raster-tools`;
//! this module decides which part of a picture a box shows, at what resolution, and
//! remembers the results so that panning and slider drags stay quick.

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use raster_tools::transform::render_framing;
use raster_tools::{
    EditStack, Filter, FormatView, Framing, Image, MaskSpec, Op, Point, Rect, Renderer,
    straighten_crop,
};
use tiny_skia::{IntSize, Pixmap};

use crate::asset::Asset;
use crate::props::Props;

/// Longest side of a processed picture.
const MAX_SIDE: f32 = 8192.0;
/// Finished pictures kept for redrawing, in bytes.
const PICTURES: usize = 192 * 1024 * 1024;

/// True when the image can be drawn straight from the asset.
pub fn is_plain(props: &Props) -> bool {
    props.edits.is_empty()
        && props.mask.is_none()
        && props.framing == Framing::default()
        && props.focus == [0.5, 0.5]
}

/// The crop that `framing` leaves of a `src_w` x `src_h` picture: all of it unless a
/// crop was chosen, and never reaching outside it, so turning shows no empty corners.
pub fn cropped(src_w: u32, src_h: u32, framing: &Framing) -> Framing {
    let (sw, sh) = (src_w as f32, src_h as f32);
    let angle = if framing.angle.is_finite() {
        framing.angle
    } else {
        0.0
    };
    let crop = match framing.crop {
        None => {
            // A quarter turn swaps the sides.
            let sideways = (angle / 90.0).round().rem_euclid(2.0) == 1.0;
            let aspect = if sideways { sh / sw } else { sw / sh };
            straighten_crop(src_w, src_h, angle, aspect)
        }
        Some(c) => {
            let finite = |v: f32, or: f32| if v.is_finite() { v } else { or };
            let (w, h) = (finite(c.w, sw).max(1.0), finite(c.h, sh).max(1.0));
            let (cx, cy) = (finite(c.x, 0.0) + w / 2.0, finite(c.y, 0.0) + h / 2.0);
            let (s, co) = angle.to_radians().sin_cos();
            let (s, co) = (s.abs(), co.abs());
            let fit = (sw / (w * co + h * s)).min(sh / (w * s + h * co)).min(1.0);
            let (w, h) = (w * fit, h * fit);
            let (bw, bh) = (w * co + h * s, w * s + h * co);
            let cx = cx.max(bw / 2.0).min(sw - bw / 2.0);
            let cy = cy.max(bh / 2.0).min(sh - bh / 2.0);
            Rect::new(cx - w / 2.0, cy - h / 2.0, w, h)
        }
    };
    Framing {
        crop: Some(crop),
        angle,
        ..*framing
    }
}

/// The part of the picture that a box of width/height `aspect` shows: the crop,
/// covering the box, as close to `focus` (0..1 across and down) as its edges allow.
pub fn shown(src_w: u32, src_h: u32, framing: &Framing, focus: [f32; 2], aspect: f32) -> Framing {
    let frame = cropped(src_w, src_h, framing);
    let crop = frame.crop_or_full(src_w, src_h);
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        1.0
    };
    let (w, h) = if crop.w / crop.h > aspect {
        (crop.h * aspect, crop.h)
    } else {
        (crop.w, crop.w / aspect)
    };
    let along = |focus: f32, whole: f32, part: f32| {
        let focus = if focus.is_finite() { focus } else { 0.5 };
        (focus * whole - part / 2.0).min(whole - part).max(0.0) + part / 2.0
    };
    let centre = frame.output_to_source(
        along(focus[0], crop.w, w) / crop.w,
        along(focus[1], crop.h, h) / crop.h,
        src_w,
        src_h,
    );
    Framing {
        crop: Some(Rect::new(centre.x - w / 2.0, centre.y - h / 2.0, w, h)),
        ..frame
    }
}

/// Splits off the edits that belong to what a format shows rather than to the whole
/// picture, so that a vignette darkens the corners of every crop.
fn split(edits: &EditStack) -> (EditStack, EditStack) {
    let framed = |s: &raster_tools::Step| {
        s.mask.is_none() && matches!(s.op, Op::Filter(Filter::Vignette { .. }))
    };
    let (local, shared) = edits.steps.iter().cloned().partition(|s| framed(s));
    (EditStack { steps: shared }, EditStack { steps: local })
}

#[derive(PartialEq)]
struct Key {
    source: u64,
    framing: Framing,
    width: u32,
    height: u32,
    edits: EditStack,
    mask: Option<Arc<MaskSpec>>,
}

#[derive(Default)]
struct Cache {
    renderer: Renderer,
    sources: Vec<(Weak<Asset>, u64, Arc<Image>)>,
    /// Least recently used first.
    pictures: Vec<(Key, Arc<Pixmap>)>,
    next: u64,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::default();
}

impl Cache {
    fn source(&mut self, asset: &Arc<Asset>) -> (u64, Arc<Image>) {
        self.sources.retain(|s| s.0.strong_count() > 0);
        let weak = Arc::downgrade(asset);
        if let Some((_, id, image)) = self.sources.iter().find(|s| s.0.ptr_eq(&weak)) {
            return (*id, image.clone());
        }
        let pixels = &asset.mips[0];
        let image =
            Image::from_premultiplied(pixels.width(), pixels.height(), pixels.data().into())
                .expect("a pixmap holds width x height pixels");
        let image = Arc::new(image);
        self.next += 1;
        self.sources.push((weak, self.next, image.clone()));
        (self.next, image)
    }

    /// `mask` rendered on the untouched picture, then cut and turned like it.
    fn framed_mask(
        &mut self,
        source_id: u64,
        source: &Arc<Image>,
        mask: &MaskSpec,
        framing: &Framing,
        (width, height): (u32, u32),
    ) -> Vec<u8> {
        let crop = framing.crop_or_full(source.width, source.height);
        let needed = (width as f32 / crop.w.max(1.0)).max(height as f32 / crop.h.max(1.0));
        // The same halving steps as the picture, so both share the reduced copy.
        let mut scale = 1.0f32;
        while scale * 0.5 >= needed && scale > 1.0 / 32.0 {
            scale *= 0.5;
        }
        let reference = self
            .renderer
            .render(source_id, source, &EditStack::default(), scale);
        let coverage = mask.render(&reference, scale);
        let white = Image {
            width: coverage.width,
            height: coverage.height,
            data: coverage
                .data
                .iter()
                .flat_map(|&a| [255, 255, 255, a])
                .collect(),
        };
        render_framing(&white, framing, scale, width, height)
            .data
            .chunks_exact(4)
            .map(|p| p[3])
            .collect()
    }
}

/// The straight-alpha pixels of an asset, for tools that look at the picture.
pub fn source(asset: &Arc<Asset>) -> Arc<Image> {
    CACHE.with_borrow_mut(|c| c.source(asset).1)
}

/// The crop a `width` x `height` box shows and the pixels it is worth rendering at:
/// no more than the box has on the target, nor than the source can give.
fn sized(asset: &Asset, props: &Props, width: f32, height: f32) -> Option<(Framing, u32, u32)> {
    if !(width > 0.0 && height > 0.0) {
        return None;
    }
    let framing = shown(
        asset.width(),
        asset.height(),
        &props.framing,
        props.focus,
        width / height,
    );
    let crop = framing.crop?;
    let k = (crop.w / width)
        .min(crop.h / height)
        .min(MAX_SIDE / width.max(height))
        .min(1.0);
    Some((
        framing,
        (width * k).round().max(1.0) as u32,
        (height * k).round().max(1.0) as u32,
    ))
}

/// Where the point `(u, v)` of a layer's box (0..1 across and down) lies in the
/// picture, in its pixels. `aspect` is the box's width over its height.
pub fn source_point(asset: &Asset, props: &Props, aspect: f32, u: f32, v: f32) -> Point {
    let (w, h) = (asset.width(), asset.height());
    shown(w, h, &props.framing, props.focus, aspect).output_to_source(u, v, w, h)
}

/// How much of each pixel of a layer's box a mask made on the picture lets through,
/// as `(width, height, values)`, for drawing a selection over the layer.
pub fn mask_view(
    asset: &Arc<Asset>,
    props: &Props,
    mask: &MaskSpec,
    width: f32,
    height: f32,
) -> Option<(u32, u32, Vec<u8>)> {
    let (framing, w, h) = sized(asset, props, width, height)?;
    CACHE.with_borrow_mut(|cache| {
        let (source_id, source) = cache.source(asset);
        let alpha = cache.framed_mask(source_id, &source, mask, &framing, (w, h));
        Some((w, h, alpha))
    })
}

/// What an image layer shows in a box that covers `width` x `height` pixels on the
/// target. Rendered no larger than that (nor than the source), so previews are cheap
/// and exports are full size.
pub fn picture(asset: &Arc<Asset>, props: &Props, width: f32, height: f32) -> Option<Arc<Pixmap>> {
    let (framing, w, h) = sized(asset, props, width, height)?;
    CACHE.with_borrow_mut(|cache| {
        let (source_id, source) = cache.source(asset);
        let key = Key {
            source: source_id,
            framing,
            width: w,
            height: h,
            edits: props.edits.clone(),
            mask: props.mask.clone(),
        };
        if let Some(i) = cache.pictures.iter().position(|(k, _)| *k == key) {
            let entry = cache.pictures.remove(i);
            let pixmap = entry.1.clone();
            cache.pictures.push(entry);
            return Some(pixmap);
        }
        let (shared, local) = split(&props.edits);
        let image = cache.renderer.render_format(
            source_id,
            &source,
            FormatView {
                shared: &shared,
                framing: &framing,
                local: &local,
                width: w,
                height: h,
                local_scale: 1.0,
            },
        );
        let mut image = image;
        if let Some(mask) = &props.mask {
            let alpha = cache.framed_mask(source_id, &source, mask, &framing, (w, h));
            for (pixel, a) in image.data.chunks_exact_mut(4).zip(alpha) {
                pixel[3] = ((u32::from(pixel[3]) * u32::from(a) + 127) / 255) as u8;
            }
        }
        let pixmap = Arc::new(Pixmap::from_vec(
            image.to_premultiplied(),
            IntSize::from_wh(w, h)?,
        )?);
        cache.pictures.push((key, pixmap.clone()));
        let mut total: usize = cache.pictures.iter().map(|p| p.1.data().len()).sum();
        while total > PICTURES && cache.pictures.len() > 1 {
            total -= cache.pictures.remove(0).1.data().len();
        }
        Some(pixmap)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crop_of(f: Framing) -> (f32, f32, f32, f32) {
        let c = f.crop.unwrap();
        (c.x.round(), c.y.round(), c.w.round(), c.h.round())
    }

    #[test]
    fn a_plain_picture_covers_the_box_from_the_centre() {
        let plain = Framing::default();
        assert_eq!(
            crop_of(shown(400, 200, &plain, [0.5, 0.5], 1.0)),
            (100.0, 0.0, 200.0, 200.0)
        );
        assert_eq!(
            crop_of(shown(400, 200, &plain, [1.0, 0.5], 1.0)),
            (200.0, 0.0, 200.0, 200.0)
        );
    }

    #[test]
    fn a_quarter_turn_swaps_the_sides() {
        let turned = Framing {
            angle: 90.0,
            ..Framing::default()
        };
        assert_eq!(
            crop_of(cropped(400, 200, &turned)),
            (100.0, -100.0, 200.0, 400.0)
        );
    }

    #[test]
    fn a_crop_never_leaves_the_picture() {
        let wild = Framing {
            crop: Some(Rect::new(-50.0, 150.0, 900.0, 900.0)),
            angle: 10.0,
            ..Framing::default()
        };
        let c = cropped(400, 200, &wild).crop.unwrap();
        let (s, co) = 10f32.to_radians().sin_cos();
        let (bw, bh) = (c.w * co + c.h * s, c.w * s + c.h * co);
        let (cx, cy) = (c.x + c.w / 2.0, c.y + c.h / 2.0);
        assert!(cx - bw / 2.0 >= -0.01 && cx + bw / 2.0 <= 400.01);
        assert!(cy - bh / 2.0 >= -0.01 && cy + bh / 2.0 <= 200.01);
    }
}
