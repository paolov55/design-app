//! The adaptation pipeline:
//! classify elements → place structural ones (backgrounds, panels, pinned,
//! constrained, decorations) → flow the rest into the remaining content frame →
//! apply manual overrides → report warnings.

mod classify;
mod flow;
mod mirror;

use std::borrow::Cow;

use crate::geom::{Insets, Rect};
use crate::measure::{ApproxMeasurer, TextMeasurer};
use crate::model::*;
use crate::output::*;
use crate::overrides::{OverrideSet, fingerprint};

use classify::{Class, Edge};

/// Optional inputs to [`adapt_with`].
#[derive(Clone, Copy)]
pub struct Options<'a> {
    pub measurer: &'a dyn TextMeasurer,
    pub overrides: Option<&'a OverrideSet>,
    pub variant: Variant,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options {
            measurer: &ApproxMeasurer,
            overrides: None,
            variant: Variant::Automatic,
        }
    }
}

/// Lays `design` out in `target` with the fallback text measurer and no overrides.
pub fn adapt(design: &Design, target: &Format) -> Adaptation {
    adapt_with(design, target, Options::default())
}

/// The arrangements of `design` in `target` that are worth offering: the
/// automatic one first, then each other that looks different from those before
/// it, is no more troubled, and keeps the text about as large.
pub fn alternatives(
    design: &Design,
    target: &Format,
    opts: Options<'_>,
) -> Vec<(Variant, Adaptation)> {
    let mut out: Vec<(Variant, Adaptation)> = Vec::new();
    for variant in Variant::ALL {
        let a = adapt_with(design, target, Options { variant, ..opts });
        let clean = out.first().is_none_or(|(_, auto)| {
            a.warnings.len() <= auto.warnings.len()
                && a.placements.iter().zip(&auto.placements).all(|(p, q)| {
                    p.font_size
                        .zip(q.font_size)
                        .is_none_or(|(now, was)| now >= 0.8 * was)
                })
                && holds_together(design, target, auto, &a, opts.measurer)
        });
        if clean && out.iter().all(|(_, b)| differ(target, &a, b)) {
            out.push((variant, a));
        }
    }
    out
}

/// The design with its main picture spread behind everything else, when that
/// can be done without covering anything: every word and mark is drawn over
/// the picture, and only a backdrop lies under it.
fn behind(design: &Design) -> Option<Design> {
    let canvas = design.format.canvas();
    let covers = |r: Rect| r.w >= 0.95 * canvas.w && r.h >= 0.95 * canvas.h;
    let (at, picture) = design
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            matches!(&e.kind, ElementKind::Image(i) if i.fit == ImageFit::Cover)
                && e.rect.area() >= 0.15 * canvas.area()
        })
        .max_by(|a, b| a.1.rect.area().total_cmp(&b.1.rect.area()))?;
    let under = &design.elements[..at];
    // A shape drawn on the picture may mark a spot of it, such as a pin on a
    // map, which a different crop would move.
    let marked = design.elements[at + 1..].iter().any(|e| {
        e.kind == ElementKind::Shape && picture.rect.contains_point(e.rect.cx(), e.rect.cy())
    });
    if covers(picture.rect)
        || marked
        || !under.iter().all(|e| covers(e.rect))
        || !design.elements.iter().any(|e| e.kind.is_words())
    {
        return None;
    }
    let mut design = design.clone();
    let picture = &mut design.elements[at];
    picture.rect = canvas;
    picture.constraints = Constraints::default();
    picture.group = None;
    Some(design)
}

/// Whether what belongs together in the automatic result still does in `other`:
/// shared left edges, rows such as a name and its price, lines set close under
/// one another, and, on a wide canvas without pictures, both halves in use.
fn holds_together(
    design: &Design,
    target: &Format,
    auto: &Adaptation,
    other: &Adaptation,
    measurer: &dyn TextMeasurer,
) -> bool {
    let (w, h) = (target.width, target.height);
    let source = &design.format;
    // Each text as designed, in the automatic result and in the other one.
    let words: Vec<(&Element, Rect, Rect)> = design
        .elements
        .iter()
        .zip(auto.placements.iter().zip(&other.placements))
        .filter(|(e, (p, _))| e.kind.is_words() && p.visible)
        .map(|(e, (p, q))| (e, p.rect, q.rect))
        .collect();
    let level = |a: Rect, b: Rect| {
        (a.y..=a.bottom()).contains(&b.cy()) && (b.y..=b.bottom()).contains(&a.cy())
    };
    let close = |a: Rect, b: Rect, height: f32| {
        let gap = b.y - a.bottom();
        a.x < b.right() && b.x < a.right() && (-1.0..0.08 * height).contains(&gap)
    };
    let left = |e: &Element| matches!(&e.kind, ElementKind::Text(s) if s.align == TextAlign::Left);
    for &(e, a, a2) in &words {
        for &(f, b, b2) in &words {
            let edge = left(e)
                && left(f)
                && (e.rect.x - f.rect.x).abs() < 0.01 * source.width
                && (a.x - b.x).abs() < 0.01 * w;
            if edge && (0.015 * w..0.25 * w).contains(&(a2.x - b2.x).abs()) {
                return false;
            }
            let row = e.rect.right() <= f.rect.x
                && level(e.rect, f.rect)
                && a.right() <= b.x
                && level(a, b);
            if row && !(level(a2, b2) && a2.right() <= b2.x + 1.0) {
                return false;
            }
            let pair = close(e.rect, f.rect, source.height) && close(a, b, h);
            if pair && b2.y - a2.bottom() > 0.15 * h {
                return false;
            }
        }
    }
    let pictured = design
        .elements
        .iter()
        .any(|e| matches!(e.kind, ElementKind::Image(_)));
    if pictured || w <= 1.15 * h {
        return true;
    }
    let reach = |a: &Adaptation| {
        design
            .elements
            .iter()
            .zip(&a.placements)
            .filter(|(_, p)| p.visible)
            .filter_map(|(e, p)| match &e.kind {
                ElementKind::Text(spec) => Some(ink_right(spec, p.font_size?, p.rect, measurer)),
                // A panel fills its side; a backdrop or a small ornament doesn't.
                _ => (p.rect.w < 0.95 * w && p.rect.area() >= 0.15 * w * h).then(|| p.rect.right()),
            })
            .fold(0.0, f32::max)
    };
    reach(auto) < 0.65 * w || reach(other) >= 0.65 * w
}

/// Where the glyphs of a text end on the right, which may be well inside its box.
/// A word is never broken in two, nor a short line of small type wrapped: where
/// the type is already as small as it may be and its box went on shrinking,
/// the box is widened to hold it, if that covers no other words.
fn keep_words_whole(ctx: &Ctx<'_>, placements: &mut [Placement]) {
    let canvas = ctx.target.width;
    for i in 0..placements.len() {
        let e = &ctx.design.elements[i];
        let p = &placements[i];
        let (ElementKind::Text(spec), Some(font)) = (&e.kind, p.font_size) else {
            continue;
        };
        if !p.visible || p.overridden || p.rotation != 0.0 {
            continue;
        }
        let longest = ctx.measurer.longest_word_width(spec, font);
        // Words the source itself breaks are left broken.
        let broken = ctx.measurer.longest_word_width(spec, spec.font_size) > e.rect.w * 1.02;
        let mut need = longest * 1.02 + 1.0;
        // A byline or the words on a button stay on their one line.
        let source = &ctx.design.format;
        let small = spec.font_size < 0.05 * source.width.min(source.height);
        let line = small
            && spec.content.chars().count() <= 24
            && flow::source_lines(spec, e.rect.h) == 1
            && p.lines.is_some_and(|n| n > 1)
            && font / spec.font_size > 1.02 * p.rect.w / e.rect.w;
        if line {
            need = need.max(e.rect.w * font / spec.font_size + 1.0);
        }
        if broken || need <= p.rect.w + 1.0 || (!line && longest <= p.rect.w) || need > canvas {
            continue;
        }
        let r = p.rect;
        let x = match spec.align {
            TextAlign::Left => r.x,
            TextAlign::Right => r.right() - need,
            _ => r.cx() - need / 2.0,
        };
        let wide = Rect::new(x.clamp(0.0, canvas - need), r.y, need, r.h);
        let covers = placements.iter().enumerate().any(|(j, o)| {
            j != i
                && o.visible
                && ctx.design.elements[j].kind.is_words()
                && wide.intersection_area(&o.rect) > r.intersection_area(&o.rect) + 1.0
        });
        if covers {
            continue;
        }
        let lines = ctx.measurer.line_count(spec, font, wide.w) as u32;
        let p = &mut placements[i];
        let before = p.lines.unwrap_or(lines).max(1);
        p.rect = Rect::new(wide.x, wide.y, wide.w, r.h * lines as f32 / before as f32);
        p.auto_rect = p.rect;
        p.lines = Some(lines);
    }
}

