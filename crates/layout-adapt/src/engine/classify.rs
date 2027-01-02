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
    /// A large plain panel that holds the flowing content.
    Ground(Edge),
    /// Sits on the n-th panel.
    PanelChild(usize),
    /// Straddles the inner edge of the n-th panel.
    Seam(usize),
    Decoration,
    Pinned,
    Constrained,
    Flow,
}

fn bounds(design: &Design, i: usize) -> Rect {
    let e = &design.elements[i];
    e.rect.rotated_bounds(e.rotation)
}

fn union(design: &Design, items: &[usize]) -> Rect {
    items
        .iter()
        .map(|&i| bounds(design, i))
        .reduce(|a, b| a.union(&b))
        .unwrap_or_default()
}

/// A shape reaching from one side of the canvas to the other without being a
/// panel: a ribbon or a rule across the whole width.
pub(crate) fn is_band(design: &Design, i: usize) -> bool {
    let (w, h) = (design.format.width, design.format.height);
    let e = &design.elements[i];
    let tol = 0.01 * w.min(h);
    matches!(e.kind, ElementKind::Shape)
        && e.rotation == 0.0
        && e.constraints.is_auto()
        && e.rect.x <= tol
        && e.rect.right() >= w - tol
        && e.rect.h < 0.4 * h
}

/// A thin upright accent bar.
pub(crate) fn is_rule(design: &Design, i: usize) -> bool {
    let e = &design.elements[i];
    let thin = 0.012 * design.format.width.min(design.format.height);
    matches!(e.kind, ElementKind::Shape) && e.rect.w <= thin && e.rect.h >= 6.0 * e.rect.w
}

/// Whether two elements have to move as one.
fn belong_together(design: &Design, i: usize, j: usize) -> bool {
    let (a, b) = (&design.elements[i], &design.elements[j]);
    let (ra, rb) = (bounds(design, i), bounds(design, j));
    if a.group.is_some() && a.group == b.group {
        return true;
    }
    let shared = ra.intersection_area(&rb) / ra.area().min(rb.area()).max(1.0);
    // Two groups that touch were composed that way (a pile of prints).
    if shared > 0.2
        || (a.group.is_some() && b.group.is_some() && shared > 0.02)
        || small_part(design, i, ra, j, rb)
        || small_part(design, j, rb, i, ra)
    {
        return true;
    }
    if tiled(design, i, j) {
        return true;
    }
    if lines_of_one_paragraph(design, ra, a, rb, b) {
        return true;
    }
    let beside = |rule: usize, rr: Rect, other: &Element, ro: Rect| {
        let gap = (ro.x - rr.right()).max(rr.x - ro.right());
        let level = rr.bottom().min(ro.bottom()) - rr.y.max(ro.y);
        is_rule(design, rule)
            && other.kind.is_words()
            && gap <= 0.05 * design.format.width
            && level > 0.5 * rr.h.min(ro.h)
    };
    // A bullet or small mark just before a line of words stays with it.
    let bullet = |dot: &Element, d: Rect, words: &Element, w: Rect| {
        let size = d.w.max(d.h);
        matches!(dot.kind, ElementKind::Shape)
            && words.kind.is_words()
            && size <= 2.0 * d.w.min(d.h)
            && size <= 1.2 * w.h
            && (0.0..=1.5 * size).contains(&(w.x - d.right()))
            && d.cy() >= w.y
            && d.cy() <= w.y + w.h.min(3.0 * size)
    };
    // A big figure and the small words right under it ("38" over "gardens").
    let captioned = |figure: &Element, f: Rect, caption: &Element, c: Rect| {
        let (ElementKind::Text(big), ElementKind::Text(small)) = (&figure.kind, &caption.kind)
        else {
            return false;
        };
        let tol = 0.01 * design.format.width;
        // Centred figures are already kept in their rows and columns.
        big.align == TextAlign::Left
            && big.content.chars().count() <= 8
            && big.content.chars().any(char::is_numeric)
            && big.font_size >= 1.8 * small.font_size
            && c.y > f.cy()
            && c.y - f.bottom() <= small.font_size
            && (f.x - c.x).abs() <= tol
    };
    // Lines set tight under one another are one headline, or one paragraph,
    // even when each is a layer of its own (as text from a PDF arrives). A
    // list of short entries is not.
    let headline = |first: &Element, f: Rect, next: &Element, n: Rect| {
        let (ElementKind::Text(one), ElementKind::Text(two)) = (&first.kind, &next.kind) else {
            return false;
        };
        let size = one.font_size;
        let big = size >= 0.05 * design.format.width.min(design.format.height);
        let running = one.content.chars().count() >= 30;
        let tol = 0.01 * design.format.width;
        (big || running)
            && (size - two.font_size).abs() <= 0.02 * size
            && n.y > f.cy()
            && (-0.3 * size..=0.3 * size).contains(&(n.y - f.bottom()))
            && ((f.x - n.x).abs() <= tol || (f.cx() - n.cx()).abs() <= tol)
    };
    // A figure and a smaller one set close on one line (a price and the price
    // it was) are read together.
    let pair = || {
        let (ElementKind::Text(one), ElementKind::Text(two)) = (&a.kind, &b.kind) else {
            return false;
        };
        let size = one.font_size.max(two.font_size);
        let short = |s: &str| s.chars().count() <= 10 && s.chars().any(char::is_numeric);
        let gap = (rb.x - ra.right()).max(ra.x - rb.right());
        // Figures of one size are a row of their own.
        one.font_size.min(two.font_size) <= 0.8 * size
            && short(&one.content)
            && short(&two.content)
            && (-0.2 * size..=0.4 * size).contains(&gap)
            && ra.bottom().min(rb.bottom()) - ra.y.max(rb.y) >= 0.6 * ra.h.min(rb.h)
    };
    pair()
        || beside(i, ra, b, rb)
        || beside(j, rb, a, ra)
        || headline(a, ra, b, rb)
        || headline(b, rb, a, ra)
        || bullet(a, ra, b, rb)
        || bullet(b, rb, a, ra)
        || captioned(a, ra, b, rb)
        || captioned(b, rb, a, ra)
}

