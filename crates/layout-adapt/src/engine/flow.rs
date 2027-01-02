//! The content flow: overlapping elements form blocks, blocks form rows, and the
//! rows are restacked (or split into two columns) at the largest scale that fits.

use crate::geom::Rect;
use crate::model::*;
use crate::output::{Arrangement, Warning};

use super::classify::{cluster, is_band, is_cropped_picture, is_rule};
use super::{Ctx, Slot};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    /// One text element, which may rewrap.
    Text,
    /// One cropped picture, whose frame may change shape.
    Media,
    /// A text with accent bars beside it: the text rewraps, the bars follow.
    Ruled { text: usize },
    /// A strip across the canvas, with whatever sits on it.
    Band { strip: usize },
    /// Pictures tiled into a collage. The collage's frame may change shape.
    Collage,
    /// A small picture or badge with the words beside it. Scales as one.
    Captioned,
    /// Anything else. Scales uniformly.
    Fixed,
}

/// The largest share of the canvas a picture or badge can cover and still be
/// read together with the words beside it.
const FIGURE_MAX: f32 = 0.12;
/// Smaller pictures than this are never a column of their own.
const VISUAL_MIN: f32 = 0.05;

/// How much wider for its height than in the source a picture's frame may get.
const MOST_CUT: f32 = 1.6;

/// How much longer than in the source the lines of a paragraph may get.
const LONGEST_LINE: f32 = 1.3;

#[derive(Clone)]
struct Block {
    members: Vec<usize>,
    /// Where the block counts as being when rows and gaps are worked out.
    bounds: Rect,
    /// Where it is in the source, which its members are placed against.
    home: Rect,
    kind: Kind,
    visual: bool,
}

#[derive(Clone, Copy)]
struct Size {
    w: f32,
    h: f32,
    /// How far a picture's frame may be squeezed or stretched.
    h_min: f32,
    h_max: f32,
    font: Option<f32>,
    lines: Option<u32>,
    scale: f32,
    /// The layout scale the block was measured at.
    spacing: f32,
}

fn union_of(ctx: &Ctx<'_>, members: impl Iterator<Item = usize>) -> Option<Rect> {
    members.map(|i| ctx.bounds(i)).reduce(|a, b| a.union(&b))
}

/// Whether the cluster is a small picture, or a small round or square badge,
/// that words can sit beside.
fn is_figure(ctx: &Ctx<'_>, members: &[usize], b: Rect) -> bool {
    let canvas = ctx.design.format.width * ctx.design.format.height;
    b.area() <= FIGURE_MAX * canvas
        && b.w <= 1.5 * b.h
        && b.h <= 1.5 * b.w
        && members.iter().any(|&i| {
            matches!(
                ctx.el(i).kind,
                ElementKind::Image(_) | ElementKind::Shape | ElementKind::Logo
            )
        })
}