fn ink_right(spec: &TextSpec, size: f32, r: Rect, measurer: &dyn TextMeasurer) -> f32 {
    let lines = measurer.line_count(spec, size, r.w);
    // The narrowest box that breaks into no more lines.
    let (mut lo, mut hi) = (0.0, r.w);
    for _ in 0..10 {
        let mid = (lo + hi) / 2.0;
        if measurer.line_count(spec, size, mid) > lines {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    match spec.align {
        TextAlign::Left => r.x + hi,
        TextAlign::Center => r.cx() + hi / 2.0,
        TextAlign::Right => r.right(),
    }
}

/// Whether two arrangements would look different in a small preview.
fn differ(target: &Format, a: &Adaptation, b: &Adaptation) -> bool {
    let short = target.width.min(target.height);
    a.placements.iter().zip(&b.placements).any(|(p, q)| {
        let (p, q) = (p.rect, q.rect);
        (p.cx() - q.cx()).abs().max((p.cy() - q.cy()).abs()) > 0.04 * short
            || (p.w - q.w).abs().max((p.h - q.h).abs()) > 0.08 * short
    })
}

/// Automatic position of one element, before overrides.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Slot {
    pub rect: Rect,
    pub font: Option<f32>,
    pub lines: Option<u32>,
    pub scale: f32,
}

pub(crate) struct Ctx<'a> {
    pub design: &'a Design,
    pub target: &'a Format,
    pub measurer: &'a dyn TextMeasurer,
    /// Preferred factor from source pixels to target pixels.
    pub base: f32,
    /// Laying out in the small window of a banner.
    pub windowed: bool,
    pub variant: Variant,
}

impl Ctx<'_> {
    pub fn el(&self, i: usize) -> &Element {
        &self.design.elements[i]
    }

    pub fn bounds(&self, i: usize) -> Rect {
        let e = self.el(i);
        e.rect.rotated_bounds(e.rotation)
    }

    /// Slot for an element scaled by `k` and centered on (cx, cy).
    pub fn uniform_slot(&self, i: usize, cx: f32, cy: f32, k: f32) -> Slot {
        let e = self.el(i);
        let (w, h) = (e.rect.w * k, e.rect.h * k);
        let text = match &e.kind {
            ElementKind::Text(t) => Some(t),
            _ => None,
        };
        Slot {
            rect: Rect::new(cx - w / 2.0, cy - h / 2.0, w, h),
            font: text.map(|t| t.font_size * k),
            lines: text.map(|t| flow::source_lines(t, e.rect.h)),
            scale: k,
        }
    }
}

fn base_scale(source: &Format, target: &Format) -> f32 {
    let short = target.width.min(target.height) / source.width.min(source.height);
    let fit = (target.width / source.width).min(target.height / source.height);
    // Going from wide to tall, the short side alone would blow text up too much.
    if target.width / target.height < 0.75 * source.width / source.height {
        (short * fit).sqrt()
    } else {
        short
    }
}

/// Distance from each canvas edge at which content may start.
fn content_insets(safe: Insets, margin: (f32, f32)) -> Insets {
    Insets::new(
        safe.top.max(margin.1),
        safe.right.max(margin.0),
        safe.bottom.max(margin.1),
        safe.left.max(margin.0),
    )
}

/// The part of `region` that respects `insets` measured from the canvas edges.
/// Sides that border a panel keep `gap` away from it instead.
fn inset_region(region: Rect, canvas: &Format, i: Insets, gap: Insets) -> Rect {
    let left = if region.x > 0.5 {
        region.x + gap.left
    } else {
        i.left
    };
    let top = if region.y > 0.5 {
        region.y + gap.top
    } else {
        i.top
    };
    let right = if region.right() < canvas.width - 0.5 {
        region.right() - gap.right
    } else {
        canvas.width - i.right
    };
    let bottom = if region.bottom() < canvas.height - 0.5 {
        region.bottom() - gap.bottom
    } else {
        canvas.height - i.bottom
    };
    Rect::new(left, top, (right - left).max(1.0), (bottom - top).max(1.0))
}

fn side(i: &mut Insets, edge: Edge) -> &mut f32 {
    match edge {
        Edge::Top => &mut i.top,
        Edge::Bottom => &mut i.bottom,
        Edge::Left => &mut i.left,
        Edge::Right => &mut i.right,
    }
}

/// Zero-sized boxes and zero-sized type would divide by zero further down.
fn sanitized(design: &Design) -> Cow<'_, Design> {
    let ok = |e: &Element| {
        let text_ok = match &e.kind {
            ElementKind::Text(t) => t.font_size >= 1.0 && t.line_height >= 0.5,
            _ => true,
        };
        text_ok && e.rect.w >= 1.0 && e.rect.h >= 1.0
    };
    if design.elements.iter().all(ok) {
        return Cow::Borrowed(design);
    }
    let mut d = design.clone();
    for e in &mut d.elements {
        e.rect.w = e.rect.w.max(1.0);
        e.rect.h = e.rect.h.max(1.0);
        if let ElementKind::Text(t) = &mut e.kind {
            t.font_size = t.font_size.max(1.0);
            t.line_height = t.line_height.max(0.5);
        }
    }
    Cow::Owned(d)
}

/// Full control over measuring and manual overrides.
pub fn adapt_with(design: &Design, target: &Format, opts: Options<'_>) -> Adaptation {
    if opts.variant == Variant::PictureBehind {
        let opts = Options {
            variant: Variant::Automatic,
            ..opts
        };
        let behind = behind(design);
        return adapt_with(behind.as_ref().unwrap_or(design), target, opts);
    }
    let authored = design;
    let design = &*sanitized(design);
    let source = &design.format;
    let n = design.elements.len();
    let ctx = Ctx {
        windowed: false,
        design,
        target,
        measurer: opts.measurer,
        base: base_scale(source, target)
            * match opts.variant {
                Variant::Larger => 1.2,
                Variant::Airy => 0.82,
                _ => 1.0,
            },
        variant: opts.variant,
    };
    let over = |i: usize| {
        opts.overrides
            .and_then(|o| o.get(&target.id, &design.elements[i].id))
    };
    let visible: Vec<bool> = (0..n).map(|i| !over(i).is_some_and(|o| o.hidden)).collect();

    let original = source.width == target.width
        && source.height == target.height
        && source.safe == target.safe;

    let mut slots: Vec<Option<Slot>> = vec![None; n];
    let mut warnings = Vec::new();
    let arrangement = if original {
        for (i, slot) in slots.iter_mut().enumerate() {
            let r = design.elements[i].rect;
            *slot = Some(ctx.uniform_slot(i, r.cx(), r.cy(), 1.0));
        }
        Arrangement::Original
    } else if mirror::right_to_left(design) {
        mirror::arrange(&ctx, &visible, &mut slots, &mut warnings)
    } else {
        windowed(&ctx, &visible, &mut slots, &mut warnings)
    };

    let mut placements = Vec::with_capacity(n);
    for (i, e) in design.elements.iter().enumerate() {
        let slot = slots[i].unwrap_or(Slot {
            rect: Rect::default(),
            font: None,
            lines: None,
            scale: ctx.base,
        });
        let mut p = Placement {
            id: e.id.clone(),
            rect: slot.rect,
            rotation: e.rotation,
            font_size: slot.font,
            lines: slot.lines,
            crop: None,
            scale: slot.scale,
            visible: visible[i],
            auto_rect: slot.rect,
            auto_font_size: slot.font,
            overridden: false,
        };
        if let Some(o) = over(i) {
            p.overridden = true;
            if let Some(l) = o.locked {
                p.rect = Rect::new(
                    l.x * target.width,
                    l.y * target.height,
                    l.w * target.width,
                    l.h * target.height,
                );
            } else {
                let mut r = p.rect;
                if let Some((sx, sy)) = o.size {
                    r = Rect::new(
                        r.cx() - r.w * sx / 2.0,
                        r.cy() - r.h * sy / 2.0,
                        r.w * sx,
                        r.h * sy,
                    );
                }
                if let Some((dx, dy)) = o.offset {
                    r.x += dx * target.width;
                    r.y += dy * target.height;
                }
                p.rect = r;
            }
            if let (Some(k), Some(f)) = (o.font_scale, p.font_size) {
                p.font_size = Some(f * k);
                p.scale *= k;
            }
            p.rotation += o.rotation.unwrap_or(0.0);
            if let (ElementKind::Text(t), Some(f)) = (&e.kind, p.font_size)
                && (p.rect != p.auto_rect || p.font_size != p.auto_font_size)
            {
                p.lines = Some(opts.measurer.line_count(t, f, p.rect.w) as u32);
            }
            if o.source_fingerprint
                .is_some_and(|f| f != fingerprint(&authored.elements[i]))
            {
                warnings.push(Warning::SourceChangedSinceOverride { id: e.id.clone() });
            }
        }
        if let ElementKind::Image(img) = &e.kind
            && img.fit == ImageFit::Cover
            && p.visible
        {
            p.crop = Some(cover_crop(img, e.rect, p.rect));
        }
        placements.push(p);
    }

    if !original {
        keep_words_whole(&ctx, &mut placements);
        check(&ctx, &placements, &mut warnings);
    }

    Adaptation {
        format_id: target.id.clone(),
        arrangement,
        placements,
        warnings,
    }
}

