//! The adaptation pipeline:
//! classify elements → place structural ones (backgrounds, panels, pinned,
//! constrained, decorations) → flow the rest into the remaining content frame →
//! apply manual overrides → report warnings.

mod classify;
mod flow;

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
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options {
            measurer: &ApproxMeasurer,
            overrides: None,
        }
    }
}

/// Lays `design` out in `target` with the fallback text measurer and no overrides.
pub fn adapt(design: &Design, target: &Format) -> Adaptation {
    adapt_with(design, target, Options::default())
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
    let authored = design;
    let design = &*sanitized(design);
    let source = &design.format;
    let n = design.elements.len();
    let ctx = Ctx {
        design,
        target,
        measurer: opts.measurer,
        base: base_scale(source, target),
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
    } else {
        layout(&ctx, &visible, &mut slots, &mut warnings)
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

    // Design margin: how close to the canvas edges the source puts content.
    let cap = 0.12 * source.width.min(source.height);
    let mut margin = (cap, cap);
    let mut any = false;
    for (i, c) in classes.iter().enumerate() {
        if matches!(c, Class::Flow | Class::Pinned) {
            let b = ctx.bounds(i);
            margin.0 = margin.0.min(b.x).min(source.width - b.right()).max(0.0);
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

    let tgt_margin = (margin.0 * ctx.base, margin.1 * ctx.base);

    // Panels (photo halves, header and footer bars) keep hugging an edge. The
    // content region is what they leave free.
    let mut src_region = source.canvas();
    let mut tgt_region = target.canvas();
    let mut panels: Vec<(usize, Rect)> = Vec::new();
    // Space between each panel and the content next to it, keyed by the side of
    // the content region the panel borders.
    let mut src_gap = Insets::new(margin.1, margin.0, margin.1, margin.0);
    let mut tgt_gap = Insets::new(tgt_margin.1, tgt_margin.0, tgt_margin.1, tgt_margin.0);
    for (i, c) in classes.iter().enumerate() {
        let Class::Panel(edge) = *c else { continue };
        let r = ctx.el(i).rect;
        let placed = panel_rect(ctx, r, edge, need);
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
        slots[i] = Some(Slot {
            rect: placed.0,
            font: None,
            lines: None,
            scale: ctx.base,
        });
        panels.push((i, placed.0));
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
            src_frame = src_frame.union(&ctx.bounds(i));
        }
    }

    for (p, (panel, placed)) in panels.iter().enumerate() {
        let children: Vec<usize> = (0..classes.len())
            .filter(|&i| classes[i] == Class::PanelChild(p))
            .collect();
        place_in_panel(ctx, ctx.el(*panel).rect, *placed, &children, slots);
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
    for (i, c) in classes.iter().enumerate() {
        if *c != Class::Pinned {
            continue;
        }
        let slot = pinned(ctx, i, src_frame, tgt_frame);
        slots[i] = Some(slot);
        obstacles.push(slot.rect);
        reserve(ctx, i, slot.rect, &flow_items, &mut flow_src, &mut flow_tgt);
    }
    // Vertical space that hidden elements leave behind closes up.
    let hidden: Vec<(f32, f32)> = (0..classes.len())
        .filter(|&i| classes[i] == Class::Hidden)
        .map(|i| (ctx.bounds(i).y, ctx.bounds(i).bottom()))
        .collect();

    flow::run(
        ctx,
        flow::Input {
            items: &flow_items,
            src: flow_src,
            dst: flow_tgt,
            open: tgt_frame,
            obstacles: &obstacles,
            hidden: &hidden,
        },
        slots,
        warnings,
    )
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
    let large = frac >= 0.3;
    let aspect = t.width / t.height;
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
    let from = overlap_rect(source_panel, ctx.design.format.safe_rect());
    let to = overlap_rect(target_panel, ctx.target.safe_rect());
    for cluster in flow::cluster(ctx, children) {
        let b = cluster
            .iter()
            .map(|&i| ctx.bounds(i))
            .reduce(|a, b| a.union(&b))
            .unwrap_or_default();
        let k = ctx.base.min(to.w / b.w.max(1.0)).min(to.h / b.h.max(1.0));
        let mut cx = to.x + (b.cx() - from.x) / from.w * to.w;
        let mut cy = to.y + (b.cy() - from.y) / from.h * to.h;
        let (hw, hh) = (b.w * k / 2.0, b.h * k / 2.0);
        cx = cx.clamp(to.x + hw, (to.right() - hw).max(to.x + hw));
        cy = cy.clamp(to.y + hh, (to.bottom() - hh).max(to.y + hh));
        for i in cluster {
            let e = ctx.el(i).rect;
            slots[i] = Some(ctx.uniform_slot(
                i,
                cx + (e.cx() - b.cx()) * k,
                cy + (e.cy() - b.cy()) * k,
                k,
            ));
        }
    }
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
    match a {
        0 => d0 + (pos - s0) * k,
        2 => d0 + dl - (s0 + sl - (pos + len)) * k - new_len,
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

fn pinned(ctx: &Ctx<'_>, i: usize, src: Rect, tgt: Rect) -> Slot {
    let b = ctx.bounds(i);
    let source = &ctx.design.format;
    let k = ctx.base.min(tgt.w / b.w).min(tgt.h / b.h);
    let (w, h) = (b.w * k, b.h * k);
    let ax = guess_anchor(b.cx(), source.width);
    let ay = if b.cy() < source.height / 2.0 { 0 } else { 2 };
    let x = anchored(ax, b.x, b.w, (src.x, src.w), (tgt.x, tgt.w), k, w);
    let y = anchored(ay, b.y, b.h, (src.y, src.h), (tgt.y, tgt.h), k, h);
    let x = x.clamp(0.0, (ctx.target.width - w).max(0.0));
    let y = y.clamp(0.0, (ctx.target.height - h).max(0.0));
    ctx.uniform_slot(i, x + w / 2.0, y + h / 2.0, k)
}

/// Shrinks the flow frames so that the flow does not run into a pinned element.
fn reserve(
    ctx: &Ctx<'_>,
    i: usize,
    placed: Rect,
    flow_items: &[usize],
    src: &mut Rect,
    tgt: &mut Rect,
) {
    let b = ctx.bounds(i);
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
                    Class::Flow | Class::Pinned | Class::Constrained | Class::PanelChild(_)
                )
        })
        .collect();
    for &i in &content {
        let p = &placements[i];
        let e = ctx.el(i);
        if matches!(e.kind, ElementKind::Text(_) | ElementKind::Logo) {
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
            if now > 0.02 * a.rect.area().min(b.rect.area())
                && ctx.bounds(i).intersection_area(&ctx.bounds(j)) <= 0.0
            {
                warnings.push(Warning::NewOverlap {
                    a: a.id.clone(),
                    b: b.id.clone(),
                });
            }
        }
    }
}