/// Joins each figure with the texts beside it (a speaker photo and their name,
/// a number and its list item), so they are never stacked or pulled apart.
/// Returns the clusters, marking the joined ones.
fn captioned(ctx: &Ctx<'_>, clusters: Vec<Vec<usize>>) -> Vec<(Vec<usize>, bool)> {
    let bounds: Vec<Rect> = clusters
        .iter()
        .map(|c| union_of(ctx, c.iter().copied()).unwrap_or_default())
        .collect();
    let words = |c: &[usize]| {
        c.iter()
            .all(|&i| ctx.el(i).kind.is_words() && ctx.el(i).rotation == 0.0)
    };
    let figures: Vec<bool> = clusters
        .iter()
        .zip(&bounds)
        .map(|(c, &b)| is_figure(ctx, c, b))
        .collect();
    // The nearest figure each text is beside.
    let owner: Vec<Option<usize>> = (0..clusters.len())
        .map(|t| {
            if !words(&clusters[t]) {
                return None;
            }
            let tb = bounds[t];
            (0..clusters.len())
                .filter(|&f| figures[f])
                .filter_map(|f| {
                    let fb = bounds[f];
                    let gap = (tb.x - fb.right()).max(fb.x - tb.right());
                    let level = tb.cy() >= fb.y && tb.cy() <= fb.bottom();
                    // Words further off than the figure is wide are not its own.
                    let reach = (0.08 * ctx.design.format.width).min(0.8 * fb.w);
                    (level && gap >= -1.0 && gap <= reach).then_some((f, gap))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(f, _)| f)
        })
        .collect();
    let mut out = Vec::new();
    for (c, members) in clusters.iter().enumerate() {
        if owner[c].is_some() {
            continue;
        }
        let mut members = members.clone();
        let own = members.len();
        for (t, o) in owner.iter().enumerate() {
            if *o == Some(c) {
                members.extend_from_slice(&clusters[t]);
            }
        }
        let joined = members.len() > own;
        out.push((members, joined));
    }
    out
}

/// Joins pictures set side by side with the short lines centred or ranged
/// under each (names under portraits, "before" and "after"), so a caption
/// never leaves its picture.
fn under(ctx: &Ctx<'_>, clusters: Vec<(Vec<usize>, bool)>) -> Vec<(Vec<usize>, bool)> {
    let f = &ctx.design.format;
    // The text of a cluster that is one line or two of small print.
    let line = |c: &(Vec<usize>, bool)| match (c.1, c.0.as_slice()) {
        (false, &[i]) => match &ctx.el(i).kind {
            ElementKind::Text(t)
                if ctx.el(i).rotation == 0.0
                    && t.font_size <= 0.05 * f.width.min(f.height)
                    && source_lines(t, ctx.bounds(i).h) <= 2 =>
            {
                Some(ctx.bounds(i))
            }
            ElementKind::Lettering if ctx.bounds(i).h <= 0.08 * f.width.min(f.height) => {
                Some(ctx.bounds(i))
            }
            _ => None,
        },
        _ => None,
    };
    let mut pictures: Vec<(usize, Rect)> = clusters
        .iter()
        .enumerate()
        .flat_map(|(c, (members, _))| members.iter().map(move |&i| (c, i)))
        .filter(|&(_, i)| matches!(ctx.el(i).kind, ElementKind::Image(_)))
        .map(|(c, i)| (c, ctx.bounds(i)))
        .collect();
    // A round or square badge holds a caption as a picture does.
    pictures.extend(clusters.iter().enumerate().filter_map(|(c, (members, _))| {
        let b = union_of(ctx, members.iter().copied())?;
        let pictured = members
            .iter()
            .any(|&i| matches!(ctx.el(i).kind, ElementKind::Image(_)));
        (!pictured && is_figure(ctx, members, b)).then_some((c, b))
    }));
    let mut texts: Vec<(usize, Rect)> = clusters
        .iter()
        .enumerate()
        .filter_map(|(c, cluster)| Some((c, line(cluster)?)))
        .collect();
    texts.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    // How far down each picture's captions reach, and which they are.
    let mut bottoms: Vec<f32> = pictures.iter().map(|p| p.1.bottom()).collect();
    let mut captions: Vec<Vec<usize>> = vec![Vec::new(); pictures.len()];
    for (c, t) in texts {
        let owner = (0..pictures.len()).find(|&n| {
            let p = pictures[n].1;
            let reach = (0.04 * f.height).min(0.3 * p.h);
            let centred = (t.cx() - p.cx()).abs() <= 0.25 * p.w;
            let ranged = (t.x - p.x).abs() <= 0.1 * p.w;
            (-1.0..=reach).contains(&(t.y - bottoms[n])) && (centred || ranged) && t.w <= 1.6 * p.w
        });
        if let Some(n) = owner {
            bottoms[n] = t.bottom();
            captions[n].push(c);
        }
    }
    // Only pictures with a captioned neighbour: one picture over a line of
    // text is already kept in order by the flow.
    let paired = |n: usize| {
        let a = pictures[n].1;
        (0..pictures.len()).any(|m| {
            let b = pictures[m].1;
            m != n
                && !captions[m].is_empty()
                && (a.cy() - b.cy()).abs() <= 0.25 * a.h.min(b.h)
                && (a.right() <= b.x + 1.0 || b.right() <= a.x + 1.0)
        })
    };
    let mut owner: Vec<Option<usize>> = vec![None; clusters.len()];
    for (n, under) in captions.iter().enumerate() {
        if paired(n) {
            for &c in under {
                owner[c] = Some(pictures[n].0);
            }
        }
    }
    let mut out = Vec::new();
    for (c, (members, joined)) in clusters.iter().enumerate() {
        if owner[c].is_some() {
            continue;
        }
        let mut members = members.clone();
        let own = members.len();
        for (t, o) in owner.iter().enumerate() {
            if *o == Some(c) {
                members.extend_from_slice(&clusters[t].0);
            }
        }
        let joined = *joined || members.len() > own;
        out.push((members, joined));
    }
    out
}

/// Joins a timeline: an upright line with marks strung on it and the words
/// beside them, which only reads while all of it keeps its arrangement.
fn timeline(ctx: &Ctx<'_>, clusters: Vec<(Vec<usize>, bool)>) -> Vec<(Vec<usize>, bool)> {
    let f = &ctx.design.format;
    let shape = |i: usize| matches!(ctx.el(i).kind, ElementKind::Shape);
    let line = clusters.iter().flat_map(|c| &c.0).copied().find(|&i| {
        let b = ctx.bounds(i);
        let marks = clusters
            .iter()
            .flat_map(|c| &c.0)
            .filter(|&&m| m != i && shape(m))
            .filter(|&&m| {
                let r = ctx.bounds(m);
                r.x <= b.x && r.right() >= b.right() && r.cy() >= b.y && r.cy() <= b.bottom()
            })
            .count();
        shape(i) && b.w <= 0.02 * f.width && b.h >= 0.25 * f.height && marks >= 2
    });
    let Some(line) = line else { return clusters };
    let rail = ctx.bounds(line);
    let along: Vec<bool> = clusters
        .iter()
        .map(|c| {
            let Some(b) = union_of(ctx, c.0.iter().copied()) else {
                return false;
            };
            let gap = (b.x - rail.right()).max(rail.x - b.right());
            let reach = 0.03 * f.height;
            c.0.contains(&line)
                || (b.cy() >= rail.y - reach
                    && b.cy() <= rail.bottom() + reach
                    && gap <= 0.1 * f.width)
        })
        .collect();
    let mut all = Vec::new();
    let mut out = Vec::new();
    for (c, along) in clusters.into_iter().zip(along) {
        if along {
            all.extend(c.0);
        } else {
            out.push(c);
        }
    }
    out.push((all, true));
    out
}

/// Joins marks linked by short level lines (numbered steps and the arrows
/// between them) with the words under each mark, so the sequence keeps its
/// arrangement.
fn sequence(ctx: &Ctx<'_>, clusters: Vec<(Vec<usize>, bool)>) -> Vec<(Vec<usize>, bool)> {
    let f = &ctx.design.format;
    let shapes: Vec<(usize, Rect)> = clusters
        .iter()
        .flat_map(|c| &c.0)
        .filter(|&&i| matches!(ctx.el(i).kind, ElementKind::Shape))
        .map(|&i| (i, ctx.bounds(i)))
        .collect();
    // The marks at the two ends of each linking line.
    let mut marks: Vec<Rect> = Vec::new();
    let mut linking: Vec<usize> = Vec::new();
    for &(i, line) in &shapes {
        if line.h > 0.01 * f.height || !(0.03 * f.width..=0.35 * f.width).contains(&line.w) {
            continue;
        }
        let end = |left: bool| {
            shapes.iter().find(|&&(_, b)| {
                let gap = if left {
                    line.x - b.right()
                } else {
                    b.x - line.right()
                };
                (0.8..=1.25).contains(&(b.w / b.h.max(1.0)))
                    && line.cy() >= b.y
                    && line.cy() <= b.bottom()
                    && (-0.01 * f.width..=0.06 * f.width).contains(&gap)
            })
        };
        if let (Some(a), Some(b)) = (end(true), end(false)) {
            linking.extend([i, a.0, b.0]);
            marks.extend([a.1, b.1]);
        }
    }
    if marks.is_empty() {
        return clusters;
    }
    let bounds: Vec<Rect> = clusters
        .iter()
        .map(|c| union_of(ctx, c.0.iter().copied()).unwrap_or_default())
        .collect();
    let mut along: Vec<bool> = clusters
        .iter()
        .map(|c| c.0.iter().any(|i| linking.contains(i)))
        .collect();
    // Then what is set under each mark, from the top down.
    let mut order: Vec<usize> = (0..clusters.len()).collect();
    order.sort_by(|&a, &b| bounds[a].y.total_cmp(&bounds[b].y));
    let mut bottoms: Vec<f32> = marks.iter().map(|m| m.bottom()).collect();
    for c in order {
        let b = bounds[c];
        if along[c] {
            continue;
        }
        for (mark, bottom) in marks.iter().zip(&mut bottoms) {
            if (b.cx() - mark.cx()).abs() <= 0.5 * mark.w
                && (-1.0..=0.05 * f.height).contains(&(b.y - *bottom))
                && b.w <= 2.0 * mark.w
            {
                *bottom = b.bottom();
                along[c] = true;
            }
        }
    }
    let mut all = Vec::new();
    let mut out = Vec::new();
    for (c, along) in clusters.into_iter().zip(along) {
        if along {
            all.extend(c.0);
        } else {
            out.push(c);
        }
    }
    out.push((all, true));
    out
}

/// Joins shapes of one height set close together, with whatever is on them
/// (buttons, tags, a strip of partner logos), so a set keeps its arrangement.
fn chips(ctx: &Ctx<'_>, clusters: Vec<(Vec<usize>, bool)>) -> Vec<(Vec<usize>, bool)> {
    let f = &ctx.design.format;
    // The bounds of a cluster that is one chip.
    let chip = |(members, joined): &(Vec<usize>, bool)| {
        let b = union_of(ctx, members.iter().copied())?;
        // A shape that is most of it: a ruled line under a row is not a chip.
        let shape = members.iter().any(|&i| {
            matches!(ctx.el(i).kind, ElementKind::Shape)
                && !is_band(ctx.design, i)
                && ctx.bounds(i).area() >= 0.6 * b.area()
        });
        (!joined && shape && b.area() <= 0.15 * f.width * f.height).then_some(b)
    };
    let found: Vec<Option<Rect>> = clusters.iter().map(chip).collect();
    let neighbours = |a: Rect, b: Rect| {
        let across = (b.x - a.right()).max(a.x - b.right());
        let down = (b.y - a.bottom()).max(a.y - b.bottom());
        (a.h - b.h).abs() <= 0.15 * a.h.max(b.h)
            && ((down < 0.0 && (0.0..=0.05 * f.width).contains(&across))
                || (across < 0.0 && (0.0..=0.03 * f.height).contains(&down)))
    };
    // Each cluster's set, named by its first member.
    let mut set: Vec<usize> = (0..clusters.len()).collect();
    for a in 0..clusters.len() {
        for b in a + 1..clusters.len() {
            let (Some(x), Some(y)) = (found[a], found[b]) else {
                continue;
            };
            if neighbours(x, y) {
                let (from, to) = (set[a].max(set[b]), set[a].min(set[b]));
                for n in set.iter_mut().filter(|n| **n == from) {
                    *n = to;
                }
            }
        }
    }
    let mut out: Vec<(Vec<usize>, bool)> = Vec::new();
    let mut at = vec![0; clusters.len()];
    for (c, (members, joined)) in clusters.into_iter().enumerate() {
        if set[c] == c {
            at[c] = out.len();
            out.push((members, joined));
        } else {
            out[at[set[c]]].0.extend(members);
        }
    }
    out
}

fn make_block(ctx: &Ctx<'_>, members: Vec<usize>, joined: bool) -> Block {
    let mut bounds = union_of(ctx, members.iter().copied()).unwrap_or_default();
    let single = (members.len() == 1).then(|| ctx.el(members[0]));
    let strip = members.iter().copied().find(|&i| is_band(ctx.design, i));
    let texts: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&i| matches!(ctx.el(i).kind, ElementKind::Text(_)) && ctx.el(i).rotation == 0.0)
        .collect();
    let ruled = members.len() > 1
        && texts.len() == 1
        && members
            .iter()
            .all(|&i| i == texts[0] || is_rule(ctx.design, i));
    let canvas = ctx.design.format.width * ctx.design.format.height;
    let kind = if joined {
        Kind::Captioned
    } else if let Some(strip) = strip {
        // Sideways, a band is only as wide as what is written on it.
        let labels = union_of(ctx, members.iter().copied().filter(|&i| i != strip));
        let band = ctx.bounds(strip);
        bounds = labels.map_or(band, |l| Rect::new(l.x, band.y, l.w, band.h));
        Kind::Band { strip }
    } else if ruled {
        Kind::Ruled { text: texts[0] }
    } else if members.len() > 1 && members.iter().all(|&i| is_cropped_picture(ctx.el(i))) {
        Kind::Collage
    } else {
        match single {
            Some(e) if e.rotation == 0.0 => match &e.kind {
                ElementKind::Text(_) => Kind::Text,
                // An avatar keeps its shape.
                ElementKind::Image(i)
                    if i.fit == ImageFit::Cover && bounds.area() >= VISUAL_MIN * canvas =>
                {
                    Kind::Media
                }
                _ => Kind::Fixed,
            },
            _ => Kind::Fixed,
        }
    };
    let pictures: f32 = members
        .iter()
        .filter(|&&i| matches!(ctx.el(i).kind, ElementKind::Image(_)))
        .map(|&i| ctx.bounds(i).area())
        .sum();
    // A speaker photo with a name under or beside it can hold a column; an
    // avatar cannot.
    let share = if joined { 0.2 } else { 0.35 };
    let visual = (pictures >= share * bounds.area() && pictures >= VISUAL_MIN * canvas)
        || members.iter().any(|&i| {
            matches!(ctx.el(i).kind, ElementKind::Logo) && ctx.bounds(i).area() >= 0.08 * canvas
        });
    Block {
        members,
        bounds,
        home: bounds,
        kind,
        visual,
    }
}