/// Which part of the picture fills `frame`, keeping the focal point centered
/// where the picture's edges allow it.
fn cover_crop(img: &ImageSpec, source_frame: Rect, frame: Rect) -> Rect {
    let (nw, nh) = img.natural_size.unwrap_or((source_frame.w, source_frame.h));
    let picture = nw / nh.max(0.001);
    let shape = frame.w / frame.h.max(0.001);
    let (w, h) = if picture > shape {
        (shape / picture, 1.0)
    } else {
        (1.0, picture / shape)
    };
    let x = (img.focal.0 - w / 2.0).clamp(0.0, (1.0 - w).max(0.0));
    let y = (img.focal.1 - h / 2.0).clamp(0.0, (1.0 - h).max(0.0));
    Rect::new(x, y, w, h)
}

/// Where a platform leaves only a small window of the canvas to write in (a
/// channel banner), the design is laid out in the window, and whatever filled
/// a side of it carries on to the edge of the canvas.
fn windowed(
    ctx: &Ctx<'_>,
    visible: &[bool],
    slots: &mut [Option<Slot>],
    warnings: &mut Vec<Warning>,
) -> Arrangement {
    let target = ctx.target;
    let window = target.safe_rect();
    if window.area() >= 0.3 * target.width * target.height {
        return layout(ctx, visible, slots, warnings);
    }
    let mut inner = target.clone();
    (inner.width, inner.height, inner.safe) = (window.w, window.h, Insets::ZERO);
    let within = Ctx {
        windowed: true,
        variant: ctx.variant,
        design: ctx.design,
        target: &inner,
        measurer: ctx.measurer,
        // A strip is far wider than it is high, so its short side alone would
        // leave everything smaller than the width has room for.
        base: 1.5 * base_scale(&ctx.design.format, &inner),
    };
    let arrangement = layout(&within, visible, slots, warnings);
    // Pictures that carried on to the edges, as (element, before, after).
    let mut grown: Vec<(usize, Rect, Rect)> = Vec::new();
    for (i, slot) in slots.iter_mut().enumerate() {
        let Some(slot) = slot else { continue };
        let r = slot.rect;
        let (mut left, mut top) = (r.x + window.x, r.y + window.y);
        let (mut right, mut bottom) = (left + r.w, top + r.h);
        let before = Rect::new(left, top, r.w, r.h);
        // Only what ran edge to edge in the source, and fills a side here.
        let source = ctx.bounds(i);
        let format = &ctx.design.format;
        let bled = matches!(ctx.el(i).kind, ElementKind::Image(_) | ElementKind::Shape)
            && (source.w >= 0.98 * format.width || source.h >= 0.98 * format.height);
        let (wide, tall) = (r.w >= 0.98 * window.w, r.h >= 0.98 * window.h);
        if bled && (wide || tall) {
            if r.x <= 1.0 {
                left = left.min(0.0);
            }
            if r.right() >= window.w - 1.0 {
                right = right.max(target.width);
            }
            if r.y <= 1.0 {
                top = top.min(0.0);
            }
            if r.bottom() >= window.h - 1.0 {
                bottom = bottom.max(target.height);
            }
        }
        slot.rect = Rect::new(left, top, right - left, bottom - top);
        if matches!(ctx.el(i).kind, ElementKind::Image(_)) && slot.rect != before {
            grown.push((i, before, slot.rect));
        }
    }
    for (picture, before, after) in grown {
        place_markers(ctx, picture, before, after, slots);
    }
    // Ornaments belong to the corners of the canvas, not of the window.
    let classes = classify::classify(ctx.design, visible);
    for (i, c) in classes.iter().enumerate() {
        if matches!(c, Class::Decoration) && slots[i].is_some() {
            slots[i] = Some(decoration(ctx, i));
        }
    }
    clear_ornaments(ctx, &classes, slots);
    arrangement
}

