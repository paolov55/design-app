//! Designs in Arabic or Hebrew read from the right, so their layouts run the
//! other way. The rules that place things are written for left to right: such
//! a design is flipped, laid out, and flipped back. Only places are flipped,
//! never what a picture or a text shows.

use super::{Ctx, Slot, windowed};
use crate::geom::Insets;
use crate::model::*;
use crate::output::{Arrangement, Warning};

/// Whether most of the letters of a design are written from right to left.
pub(super) fn right_to_left(design: &Design) -> bool {
    let (mut leftward, mut rightward) = (0, 0);
    for e in &design.elements {
        let ElementKind::Text(t) = &e.kind else {
            continue;
        };
        for c in t.content.chars().filter(|c| c.is_alphabetic()) {
            // Hebrew, Arabic and their neighbours, with the presentation forms.
            if matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
            {
                leftward += 1;
            } else {
                rightward += 1;
            }
        }
    }
    leftward > rightward
}

fn insets(i: Insets) -> Insets {
    Insets::new(i.top, i.left, i.bottom, i.right)
}

fn format(f: &Format) -> Format {
    Format {
        safe: insets(f.safe),
        ..f.clone()
    }
}

fn element(e: &Element, width: f32) -> Element {
    let mut e = e.clone();
    e.rect.x = width - e.rect.right();
    e.rotation = -e.rotation;
    e.constraints.h = match e.constraints.h {
        HConstraint::Left => HConstraint::Right,
        HConstraint::Right => HConstraint::Left,
        other => other,
    };
    match &mut e.kind {
        ElementKind::Text(t) => {
            t.align = match t.align {
                TextAlign::Left => TextAlign::Right,
                TextAlign::Right => TextAlign::Left,
                TextAlign::Center => TextAlign::Center,
            }
        }
        ElementKind::Image(i) => i.focal.0 = 1.0 - i.focal.0,
        _ => {}
    }
    e
}

pub(super) fn arrange(
    ctx: &Ctx<'_>,
    visible: &[bool],
    slots: &mut [Option<Slot>],
    warnings: &mut Vec<Warning>,
) -> Arrangement {
    let source = &ctx.design.format;
    let design = Design {
        format: format(source),
        elements: ctx
            .design
            .elements
            .iter()
            .map(|e| element(e, source.width))
            .collect(),
    };
    let target = format(ctx.target);
    let flipped = Ctx {
        design: &design,
        target: &target,
        measurer: ctx.measurer,
        base: ctx.base,
        windowed: ctx.windowed,
        variant: ctx.variant,
    };
    let arrangement = windowed(&flipped, visible, slots, warnings);
    for slot in slots.iter_mut().flatten() {
        slot.rect.x = target.width - slot.rect.right();
    }
    arrangement
}