/// Whether another box of one line, set alike, sits right above or below.
fn one_of_several_lines(ctx: &Ctx<'_>, t: &TextSpec, src: Rect) -> bool {
    ctx.design.elements.iter().any(|e| {
        let ElementKind::Text(other) = &e.kind else {
            return false;
        };
        let gap = (e.rect.y - src.bottom()).max(src.y - e.rect.bottom());
        e.rect != src
            && (other.font_size - t.font_size).abs() <= 0.05 * t.font_size
            && source_lines(other, e.rect.h) == 1
            && (e.rect.x - src.x).abs() <= 0.02 * ctx.design.format.width
            && (-0.3 * t.font_size..=0.6 * t.font_size).contains(&gap)
    })
}

/// Whether every one of `items` is words set to the left.
fn ranged_left(ctx: &Ctx<'_>, blocks: &[&Block], items: &[usize]) -> bool {
    items.iter().all(|&i| {
        let first = blocks[i].members[0];
        matches!(&ctx.el(first).kind, ElementKind::Text(t) if t.align == TextAlign::Left)
    })
}

pub(crate) fn source_lines(t: &TextSpec, height: f32) -> u32 {
    (height / (t.font_size * t.line_height).max(0.01))
        .round()
        .max(1.0) as u32
}

pub(crate) fn min_font(ctx: &Ctx<'_>, t: &TextSpec) -> f32 {
    let t_min = 0.02 * ctx.target.width.min(ctx.target.height);
    t.min_font_size.unwrap_or(t_min).min(t.font_size)
}

fn fit_text(ctx: &Ctx<'_>, t: &TextSpec, src: Rect, width: f32, s: f32) -> Size {
    let floor = min_font(ctx, t);
    let mut font = (t.font_size * s).max(floor);
    let planned = source_lines(t, src.h);
    let ratio = src.w / t.font_size;
    let size = |font: f32, lines: u32, h: f32| Size {
        w: width,
        h,
        h_min: h,
        h_max: h,
        font: Some(font),
        lines: Some(lines),
        scale: font / t.font_size,
        spacing: s,
    };
    // Same proportions as the source: the wrapping cannot change.
    if (width / font - ratio).abs() <= 0.02 * ratio {
        return size(font, planned, src.h * font / t.font_size);
    }
    // Calibrate the measurer against what the source box shows.
    let mut slack = 1.0_f32;
    while slack < 1.5 && ctx.measurer.line_count(t, t.font_size, src.w * slack) > planned as usize {
        slack += 0.05;
    }
    let pad = (src.h - planned as f32 * t.font_size * t.line_height).max(0.0) / t.font_size;
    let max_lines = t.max_lines.unwrap_or(planned + 2);
    // On a wide canvas, a headline of one line stays on one if slightly smaller
    // type does it. A tall one has room to wrap it instead.
    let source = &ctx.design.format;
    let landscape = ctx.target.width > 1.15 * ctx.target.height;
    // So does one line of a headline typed as a box for each line, on any
    // canvas: wrapping each would make four lines of two.
    let big = t.font_size >= 0.08 * source.width.min(source.height);
    if planned == 1 && big && (landscape || one_of_several_lines(ctx, t, src)) {
        let least = (font * 0.7).max(floor);
        let mut one = font;
        while one >= least {
            let fits = ctx.measurer.longest_word_width(t, one) / slack <= width
                && ctx
                    .measurer
                    .line_count(t, one, (width * slack - 1.0).max(1.0))
                    == 1;
            if fits {
                return size(one, 1, one * t.line_height + pad * one);
            }
            one *= 0.97;
        }
    }
    loop {
        let longest = ctx.measurer.longest_word_width(t, font) / slack;
        if longest > width && font > floor {
            font = (font * width / longest * 0.995).max(floor);
        }
        // The search below settles right where a line is about to break, so
        // leave a pixel to spare for whatever draws the box.
        let lines = ctx
            .measurer
            .line_count(t, font, (width * slack - 1.0).max(1.0)) as u32;
        if lines > max_lines && font > floor {
            font = (font * 0.94).max(floor);
            continue;
        }
        return size(
            font,
            lines,
            lines as f32 * font * t.line_height + pad * font,
        );
    }
}

struct Region<'a> {
    blocks: Vec<&'a Block>,
    src: Rect,
    dst: Rect,
    /// Source spans occupied by things that are not laid out in this region.
    removed: Vec<(f32, f32)>,
    /// Forces one horizontal alignment on every block.
    align: Option<TextAlign>,
    /// Left edge and width that a band spans.
    across: (f32, f32),
}

/// How wide a text box wants to be at scale `s`, given `available` room.
fn text_width(region: &Region<'_>, box_width: f32, own: f32, available: f32, s: f32) -> f32 {
    let (src, dst) = (region.src, region.dst);
    let (shape, source_shape) = (dst.w / dst.h, src.w / src.h);
    let mut width = own * s;
    if box_width >= 0.97 * src.w || (shape < 0.7 * source_shape && width >= 0.5 * dst.w) {
        width = available;
    } else if shape > 1.15 * source_shape && box_width >= 0.55 * src.w {
        width *= (dst.w / (src.w * s)).clamp(1.0, 1.6);
    }
    width.min(available)
}

/// Length of the part of `from..to` covered by `spans`.
fn covered(spans: &[(f32, f32)], from: f32, to: f32) -> f32 {
    let mut sorted: Vec<(f32, f32)> = spans.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut at = from;
    let mut sum = 0.0;
    for (a, b) in sorted {
        let (a, b) = (a.max(at), b.min(to));
        if b > a {
            sum += b - a;
            at = b;
        }
    }
    sum
}

fn measure(ctx: &Ctx<'_>, region: &Region<'_>, b: &Block, s: f32) -> Size {
    let (src, dst) = (region.src, region.dst);
    let r = b.bounds;
    let full = r.w >= 0.97 * src.w;
    let taller = dst.w / dst.h < 0.7 * (src.w / src.h);
    match b.kind {
        Kind::Text => {
            let ElementKind::Text(t) = &ctx.el(b.members[0]).kind else {
                unreachable!("text block holds a text element")
            };
            let mut width = text_width(region, r.w, r.w, dst.w, s);
            // A paragraph spread much wider than it was is hard to read.
            if source_lines(t, r.h) >= 3 {
                width = width.min(r.w * s * LONGEST_LINE);
            }
            fit_text(ctx, t, r, width, s)
        }
        Kind::Ruled { text } => {
            let ElementKind::Text(t) = &ctx.el(text).kind else {
                unreachable!("ruled block holds a text element")
            };
            let tr = ctx.bounds(text);
            let beside = (r.w - tr.w) * s;
            let width = text_width(region, r.w, tr.w, (dst.w - beside).max(1.0), s);
            let z = fit_text(ctx, t, tr, width, s);
            let h = z.h + (r.h - tr.h) * s;
            Size {
                w: z.w + beside,
                h,
                h_min: h,
                h_max: h,
                ..z
            }
        }
        Kind::Band { strip } => {
            let lone = b.members.len() == 1;
            let k = if lone { s } else { s.min(dst.w / r.w.max(1.0)) };
            let h = ctx.bounds(strip).h * k;
            Size {
                w: if lone { dst.w } else { r.w * k },
                h,
                h_min: h,
                h_max: h,
                font: None,
                lines: None,
                scale: k,
                spacing: s,
            }
        }
        Kind::Media => {
            let (w, h) = if taller && r.w >= 0.35 * src.w {
                (
                    dst.w,
                    dst.w / (r.w / r.h).clamp(0.8, 1.9) * (s / ctx.base).min(1.0),
                )
            } else {
                let w = if full { dst.w } else { (r.w * s).min(dst.w) };
                (w, r.h * s)
            };
            Size {
                w,
                h,
                h_min: 0.55 * h,
                h_max: 1.35 * h,
                font: None,
                lines: None,
                scale: s,
                spacing: s,
            }
        }
        Kind::Collage => {
            let k = s.min(dst.w / r.w.max(1.0));
            let (w, h) = (r.w * k, r.h * k);
            Size {
                w,
                h,
                h_min: 0.6 * h,
                h_max: 1.2 * h,
                font: None,
                lines: None,
                scale: k,
                spacing: s,
            }
        }
        Kind::Captioned | Kind::Fixed => {
            // A divider as wide as the content stays as wide as the content.
            let lone_bar = r.w >= 0.97 * region.src.w
                && b.members.len() == 1
                && matches!(ctx.el(b.members[0]).kind, ElementKind::Shape);
            let k = s.min(dst.w / r.w.max(1.0));
            let (w, h) = if lone_bar {
                (dst.w, r.h * s)
            } else {
                (r.w * k, r.h * k)
            };
            Size {
                w,
                h,
                h_min: h,
                h_max: h,
                font: None,
                lines: None,
                scale: k,
                spacing: s,
            }
        }
    }
}

/// Blocks that share a horizontal band.
struct Row {
    items: Vec<usize>,
    top: f32,
    bottom: f32,
}