fn layout(
    ctx: &Ctx<'_>,
    visible: &[bool],
    slots: &mut [Option<Slot>],
    warnings: &mut Vec<Warning>,
) -> Arrangement {
    let source = &ctx.design.format;
    let target = ctx.target;
    let classes = classify::classify(ctx.design, visible);

    // Backgrounds fill the canvas.
    for (i, c) in classes.iter().enumerate() {
        if matches!(c, Class::Background) {
            slots[i] = Some(Slot {
                rect: target.canvas(),
                font: None,
                lines: None,
                scale: ctx.base,
            });
        }
    }

    // Design margin: how close to the canvas edges the source puts content. A
    // band reaches the sides on purpose, so only its height counts.
    let cap = 0.12 * source.width.min(source.height);
    let mut margin = (cap, cap);
    let mut any = false;
    for (i, c) in classes.iter().enumerate() {
        if matches!(c, Class::Flow | Class::Pinned) {
            let b = ctx.bounds(i);
            if !classify::is_band(ctx.design, i) {
                margin.0 = margin.0.min(b.x).min(source.width - b.right()).max(0.0);
            }
            margin.1 = margin.1.min(b.y).min(source.height - b.bottom()).max(0.0);
            any = true;
        }
    }
    if !any {
        margin = (0.0, 0.0);
    }
    // Height the free content wants, so that a photo panel does not starve it.
    let content = classes
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, Class::Flow))
        .map(|(i, _)| ctx.bounds(i))
        .reduce(|a, b| a.union(&b));
    let need = content.map_or(0.0, |r| (r.h + 0.5 * margin.1) * ctx.base);

    let mut tgt_margin = (margin.0 * ctx.base, margin.1 * ctx.base);
    // A banner's window already has the whole banner around it.
    if ctx.windowed {
        let most = 0.05 * target.height;
        tgt_margin = (tgt_margin.0.min(most), tgt_margin.1.min(most));
    }

    // Panels (photo halves, header and footer bars) keep hugging an edge. The
    // content region is what they leave free.
    let mut src_region = source.canvas();
    let mut tgt_region = target.canvas();
    let mut panels: Vec<Panel> = Vec::new();
    let mut ground: Option<usize> = None;
    // Space between each panel and the content next to it, keyed by the side of
    // the content region the panel borders.
    let mut src_gap = Insets::new(margin.1, margin.0, margin.1, margin.0);
    let mut tgt_gap = Insets::new(tgt_margin.1, tgt_margin.0, tgt_margin.1, tgt_margin.0);
    for (i, c) in classes.iter().enumerate() {
        let (edge, holds_content) = match *c {
            Class::Panel(edge) => (edge, false),
            Class::Ground(edge) => (edge, true),
            _ => continue,
        };
        let r = ctx.el(i).rect;
        // Two panels that tile the source canvas still tile the target.
        let placed = panels
            .iter()
            .find_map(|p| complement(ctx, p, r, edge))
            .unwrap_or_else(|| {
                let placed = panel_rect(ctx, r, edge, need);
                // Photo halves change sides; header and footer bars stay.
                let large = r.w * r.h >= 0.3 * source.width * source.height;
                if ctx.variant == Variant::Swapped && large && !holds_content {
                    other_side(target, placed)
                } else {
                    placed
                }
            });
        if holds_content {
            ground = Some(panels.len());
        } else {
            src_region = shrink(src_region, r, edge);
            tgt_region = shrink(tgt_region, placed.0, placed.1);
            if let Some(c) = content {
                let (space, limit) = match edge {
                    Edge::Top => (c.y - r.bottom(), margin.1),
                    Edge::Bottom => (r.y - c.bottom(), margin.1),
                    Edge::Left => (c.x - r.right(), margin.0),
                    Edge::Right => (r.x - c.right(), margin.0),
                };
                let space = space.clamp(0.0, limit.max(0.0));
                *side(&mut src_gap, edge) = space;
                // A panel that turned sideways keeps the ordinary margin.
                if placed.1 == edge {
                    *side(&mut tgt_gap, edge) = space * ctx.base;
                }
            }
        }
        slots[i] = Some(Slot {
            rect: placed.0,
            font: None,
            lines: None,
            scale: ctx.base,
        });
        panels.push(Panel {
            element: i,
            source: r,
            edge,
            placed: placed.0,
            placed_edge: placed.1,
        });
    }
    if let Some(g) = ground {
        src_region = overlap_rect(src_region, panels[g].source);
        tgt_region = overlap_rect(tgt_region, panels[g].placed);
    }

    let mut src_frame = inset_region(
        src_region,
        source,
        content_insets(source.safe, margin),
        src_gap,
    );
    let tgt_frame = inset_region(
        tgt_region,
        target,
        content_insets(target.safe, tgt_margin),
        tgt_gap,
    );
    // Content closer to an edge than the margin still has to sit inside the frame.
    for (i, c) in classes.iter().enumerate() {
        if matches!(c, Class::Flow) {
            let mut b = ctx.bounds(i);
            if classify::is_band(ctx.design, i) {
                (b.x, b.w) = (src_frame.x, 0.0);
            }
            src_frame = src_frame.union(&b);
        }
    }

    for (p, panel) in panels.iter().enumerate() {
        let children: Vec<usize> = (0..classes.len())
            .filter(|&i| classes[i] == Class::PanelChild(p))
            .collect();
        place_in_panel(ctx, panel.source, panel.placed, &children, slots);
        place_markers(ctx, panel.element, panel.source, panel.placed, slots);
        if crowded(ctx, panel, &children, slots) {
            restack_in_panel(ctx, panel, &children, slots, warnings);
        }
    }

    for (i, c) in classes.iter().enumerate() {
        match c {
            Class::Constrained => slots[i] = Some(constrained(ctx, i, src_frame, tgt_frame)),
            Class::Decoration => slots[i] = Some(decoration(ctx, i)),
            _ => {}
        }
    }

    let flow_items: Vec<usize> = (0..classes.len())
        .filter(|&i| classes[i] == Class::Flow)
        .collect();
    let mut flow_src = src_frame;
    let mut flow_tgt = tgt_frame;
    let mut obstacles = Vec::new();
    let pinned_items: Vec<usize> = (0..classes.len())
        .filter(|&i| classes[i] == Class::Pinned)
        .collect();
    for cluster in classify::cluster(ctx.design, &pinned_items) {
        let (bounds, placed) = pinned(ctx, &cluster, src_frame, tgt_frame, slots);
        obstacles.push(placed);
        reserve(
            ctx,
            bounds,
            placed,
            &flow_items,
            &mut flow_src,
            &mut flow_tgt,
        );
    }
    // Vertical space that hidden elements leave behind closes up.
    let hidden: Vec<(f32, f32)> = (0..classes.len())
        .filter(|&i| classes[i] == Class::Hidden)
        .map(|i| (ctx.bounds(i).y, ctx.bounds(i).bottom()))
        .collect();
    // Where the subject of a full-canvas photo sits, if there is one.
    let backdrop = classes
        .iter()
        .enumerate()
        .find_map(|(i, c)| match (c, &ctx.el(i).kind) {
            (Class::Background, ElementKind::Image(img)) => Some(img.focal.0),
            _ => None,
        });

    // Where ornaments ended up, leaving out those the content was drawn over.
    let ornaments: Vec<Rect> = classes
        .iter()
        .enumerate()
        .filter(|&(i, c)| {
            matches!(c, Class::Decoration)
                && flow_items.iter().all(|&j| {
                    let item = ctx.bounds(j);
                    ctx.bounds(i).intersection_area(&item) < 0.5 * item.area()
                })
        })
        .filter_map(|(i, _)| slots[i].map(|s| s.rect))
        .collect();
    let arrangement = flow::run(
        ctx,
        flow::Input {
            items: &flow_items,
            ornaments: &ornaments,
            src: flow_src,
            dst: flow_tgt,
            open: tgt_frame,
            obstacles: &obstacles,
            hidden: &hidden,
            region: tgt_region,
            backdrop,
        },
        slots,
        warnings,
    );

    // Elements on a panel edge go last, so they can avoid what is there.
    for (p, panel) in panels.iter().enumerate() {
        let items: Vec<usize> = (0..classes.len())
            .filter(|&i| classes[i] == Class::Seam(p))
            .collect();
        for cluster in classify::cluster(ctx.design, &items) {
            place_on_seam(ctx, panel, &cluster, &classes, slots);
        }
    }
    // A windowed layout does this against the whole canvas.
    if !ctx.windowed {
        clear_ornaments(ctx, &classes, slots);
    }
    arrangement
}

/// A panel in the source and where it went.
struct Panel {
    element: usize,
    source: Rect,
    edge: Edge,
    placed: Rect,
    placed_edge: Edge,
}

/// The same panel hugging the opposite edge.
fn other_side(canvas: &Format, (r, edge): (Rect, Edge)) -> (Rect, Edge) {
    let across = Rect::new(canvas.width - r.right(), r.y, r.w, r.h);
    let down = Rect::new(r.x, canvas.height - r.bottom(), r.w, r.h);
    match edge {
        Edge::Left => (across, Edge::Right),
        Edge::Right => (across, Edge::Left),
        Edge::Top => (down, Edge::Bottom),
        Edge::Bottom => (down, Edge::Top),
    }
}

fn complement(ctx: &Ctx<'_>, other: &Panel, r: Rect, edge: Edge) -> Option<(Rect, Edge)> {
    let source = &ctx.design.format;
    let t = ctx.target;
    let tol = 0.01 * source.width.min(source.height);
    let tiles = match (other.edge, edge) {
        (Edge::Top, Edge::Bottom) => (other.source.bottom() - r.y).abs() <= tol,
        (Edge::Bottom, Edge::Top) => (r.bottom() - other.source.y).abs() <= tol,
        (Edge::Left, Edge::Right) => (other.source.right() - r.x).abs() <= tol,
        (Edge::Right, Edge::Left) => (r.right() - other.source.x).abs() <= tol,
        _ => false,
    };
    let o = other.placed;
    tiles.then(|| match other.placed_edge {
        Edge::Top => (
            Rect::new(0.0, o.bottom(), t.width, t.height - o.bottom()),
            Edge::Bottom,
        ),
        Edge::Bottom => (Rect::new(0.0, 0.0, t.width, o.y), Edge::Top),
        Edge::Left => (
            Rect::new(o.right(), 0.0, t.width - o.right(), t.height),
            Edge::Right,
        ),
        Edge::Right => (Rect::new(0.0, 0.0, o.x, t.height), Edge::Left),
    })
}

