//! Adjustment layers: a layer with no pixels of its own, whose edits change the
//! colours of everything drawn below it, inside its box. As in Photoshop, its
//! opacity, blend mode and mask say how much.

use raster_tools::{EditStack, Image, Mask, MaskShape, MaskSpec, Op, Point};
use tiny_skia::{FillRule, Paint, Path, Pixmap, PixmapMut, Transform};

use crate::geom::Rect;
use crate::props::Props;

/// The square a layer's mask is drawn on and stretched over its box from, so
/// that it fits the box in every format. A mask's coordinates run 0 to this.
pub const MASK_SIDE: u32 = 1000;

/// The square is rendered at this share of its size, which is fine enough.
const MASK_SCALE: f32 = 0.5;
/// Longer boxes than this get a coarser mask, to bound its memory.
const MAX_SIDE: f32 = 8000.0;

/// The mask in the units of a `width` x `height` box, from the square it is kept
/// in. Sizes such as a brush's follow the width.
fn stretched(spec: &MaskSpec, width: f32, height: f32) -> MaskSpec {
    let (sx, sy) = (width / MASK_SIDE as f32, height / MASK_SIDE as f32);
    let at = |p: Point| Point::new(p.x * sx, p.y * sy);
    let boxed =
        |r: raster_tools::Rect| raster_tools::Rect::new(r.x * sx, r.y * sy, r.w * sx, r.h * sy);
    let mut spec = spec.clone();
    spec.grow *= sx;
    spec.feather *= sx;
    spec.refine *= sx;
    for part in &mut spec.parts {
        match &mut part.shape {
            MaskShape::Rect { rect } | MaskShape::Ellipse { rect } => *rect = boxed(*rect),
            MaskShape::Polygon { points } => points.iter_mut().for_each(|p| *p = at(*p)),
            MaskShape::MagicWand { x, y, .. } => (*x, *y) = (*x * sx, *y * sy),
            MaskShape::LinearGradient { from, to } => (*from, *to) = (at(*from), at(*to)),
            MaskShape::RadialGradient { center, radius, .. } => {
                (*center, *radius) = (at(*center), *radius * sx);
            }
            MaskShape::Nested { mask } => **mask = stretched(mask, width, height),
            MaskShape::Moved { mask, x, y } => {
                **mask = stretched(mask, width, height);
                (*x, *y) = (*x * sx, *y * sy);
            }
            MaskShape::Brush { stroke } | MaskShape::Quick { stroke, .. } => {
                stroke.brush.size *= sx;
                for p in &mut stroke.points {
                    (p.x, p.y) = (p.x * sx, p.y * sy);
                }
            }
            MaskShape::All
            | MaskShape::ColorRange { .. }
            | MaskShape::Subject
            | MaskShape::NotBackground { .. }
            | MaskShape::Luminosity { .. }
            | MaskShape::Bitmap { .. } => {}
        }
    }
    spec
}

/// Longer pictures than this get a coarser mask, to bound the work of drawing it.
const PHOTO_SIDE: f32 = 1536.0;

/// The picture under an adjustment layer, as one format shows it.
#[derive(Debug, Clone, Copy)]
pub struct Photo {
    /// Takes a place of the format to the picture's pixel shown there.
    pub from_format: Transform,
    /// The picture's width and height.
    pub size: [u32; 2],
}