fn rows(blocks: &[&Block]) -> Vec<Row> {
    let mut order: Vec<usize> = (0..blocks.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (blocks[a].bounds, blocks[b].bounds);
        a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
    });
    let mut out: Vec<Row> = Vec::new();
    for i in order {
        let r = blocks[i].bounds;
        if let Some(row) = out.last_mut() {
            let shared = row.bottom.min(r.bottom()) - r.y.max(row.top);
            if shared > 0.5 * r.h.min(row.bottom - row.top) {
                row.items.push(i);
                row.bottom = row.bottom.max(r.bottom());
                continue;
            }
        }
        out.push(Row {
            items: vec![i],
            top: r.y,
            bottom: r.bottom(),
        });
    }
    for row in &mut out {
        row.items
            .sort_by(|&a, &b| blocks[a].bounds.x.total_cmp(&blocks[b].bounds.x));
    }
    out
}

/// A row as planned for the target.
struct Line {
    items: Vec<usize>,
    /// Source bounds used to decide horizontal alignment.
    anchor: Option<Rect>,
    height: f32,
    gap: f32,
}

struct Plan {
    sizes: Vec<Size>,
    lines: Vec<Line>,
    total: f32,
    squeeze: f32,
    /// How much of the gaps can close, and the size a gap keeps.
    slack: f32,
    loose: f32,
}

/// Narrows the boxes of a row of texts that are too wide to sit side by side,
/// if none of them needs another line for it. Boxes are often much wider than
/// their words.
fn narrow(ctx: &Ctx<'_>, blocks: &[&Block], row: &Row, sizes: &mut [Size], room: f32, s: f32) {
    let gaps: f32 = row
        .items
        .windows(2)
        .map(|p| (blocks[p[1]].bounds.x - blocks[p[0]].bounds.right()).max(0.0) * s)
        .sum();
    // A box may have been widened to the column; go by what it was.
    let own = |i: usize| sizes[i].w.min(blocks[i].bounds.w * s);
    let widths: f32 = row.items.iter().map(|&i| sizes[i].w).sum();
    let owned: f32 = row.items.iter().map(|&i| own(i)).sum();
    let factor = ((room - gaps) / owned.max(1.0)).min(1.0);
    if row.items.len() < 2 || widths + gaps <= room + 0.5 || factor < 0.7 {
        return;
    }
    let narrowed: Option<Vec<(usize, Size)>> = row
        .items
        .iter()
        .map(|&i| {
            let b = blocks[i];
            let &[member] = b.members.as_slice() else {
                return None;
            };
            let ElementKind::Text(t) = &ctx.el(member).kind else {
                return None;
            };
            let size = fit_text(ctx, t, b.bounds, own(i) * factor, s);
            (size.lines == sizes[i].lines).then_some((i, size))
        })
        .collect();
    for (i, size) in narrowed.into_iter().flatten() {
        sizes[i] = size;
    }
}

/// The widths of a row of one line at the left and one at the right, when they
/// fit side by side.
fn leader_widths(region: &Region<'_>, row: &Row, sizes: &[Size], s: f32) -> Option<[f32; 2]> {
    let &[left, right] = row.items.as_slice() else {
        return None;
    };
    let width = |i: usize, side: TextAlign| {
        let b = region.blocks[i];
        let one_line = matches!(b.kind, Kind::Text) && sizes[i].lines == Some(1);
        (one_line && natural_anchor(region.src, b.bounds) == side)
            .then(|| sizes[i].w.min(b.bounds.w * s))
    };
    let widths = [
        width(left, TextAlign::Left)?,
        width(right, TextAlign::Right)?,
    ];
    let apart = region.blocks[right].bounds.x - region.blocks[left].bounds.right();
    // Only where they were far apart: close neighbors keep their spacing.
    let fits = widths[0] + widths[1] + 0.03 * region.src.w * s <= region.dst.w;
    (apart > 0.1 * region.src.w && fits).then_some(widths)
}

fn plan(ctx: &Ctx<'_>, region: &Region<'_>, source_rows: &[Row], s: f32) -> Plan {
    let blocks = &region.blocks;
    let mut sizes: Vec<Size> = blocks.iter().map(|b| measure(ctx, region, b, s)).collect();
    for row in source_rows {
        narrow(ctx, blocks, row, &mut sizes, region.dst.w, s);
    }
    let loose_gap = 0.025 * region.src.w * s;
    let mut lines: Vec<Line> = Vec::new();
    let mut previous_bottom: Option<f32> = None;
    for row in source_rows {
        let gap = previous_bottom.map_or(0.0, |b| {
            let raw = row.top - b;
            let gone = covered(&region.removed, b, row.top);
            if gone > 0.0 {
                (raw - gone).max(raw.min(0.025 * region.src.w)) * s
            } else {
                raw * s
            }
        });
        previous_bottom = Some(row.bottom);
        let mut needed = 0.0;
        for (n, &i) in row.items.iter().enumerate() {
            needed += sizes[i].w;
            if n > 0 {
                let prev = blocks[row.items[n - 1]].bounds;
                needed += (blocks[i].bounds.x - prev.right()).max(0.0) * s;
            }
        }
        // A name at one side and its price at the other stay on one line as
        // long as the two fit: the space between them is only what is left.
        let leader = leader_widths(region, row, &sizes, s);
        if let Some(widths) = leader {
            for (&i, w) in row.items.iter().zip(widths) {
                sizes[i].w = w;
            }
        }
        // Three or more in a row ranged left, such as a run of figures, close
        // up before they are stacked: the space between them goes first.
        if row.items.len() >= 3 && ranged_left(ctx, &region.blocks, &row.items) {
            let widths: f32 = row.items.iter().map(|&i| sizes[i].w).sum();
            let close = 0.025 * region.src.w * s * (row.items.len() - 1) as f32;
            needed = needed.min(widths + close);
        }
        if row.items.len() > 1 && needed > region.dst.w + 0.5 && leader.is_none() {
            // Too wide to stay side by side: one line each, left item first.
            let whole = row
                .items
                .iter()
                .map(|&i| blocks[i].bounds)
                .reduce(|a, b| a.union(&b));
            for (n, &i) in row.items.iter().enumerate() {
                lines.push(Line {
                    items: vec![i],
                    anchor: whole,
                    height: sizes[i].h,
                    gap: if n == 0 { gap } else { loose_gap },
                });
            }
        } else {
            let height = row
                .items
                .iter()
                .map(|&i| (blocks[i].bounds.y - row.top) * s + sizes[i].h)
                .fold(0.0, f32::max);
            lines.push(Line {
                items: row.items.clone(),
                anchor: None,
                height,
                gap,
            });
        }
    }
    let total = lines.iter().map(|l| l.height + l.gap).sum();
    let squeeze = lines
        .iter()
        .filter(|l| l.items.len() == 1)
        .map(|l| sizes[l.items[0]].h - sizes[l.items[0]].h_min)
        .sum();
    // White space gives way before type shrinks.
    let loose = 0.06 * region.src.w * s;
    let slack = lines.iter().map(|l| (l.gap - loose).max(0.0)).sum();
    Plan {
        sizes,
        lines,
        total,
        squeeze,
        slack,
        loose,
    }
}

/// Which side of the frame a box belongs to, going by its margins.
fn natural_anchor(src: Rect, b: Rect) -> TextAlign {
    let left = b.x - src.x;
    let right = src.right() - b.right();
    // Something well clear of both sides is placed from the middle.
    if left.min(right) > 0.15 * src.w || (left - right).abs() <= 0.04 * src.w {
        TextAlign::Center
    } else if left < right {
        TextAlign::Left
    } else {
        TextAlign::Right
    }
}

/// The horizontal anchor of every block. Boxes that shared an edge in the
/// source go on sharing it.
fn anchors(ctx: &Ctx<'_>, region: &Region<'_>) -> Vec<TextAlign> {
    let src = region.src;
    let blocks = &region.blocks;
    if let Some(forced) = region.align {
        return vec![forced; blocks.len()];
    }
    let text_align = |b: &Block| {
        let text = match b.kind {
            Kind::Text => b.members[0],
            Kind::Ruled { text } => text,
            _ => return None,
        };
        match &ctx.el(text).kind {
            ElementKind::Text(t) => Some(t.align),
            _ => None,
        }
    };
    let natural: Vec<TextAlign> = blocks
        .iter()
        .map(|b| {
            let by_box = natural_anchor(src, b.bounds);
            // A box centered on the canvas can still hold ranged-left type.
            let near = |gap: f32| gap <= 0.04 * src.w;
            match (by_box, text_align(b)) {
                (TextAlign::Center, Some(TextAlign::Left)) if near(b.bounds.x - src.x) => {
                    TextAlign::Left
                }
                (TextAlign::Center, Some(TextAlign::Right))
                    if near(src.right() - b.bounds.right()) =>
                {
                    TextAlign::Right
                }
                _ => by_box,
            }
        })
        .collect();
    let tol = 0.02 * src.w;
    (0..blocks.len())
        .map(|i| {
            let b = blocks[i].bounds;
            let shares = |side: TextAlign, edge: &dyn Fn(Rect) -> f32| {
                (0..blocks.len()).any(|j| {
                    j != i && natural[j] == side && (edge(blocks[j].bounds) - edge(b)).abs() <= tol
                })
            };
            let own = text_align(blocks[i]);
            if natural[i] == TextAlign::Left || natural[i] == TextAlign::Right {
                let other_way = natural[i] == TextAlign::Right
                    && own == Some(TextAlign::Left)
                    && shares(TextAlign::Left, &|r| r.x);
                if other_way {
                    TextAlign::Left
                } else {
                    natural[i]
                }
            } else if own != Some(TextAlign::Right) && shares(TextAlign::Left, &|r| r.x) {
                TextAlign::Left
            } else if own != Some(TextAlign::Left) && shares(TextAlign::Right, &|r| r.right()) {
                TextAlign::Right
            } else {
                TextAlign::Center
            }
        })
        .collect()
}