/// Keeps a sticker straddling the same panel edge, sliding it along that edge
/// if it would cover something.
fn place_on_seam(
    ctx: &Ctx<'_>,
    panel: &Panel,
    cluster: &[usize],
    classes: &[Class],
    slots: &mut [Option<Slot>],
) {
    let source = &ctx.design.format;
    let t = ctx.target;
    let safe = t.safe_rect();
    let Some(b) = cluster
        .iter()
        .map(|&i| ctx.bounds(i))
        .reduce(|a, b| a.union(&b))
    else {
        return;
    };
    let (at, horizontal) = classify::inner_edge(panel.source, panel.edge);
    let (to, to_horizontal) = classify::inner_edge(panel.placed, panel.placed_edge);
    let k = ctx
        .base
        .min(safe.w / b.w.max(1.0))
        .min(safe.h / b.h.max(1.0));
    let (w, h) = (b.w * k, b.h * k);
    let (across, along, from_len) = if horizontal {
        (b.cy() - at, b.cx(), source.width)
    } else {
        (b.cx() - at, b.cy(), source.height)
    };
    let len = if to_horizontal { t.width } else { t.height };
    let flipped = horizontal != to_horizontal;
    let preferred = if (along - from_len / 2.0).abs() < 0.06 * from_len {
        len / 2.0
    } else if along < from_len / 2.0 {
        along * k
    } else if flipped {
        // The far end of a sideways seam is where the copy ends up.
        (from_len - along) * k
    } else {
        len - (from_len - along) * k
    };
    let (half, lo, hi) = if to_horizontal {
        (w / 2.0, safe.x, safe.right())
    } else {
        (h / 2.0, safe.y, safe.bottom())
    };
    // Toward the panel's own side, away from what is written beside it.
    let out = match panel.placed_edge {
        Edge::Top | Edge::Left => -1.0,
        Edge::Bottom | Edge::Right => 1.0,
    };
    let rect_at = |pos: f32, shift: f32| {
        let pos = pos.clamp(lo + half, (hi - half).max(lo + half));
        let cross = to + across * k + shift * out;
        let (cx, cy) = if to_horizontal {
            (pos, cross.clamp(h / 2.0, (t.height - h / 2.0).max(h / 2.0)))
        } else {
            (cross.clamp(w / 2.0, (t.width - w / 2.0).max(w / 2.0)), pos)
        };
        Rect::new(cx - w / 2.0, cy - h / 2.0, w, h)
    };
    let blocked = |r: Rect| {
        classes.iter().enumerate().any(|(i, c)| {
            if !matches!(
                c,
                Class::Flow | Class::Pinned | Class::PanelChild(_) | Class::Constrained
            ) {
                return false;
            }
            // What the sticker mostly covered to begin with, it may cover.
            let other = ctx.bounds(i);
            let meant = other.intersection_area(&b) > 0.25 * other.area().min(b.area());
            !meant && slots[i].is_some_and(|s| r.intersection_area(&s.rect) > 1.0)
        })
    };
    // Slide along the edge first, then lean away from the text.
    let thickness = if to_horizontal { h } else { w };
    let step = 0.04 * len;
    let rect = (0..=25)
        .flat_map(|n| {
            [0.0, 0.25, 0.5].into_iter().flat_map(move |lean| {
                let shift = lean * thickness;
                let slide = n as f32 * step;
                [(preferred + slide, shift), (preferred - slide, shift)]
            })
        })
        .map(|(pos, shift)| (rect_at(pos, shift), (pos - preferred).abs() + 2.0 * shift))
        .filter(|(r, _)| !blocked(*r))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or_else(|| rect_at(preferred, 0.0), |(r, _)| r);
    for &i in cluster {
        let e = ctx.el(i).rect;
        slots[i] = Some(ctx.uniform_slot(
            i,
            rect.cx() + (e.cx() - b.cx()) * k,
            rect.cy() + (e.cy() - b.cy()) * k,
            k,
        ));
    }
}

fn shrink(region: Rect, panel: Rect, edge: Edge) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (region.x, region.y, region.right(), region.bottom());
    match edge {
        Edge::Top => y0 = y0.max(panel.bottom()),
        Edge::Bottom => y1 = y1.min(panel.y),
        Edge::Left => x0 = x0.max(panel.right()),
        Edge::Right => x1 = x1.min(panel.x),
    }
    Rect::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0))
}

fn panel_rect(ctx: &Ctx<'_>, r: Rect, edge: Edge, need: f32) -> (Rect, Edge) {
    let source = &ctx.design.format;
    let t = ctx.target;
    let horizontal = matches!(edge, Edge::Top | Edge::Bottom);
    let mut frac = if horizontal {
        r.h / source.height
    } else {
        r.w / source.width
    };
    let aspect = t.width / t.height;
    // Across a banner's strip, a header a quarter of the design high would
    // leave the rest no room: it goes beside, as a large one would.
    let strip = ctx.windowed && aspect > 2.8 && edge == Edge::Top;
    let large = frac >= if strip { 0.2 } else { 0.3 };
    let mut edge = edge;
    // A large photo half turns sideways when the canvas does.
    if large && horizontal && aspect > 1.3 {
        edge = if edge == Edge::Top {
            Edge::Left
        } else {
            Edge::Right
        };
        frac = frac.clamp(0.38, 0.55);
    } else if large && !horizontal && aspect < 0.95 {
        edge = if edge == Edge::Left {
            Edge::Top
        } else {
            Edge::Bottom
        };
        frac = frac.clamp(0.4, 0.6);
    }
    let horizontal = matches!(edge, Edge::Top | Edge::Bottom);
    let (near, far) = match edge {
        Edge::Top => (t.safe.top, t.safe.bottom),
        Edge::Bottom => (t.safe.bottom, t.safe.top),
        Edge::Left => (t.safe.left, t.safe.right),
        Edge::Right => (t.safe.right, t.safe.left),
    };
    let thickness = if large {
        // The share is of the safe area; the panel then bleeds over the inset.
        let dim = if horizontal { t.height } else { t.width };
        let room = dim - near - far;
        let mut thickness = near + frac * room;
        if horizontal {
            thickness = thickness.min(dim - far - need).max(near + 0.25 * room);
        }
        thickness
    } else {
        // Thin bars keep their size and grow to cover the platform's inset.
        let src = if horizontal { r.h } else { r.w };
        src * ctx.base + near
    };
    let rect = match edge {
        Edge::Top => Rect::new(0.0, 0.0, t.width, thickness),
        Edge::Bottom => Rect::new(0.0, t.height - thickness, t.width, thickness),
        Edge::Left => Rect::new(0.0, 0.0, thickness, t.height),
        Edge::Right => Rect::new(t.width - thickness, 0.0, thickness, t.height),
    };
    (rect, edge)
}

fn overlap_rect(a: Rect, b: Rect) -> Rect {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    Rect::new(
        x,
        y,
        (a.right().min(b.right()) - x).max(1.0),
        (a.bottom().min(b.bottom()) - y).max(1.0),
    )
}

