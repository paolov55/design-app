//! Adjustment layers: a layer with no pixels of its own, whose edits change the
//! colours of everything drawn below it, inside its box. As in Photoshop, its
//! opacity, blend mode and mask say how much.

use raster_tools::{EditStack, Image, Mask, Op};
use tiny_skia::{FillRule, Paint, Path, Pixmap, PixmapMut, Transform};

use crate::geom::Rect;
use crate::props::Props;

/// The square a layer's mask is drawn on and stretched over its box from, so
/// that it fits the box in every format. A mask's coordinates run 0 to this.
pub const MASK_SIDE: u32 = 1000;

/// The square is rendered at this share of its size, which is fine enough.
const MASK_SCALE: f32 = 0.5;

/// Applies the layer whose box is `shape` (the path of `rect`) to `target`.
/// Only colour adjustments count: they look the same wherever the picture is cut
/// off, which filters such as blurs would not.
pub(crate) fn apply(
    props: &Props,
    rect: Rect,
    shape: &Path,
    target: &mut PixmapMut<'_>,
    view: Transform,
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
    let Some(mut cover) = Pixmap::new(target.width(), target.height()) else {
        return;
    };
    let mut white = Paint::default();
    white.set_color_rgba8(255, 255, 255, 255);
    cover.fill_path(shape, &white, FillRule::Winding, view, None);

    // Where the box lands, kept inside the target.
    let Some(bounds) = shape.clone().transform(view).map(|p| p.bounds()) else {
        return;
    };
    let edge = |v: f32, max: u32| (v.max(0.0) as u32).min(max);
    let (left, right) = (
        edge(bounds.left().floor(), target.width()),
        edge(bounds.right().ceil(), target.width()),
    );
    let (top, bottom) = (
        edge(bounds.top().floor(), target.height()),
        edge(bounds.bottom().ceil(), target.height()),
    );
    let (w, h) = (right - left, bottom - top);
    if w == 0 || h == 0 {
        return;
    }

    let stride = target.width() as usize * 4;
    let row_of = |y: u32| {
        let start = (top + y) as usize * stride + left as usize * 4;
        start..start + w as usize * 4
    };
    let mut below = Image::new(w, h);
    for (y, row) in below.data.chunks_exact_mut(w as usize * 4).enumerate() {
        row.copy_from_slice(&target.data_mut()[row_of(y as u32)]);
        for p in row.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            for c in &mut p[..3] {
                *c = (u32::from(*c) * 255 + a / 2)
                    .checked_div(a)
                    .unwrap_or(0)
                    .min(255) as u8;
            }
        }
    }
    let edited = raster_tools::render(&below, &stack, 1.0);

    let painted = props.mask.as_ref().map(|spec| {
        let side = (MASK_SIDE as f32 * MASK_SCALE) as u32;
        spec.render(&Image::new(side, side), MASK_SCALE)
    });
    let back = view.invert();
    let mut amount = Mask::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let covered = cover.data()[row_of(y).start + x as usize * 4 + 3];
            let mut value = u32::from(covered);
            if let (Some(painted), Some(back)) = (&painted, back)
                && value > 0
            {
                let mut point =
                    tiny_skia::Point::from_xy((left + x) as f32 + 0.5, (top + y) as f32 + 0.5);
                back.map_point(&mut point);
                let along =
                    |at: f32, size: u32| ((at.clamp(0.0, 1.0) * size as f32) as u32).min(size - 1);
                let through = painted.get(
                    along((point.x - rect.x) / rect.w.max(1.0), painted.width),
                    along((point.y - rect.y) / rect.h.max(1.0), painted.height),
                );
                value = (value * u32::from(through) + 127) / 255;
            }
            amount.set(x, y, value as u8);
        }
    }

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
            for i in 0..3 {
                to[i] = ((u32::from(from[i]) * a + 127) / 255) as u8;
            }
            to[3] = from[3];
        }
    }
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
}