/// Lays out one region and returns false if it could not be made to fit.
fn solve(ctx: &Ctx<'_>, region: &Region<'_>, slots: &mut [Option<Slot>]) -> bool {
    let blocks = &region.blocks;
    if blocks.is_empty() {
        return true;
    }
    let (src, dst) = (region.src, region.dst);
    // Text may grow past the canvas factor when its own region has the room.
    let used_height = (src.h - covered(&region.removed, src.y, src.bottom())).max(1.0);
    // A banner's window is wide and short: text rewraps and gaps close long
    // before the source's proportions say so, so only the fit holds it back.
    let room = if ctx.windowed {
        2.0 * ctx.base
    } else {
        (dst.w / src.w).min(dst.h / used_height).min(1.6 * ctx.base)
    };
    let max_scale = room.max(ctx.base);
    let source_rows = rows(blocks);
    let fits = |p: &Plan| {
        let widest = p.sizes.iter().map(|z| z.w).fold(0.0, f32::max);
        p.total - p.squeeze - p.slack <= dst.h + 0.5 && widest <= dst.w + 0.5
    };

    let mut s = max_scale;
    let mut p = plan(ctx, region, &source_rows, s);
    let mut ok = fits(&p);
    if !ok {
        let (mut lo, mut hi) = (0.2 * ctx.base, max_scale);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if fits(&plan(ctx, region, &source_rows, mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        s = lo;
        p = plan(ctx, region, &source_rows, s);
        ok = fits(&p);
    }

    let first_top = source_rows.first().map_or(src.y, |r| r.top);
    let last_bottom = source_rows
        .iter()
        .map(|r| r.bottom)
        .fold(first_top, f32::max);
    let src_free = (src.h - (last_bottom - first_top)).max(0.0);
    let top_share = if src_free > 1.0 {
        ((first_top - src.y) / src_free).clamp(0.0, 1.0)
    } else {
        0.5
    };

    let mut total = p.total;
    if total > dst.h && p.slack > 0.0 {
        let cut = ((total - dst.h) / p.slack).min(1.0);
        for line in &mut p.lines {
            let d = (line.gap - p.loose).max(0.0) * cut;
            line.gap -= d;
            total -= d;
        }
    }
    if total > dst.h && p.squeeze > 0.0 {
        let cut = ((total - dst.h) / p.squeeze).min(1.0);
        for line in &mut p.lines {
            if line.items.len() != 1 {
                continue;
            }
            let z = &mut p.sizes[line.items[0]];
            let d = (z.h - z.h_min) * cut;
            z.h -= d;
            line.height -= d;
            total -= d;
            // Squeezing a frame crops its picture. Rather than leave a thin
            // strip of it, the frame narrows too, and type keeps its size.
            let b = blocks[line.items[0]];
            if b.kind == Kind::Media {
                z.w = z.w.min(z.h * MOST_CUT * b.bounds.w / b.bounds.h.max(1.0));
            }
        }
    } else if total < dst.h {
        // Room beyond what the source leaves empty goes to pictures, then gaps.
        let mut surplus = dst.h - total - src_free * s;
        if surplus > 0.5 {
            for line in &mut p.lines {
                if line.items.len() != 1 {
                    continue;
                }
                let z = &mut p.sizes[line.items[0]];
                let d = (z.h_max - z.h).min(surplus).max(0.0);
                z.h += d;
                line.height += d;
                total += d;
                surplus -= d;
            }
            let gaps: f32 = p.lines.iter().map(|l| l.gap.max(0.0)).sum();
            if surplus > 0.5 && gaps > 0.0 {
                let grow = (surplus / gaps).min(0.6);
                for line in &mut p.lines {
                    let d = line.gap.max(0.0) * grow;
                    line.gap += d;
                    total += d;
                }
            }
        }
    }

    // Far more room than the source leaves empty must not all end up on one
    // side of the content: half of the excess goes above it. A lone block,
    // such as a handle, keeps its place by the edge.
    let spare = (dst.h - total).max(0.0);
    let excess = if blocks.len() > 1 {
        (spare - src_free * s - 0.2 * dst.h).max(0.0)
    } else {
        0.0
    };
    let mut y = dst.y + (spare - excess) * top_share + excess / 2.0;
    let mut anchors = anchors(ctx, region);
    // A picture across the column stays in the middle of it when its frame
    // narrows to keep from being cut to a strip.
    for (i, block) in blocks.iter().enumerate() {
        let (left, right) = (block.bounds.x - src.x, src.right() - block.bounds.right());
        if block.kind == Kind::Media && (left - right).abs() <= 0.02 * src.w {
            anchors[i] = TextAlign::Center;
        }
    }
    // A run that starts at the left keeps its spacing from there.
    let run = |line: &Line, anchors: &[TextAlign]| {
        line.items.len() >= 3
            && line.anchor.is_none()
            && anchors[line.items[0]] == TextAlign::Left
            && ranged_left(ctx, blocks, &line.items)
    };
    for line in &p.lines {
        if run(line, &anchors) {
            for &i in &line.items {
                anchors[i] = TextAlign::Left;
            }
        }
    }
    let align = |b: Rect, anchor: TextAlign, w: f32| {
        match region.align {
            Some(TextAlign::Left) => return dst.x,
            Some(TextAlign::Center) => return dst.cx() - w / 2.0,
            Some(TextAlign::Right) => return (dst.right() - w).max(dst.x),
            None => {}
        }
        let x = match anchor {
            TextAlign::Left => dst.x + (b.x - src.x) * s,
            TextAlign::Center => dst.cx() - w / 2.0 + (b.cx() - src.cx()) * s,
            TextAlign::Right => dst.right() - (src.right() - b.right()) * s - w,
        };
        x.clamp(dst.x, (dst.right() - w).max(dst.x))
    };
    for line in &p.lines {
        y += line.gap;
        let row_top = line
            .items
            .iter()
            .map(|&i| blocks[i].bounds.y)
            .fold(f32::MAX, f32::min);
        let mut xs: Vec<f32> = line
            .items
            .iter()
            .map(|&i| {
                let w = p.sizes[i].w;
                match line.anchor {
                    // A broken-up row keeps the alignment of the row as a whole.
                    Some(whole) => {
                        let b = blocks[i].bounds;
                        let mut anchor = natural_anchor(src, whole);
                        // A row as wide as the column (a date and a button),
                        // under lines ranged left, ranges left too.
                        let ranged = (0..blocks.len()).any(|j| {
                            anchors[j] == TextAlign::Left
                                && !line.items.contains(&j)
                                && (blocks[j].bounds.x - whole.x).abs() <= 0.02 * src.w
                        });
                        if anchor == TextAlign::Center && ranged {
                            anchor = TextAlign::Left;
                        }
                        let x = match anchor {
                            TextAlign::Left => whole.x,
                            TextAlign::Center => src.cx() - b.w / 2.0,
                            TextAlign::Right => whole.right() - b.w,
                        };
                        align(Rect::new(x, b.y, b.w, b.h), anchor, w)
                    }
                    None => align(blocks[i].bounds, anchors[i], w),
                }
            })
            .collect();
        // A run too long for the column closes up evenly, not only at its end.
        if run(line, &anchors) {
            let from = blocks[line.items[0]].bounds.x;
            let last = line.items[line.items.len() - 1];
            let reach = (blocks[last].bounds.x - from) * s;
            let room = dst.right() - p.sizes[last].w - xs[0];
            if reach > room && room > 0.0 {
                for (n, &i) in line.items.iter().enumerate() {
                    xs[n] = xs[0] + (blocks[i].bounds.x - from) * s * room / reach;
                }
            }
        }
        // Side-by-side blocks that now collide are packed in order, centered.
        let collide = (1..xs.len()).any(|n| {
            let prev = line.items[n - 1];
            let was_clear = blocks[line.items[n]].bounds.x >= blocks[prev].bounds.right();
            was_clear && xs[n] < xs[n - 1] + p.sizes[prev].w - 0.5
        });
        if collide {
            let widths: f32 = line.items.iter().map(|&i| p.sizes[i].w).sum();
            let space =
                ((dst.w - widths) / (line.items.len() - 1) as f32).clamp(0.0, 0.025 * src.w * s);
            let total = widths + space * (line.items.len() - 1) as f32;
            // In a column ranged left, the row starts where the column does.
            let first = line.items[0];
            let mut x = if line.anchor.is_none() && anchors[first] == TextAlign::Left {
                xs[0].min(dst.right() - total).max(dst.x)
            } else {
                dst.cx() - total / 2.0
            };
            for (n, &i) in line.items.iter().enumerate() {
                xs[n] = x;
                x += p.sizes[i].w + space;
            }
        }
        for (n, &i) in line.items.iter().enumerate() {
            let top = if line.anchor.is_some() {
                y
            } else {
                y + (blocks[i].bounds.y - row_top) * s
            };
            let at = Rect::new(xs[n], top, p.sizes[i].w, p.sizes[i].h);
            place(ctx, blocks[i], at, p.sizes[i], region.across, slots);
        }
        y += line.height;
    }
    ok
}

fn place(
    ctx: &Ctx<'_>,
    b: &Block,
    at: Rect,
    z: Size,
    across: (f32, f32),
    slots: &mut [Option<Slot>],
) {
    match b.kind {
        Kind::Text | Kind::Media => {
            slots[b.members[0]] = Some(Slot {
                rect: at,
                font: z.font,
                lines: z.lines,
                scale: z.scale,
            });
        }
        Kind::Ruled { text } => {
            let tr = ctx.bounds(text);
            // The spacing around the text scales with the layout, not the type.
            let k = z.spacing;
            let x = at.x + (tr.x - b.home.x) * k;
            let y = at.y + (tr.y - b.home.y) * k;
            let w = (at.w - (b.home.w - tr.w) * k).max(1.0);
            let h = (at.h - (b.home.h - tr.h) * k).max(1.0);
            slots[text] = Some(Slot {
                rect: Rect::new(x, y, w, h),
                font: z.font,
                lines: z.lines,
                scale: z.scale,
            });
            for &i in b.members.iter().filter(|&&i| i != text) {
                let rr = ctx.bounds(i);
                let rx = if rr.cx() < tr.cx() {
                    x - (tr.x - rr.x) * k
                } else {
                    x + w + (rr.x - tr.right()) * k
                };
                slots[i] = Some(Slot {
                    rect: Rect::new(
                        rx,
                        y + (rr.y - tr.y) * k,
                        (rr.w * k).max(1.0),
                        (h + (rr.h - tr.h) * k).max(1.0),
                    ),
                    font: None,
                    lines: None,
                    scale: k,
                });
            }
        }
        Kind::Band { strip } => {
            let band = ctx.bounds(strip);
            slots[strip] = Some(Slot {
                rect: Rect::new(across.0, at.y, across.1, at.h),
                font: None,
                lines: None,
                scale: z.scale,
            });
            for &i in b.members.iter().filter(|&&i| i != strip) {
                let e = ctx.el(i).rect;
                slots[i] = Some(ctx.uniform_slot(
                    i,
                    at.x + (e.cx() - b.home.x) * z.scale,
                    at.y + (e.cy() - band.y) * z.scale,
                    z.scale,
                ));
            }
        }
        Kind::Collage | Kind::Captioned | Kind::Fixed => {
            let kx = at.w / b.home.w.max(1.0);
            let ky = at.h / b.home.h.max(1.0);
            for &i in &b.members {
                let e = ctx.el(i).rect;
                let cx = at.x + (e.cx() - b.home.x) * kx;
                let cy = at.y + (e.cy() - b.home.y) * ky;
                let mut slot = ctx.uniform_slot(i, cx, cy, z.scale);
                slot.rect = Rect::new(cx - e.w * kx / 2.0, cy - e.h * ky / 2.0, e.w * kx, e.h * ky);
                slots[i] = Some(slot);
            }
        }
    }
}

pub(crate) struct Input<'a> {
    pub items: &'a [usize],
    /// Content frames with room for pinned elements already taken out.
    pub src: Rect,
    pub dst: Rect,
    /// The target content frame before that.
    pub open: Rect,
    /// Where the pinned elements ended up.
    pub obstacles: &'a [Rect],
    /// Ornaments the content was clear of.
    pub ornaments: &'a [Rect],
    pub hidden: &'a [(f32, f32)],
    /// The part of the target canvas the panels leave free.
    pub region: Rect,
    /// Focal point, across, of a photo that fills the canvas.
    pub backdrop: Option<f32>,
}

/// Cuts a column short where a pinned element sits above or below it.
fn carve(column: Rect, obstacles: &[Rect], gap: f32) -> Rect {
    let (mut top, mut bottom) = (column.y, column.bottom());
    for o in obstacles {
        if o.right() <= column.x || o.x >= column.right() {
            continue;
        }
        if o.cy() < column.cy() {
            top = top.max(o.bottom() + gap);
        } else {
            bottom = bottom.min(o.y - gap);
        }
    }
    Rect::new(column.x, top, column.w, (bottom - top).max(1.0))
}

fn union_bounds(blocks: &[&Block]) -> Rect {
    blocks
        .iter()
        .map(|b| b.bounds)
        .reduce(|a, b| a.union(&b))
        .unwrap_or_default()
}

/// Splits a card of words alone in two for a wide canvas: the headline and
/// what leads into it on the left, what follows on the right. Returns nothing
/// unless there is enough after the headline to hold a column.
fn columns<'a>(
    ctx: &Ctx<'_>,
    blocks: &'a [Block],
    src: Rect,
) -> Option<(Vec<&'a Block>, Vec<&'a Block>)> {
    let font = |b: &Block| {
        b.members
            .iter()
            .filter_map(|&i| match &ctx.el(i).kind {
                ElementKind::Text(t) => Some(t.font_size),
                _ => None,
            })
            .fold(0.0, f32::max)
    };
    let all: Vec<&Block> = blocks.iter().collect();
    let rows = rows(&all);
    let size = |r: &Row| r.items.iter().map(|&i| font(all[i])).fold(0.0, f32::max);
    let mut head = (0..rows.len()).max_by(|&a, &b| size(&rows[a]).total_cmp(&size(&rows[b])))?;
    let headline = size(&rows[head]);
    // A line set close under the headline is its subtitle and stays with it,
    // as does anything set tight under that.
    let mut reach = 0.8 * headline;
    while head + 1 < rows.len() && rows[head + 1].top - rows[head].bottom <= reach {
        head += 1;
        reach = 0.5 * headline;
    }
    let (top, rest) = rows.split_at(head + 1);
    let take = |rows: &[Row]| -> Vec<&'a Block> {
        rows.iter()
            .flat_map(|r| r.items.iter().map(|&i| &blocks[i]))
            .collect()
    };
    let (left, right) = (take(top), take(rest));
    let (l, r) = (union_bounds(&left), union_bounds(&right));
    // A headline, with clearly smaller words after it.
    let quieter = rest.iter().all(|row| size(row) * 1.5 <= headline);
    // Enough to hold a column: a few rows, or one tall thing like a timeline.
    let enough = rest.len() >= 2 || (!rest.is_empty() && r.h >= 0.5 * src.h);
    (enough && quieter && r.h >= 0.75 * l.h && r.h >= 0.35 * src.h).then_some((left, right))
}