/// Applies the layer whose box is `shape` (the path of `rect`) to `target`.
/// Only colour adjustments count: they look the same wherever the picture is cut
/// off, which filters such as blurs would not.
pub(crate) fn apply(
    props: &Props,
    rect: Rect,
    shape: &Path,
    target: &mut PixmapMut<'_>,
    view: Transform,
    photo: Option<&Photo>,
) {
    let stack = EditStack {
        steps: (props.edits.steps.iter())
            .filter(|s| s.enabled && matches!(s.op, Op::Adjust(_)))
            .cloned()
            .collect(),
    };
    if stack.steps.is_empty() {
        return;
    }
    let (width, height) = (target.width(), target.height());
    let Some(Reach { amount, left, top }) = reach(props, rect, shape, view, (width, height), photo)
    else {
        return;
    };
    let (w, h) = (amount.width, amount.height);

    let stride = target.width() as usize * 4;
    let row_of = |y: u32| {
        let start = (top + y) as usize * stride + left as usize * 4;
        start..start + w as usize * 4
    };
    let mut below = Image::new(w, h);
    for (y, row) in below.data.chunks_exact_mut(w as usize * 4).enumerate() {
        row.copy_from_slice(&target.data_mut()[row_of(y as u32)]);
    }
    below.for_each_pixel(|_, _, p| {
        let a = u32::from(p[3]);
        // Most of a card is opaque, where both kinds of color are the same.
        if a == 255 {
            return;
        }
        for c in &mut p[..3] {
            *c = (u32::from(*c) * 255 + a / 2)
                .checked_div(a)
                .unwrap_or(0)
                .min(255) as u8;
        }
    });
    let edited = raster_tools::render(&below, &stack, 1.0);

    let mixed = raster_tools::blend::mix(
        &below,
        &edited,
        props.blend.raster(),
        props.opacity,
        Some(&amount),
    );
    for (y, row) in mixed.data.chunks_exact(w as usize * 4).enumerate() {
        let to = &mut target.data_mut()[row_of(y as u32)];
        for ((to, from), amount) in (to.chunks_exact_mut(4))
            .zip(row.chunks_exact(4))
            .zip(&amount.data[y * w as usize..])
        {
            // Untouched pixels keep their exact values.
            if *amount == 0 {
                continue;
            }
            let a = u32::from(from[3]);
            if a == 255 {
                to.copy_from_slice(from);
                continue;
            }
            for i in 0..3 {
                to[i] = ((u32::from(from[i]) * a + 127) / 255) as u8;
            }
            to[3] = from[3];
        }
    }
}

/// How much of each pixel an adjustment changes, 0 to 255, over the part of a
/// picture its box lands on.
pub(crate) struct Reach {
    pub(crate) amount: Mask,
    pub(crate) left: u32,
    pub(crate) top: u32,
}