/// Text and logos that sit on a panel keep their relative spot on it.
fn place_in_panel(
    ctx: &Ctx<'_>,
    source_panel: Rect,
    target_panel: Rect,
    children: &[usize],
    slots: &mut [Option<Slot>],
) {
    let mut from = overlap_rect(source_panel, ctx.design.format.safe_rect());
    let mut to = overlap_rect(target_panel, ctx.target.safe_rect());
    // The room the content keeps to the panel's edges is kept in the target.
    // Measured from the panel itself: a platform's margin that gave the room
    // in the source may not be there to give it in the target.
    let inside = children
        .iter()
        .map(|&i| ctx.bounds(i))
        .reduce(|a, b| a.union(&b));
    if let Some(all) = inside
        && ctx.design.format.safe != Insets::ZERO
    {
        let panel = source_panel;
        let room = |gap: f32, side: f32| gap.clamp(0.0, 0.1 * side);
        let (l, r) = (
            room(all.x - panel.x, panel.w),
            room(panel.right() - all.right(), panel.w),
        );
        let (t, b) = (
            room(all.y - panel.y, panel.h),
            room(panel.bottom() - all.bottom(), panel.h),
        );
        let k = ctx.base;
        from = Rect::new(panel.x + l, panel.y + t, panel.w - l - r, panel.h - t - b);
        let kept = Rect::new(
            target_panel.x + l * k,
            target_panel.y + t * k,
            (target_panel.w - (l + r) * k).max(1.0),
            (target_panel.h - (t + b) * k).max(1.0),
        );
        to = overlap_rect(kept, to);
    }
    let clusters = classify::cluster(ctx.design, children);
    for cluster in &clusters {
        let b = cluster
            .iter()
            .map(|&i| ctx.bounds(i))
            .reduce(|a, b| a.union(&b))
            .unwrap_or_default();
        let k = ctx.base.min(to.w / b.w.max(1.0)).min(to.h / b.h.max(1.0));
        let mut cx = to.x + (b.cx() - from.x) / from.w * to.w;
        let mut cy = to.y + (b.cy() - from.y) / from.h * to.h;
        // Things that started or ended on one line still do in a panel of
        // another shape.
        if let Some(all) = inside {
            let (left, right) = (b.x - from.x, from.right() - b.right());
            let lopsided = (left - right).abs() > 0.05 * from.w;
            if lopsided && left < right && b.x - all.x <= 0.01 * from.w {
                cx = to.x + left / from.w * to.w + b.w * k / 2.0;
            } else if lopsided && right < left && all.right() - b.right() <= 0.01 * from.w {
                cx = to.right() - right / from.w * to.w - b.w * k / 2.0;
            }
        }
        let (hw, hh) = (b.w * k / 2.0, b.h * k / 2.0);
        cx = cx.clamp(to.x + hw, (to.right() - hw).max(to.x + hw));
        cy = cy.clamp(to.y + hh, (to.bottom() - hh).max(to.y + hh));
        for &i in cluster {
            let e = ctx.el(i).rect;
            slots[i] = Some(ctx.uniform_slot(
                i,
                cx + (e.cx() - b.cx()) * k,
                cy + (e.cy() - b.cy()) * k,
                k,
            ));
        }
    }
    follow_headlines(ctx, &clusters, slots);
}

/// A line right under a headline stays with it where a taller panel spread the
/// two apart.
fn follow_headlines(ctx: &Ctx<'_>, clusters: &[Vec<usize>], slots: &mut [Option<Slot>]) {
    let source = &ctx.design.format;
    let short = source.width.min(source.height);
    for (n, head) in clusters.iter().enumerate() {
        for &i in head {
            let ElementKind::Text(title) = &ctx.el(i).kind else {
                continue;
            };
            if title.font_size < 0.06 * short {
                continue;
            }
            let a = ctx.bounds(i);
            for (m, under) in clusters.iter().enumerate() {
                let next = under.iter().find(|&&j| {
                    let b = ctx.bounds(j);
                    ctx.el(j).kind.is_words()
                        && b.x < a.right()
                        && a.x < b.right()
                        && (0.0..=0.8 * title.font_size).contains(&(b.y - a.bottom()))
                });
                let Some(&j) = next.filter(|_| m != n) else {
                    continue;
                };
                let (Some(over), Some(line)) = (slots[i], slots[j]) else {
                    continue;
                };
                let gap = (ctx.bounds(j).y - a.bottom()) * over.rect.h / a.h.max(1.0);
                let up = line.rect.y - (over.rect.bottom() + gap);
                if up <= 0.0 {
                    continue;
                }
                for &k in under {
                    if let Some(slot) = &mut slots[k] {
                        slot.rect.y -= up;
                    }
                }
            }
        }
    }
}

/// Small wordless shapes inside a photo mark something in it (a pin on a map),
/// so they follow that part of the picture from the frame `was_at`, where
/// they are placed now, to the frame `now_at`.
fn place_markers(
    ctx: &Ctx<'_>,
    picture: usize,
    was_at: Rect,
    now_at: Rect,
    slots: &mut [Option<Slot>],
) {
    let ElementKind::Image(img) = &ctx.el(picture).kind else {
        return;
    };
    if img.fit != ImageFit::Cover {
        return;
    }
    let source = ctx.el(picture).rect;
    let was = cover_crop(img, source, was_at);
    let now = cover_crop(img, source, now_at);
    let canvas = ctx.design.format.width * ctx.design.format.height;
    let marks: Vec<usize> = (0..ctx.design.elements.len())
        .filter(|&i| {
            let b = ctx.bounds(i);
            // A shape with words on it is a chip or a button, not a mark.
            let labelled = ctx.design.elements.iter().enumerate().any(|(j, e)| {
                let t = ctx.bounds(j);
                e.kind.is_words()
                    && t.cx() > b.x
                    && t.cx() < b.right()
                    && t.cy() > b.y
                    && t.cy() < b.bottom()
            });
            !labelled
                && matches!(ctx.el(i).kind, ElementKind::Shape)
                && b.area() <= 0.02 * canvas
                && b.x >= source.x + 0.05 * source.w
                && b.right() <= source.right() - 0.05 * source.w
                && b.y >= source.y + 0.05 * source.h
                && b.bottom() <= source.bottom() - 0.05 * source.h
        })
        .collect();
    for cluster in classify::cluster(ctx.design, &marks) {
        let Some((from, at)) = cluster
            .iter()
            .filter_map(|&i| slots[i].map(|s| (ctx.bounds(i), s.rect)))
            .reduce(|a, b| (a.0.union(&b.0), a.1.union(&b.1)))
        else {
            continue;
        };
        // The point of the picture under the mark: from where the mark sits in
        // the source when it has not been placed against this frame.
        let (px, py) = if was_at == source {
            (
                (from.cx() - source.x) / source.w,
                (from.cy() - source.y) / source.h,
            )
        } else {
            (
                (at.cx() - was_at.x) / was_at.w,
                (at.cy() - was_at.y) / was_at.h,
            )
        };
        let (u, v) = (was.x + px * was.w, was.y + py * was.h);
        // Where the new crop shows that point, kept on the frame.
        let cx = (now_at.x + (u - now.x) / now.w * now_at.w).clamp(now_at.x, now_at.right());
        let cy = (now_at.y + (v - now.y) / now.h * now_at.h).clamp(now_at.y, now_at.bottom());
        for i in cluster {
            let Some(slot) = slots[i] else { continue };
            slots[i] = Some(ctx.uniform_slot(
                i,
                slot.rect.cx() + (cx - at.cx()),
                slot.rect.cy() + (cy - at.cy()),
                slot.scale,
            ));
        }
    }
}

/// Whether keeping their relative spots left the things on a large panel on top
/// of each other, or a text against the side of the panel.
fn crowded(ctx: &Ctx<'_>, panel: &Panel, children: &[usize], slots: &[Option<Slot>]) -> bool {
    let source = &ctx.design.format;
    let r = panel.source;
    // Thin bars keep their layout: there is no other way to fill them.
    if r.w < 0.3 * source.width || r.h < 0.3 * source.height {
        return false;
    }
    let clusters = classify::cluster(ctx.design, children);
    let spans: Vec<(Rect, Rect)> = clusters
        .iter()
        .filter_map(|c| {
            let was = c
                .iter()
                .map(|&i| ctx.bounds(i))
                .reduce(|a, b| a.union(&b))?;
            let now = c
                .iter()
                .filter_map(|&i| slots[i].map(|s| s.rect))
                .reduce(|a, b| a.union(&b))?;
            Some((was, now))
        })
        .collect();
    let collide = spans.iter().enumerate().any(|(n, &(was, now))| {
        spans[n + 1..]
            .iter()
            .any(|&(w, x)| was.intersection_area(&w) <= 0.0 && now.intersection_area(&x) > 1.0)
    });
    let edge = 0.02 * source.width.min(source.height);
    let flush = children.iter().any(|&i| {
        let was = ctx.bounds(i);
        ctx.el(i).kind.is_words()
            && (was.x - r.x).min(r.right() - was.right()) >= edge
            && slots[i].is_some_and(|s| {
                (s.rect.x - panel.placed.x).min(panel.placed.right() - s.rect.right())
                    < 0.5 * edge * ctx.base
            })
    });
    collide || flush
}