/// Moves the second of two columns under the first, for a canvas too narrow to
/// hold them side by side, and returns the frame the result fills. A column of
/// pictures goes first, otherwise the one with the largest text. Columns that line up row by row (a price
/// list) are left alone.
fn unfold(ctx: &Ctx<'_>, blocks: &mut [Block], src: Rect) -> Option<Rect> {
    if blocks.len() < 3 {
        return None;
    }
    let mut order: Vec<usize> = (0..blocks.len()).collect();
    order.sort_by(|&a, &b| blocks[a].bounds.x.total_cmp(&blocks[b].bounds.x));
    // The widest clear gutter between two sets of blocks.
    let mut right_edge = f32::MIN;
    let mut gutter: Option<(f32, usize)> = None;
    for n in 0..order.len() - 1 {
        right_edge = right_edge.max(blocks[order[n]].bounds.right());
        let gap = blocks[order[n + 1]].bounds.x - right_edge;
        if gap >= 0.03 * src.w && gutter.is_none_or(|(g, _)| gap > g) {
            gutter = Some((gap, n + 1));
        }
    }
    let (left, right) = order.split_at(gutter?.1);
    let union = |side: &[usize]| {
        side.iter()
            .map(|&i| blocks[i].bounds)
            .reduce(|a, b| a.union(&b))
            .unwrap_or_default()
    };
    let (l, r) = (union(left), union(right));
    let level = |i: usize, others: &[usize]| {
        let a = blocks[i].bounds;
        others.iter().any(|&j| {
            let b = blocks[j].bounds;
            (a.cy() - b.cy()).abs() <= 0.25 * a.h.min(b.h)
        })
    };
    let in_rows = |side: &[usize], others: &[usize]| {
        2 * side.iter().filter(|&&i| level(i, others)).count() > side.len()
    };
    // Side by side, not one above the other, and not the cells of a table.
    if l.y >= r.bottom() || r.y >= l.bottom() || (in_rows(left, right) && in_rows(right, left)) {
        return None;
    }
    let font = |side: &[usize]| {
        side.iter()
            .flat_map(|&i| &blocks[i].members)
            .filter_map(|&i| match &ctx.el(i).kind {
                ElementKind::Text(t) => Some(t.font_size),
                _ => None,
            })
            .fold(0.0, f32::max)
    };
    // A column of pictures alone goes on top.
    let wordless = font(right) == 0.0 && font(left) > 0.0;
    let (second, a, b) = if wordless || (font(left) > 0.0 && font(right) > font(left)) {
        (left, r, l)
    } else {
        (right, l, r)
    };
    let gap = 0.08 * a.h.max(b.h);
    let (dx, dy) = (a.x - b.x, a.bottom() + gap - b.y);
    for &i in second {
        blocks[i].bounds.x += dx;
        blocks[i].bounds.y += dy;
    }
    Some(Rect::new(a.x, a.y, a.w.max(b.w), a.h + gap + b.h))
}

