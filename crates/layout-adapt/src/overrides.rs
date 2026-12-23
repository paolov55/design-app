//! Manual adjustments a designer makes in one format.
//!
//! An override is stored as a *difference* from the automatic layout, so when the
//! shared design changes the automatic layout is recomputed and the designer's
//! nudge is applied on top of it. A property that was never touched keeps
//! following the design.

use std::collections::BTreeMap;

use crate::geom::Rect;
use crate::model::{Element, ElementKind, Format};
use crate::output::Placement;

#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Override {
    /// Move of the center, as fractions of the canvas width and height.
    #[cfg_attr(feature = "serde", serde(default))]
    pub offset: Option<(f32, f32)>,
    /// Width and height multipliers over the automatic size.
    #[cfg_attr(feature = "serde", serde(default))]
    pub size: Option<(f32, f32)>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub font_scale: Option<f32>,
    /// Degrees added to the source rotation.
    #[cfg_attr(feature = "serde", serde(default))]
    pub rotation: Option<f32>,
    /// Absolute rect as fractions of the canvas. When set, `offset` and `size`
    /// are ignored and the element no longer follows the automatic layout.
    #[cfg_attr(feature = "serde", serde(default))]
    pub locked: Option<Rect>,
    /// Leaves the element out of this format. The rest reflows around the gap.
    #[cfg_attr(feature = "serde", serde(default))]
    pub hidden: bool,
    /// Fingerprint of the source element when the override was last recorded.
    #[cfg_attr(feature = "serde", serde(default))]
    pub source_fingerprint: Option<u64>,
}

impl Override {
    pub fn is_empty(&self) -> bool {
        self.offset.is_none()
            && self.size.is_none()
            && self.font_scale.is_none()
            && self.rotation.is_none()
            && self.locked.is_none()
            && !self.hidden
    }
}

/// What the designer changed on screen. `None` means "not touched by this edit".
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edit {
    pub rect: Option<Rect>,
    pub font_size: Option<f32>,
    /// Resulting absolute rotation in degrees.
    pub rotation: Option<f32>,
}

/// Overrides for every format, keyed by format id then element id.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct OverrideSet {
    pub formats: BTreeMap<String, BTreeMap<String, Override>>,
}

impl OverrideSet {
    pub fn get(&self, format_id: &str, element_id: &str) -> Option<&Override> {
        self.formats.get(format_id)?.get(element_id)
    }

    pub fn entry(&mut self, format_id: &str, element_id: &str) -> &mut Override {
        self.formats
            .entry(format_id.to_string())
            .or_default()
            .entry(element_id.to_string())
            .or_default()
    }

    /// Stores a move, resize, font change or rotation made in `target`.
    /// `placement` is what [`crate::adapt`] returned for `element` in that format.
    pub fn record(
        &mut self,
        target: &Format,
        element: &Element,
        placement: &Placement,
        edit: Edit,
    ) {
        const EPS: f32 = 0.01;
        let o = self.entry(&target.id, &element.id);
        if let Some(r) = edit.rect {
            if let Some(locked) = o.locked.as_mut() {
                *locked = normalize(r, target);
            } else {
                let a = placement.auto_rect;
                let offset = (
                    (r.cx() - a.cx()) / target.width,
                    (r.cy() - a.cy()) / target.height,
                );
                let size = (r.w / a.w.max(EPS), r.h / a.h.max(EPS));
                let moved =
                    (offset.0 * target.width).abs() > EPS || (offset.1 * target.height).abs() > EPS;
                let resized = (size.0 - 1.0).abs() * a.w > EPS || (size.1 - 1.0).abs() * a.h > EPS;
                o.offset = moved.then_some(offset);
                o.size = resized.then_some(size);
            }
        }
        if let (Some(f), Some(auto)) = (edit.font_size, placement.auto_font_size) {
            let k = f / auto.max(EPS);
            o.font_scale = ((k - 1.0).abs() > 1e-4).then_some(k);
        }
        if let Some(rot) = edit.rotation {
            let d = rot - element.rotation;
            o.rotation = (d.abs() > EPS).then_some(d);
        }
        o.source_fingerprint = Some(fingerprint(element));
        self.prune(&target.id, &element.id);
    }

    /// Freezes an element at `rect` in this format.
    pub fn lock(&mut self, target: &Format, element: &Element, rect: Rect) {
        let o = self.entry(&target.id, &element.id);
        o.locked = Some(normalize(rect, target));
        o.offset = None;
        o.size = None;
        o.source_fingerprint = Some(fingerprint(element));
    }

    pub fn set_hidden(&mut self, format_id: &str, element_id: &str, hidden: bool) {
        self.entry(format_id, element_id).hidden = hidden;
        self.prune(format_id, element_id);
    }

    /// Returns one element in one format to the automatic layout.
    pub fn reset(&mut self, format_id: &str, element_id: &str) {
        if let Some(m) = self.formats.get_mut(format_id) {
            m.remove(element_id);
            if m.is_empty() {
                self.formats.remove(format_id);
            }
        }
    }

    pub fn reset_format(&mut self, format_id: &str) {
        self.formats.remove(format_id);
    }

    fn prune(&mut self, format_id: &str, element_id: &str) {
        if self
            .get(format_id, element_id)
            .is_some_and(Override::is_empty)
        {
            self.reset(format_id, element_id);
        }
    }
}

fn normalize(r: Rect, f: &Format) -> Rect {
    Rect::new(r.x / f.width, r.y / f.height, r.w / f.width, r.h / f.height)
}

/// Stable hash (FNV-1a) of the parts of an element that matter for layout.
pub fn fingerprint(e: &Element) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for v in [e.rect.x, e.rect.y, e.rect.w, e.rect.h, e.rotation] {
        eat(&v.to_bits().to_le_bytes());
    }
    if let ElementKind::Text(t) = &e.kind {
        eat(t.content.as_bytes());
        eat(&t.font_size.to_bits().to_le_bytes());
    }
    h
}