/// Lays the things on a panel out again as a column of their own, with the
/// margins they had on it.
fn restack_in_panel(
    ctx: &Ctx<'_>,
    panel: &Panel,
    children: &[usize],
    slots: &mut [Option<Slot>],
    warnings: &mut Vec<Warning>,
) {
    // As in `place_in_panel`, room is measured from the panel where a
    // platform's margin gave it in the source.
    let guarded = ctx.design.format.safe != Insets::ZERO;
    let from = if guarded {
        panel.source
    } else {
        overlap_rect(panel.source, ctx.design.format.safe_rect())
    };
    let to = overlap_rect(panel.placed, ctx.target.safe_rect());
    let Some(used) = children
        .iter()
        .map(|&i| ctx.bounds(i))
        .reduce(|a, b| a.union(&b))
    else {
        return;
    };
    let mut side = (used.x - from.x).min(from.right() - used.right()).max(0.0);
    let mut end = (used.y - from.y)
        .min(from.bottom() - used.bottom())
        .max(0.0);
    if guarded {
        (side, end) = (side.min(0.1 * from.w), end.min(0.1 * from.h));
    }
    // The same margin above and below centers the column.
    let src = Rect::new(
        from.x + side,
        used.y - end,
        (from.w - 2.0 * side).max(1.0),
        used.h + 2.0 * end,
    );
    let dst = Rect::new(
        to.x + side * ctx.base,
        to.y + end * ctx.base,
        (to.w - 2.0 * side * ctx.base).max(1.0),
        (to.h - 2.0 * end * ctx.base).max(1.0),
    );
    flow::run(
        ctx,
        flow::Input {
            items: children,
            ornaments: &[],
            src,
            dst,
            open: dst,
            obstacles: &[],
            hidden: &[],
            region: panel.placed,
            backdrop: None,
        },
        slots,
        warnings,
    );
}

/// Anchor along one axis: 0 = start, 1 = middle, 2 = end.
fn anchored(
    a: u8,
    pos: f32,
    len: f32,
    src: (f32, f32),
    dst: (f32, f32),
    k: f32,
    new_len: f32,
) -> f32 {
    let (s0, sl) = src;
    let (d0, dl) = dst;
    // Nothing goes beyond the target's frame for having been beyond the
    // source's, as a mark in a platform's margin is.
    match a {
        0 => d0 + (pos - s0).max(0.0) * k,
        2 => d0 + dl - (s0 + sl - (pos + len)).max(0.0) * k - new_len,
        _ => d0 + dl / 2.0 + (pos + len / 2.0 - (s0 + sl / 2.0)) * k - new_len / 2.0,
    }
}

fn guess_anchor(center: f32, len: f32) -> u8 {
    if (center - len / 2.0).abs() <= 0.06 * len {
        1
    } else if center < len / 2.0 {
        0
    } else {
        2
    }
}