/// Outlined text often arrives one shape a line. Lines of much the same size,
/// close together and starting or centred alike, are one paragraph.
fn lines_of_one_paragraph(design: &Design, ra: Rect, a: &Element, rb: Rect, b: &Element) -> bool {
    if !matches!(a.kind, ElementKind::Lettering) || !matches!(b.kind, ElementKind::Lettering) {
        return false;
    }
    let short = ra.h.min(rb.h);
    let gap = (rb.y - ra.bottom()).max(ra.y - rb.bottom());
    let tol = 0.02 * design.format.width;
    ra.h.max(rb.h) <= 1.6 * short
        && (0.0..=0.8 * short).contains(&gap)
        && ((ra.x - rb.x).abs() <= tol || (ra.cx() - rb.cx()).abs() <= tol)
}

/// A picture whose frame may be cropped to another shape.
pub(crate) fn is_cropped_picture(e: &Element) -> bool {
    matches!(&e.kind, ElementKind::Image(i) if i.fit == ImageFit::Cover) && e.rotation == 0.0
}

/// Two pictures laid edge to edge or with a thin gutter, lined up: tiles of one
/// collage.
fn tiled(design: &Design, i: usize, j: usize) -> bool {
    let (a, b) = (&design.elements[i], &design.elements[j]);
    if !is_cropped_picture(a) || !is_cropped_picture(b) {
        return false;
    }
    let (p, q) = (a.rect, b.rect);
    let short = design.format.width.min(design.format.height);
    let (gutter, tol) = (0.04 * short, 0.01 * short);
    let across = (q.x - p.right()).max(p.x - q.right());
    let down = (q.y - p.bottom()).max(p.y - q.bottom());
    let same = |x: f32, y: f32| (x - y).abs() <= tol;
    let side_by_side = across >= -tol && across <= gutter && same(p.y, q.y) && same(p.h, q.h);
    let stacked = down >= -tol && down <= gutter && same(p.x, q.x) && same(p.w, q.w);
    side_by_side || stacked
}