/// The blocks as one, where there are several and each lies over another.
fn collage(blocks: &[&Block]) -> Option<Block> {
    if blocks.len() < 2 {
        return None;
    }
    let mut joined = vec![false; blocks.len()];
    joined[0] = true;
    while let Some(next) = (0..blocks.len()).find(|&i| {
        !joined[i]
            && blocks
                .iter()
                .zip(&joined)
                .any(|(b, &in_it)| in_it && b.bounds.intersection_area(&blocks[i].bounds) > 0.0)
    }) {
        joined[next] = true;
    }
    if joined.contains(&false) {
        return None;
    }
    let bounds = blocks.iter().map(|b| b.bounds).reduce(|a, b| a.union(&b))?;
    Some(Block {
        members: blocks.iter().flat_map(|b| b.members.clone()).collect(),
        bounds,
        home: bounds,
        kind: Kind::Fixed,
        visual: true,
    })
}

/// A list cut in two for a wide canvas: what goes in each column, with what
/// follows the list in both, and the frame either column is laid out from.
struct Folded {
    left: Vec<Block>,
    right: Vec<Block>,
    tail: Vec<usize>,
    frame: Rect,
}

/// Puts the second half of a long ruled list (a menu, a price list) beside
/// the first, so the type can be bigger. What follows the list goes under
/// both, in the middle.
fn fold(ctx: &Ctx<'_>, blocks: &[Block], src: Rect) -> Option<Folded> {
    let canvas = &ctx.design.format;
    let rule = |b: &Block| {
        b.bounds.w >= 0.6 * src.w
            && b.bounds.h <= 0.008 * canvas.height
            && b.members
                .iter()
                .all(|&i| matches!(ctx.el(i).kind, ElementKind::Shape))
    };
    let mut rules: Vec<f32> = blocks
        .iter()
        .filter(|&b| rule(b))
        .map(|b| b.bounds.cy())
        .collect();
    rules.sort_by(f32::total_cmp);
    // Four rows or more, evenly spaced.
    if rules.len() < 4 {
        return None;
    }
    let pitch = (rules[rules.len() - 1] - rules[0]) / (rules.len() - 1) as f32;
    if rules
        .windows(2)
        .any(|w| (w[1] - w[0] - pitch).abs() > 0.15 * pitch)
    {
        return None;
    }
    // Each rule closes a row; the first row starts a pitch above its rule.
    let (start, end) = (rules[0] - pitch, rules[rules.len() - 1] + 0.05 * pitch);
    if blocks.iter().any(|b| b.bounds.cy() < start) {
        return None;
    }
    let first = rules.len().div_ceil(2);
    let cut = rules[first - 1] + 0.05 * pitch;
    let up = first as f32 * pitch;
    let folded = (rules.len() - first) as f32 * pitch;
    let (mut left, mut right, mut tail) = (Vec::new(), Vec::new(), Vec::new());
    for b in blocks {
        let cy = b.bounds.cy();
        let mut b = b.clone();
        if cy > end {
            b.bounds.y -= folded;
            tail.extend_from_slice(&b.members);
            left.push(b.clone());
            right.push(b);
        } else if cy > cut {
            b.bounds.y -= up;
            right.push(b);
        } else {
            left.push(b);
        }
    }
    let mut all = left.iter().map(|b| b.bounds);
    let one = all.next()?;
    let frame = all.fold(one, |a, b| a.union(&b));
    Some(Folded {
        left,
        right,
        tail,
        frame,
    })
}

/// The cards in a set of elements: large panels with words on them, when
/// every element is one of them or is written on one.
fn cards_in(ctx: &Ctx<'_>, members: &[usize]) -> Option<Vec<Vec<usize>>> {
    let canvas = &ctx.design.format;
    let panels: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&i| {
            let r = ctx.bounds(i);
            matches!(ctx.el(i).kind, ElementKind::Shape)
                && r.h >= 0.25 * canvas.height
                && r.w >= 0.15 * canvas.width
        })
        .collect();
    let mut cards: Vec<Vec<usize>> = panels.iter().map(|&p| vec![p]).collect();
    for &i in members.iter().filter(|i| !panels.contains(i)) {
        let r = ctx.bounds(i);
        let on = panels.iter().position(|&p| {
            let panel = ctx.bounds(p);
            (panel.x..=panel.right()).contains(&r.cx())
                && (panel.y..=panel.bottom()).contains(&r.cy())
        })?;
        if !matches!(ctx.el(i).kind, ElementKind::Text(_) | ElementKind::Shape) {
            return None;
        }
        cards[on].push(i);
    }
    let written = |card: &Vec<usize>| {
        card.iter()
            .any(|&i| matches!(ctx.el(i).kind, ElementKind::Text(_)))
    };
    (!cards.is_empty() && cards.iter().all(written)).then_some(cards)
}

/// Stacks a row of equal cards for a canvas much taller than the source,
/// where side by side they would shrink to nothing. The cards take the width
/// of whatever else is there. Returns the frame the result fills.
fn stack_cards(ctx: &Ctx<'_>, blocks: &mut Vec<Block>, src: Rect) -> Option<Rect> {
    // Each card on its own, also where the row was taken as one set.
    let mut apart: Vec<Block> = Vec::new();
    let mut cards: Vec<usize> = Vec::new();
    for block in blocks.iter() {
        match cards_in(ctx, &block.members) {
            Some(found) => {
                for members in found {
                    cards.push(apart.len());
                    apart.push(make_block(ctx, members, false));
                }
            }
            None => apart.push(block.clone()),
        }
    }
    let alike = |a: Rect, b: Rect| {
        (a.y - b.y).abs() <= 0.05 * a.h
            && (a.w - b.w).abs() <= 0.05 * a.w
            && (a.h - b.h).abs() <= 0.05 * a.h
    };
    let mut row: Vec<usize> = cards
        .iter()
        .map(|&first| {
            let like = apart[first].bounds;
            cards
                .iter()
                .copied()
                .filter(|&i| alike(like, apart[i].bounds))
                .collect::<Vec<_>>()
        })
        .max_by_key(Vec::len)?;
    row.sort_by(|&a, &b| apart[a].bounds.x.total_cmp(&apart[b].bounds.x));
    if row.len() < 2 {
        return None;
    }
    let first = apart[row[0]].bounds;
    let last = apart[row[row.len() - 1]].bounds;
    let gap = apart[row[1]].bounds.x - first.right();
    if gap < 0.0 || last.right() - first.x < 0.6 * src.w {
        return None;
    }
    let others = apart
        .iter()
        .enumerate()
        .filter(|(i, _)| !row.contains(i))
        .map(|(_, b)| b.bounds)
        .reduce(|a, b| a.union(&b));
    let (left, width) = others.map_or((first.x, first.w), |o| (o.x, o.w.max(first.w)));
    let step = first.h + gap;
    let added = step * (row.len() - 1) as f32;
    for block in apart.iter_mut() {
        if block.bounds.y >= first.bottom() {
            block.bounds.y += added;
        }
    }
    for (n, &i) in row.iter().enumerate() {
        let b = &mut apart[i].bounds;
        (b.x, b.y, b.w) = (left, first.y + step * n as f32, width);
    }
    *blocks = apart;
    blocks.iter().map(|b| b.bounds).reduce(|a, b| a.union(&b))
}

/// Puts the rows that hold pictures above the others, or below, keeping the
/// gaps between rows as they were.
fn reorder(blocks: &mut [Block], first: bool) {
    let all: Vec<&Block> = blocks.iter().collect();
    let found = rows(&all);
    let gaps: Vec<f32> = found.windows(2).map(|w| w[1].top - w[0].bottom).collect();
    let Some(mut y) = found.first().map(|r| r.top) else {
        return;
    };
    let pictured = |row: &Row| row.items.iter().any(|&i| all[i].visual);
    let mut order: Vec<&Row> = found.iter().collect();
    order.sort_by_key(|row| pictured(row) != first);
    let mut moves = Vec::new();
    for (n, row) in order.iter().enumerate() {
        moves.extend(row.items.iter().map(|&i| (i, y - row.top)));
        y += row.bottom - row.top + gaps.get(n).copied().unwrap_or_default();
    }
    for (i, dy) in moves {
        blocks[i].bounds.y += dy;
    }
}

/// Alignment of the largest text, which the rest of a column follows.
fn headline_align(ctx: &Ctx<'_>, blocks: &[&Block]) -> Option<TextAlign> {
    blocks
        .iter()
        .flat_map(|b| &b.members)
        .filter_map(|&i| match &ctx.el(i).kind {
            ElementKind::Text(t) => Some(t),
            _ => None,
        })
        .max_by(|a, b| a.font_size.total_cmp(&b.font_size))
        .map(|t| t.align)
}