/// Places one pinned cluster and returns its bounds before and after.
fn pinned(
    ctx: &Ctx<'_>,
    cluster: &[usize],
    src: Rect,
    tgt: Rect,
    slots: &mut [Option<Slot>],
) -> (Rect, Rect) {
    let b = cluster
        .iter()
        .map(|&i| ctx.bounds(i))
        .reduce(|a, b| a.union(&b))
        .unwrap_or_default();
    let source = &ctx.design.format;
    let mut k = ctx.base.min(tgt.w / b.w).min(tgt.h / b.h);
    // Fine print does not shrink past what can be read.
    if let [i] = cluster
        && let ElementKind::Text(t) = &ctx.el(*i).kind
    {
        k = k.max(flow::min_font(ctx, t) / t.font_size);
    }
    let (w, h) = (b.w * k, b.h * k);
    // Text ranged to one side keeps that margin, even in a box wide enough to
    // look centered.
    let ranged = match cluster {
        [i] => match &ctx.el(*i).kind {
            ElementKind::Text(t) => match t.align {
                TextAlign::Left if b.x < 0.15 * source.width => Some(0),
                TextAlign::Right if b.right() > 0.85 * source.width => Some(2),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    };
    let ax = ranged.unwrap_or_else(|| guess_anchor(b.cx(), source.width));
    let ay = if b.cy() < source.height / 2.0 { 0 } else { 2 };
    let x = anchored(ax, b.x, b.w, (src.x, src.w), (tgt.x, tgt.w), k, w);
    let y = anchored(ay, b.y, b.h, (src.y, src.h), (tgt.y, tgt.h), k, h);
    let x = x.clamp(0.0, (ctx.target.width - w).max(0.0));
    let y = y.clamp(0.0, (ctx.target.height - h).max(0.0));
    for &i in cluster {
        let e = ctx.el(i).rect;
        slots[i] = Some(ctx.uniform_slot(i, x + (e.cx() - b.x) * k, y + (e.cy() - b.y) * k, k));
    }
    (b, Rect::new(x, y, w, h))
}

/// Shrinks the flow frames so that the flow does not run into a pinned element.
fn reserve(
    ctx: &Ctx<'_>,
    b: Rect,
    placed: Rect,
    flow_items: &[usize],
    src: &mut Rect,
    tgt: &mut Rect,
) {
    let h = ctx.design.format.height;
    let tol = 0.005 * h;
    let k = placed.h / b.h.max(1.0);
    if flow_items.is_empty() {
        return;
    }
    if b.cy() < h / 2.0 {
        let first = flow_items
            .iter()
            .map(|&j| ctx.bounds(j).y)
            .fold(f32::MAX, f32::min);
        if first < b.bottom() - tol {
            return;
        }
        let gap = (first - b.bottom()).clamp(0.0, 0.03 * h);
        let (s0, t0) = (b.bottom() + gap, placed.bottom() + gap * k);
        if s0 > src.y {
            *src = Rect::new(src.x, s0, src.w, (src.bottom() - s0).max(1.0));
        }
        if t0 > tgt.y {
            *tgt = Rect::new(tgt.x, t0, tgt.w, (tgt.bottom() - t0).max(1.0));
        }
    } else {
        let last = flow_items
            .iter()
            .map(|&j| ctx.bounds(j).bottom())
            .fold(f32::MIN, f32::max);
        if last > b.y + tol {
            return;
        }
        let gap = (b.y - last).clamp(0.0, 0.03 * h);
        let (s1, t1) = (b.y - gap, placed.y - gap * k);
        if s1 < src.bottom() {
            src.h = (s1 - src.y).max(1.0);
        }
        if t1 < tgt.bottom() {
            tgt.h = (t1 - tgt.y).max(1.0);
        }
    }
}

fn constrained(ctx: &Ctx<'_>, i: usize, src: Rect, tgt: Rect) -> Slot {
    let e = ctx.el(i);
    let r = e.rect;
    let source = &ctx.design.format;
    let t = ctx.target;
    let k = ctx.base;
    let (x, w) = match e.constraints.h {
        HConstraint::Scale => (r.x / source.width * t.width, r.w / source.width * t.width),
        HConstraint::Stretch => {
            let x0 = tgt.x + (r.x - src.x) * k;
            let x1 = tgt.right() - (src.right() - r.right()) * k;
            (x0, (x1 - x0).max(1.0))
        }
        c => {
            let a = match c {
                HConstraint::Left => 0,
                HConstraint::Right => 2,
                HConstraint::Center => 1,
                _ => guess_anchor(r.cx(), source.width),
            };
            let w = r.w * k;
            (
                anchored(a, r.x, r.w, (src.x, src.w), (tgt.x, tgt.w), k, w),
                w,
            )
        }
    };
    let (y, h) = match e.constraints.v {
        VConstraint::Scale => (
            r.y / source.height * t.height,
            r.h / source.height * t.height,
        ),
        VConstraint::Stretch => {
            let y0 = tgt.y + (r.y - src.y) * k;
            let y1 = tgt.bottom() - (src.bottom() - r.bottom()) * k;
            (y0, (y1 - y0).max(1.0))
        }
        c => {
            let a = match c {
                VConstraint::Top => 0,
                VConstraint::Bottom => 2,
                VConstraint::Center => 1,
                _ => guess_anchor(r.cy(), source.height),
            };
            let h = r.h * k;
            (
                anchored(a, r.y, r.h, (src.y, src.h), (tgt.y, tgt.h), k, h),
                h,
            )
        }
    };
    let mut slot = ctx.uniform_slot(i, x + w / 2.0, y + h / 2.0, k);
    slot.rect = Rect::new(x, y, w, h);
    slot
}

/// Ornaments keep their distance to the nearest canvas edge, scaled.
fn decoration(ctx: &Ctx<'_>, i: usize) -> Slot {
    let r = ctx.el(i).rect;
    let source = &ctx.design.format;
    let t = ctx.target;
    let k = ctx.base;
    let (w, h) = (r.w * k, r.h * k);
    let x = if r.cx() < source.width / 2.0 {
        r.x * k
    } else {
        t.width - (source.width - r.right()) * k - w
    };
    let y = if r.cy() < source.height / 2.0 {
        r.y * k
    } else {
        t.height - (source.height - r.bottom()) * k - h
    };
    ctx.uniform_slot(i, x + w / 2.0, y + h / 2.0, k)
}

/// An ornament must not end up under words it was clear of. It backs away
/// towards its corner, or gets smaller there; ornaments that overlap one
/// another stay together.
fn clear_ornaments(ctx: &Ctx<'_>, classes: &[Class], slots: &mut [Option<Slot>]) {
    let ornaments: Vec<usize> = (0..classes.len())
        .filter(|&i| matches!(classes[i], Class::Decoration) && slots[i].is_some())
        .collect();
    let words: Vec<usize> = (0..classes.len())
        .filter(|&i| slots[i].is_some() && !matches!(classes[i], Class::Decoration))
        .filter(|&i| {
            let kind = &ctx.el(i).kind;
            kind.is_words() || matches!(kind, ElementKind::Logo)
        })
        .collect();
    let canvas = ctx.target.canvas();
    let source = &ctx.design.format;
    for cluster in classify::cluster(ctx.design, &ornaments) {
        // The words each part was clear of in the source.
        let clear_of: Vec<Vec<Rect>> = cluster
            .iter()
            .map(|&i| {
                let own = ctx.bounds(i);
                words
                    .iter()
                    .filter(|&&w| {
                        let text = ctx.bounds(w);
                        own.intersection_area(&text) < 0.05 * text.area()
                    })
                    .filter_map(|&w| slots[w].map(|s| s.rect))
                    .collect()
            })
            .collect();
        let parts: Vec<Rect> = cluster
            .iter()
            .filter_map(|&i| slots[i].map(|s| s.rect))
            .collect();
        let hit = |parts: &[Rect]| {
            parts.iter().zip(&clear_of).any(|(r, texts)| {
                // A box is often wider than its words, so a corner of it
                // does not count.
                texts
                    .iter()
                    .any(|t| r.intersection_area(t) >= 0.05 * t.area())
            })
        };
        if !hit(&parts) {
            continue;
        }
        let union = cluster
            .iter()
            .map(|&i| ctx.bounds(i))
            .reduce(|a, b| a.union(&b));
        let Some(union) = union else { continue };
        let left = union.cx() < source.width / 2.0;
        let top = union.cy() < source.height / 2.0;
        let seen =
            |parts: &[Rect]| -> f32 { parts.iter().map(|r| r.intersection_area(&canvas)).sum() };
        let enough = 0.35 * seen(&parts);

        // How far out each way frees the words.
        let mut out = (0.0f32, 0.0f32);
        for (r, texts) in parts.iter().zip(&clear_of) {
            for t in texts {
                if r.intersection_area(t) < 0.05 * t.area() {
                    continue;
                }
                let dx = if left {
                    t.x - r.right()
                } else {
                    t.right() - r.x
                };
                let dy = if top {
                    t.y - r.bottom()
                } else {
                    t.bottom() - r.y
                };
                if dx.abs() > out.0.abs() {
                    out.0 = dx;
                }
                if dy.abs() > out.1.abs() {
                    out.1 = dy;
                }
            }
        }
        let moved = |dx: f32, dy: f32| -> Vec<Rect> {
            parts
                .iter()
                .map(|r| Rect::new(r.x + dx, r.y + dy, r.w, r.h))
                .collect()
        };
        let mut ways = [(out.0, 0.0), (0.0, out.1)];
        ways.sort_by(|a, b| (a.0.abs() + a.1.abs()).total_cmp(&(b.0.abs() + b.1.abs())));
        let mut free = ways
            .iter()
            .map(|&(dx, dy)| moved(dx, dy))
            .find(|m| !hit(m) && seen(m) >= enough);
        // Or smaller, from the corner it hangs on.
        let (ax, ay) = (
            if left { 0.0 } else { canvas.w },
            if top { 0.0 } else { canvas.h },
        );
        let mut shrink = 0.9f32;
        while free.is_none() && shrink >= 0.5 {
            let small: Vec<Rect> = parts
                .iter()
                .map(|r| {
                    Rect::new(
                        ax + (r.x - ax) * shrink,
                        ay + (r.y - ay) * shrink,
                        r.w * shrink,
                        r.h * shrink,
                    )
                })
                .collect();
            if !hit(&small) {
                free = Some(small);
            }
            shrink -= 0.1;
        }
        let Some(free) = free else { continue };
        for (&i, new) in cluster.iter().zip(free) {
            if let Some(slot) = slots[i].as_mut() {
                slot.scale *= new.w / slot.rect.w.max(1.0);
                slot.rect = new;
            }
        }
    }
}

fn check(ctx: &Ctx<'_>, placements: &[Placement], warnings: &mut Vec<Warning>) {
    let classes = classify::classify(
        ctx.design,
        &placements.iter().map(|p| p.visible).collect::<Vec<_>>(),
    );
    let safe = ctx.target.safe_rect();
    let content: Vec<usize> = (0..placements.len())
        .filter(|&i| {
            placements[i].visible
                && matches!(
                    classes[i],
                    Class::Flow
                        | Class::Pinned
                        | Class::Constrained
                        | Class::PanelChild(_)
                        | Class::Seam(_)
                )
        })
        .collect();
    for &i in &content {
        let p = &placements[i];
        let e = ctx.el(i);
        if e.kind.is_words() || matches!(e.kind, ElementKind::Logo) {
            let r = p.rect.rotated_bounds(p.rotation);
            if r.x < safe.x - 1.0
                || r.y < safe.y - 1.0
                || r.right() > safe.right() + 1.0
                || r.bottom() > safe.bottom() + 1.0
            {
                warnings.push(Warning::OutsideSafeArea { id: p.id.clone() });
            }
        }
        if let (ElementKind::Text(t), Some(f)) = (&e.kind, p.font_size) {
            let min = flow::min_font(ctx, t);
            if f <= min + 0.01 && t.font_size * ctx.base > min + 0.01 {
                warnings.push(Warning::TextAtMinimumSize { id: p.id.clone() });
            }
        }
    }
    for (n, &i) in content.iter().enumerate() {
        for &j in &content[n + 1..] {
            let (a, b) = (&placements[i], &placements[j]);
            let now = a.rect.intersection_area(&b.rect);
            let (was_a, was_b) = (ctx.bounds(i), ctx.bounds(j));
            let share = now / a.rect.area().min(b.rect.area()).max(1.0);
            let was = was_a.intersection_area(&was_b) / was_a.area().min(was_b.area()).max(1.0);
            if (was <= 0.0 && share > 0.02) || share > was + 0.25 {
                warnings.push(Warning::NewOverlap {
                    a: a.id.clone(),
                    b: b.id.clone(),
                });
            }
        }
    }
}