/// A little shape right next to another shape is part of the same drawing
/// (steam over a cup, rays around a sun).
fn small_part(design: &Design, i: usize, r: Rect, other: usize, o: Rect) -> bool {
    let canvas = &design.format;
    let short = canvas.width.min(canvas.height);
    let shape = |i: usize| matches!(design.elements[i].kind, ElementKind::Shape);
    let gap = (o.x - r.right())
        .max(r.x - o.right())
        .max(o.y - r.bottom())
        .max(r.y - o.bottom());
    shape(i)
        && shape(other)
        && r.w.max(r.h) <= 0.15 * short
        && r.area() < 0.015 * canvas.width * canvas.height
        && gap <= 0.06 * short
}

/// Splits `items` into sets that move as one unit.
pub(crate) fn cluster(design: &Design, items: &[usize]) -> Vec<Vec<usize>> {
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut parent: Vec<usize> = (0..items.len()).collect();
    for a in 0..items.len() {
        for b in a + 1..items.len() {
            if belong_together(design, items[a], items[b]) {
                let (x, y) = (root(&mut parent, a), root(&mut parent, b));
                parent[x] = y;
            }
        }
    }
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    for (a, &item) in items.iter().enumerate() {
        let r = root(&mut parent, a);
        match out.iter_mut().find(|(k, _)| *k == r) {
            Some((_, v)) => v.push(item),
            None => out.push((r, vec![item])),
        }
    }
    out.into_iter().map(|(_, v)| v).collect()
}

fn base_class(design: &Design, i: usize) -> Class {
    let (w, h) = (design.format.width, design.format.height);
    let tol = 0.01 * w.min(h);
    let e = &design.elements[i];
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
    let b = bounds(design, i);
    if !e.kind.is_words()
        && !is_band(design, i)
        && b.intersection_area(&design.format.canvas()) < 0.92 * b.area()
    {
        return Class::Decoration;
    }
    Class::Flow
}

/// Position of a panel's inner edge and whether that edge is horizontal.
pub(crate) fn inner_edge(panel: Rect, edge: Edge) -> (f32, bool) {
    match edge {
        Edge::Top => (panel.bottom(), true),
        Edge::Bottom => (panel.y, true),
        Edge::Left => (panel.right(), false),
        Edge::Right => (panel.x, false),
    }
}

pub(crate) fn classify(design: &Design, visible: &[bool]) -> Vec<Class> {
    let (w, h) = (design.format.width, design.format.height);
    let n = design.elements.len();
    let mut out: Vec<Class> = (0..n)
        .map(|i| {
            if visible[i] {
                base_class(design, i)
            } else {
                Class::Hidden
            }
        })
        .collect();

    // (element, rect, edge) of every panel, in drawing order.
    let panels: Vec<(usize, Rect, Edge)> = out
        .iter()
        .enumerate()
        .filter_map(|(i, c)| match c {
            Class::Panel(edge) => Some((i, design.elements[i].rect, *edge)),
            _ => None,
        })
        .collect();

    let inside = |b: Rect, r: Rect| b.intersection_area(&r) >= 0.85 * b.area();
    let flow = |out: &[Class]| {
        (0..n)
            .filter(|&i| out[i] == Class::Flow)
            .collect::<Vec<_>>()
    };

    // Small clusters lying across a panel edge stay on the seam.
    let crossing = |b: Rect, (_, r, edge): (usize, Rect, Edge)| {
        let (at, horizontal) = inner_edge(r, edge);
        let (start, len, along, side) = if horizontal {
            (b.y, b.h, b.w, w)
        } else {
            (b.x, b.w, b.h, h)
        };
        let share = (at - start) / len.max(1.0);
        (0.2..=0.8).contains(&share) && len <= 0.35 * w.min(h) && along <= 0.6 * side
    };
    let large = |(_, r, edge): (usize, Rect, Edge)| {
        let frac = match edge {
            Edge::Top | Edge::Bottom => r.h / h,
            Edge::Left | Edge::Right => r.w / w,
        };
        frac >= 0.3
    };
    let seams: Vec<(Vec<usize>, usize)> = cluster(design, &flow(&out))
        .into_iter()
        .filter_map(|c| {
            let b = union(design, &c);
            let below = |p: &(usize, Rect, Edge)| c.iter().all(|&i| p.0 < i);
            // A picture's edge is the one to hold on to.
            let pick = |image: bool| {
                panels.iter().position(|p| {
                    below(p)
                        && crossing(b, *p)
                        && matches!(design.elements[p.0].kind, ElementKind::Image(_)) == image
                })
            };
            pick(true).or_else(|| pick(false)).map(|p| (c, p))
        })
        .collect();
    for (c, p) in &seams {
        for &i in c {
            out[i] = Class::Seam(*p);
        }
    }

    // A large plain panel holding all the content that is not on another panel.
    let content = flow(&out);
    let ground = panels.iter().position(|&p| {
        let (i, r, _) = p;
        if !large(p) || !matches!(design.elements[i].kind, ElementKind::Shape) {
            return false;
        }
        let holds = |j: usize| j > i && inside(bounds(design, j), r);
        content.iter().any(|&j| holds(j))
            && content.iter().all(|&j| {
                holds(j)
                    || panels
                        .iter()
                        .any(|&(pi, pr, _)| pi != i && pi < j && inside(bounds(design, j), pr))
            })
    });
    if let Some(g) = ground {
        out[panels[g].0] = Class::Ground(panels[g].2);
    }

    // Elements resting on a panel drawn beneath them belong to it.
    for i in content {
        let b = bounds(design, i);
        // Topmost panel wins.
        let on = panels
            .iter()
            .rposition(|&(pi, r, _)| pi < i && inside(b, r));
        if let Some(p) = on
            && ground != Some(p)
        {
            out[i] = Class::PanelChild(p);
        }
    }

    let auto: Vec<usize> = flow(&out);
    for c in cluster(design, &auto) {
        if c.iter().all(|&i| design.elements[i].role == Role::Auto)
            && looks_pinned(design, &out, &c)
        {
            for i in c {
                out[i] = Class::Pinned;
            }
        }
    }
    out
}