pub(crate) fn run(
    ctx: &Ctx<'_>,
    input: Input<'_>,
    slots: &mut [Option<Slot>],
    warnings: &mut Vec<Warning>,
) -> Arrangement {
    let dst = input.dst;
    let clusters = captioned(ctx, cluster(ctx.design, input.items));
    let mut blocks: Vec<Block> = chips(ctx, under(ctx, sequence(ctx, timeline(ctx, clusters))))
        .into_iter()
        .map(|(m, joined)| make_block(ctx, m, joined))
        .collect();
    let wider = |f: &Format| f.width > 1.15 * f.height;
    let tall = ctx.target.width < 0.85 * ctx.target.height;
    let unfolded = (wider(&ctx.design.format) && !wider(ctx.target))
        .then(|| {
            tall.then(|| stack_cards(ctx, &mut blocks, input.src))
                .flatten()
                .or_else(|| unfold(ctx, &mut blocks, input.src))
        })
        .flatten();
    let src = unfolded.unwrap_or(input.src);
    // Pictures laid over one another are one composition: pulled apart to
    // stack or to fill a column, they end up torn and piled up.
    let pictures: Vec<&Block> = blocks.iter().filter(|b| b.visual).collect();
    if let Some(one) = collage(&pictures) {
        blocks.retain(|b| !b.visual);
        blocks.push(one);
    }
    let (visual, other): (Vec<&Block>, Vec<&Block>) = blocks.iter().partition(|b| b.visual);
    let shape = dst.w / dst.h;
    // Room taken by a logo or fine print must not make a square count as wide.
    let landscape = ctx.target.width > 1.15 * ctx.target.height;
    let wide = landscape && shape > 1.25 && shape > 1.35 * (src.w / src.h);
    let two_up = wide && ctx.variant != Variant::OneColumn;
    let split = two_up && !visual.is_empty() && !other.is_empty();
    // A low or high card over a photo moves aside instead of covering it.
    let height = ctx.design.format.height;
    let card = input
        .backdrop
        .filter(|_| two_up && visual.is_empty())
        .zip(blocks.iter().map(|b| b.bounds).reduce(|a, b| a.union(&b)))
        .filter(|(_, u)| u.h < 0.65 * height && !(0.4 * height..=0.6 * height).contains(&u.cy()));
    let across = (input.region.x, input.region.w);
    let pair = columns(ctx, &blocks, src)
        .filter(|_| two_up && visual.is_empty() && card.is_none())
        .map(|(left, right)| {
            if ctx.variant == Variant::Swapped {
                (right, left)
            } else {
                (left, right)
            }
        });
    let split = split || pair.is_some();
    // A long list on a wide canvas goes in two columns.
    let long = two_up && ctx.target.width > 1.4 * ctx.target.height;
    let two_columns = (long && visual.is_empty() && card.is_none() && pair.is_none())
        .then(|| fold(ctx, &blocks, src))
        .flatten();

    let ok = if let Some((left, right)) = pair {
        let gutter = 0.06 * dst.w;
        let w = (dst.w - gutter) / 2.0;
        let mut ok = true;
        let in_the_way = [input.obstacles, input.ornaments].concat();
        for (n, (half, other)) in [(&left, &right), (&right, &left)].into_iter().enumerate() {
            let own = union_bounds(half);
            let mut removed: Vec<_> = other
                .iter()
                .map(|b| (b.bounds.y, b.bounds.bottom()))
                .collect();
            removed.extend_from_slice(input.hidden);
            let x = dst.x + n as f32 * (w + gutter);
            // Move clear of ornaments and pinned things if the column still fits.
            let full = Rect::new(x, dst.y, w, dst.h);
            let clear = carve(full, &in_the_way, 0.02 * dst.h);
            let column = if clear.h >= 0.85 * own.h * ctx.base {
                clear
            } else {
                full
            };
            let pad = ((column.h / ctx.base - own.h) / 2.0).max(0.0);
            let region = Region {
                blocks: half.clone(),
                // Centered at its own spacing, not stretched.
                src: Rect::new(src.x, own.y - pad, src.w, own.h + 2.0 * pad),
                dst: column,
                removed,
                align: None,
                across: (x, w),
            };
            ok &= solve(ctx, &region, slots);
        }
        ok
    } else if split {
        let union = |v: &[&Block]| {
            v.iter()
                .map(|b| b.bounds)
                .reduce(|a, b| a.union(&b))
                .unwrap_or_default()
        };
        let spans = |v: &[&Block]| {
            v.iter()
                .map(|b| (b.bounds.y, b.bounds.bottom()))
                .collect::<Vec<_>>()
        };
        let (vb, ob) = (union(&visual), union(&other));
        let tol = 0.02 * src.h;
        // What was above goes left, what was below goes right.
        let picture_left = if vb.bottom() <= ob.y + tol {
            true
        } else if ob.bottom() <= vb.y + tol {
            false
        } else {
            vb.cx() <= ob.cx()
        } != (ctx.variant == Variant::Swapped);
        let gap = 0.03 * input.open.h;
        let halves = |open: Rect| {
            let gutter = 0.04 * open.w;
            let media_w = (vb.w / vb.h * open.h).clamp(0.35 * open.w, 0.55 * open.w);
            let text_w = open.w - media_w - gutter;
            let (media_x, text_x) = if picture_left {
                (open.x, open.x + media_w + gutter)
            } else {
                (open.x + text_w + gutter, open.x)
            };
            let column = |x, w| carve(Rect::new(x, open.y, w, open.h), input.obstacles, gap);
            (column(media_x, media_w), column(text_x, text_w))
        };
        let (mut media, mut text) = halves(input.open);
        // A strip has too little height to give any up to a counter or a
        // handle in its corner: both columns move in beside it instead.
        if ctx.target.width > 2.8 * ctx.target.height {
            let open = input.open;
            let right = input
                .obstacles
                .iter()
                .filter(|o| o.cx() > open.cx())
                .fold(open.right(), |r, o| r.min(o.x - gap));
            let beside = halves(Rect::new(open.x, open.y, (right - open.x).max(1.0), open.h));
            let fit = |r: Rect| (r.w / vb.w).min(r.h / vb.h);
            if fit(beside.0) > 1.15 * fit(media) {
                (media, text) = beside;
            }
        }

        let mut removed_for_media = spans(&other);
        removed_for_media.extend_from_slice(input.hidden);
        let mut removed_for_text = spans(&visual);
        removed_for_text.extend_from_slice(input.hidden);
        let align = headline_align(ctx, &other);

        let a = if visual.len() == 1 && visual[0].kind == Kind::Media {
            // A single picture fills its column.
            slots[visual[0].members[0]] = Some(Slot {
                rect: media,
                font: None,
                lines: None,
                scale: ctx.base,
            });
            true
        } else {
            let region = Region {
                blocks: visual,
                src: vb,
                dst: media,
                removed: removed_for_media,
                align: None,
                across: (media.x, media.w),
            };
            solve(ctx, &region, slots)
        };
        let region = Region {
            blocks: other,
            src: ob,
            dst: text,
            removed: removed_for_text,
            align,
            across: (text.x, text.w),
        };
        let b = solve(ctx, &region, slots);
        a && b
    } else if let Some((focal, u)) = card {
        let open = input.open;
        let w = (u.w * ctx.base).clamp(0.4 * open.w, 0.46 * open.w);
        let x = if (focal > 0.55) != (ctx.variant == Variant::Swapped) {
            open.x
        } else {
            open.right() - w
        };
        let column = carve(
            Rect::new(x, open.y, w, open.h),
            input.obstacles,
            0.03 * open.h,
        );
        let region = Region {
            blocks: blocks.iter().collect(),
            src: u,
            dst: column,
            removed: input.hidden.to_vec(),
            align: None,
            across: (column.x, column.w),
        };
        solve(ctx, &region, slots)
    } else if let Some(list) = &two_columns {
        let gutter = 0.06 * dst.w;
        let w = (dst.w - gutter) / 2.0;
        let mut ok = true;
        // The left column last, so that it places what follows the list.
        for (n, half) in [(1, &list.right), (0, &list.left)] {
            let x = dst.x + n as f32 * (w + gutter);
            let region = Region {
                blocks: half.iter().collect(),
                src: list.frame,
                dst: Rect::new(x, dst.y, w, dst.h),
                removed: input.hidden.to_vec(),
                align: None,
                across: (x, w),
            };
            ok &= solve(ctx, &region, slots);
        }
        for &i in &list.tail {
            if let Some(slot) = slots[i].as_mut() {
                slot.rect.x += (w + gutter) / 2.0;
            }
        }
        ok
    } else {
        let mut blocks = blocks.clone();
        match ctx.variant {
            Variant::PictureFirst => reorder(&mut blocks, true),
            Variant::PictureLast => reorder(&mut blocks, false),
            _ => {}
        }
        let region = Region {
            blocks: blocks.iter().collect(),
            src,
            dst,
            removed: input.hidden.to_vec(),
            align: None,
            across,
        };
        solve(ctx, &region, slots)
    };
    if !ok {
        warnings.push(Warning::DoesNotFit);
    }
    if split || two_columns.is_some() {
        Arrangement::Split
    } else {
        Arrangement::Stack
    }
}