/// Where the box `shape` (the path of `rect`) and the painted mask let an
/// adjustment through, on a picture of `width` by `height`.
pub(crate) fn reach(
    props: &Props,
    rect: Rect,
    shape: &Path,
    view: Transform,
    (width, height): (u32, u32),
    photo: Option<&Photo>,
) -> Option<Reach> {
    let mut cover = Pixmap::new(width, height)?;
    let mut white = Paint::default();
    white.set_color_rgba8(255, 255, 255, 255);
    cover.fill_path(shape, &white, FillRule::Winding, view, None);

    // Where the box lands, kept inside the picture.
    let bounds = shape.clone().transform(view)?.bounds();
    let edge = |v: f32, max: u32| (v.max(0.0) as u32).min(max);
    let (left, right) = (
        edge(bounds.left().floor(), width),
        edge(bounds.right().ceil(), width),
    );
    let (top, bottom) = (
        edge(bounds.top().floor(), height),
        edge(bounds.bottom().ceil(), height),
    );
    let (w, h) = (right - left, bottom - top);
    if w == 0 || h == 0 {
        return None;
    }

    // The painted mask, and where a pixel of the target falls on it, as parts of
    // its width and height.
    let painted = match (&props.mask, view.invert()) {
        (Some(spec), Some(back)) => match spec.on_photo {
            // Brushed on the picture underneath: it follows that picture. Without
            // it the whole picture's mask is stretched over the box instead.
            Some([w, h]) => {
                let size = [w, h];
                let (w, h) = (w.max(1) as f32, h.max(1) as f32);
                let scale = (PHOTO_SIDE / w.max(h)).min(1.0);
                let reduced = |v: f32| ((v * scale).round() as u32).max(1);
                let mask = spec.render(&Image::new(reduced(w), reduced(h)), scale);
                let to_mask = match photo.filter(|p| p.size == size) {
                    Some(photo) => back.post_concat(photo.from_format),
                    None => back
                        .post_translate(-rect.x, -rect.y)
                        .post_scale(w / rect.w.max(1.0), h / rect.h.max(1.0)),
                };
                Some((mask, to_mask.post_scale(1.0 / w, 1.0 / h)))
            }
            None => {
                // At the box's own shape, so that brush dabs stay round.
                let (w, h) = (rect.w.clamp(1.0, MAX_SIDE), rect.h.clamp(1.0, MAX_SIDE));
                let reduced = |v: f32| ((v * MASK_SCALE).round() as u32).max(1);
                let blank = Image::new(reduced(w), reduced(h));
                let mask = stretched(spec, w, h).render(&blank, MASK_SCALE);
                let to_mask = back
                    .post_translate(-rect.x, -rect.y)
                    .post_scale(1.0 / rect.w.max(1.0), 1.0 / rect.h.max(1.0));
                Some((mask, to_mask))
            }
        },
        _ => None,
    };
    let mut amount = Mask::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let covered = cover.data()[((top + y) * width + left + x) as usize * 4 + 3];
            let mut value = u32::from(covered);
            if let Some((painted, to_mask)) = &painted
                && value > 0
            {
                let mut point =
                    tiny_skia::Point::from_xy((left + x) as f32 + 0.5, (top + y) as f32 + 0.5);
                to_mask.map_point(&mut point);
                let along =
                    |at: f32, size: u32| ((at.clamp(0.0, 1.0) * size as f32) as u32).min(size - 1);
                let through = painted.get(
                    along(point.x, painted.width),
                    along(point.y, painted.height),
                );
                value = (value * u32::from(through) + 127) / 255;
            }
            amount.data[(y * w + x) as usize] = value as u8;
        }
    }

    Some(Reach { amount, left, top })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
    use crate::props::Value;
    use crate::render::render_format;
    use crate::text::TextEngine;
    use raster_tools::{Adjustment, Filter, MaskShape, MaskSpec, Step};

    fn run(doc: &mut Document, format: FormatId, command: Command) -> Result<Vec<u64>, String> {
        let target = Target {
            format,
            scope: Scope::All,
        };
        command.apply(doc, target)
    }

    fn add(doc: &mut Document, format: FormatId, kind: LayerKind, rect: Rect) -> LayerId {
        let command = Command::AddLayer {
            kind,
            rect,
            props: Box::default(),
            name: None,
        };
        run(doc, format, command).unwrap()[0]
    }

    fn pixel(doc: &Document, format: FormatId, x: u32, y: u32) -> [u8; 3] {
        let drawn = render_format(doc, format, &mut TextEngine::bundled_only(), 1.0).unwrap();
        let p = drawn.pixel(x, y).unwrap();
        [p.red(), p.green(), p.blue()]
    }

    /// A white card with an adjustment over all of it that turns it black.
    fn inverted() -> (Document, FormatId, LayerId) {
        let mut doc = Document::default();
        let format = doc.add_format("A", 100, 100);
        let id = add(
            &mut doc,
            format,
            LayerKind::Adjustment,
            Rect::new(0.0, 0.0, 100.0, 100.0),
        );
        let step = Box::new(Step::new(Op::Adjust(Adjustment::Invert)));
        run(&mut doc, format, Command::AddEdit { id, step }).unwrap();
        (doc, format, id)
    }

    #[test]
    fn it_changes_what_is_below_it_and_nothing_above() {
        let (mut doc, format, _) = inverted();
        assert_eq!(pixel(&doc, format, 50, 50), [0, 0, 0]);
        add(
            &mut doc,
            format,
            LayerKind::Rect,
            Rect::new(0.0, 0.0, 20.0, 20.0),
        );
        let above = pixel(&doc, format, 10, 10);
        assert_ne!(above, pixel(&doc, format, 50, 50));
        doc.layers.swap(0, 1);
        assert_eq!(pixel(&doc, format, 10, 10), above.map(|c| 255 - c));
    }

    #[test]
    fn opacity_box_and_mask_say_how_much() {
        let (mut doc, format, id) = inverted();
        let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
        run(&mut doc, format, Command::SetRect { id, rect }).unwrap();
        assert_eq!(pixel(&doc, format, 50, 25), [0, 0, 0]);
        assert_eq!(pixel(&doc, format, 50, 75), [255, 255, 255]);

        let value = Value::Opacity(0.5);
        run(&mut doc, format, Command::Set { id, value }).unwrap();
        let [grey, ..] = pixel(&doc, format, 50, 25);
        assert!((126..=129).contains(&grey), "{grey}");

        // A mask over the left half of the box only.
        let half = MaskSpec::new(MaskShape::Rect {
            rect: raster_tools::Rect::new(0.0, 0.0, 500.0, 1000.0),
        });
        let value = Value::Mask(Some(std::sync::Arc::new(half)));
        run(&mut doc, format, Command::Set { id, value }).unwrap();
        assert_eq!(pixel(&doc, format, 75, 25), [255, 255, 255]);
        assert_ne!(pixel(&doc, format, 25, 25), [255, 255, 255]);
    }

    #[test]
    fn it_covers_formats_added_later_and_takes_colour_adjustments_only() {
        let (mut doc, format, id) = inverted();
        let tall = doc.add_format("Tall", 100, 300);
        for y in [2, 150, 297] {
            assert_eq!(pixel(&doc, tall, 50, y), [0, 0, 0], "row {y}");
        }
        let step = Box::new(Step::new(Op::Filter(Filter::GaussianBlur { radius: 2.0 })));
        assert!(run(&mut doc, format, Command::AddEdit { id, step }).is_err());
    }

    #[test]
    fn a_brush_on_the_mask_stays_round_on_a_tall_box() {
        let (mut doc, format, id) = inverted();
        let tall = Rect::new(0.0, 0.0, 100.0, 300.0);
        doc.format_mut(format).unwrap().height = 300;
        run(&mut doc, format, Command::SetRect { id, rect: tall }).unwrap();
        // A dab 20 wide in the middle, taken off the adjustment.
        let mut stroke = raster_tools::Stroke::new(Default::default(), [(500.0, 500.0)]);
        (stroke.brush.size, stroke.brush.hardness) = (200.0, 1.0);
        let mask = MaskSpec {
            parts: vec![raster_tools::MaskPart {
                combine: raster_tools::Combine::Subtract,
                shape: MaskShape::Brush { stroke },
            }],
            ..MaskSpec::default()
        };
        let value = Value::Mask(Some(std::sync::Arc::new(mask)));
        run(&mut doc, format, Command::Set { id, value }).unwrap();
        for (x, y) in [(50, 150), (56, 150), (50, 156)] {
            assert_eq!(pixel(&doc, format, x, y), [255, 255, 255], "{x},{y}");
        }
        for (x, y) in [(65, 150), (50, 165)] {
            assert_eq!(pixel(&doc, format, x, y), [0, 0, 0], "{x},{y}");
        }
    }

    #[test]
    fn a_mask_brushed_on_a_photo_stays_on_it_in_every_format() {
        let mut white = Pixmap::new(200, 100).unwrap();
        white.fill(tiny_skia::Color::WHITE);
        let png = white.encode_png().unwrap();

        let mut doc = Document::default();
        let wide = doc.add_format("Wide", 200, 100);
        let asset = doc.add_asset(crate::asset::Asset::decode("white.png", png).unwrap());
        let whole = Rect::new(0.0, 0.0, 200.0, 100.0);
        let picture = Command::AddLayer {
            kind: LayerKind::Image,
            rect: whole,
            props: Box::new(Props {
                asset: Some(asset),
                ..Props::default()
            }),
            name: None,
        };
        run(&mut doc, wide, picture).unwrap();
        let id = add(&mut doc, wide, LayerKind::Adjustment, whole);
        let step = Box::new(Step::new(Op::Adjust(Adjustment::Invert)));
        run(&mut doc, wide, Command::AddEdit { id, step }).unwrap();
        // A square format shows the middle of the picture.
        let square = doc.add_format("Square", 100, 100);

        let mut stroke = raster_tools::Stroke::new(Default::default(), [(120.0, 50.0)]);
        (stroke.brush.size, stroke.brush.hardness) = (20.0, 1.0);
        let mask = MaskSpec {
            parts: vec![raster_tools::MaskPart {
                combine: raster_tools::Combine::Subtract,
                shape: MaskShape::Brush { stroke },
            }],
            on_photo: Some([200, 100]),
            ..MaskSpec::default()
        };
        let value = Value::Mask(Some(std::sync::Arc::new(mask)));
        run(&mut doc, wide, Command::Set { id, value }).unwrap();

        assert_eq!(pixel(&doc, wide, 120, 50), [255, 255, 255]);
        assert_eq!(pixel(&doc, wide, 80, 50), [0, 0, 0]);
        // The same pixel of the picture is 50 further left in the square.
        assert_eq!(pixel(&doc, square, 70, 50), [255, 255, 255]);
        assert_eq!(pixel(&doc, square, 30, 50), [0, 0, 0]);
    }
}
