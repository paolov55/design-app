//! Decides how each element behaves when the canvas changes shape.

use crate::geom::Rect;
use crate::model::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    Hidden,
    Background,
    /// Touches three canvas edges.
    Panel(Edge),
    /// Sits on the n-th panel.
    PanelChild(usize),
    Decoration,
    Pinned,
    Constrained,
    Flow,
}

pub(crate) fn classify(design: &Design, visible: &[bool]) -> Vec<Class> {
    let (w, h) = (design.format.width, design.format.height);
    let tol = 0.01 * w.min(h);
    let canvas = design.format.canvas();

    let mut out: Vec<Class> = design
        .elements
        .iter()
        .enumerate()
        .map(|(i, e)| {
            if !visible[i] {
                return Class::Hidden;
            }
            match e.role {
                Role::Background => return Class::Background,
                Role::Decoration => return Class::Decoration,
                _ => {}
            }
            if !e.constraints.is_auto() {
                return Class::Constrained;
            }
            match e.role {
                Role::Content => return Class::Flow,
                Role::Pinned => return Class::Pinned,
                _ => {}
            }
            let r = e.rect;
            if matches!(e.kind, ElementKind::Image(_) | ElementKind::Shape) && e.rotation == 0.0 {
                let l = r.x <= tol;
                let t = r.y <= tol;
                let rt = r.right() >= w - tol;
                let b = r.bottom() >= h - tol;
                match (l, t, rt, b) {
                    (true, true, true, true) => return Class::Background,
                    (true, true, true, false) => return Class::Panel(Edge::Top),
                    (true, false, true, true) => return Class::Panel(Edge::Bottom),
                    (true, true, false, true) => return Class::Panel(Edge::Left),
                    (false, true, true, true) => return Class::Panel(Edge::Right),
                    _ => {}
                }
            }
            let bounds = r.rotated_bounds(e.rotation);
            if !matches!(e.kind, ElementKind::Text(_))
                && bounds.intersection_area(&canvas) < 0.92 * bounds.area()
            {
                return Class::Decoration;
            }
            Class::Flow
        })
        .collect();

    // Elements resting on a panel drawn beneath them belong to it.
    let panels: Vec<(usize, Rect)> = out
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, Class::Panel(_)))
        .map(|(i, _)| (i, design.elements[i].rect))
        .collect();
    for (i, e) in design.elements.iter().enumerate() {
        if out[i] != Class::Flow {
            continue;
        }
        let b = e.rect.rotated_bounds(e.rotation);
        // Topmost panel wins.
        if let Some(p) = panels
            .iter()
            .rposition(|&(pi, r)| pi < i && b.intersection_area(&r) >= 0.85 * b.area())
        {
            out[i] = Class::PanelChild(p);
        }
    }

    let pinned: Vec<usize> = (0..out.len())
        .filter(|&i| out[i] == Class::Flow && design.elements[i].role == Role::Auto)
        .filter(|&i| looks_pinned(design, &out, i))
        .collect();
    for i in pinned {
        out[i] = Class::Pinned;
    }
    out
}

/// Logos near the top or bottom, small corner badges and fine print stay put.
fn looks_pinned(design: &Design, classes: &[Class], i: usize) -> bool {
    let (w, h) = (design.format.width, design.format.height);
    let e = &design.elements[i];
    if e.group.is_some() {
        return false;
    }
    let b = e.rect.rotated_bounds(e.rotation);
    let alone = design.elements.iter().enumerate().all(|(j, o)| {
        j == i
            || classes[j] != Class::Flow
            || o.rect.rotated_bounds(o.rotation).intersection_area(&b) <= 0.0
    });
    if !alone {
        return false;
    }
    let near_top_or_bottom = |m: f32| b.cy() < m * h || b.cy() > (1.0 - m) * h;
    let near_side = b.cx() < 0.22 * w || b.cx() > 0.78 * w;
    match &e.kind {
        ElementKind::Logo => near_top_or_bottom(0.18) && b.area() < 0.1 * w * h,
        ElementKind::Shape | ElementKind::Image(_) => {
            b.area() < 0.035 * w * h && near_top_or_bottom(0.18) && near_side
        }
        ElementKind::Text(t) => t.font_size <= 0.026 * w.min(h) && near_top_or_bottom(0.1),
    }
}