/// Logos near the top or bottom, corner badges, wordmarks and fine print stay put.
fn looks_pinned(design: &Design, classes: &[Class], cluster: &[usize]) -> bool {
    let (w, h) = (design.format.width, design.format.height);
    let b = union(design, cluster);
    let near_top_or_bottom = |m: f32| b.cy() < m * h || b.cy() > (1.0 - m) * h;
    let near_side = b.cx() < 0.22 * w || b.cx() > 0.78 * w;
    if cluster.len() > 1 {
        // A badge: small, in a corner, and not a row of a list.
        let squarish = b.w < 2.0 * b.h && b.h < 2.0 * b.w;
        return squarish && b.area() < 0.035 * w * h && near_top_or_bottom(0.18) && near_side;
    }
    let i = cluster[0];
    let e = &design.elements[i];
    if e.group.is_some() {
        return false;
    }
    match &e.kind {
        ElementKind::Logo => near_top_or_bottom(0.18) && b.area() < 0.1 * w * h,
        // Fine print and signatures in a corner, as for text, going by how
        // high the letters are.
        ElementKind::Lettering => {
            let small = b.h <= 0.03 * w.min(h);
            let signature = b.h <= 0.07 * w.min(h) && b.area() < 0.02 * w * h && near_side;
            (small || signature) && near_top_or_bottom(0.1)
        }
        ElementKind::Shape | ElementKind::Image(_) => {
            b.area() < 0.035 * w * h && near_top_or_bottom(0.18) && near_side
        }
        ElementKind::Text(t) => {
            let small = t.font_size <= 0.026 * w.min(h);
            // A short signature in a corner that nothing is lined up under.
            let wordmark = t.font_size <= 0.055 * w.min(h)
                && b.h < 1.8 * t.font_size * t.line_height
                && b.area() < 0.03 * w * h
                && near_side
                && !classes.iter().enumerate().any(|(j, c)| {
                    let o = bounds(design, j);
                    j != i
                        && *c == Class::Flow
                        && (o.x - b.x).abs() < 0.01 * w
                        && (o.cy() - b.cy()).abs() < 0.25 * h
                });
            // A page number at the end of a line of words is part of that
            // line, not a signature of its own.
            let ends_a_line = classes.iter().enumerate().any(|(j, c)| {
                let o = bounds(design, j);
                j != i
                    && *c == Class::Flow
                    && matches!(design.elements[j].kind, ElementKind::Text(_))
                    && (o.cy() - b.cy()).abs() < 0.5 * b.h
                    && o.right() < b.x
                    && (o.cx() - w / 2.0).abs() < 0.28 * w
            });
            (small || wordmark) && near_top_or_bottom(0.1) && !ends_a_line
        }
    }
}
