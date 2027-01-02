//! Automatic layout.
//!
//! [`layout`] adapts a whole format at once with the `layout-adapt` engine and is
//! used when a format or a layer is added and on "Reset own changes". [`adapt`]
//! maps one rectangle by its distance to the edges, for edits that carry an
//! explicit position over (apply to all, paste, resizing a format).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use unicode_linebreak::linebreaks;

use layout_adapt as engine;
pub use layout_adapt::Variant as LayoutOption;

use crate::asset::Level;
use crate::carousel::SLIDE_WIDTH;
use crate::geom::Rect;
use crate::model::{Document, Format, FormatId, LayerId, LayerKind};
use crate::photo;
use crate::presets::safe_insets;
use crate::props::{ListStyle, Overrides, Props, TextAlign, TypeFeatures};
use crate::shade::subject_of;
use crate::text::TextEngine;

/// Size of one design unit: a 1080 px short side is the reference.
pub fn unit(size: (f32, f32)) -> f32 {
    (size.0.min(size.1) / 1080.0).max(0.01)
}

/// How much lengths grow from `from` to `to`. A canvas that only got wider or
/// only got taller has no more room the other way, so nothing on it grows.
fn growth(from: (f32, f32), to: (f32, f32)) -> f32 {
    let s = unit(to) / unit(from);
    let fit = (to.0 / from.0).min(to.1 / from.1);
    s.min(fit.max(1.0))
}

/// Returns the rectangle in `to`, and the factor that lengths scale by.
pub fn adapt(rect: Rect, from: (f32, f32), to: (f32, f32)) -> (Rect, f32) {
    let s = growth(from, to);
    let ax = anchor(rect.x, rect.w, from.0);
    let ay = anchor(rect.y, rect.h, from.1);
    (place(rect, (ax, ay), from, to, s), s)
}

/// [`adapt`] between two formats, slide by slide when either holds several:
/// what is on a slide is carried to the same slide, or the last there is.
pub(crate) fn adapt_slides(rect: Rect, from: &Format, to: &Format) -> (Rect, f32) {
    let slides = from.slides();
    // What runs across slides has the whole strip to be measured against.
    let slide = crate::carousel::slide_of(rect, slides);
    let Some(slide) = slide.filter(|_| slides > 1 || to.slides() > 1) else {
        return adapt(rect, from.size(), to.size());
    };
    let wide = SLIDE_WIDTH as f32;
    let there = rect.translated(-(slide as f32 * wide), 0.0);
    let (r, ratio) = adapt(there, from.slide_size(), to.slide_size());
    let slide = slide.min(to.slides() - 1);
    (r.translated(slide as f32 * wide, 0.0), ratio)
}

/// What [`adapt_together`] needs to know about a layer.
pub struct Part {
    pub rect: Rect,
    /// Outermost group.
    pub group: Option<u64>,
    pub text: bool,
}

/// [`adapt`] for layers that share a canvas: parts that overlap or touch, or
/// are in the same group, keep their places relative to each other, so a cup
/// does not lose its handle. A text is only part of a shape it mostly sits on,
/// so a headline that clips an ornament is not pulled along with it.
pub fn adapt_together(parts: &[Part], from: (f32, f32), to: (f32, f32)) -> (Vec<Rect>, f32) {
    let s = growth(from, to);
    let mut anchors: Vec<_> = parts
        .iter()
        .map(|Part { rect: r, .. }| (anchor(r.x, r.w, from.0), anchor(r.y, r.h, from.1)))
        .collect();
    // A backdrop touches everything, so it does not tie other layers together.
    let ties = |p: &Part| p.rect.w < from.0 * 0.95 && p.rect.h < from.1 * 0.95;
    let reach = 0.02 * from.0.min(from.1);
    let touch = |a: &Part, b: &Part| {
        let (p, q) = (a.rect, b.rect);
        if a.text || b.text {
            let w = (p.right().min(q.right()) - p.x.max(q.x)).max(0.0);
            let h = (p.bottom().min(q.bottom()) - p.y.max(q.y)).max(0.0);
            let area = |t: &Part, r: Rect| if t.text { r.w * r.h } else { f32::MAX };
            return w * h >= 0.6 * area(a, p).min(area(b, q));
        }
        p.x <= q.right() + reach
            && q.x <= p.right() + reach
            && p.y <= q.bottom() + reach
            && q.y <= p.bottom() + reach
    };
    let mut left: Vec<usize> = (0..parts.len()).filter(|&i| ties(&parts[i])).collect();
    while let Some(first) = left.pop() {
        let mut group = vec![first];
        let mut next = 0;
        while let Some(&member) = group.get(next) {
            left.retain(|&other| {
                let (a, b) = (&parts[member], &parts[other]);
                let joins = touch(a, b) || (a.group.is_some() && a.group == b.group);
                if joins {
                    group.push(other);
                }
                !joins
            });
            next += 1;
        }
        // Members that would follow different edges all follow the middle.
        let (ax, ay) = anchors[first];
        let same_x = group.iter().all(|&i| anchors[i].0 == ax);
        let same_y = group.iter().all(|&i| anchors[i].1 == ay);
        for &i in &group {
            if !same_x {
                anchors[i].0 = Anchor::Middle;
            }
            if !same_y {
                anchors[i].1 = Anchor::Middle;
            }
        }
    }
    let placed = parts
        .iter()
        .zip(anchors)
        .map(|(p, a)| place(p.rect, a, from, to, s))
        .collect();
    (placed, s)
}

fn place(rect: Rect, a: (Anchor, Anchor), from: (f32, f32), to: (f32, f32), s: f32) -> Rect {
    let (x, w) = axis(rect.x, rect.w, from.0, to.0, s, a.0);
    let (y, h) = axis(rect.y, rect.h, from.1, to.1, s, a.1);
    Rect::new(x, y, w, h)
}

/// Where the engine puts one layer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Laid {
    pub rect: Rect,
    /// Pixels per design unit, as in `Placement::scale`.
    pub scale: f32,
    pub rotation: f32,
}

thread_local! {
    // Loading the fonts is slow, so one engine serves every call on a thread.
    static SHAPER: RefCell<Option<TextEngine>> = const { RefCell::new(None) };
}

struct Shaper;

pub(crate) fn with_text<T>(f: impl FnOnce(&mut TextEngine) -> T) -> T {
    SHAPER.with(|s| f(s.borrow_mut().get_or_insert_with(TextEngine::new)))
}

/// The properties that decide how text wraps, packed into the engine's key.
fn style_key(p: &Props) -> String {
    format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        p.font_family,
        p.bold,
        p.italic,
        p.tracking,
        p.list as u8,
        p.features.bits(),
        p.weight,
        p.stretch
    )
}

/// The list style that `style_key` wrote as a number.
fn listed(number: &str) -> ListStyle {
    [
        ListStyle::Off,
        ListStyle::Bullets,
        ListStyle::Dashes,
        ListStyle::Numbers,
        ListStyle::Letters,
    ]
    .into_iter()
    .find(|l| number == (*l as u8).to_string())
    .unwrap_or_default()
}

fn measured(spec: &engine::TextSpec, content: &str) -> Props {
    let mut parts = spec.style_key.split('\n');
    Props {
        text: content.into(),
        font_family: parts.next().unwrap_or_default().into(),
        bold: parts.next() == Some("true"),
        italic: parts.next() == Some("true"),
        tracking: parts.next().and_then(|v| v.parse().ok()).unwrap_or(0.0),
        list: parts.next().map_or(ListStyle::Off, listed),
        features: TypeFeatures::from_bits(parts.next().and_then(|v| v.parse().ok()).unwrap_or(0)),
        weight: parts.next().and_then(|v| v.parse().ok()).unwrap_or(0),
        stretch: parts.next().and_then(|v| v.parse().ok()).unwrap_or(1.0),
        line_height: spec.line_height,
        ..Props::default()
    }
}

impl engine::TextMeasurer for Shaper {
    fn line_count(&self, spec: &engine::TextSpec, font_size: f32, max_width: f32) -> usize {
        let props = measured(spec, &spec.content);
        // Half a pixel of slack keeps rounding from adding a line.
        let height = with_text(|t| t.height(&props, font_size, max_width + 0.5));
        (height / (font_size * spec.line_height).max(1.0))
            .round()
            .max(1.0) as usize
    }

    fn longest_word_width(&self, spec: &engine::TextSpec, font_size: f32) -> f32 {
        // Where a line may break is not only at spaces: Chinese and Japanese
        // are written without them.
        let mut start = 0;
        let pieces: BTreeSet<&str> = linebreaks(&spec.content)
            .map(|(end, _)| {
                let piece = spec.content[start..end].trim();
                start = end;
                piece
            })
            .filter(|piece| !piece.is_empty())
            .collect();
        pieces
            .into_iter()
            .filter_map(|word| {
                let props = measured(spec, word);
                with_text(|t| t.ink(&props, font_size, 100_000.0)).map(|ink| ink.right())
            })
            .fold(0.0, f32::max)
    }
}

fn engine_format(f: &Format) -> engine::Format {
    engine::Format::new(
        f.id.to_string(),
        f.name.clone(),
        f.width as f32,
        f.height as f32,
    )
    .with_safe(safe_insets(&f.name, f.width, f.height))
}

/// A copy of a picture small enough to count quickly, large enough to keep
/// thin letters.
fn small_copy(doc: &Document, asset: u64) -> Option<Level<'_>> {
    Some(doc.asset(asset)?.within(256))
}

/// How much of a picture shows nothing at all.
fn clear_share(doc: &Document, asset: u64) -> f32 {
    let Some(mip) = small_copy(doc, asset) else {
        return 0.0;
    };
    let clear = mip.pixels().iter().filter(|p| p.alpha() < 16).count();
    clear as f32 / mip.pixels().len().max(1) as f32
}

/// A picture with transparency that is small on the canvas is treated as a logo,
/// which is never cropped.
fn is_logo(doc: &Document, asset: u64, rect: Rect, canvas: (f32, f32)) -> bool {
    let small = rect.w * rect.h < 0.08 * canvas.0 * canvas.1;
    small
        && doc
            .asset(asset)
            .is_some_and(|a| a.within(0).pixels().iter().any(|p| p.alpha() < 250))
}

/// Marks the groups that are one object to the eye (a price set in pieces,
/// stars beside their score), so they stay together. A group that fills much of
/// the canvas, or holds texts that are only stacked, is there to tidy the layer
/// list: its texts are still free to rewrap and move.
fn keep_lockups(
    doc: &Document,
    ids: &[LayerId],
    elements: &mut [engine::Element],
    (w, h): (f32, f32),
) {
    let mut groups: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    let paths: Vec<_> = ids.iter().map(|&id| doc.group_path(id)).collect();
    for (i, path) in paths.iter().enumerate() {
        for &group in path {
            groups.entry(group).or_default().push(i);
        }
    }
    let side_by_side = |a: engine::Rect, b: engine::Rect| {
        let level = a.bottom().min(b.bottom()) - a.y.max(b.y);
        let across = a.right().min(b.right()) - a.x.max(b.x);
        level > 0.5 * a.h.min(b.h) && across < 0.2 * a.w.min(b.w)
    };
    groups.retain(|&id, members| {
        // A chart, table or QR code is one thing made of parts, at any size.
        let code = |&i: &usize| doc.layer(ids[i]).is_some_and(|l| !l.shared.qr.is_empty());
        if doc.group(id).is_some_and(|g| {
            g.chart.is_some() || g.table.is_some() || g.auto.as_ref().is_some_and(|a| a.framed)
        }) || members.len() == 2 && members.iter().any(code)
        {
            return true;
        }
        let rects: Vec<_> = members.iter().map(|&i| elements[i].rect).collect();
        let Some(all) = rects.iter().copied().reduce(|a, b| a.union(&b)) else {
            return false;
        };
        all.h <= 0.35 * h
            && all.w * all.h <= 0.25 * w * h
            && rects
                .iter()
                .any(|&a| rects.iter().any(|&b| side_by_side(a, b)))
    });
    for (element, path) in elements.iter_mut().zip(paths) {
        // The outermost such group holds the ones inside it.
        let group = path.iter().find(|g| groups.contains_key(g));
        element.group = group.map(u64::to_string);
    }
}

/// Whether `source` is a carousel of separate slides: words on a later slide
/// and none running across them. A wide poster or banner is one canvas.
pub(crate) fn is_carousel(doc: &Document, source: FormatId) -> bool {
    if doc.format(source).map_or(1, Format::slides) < 2 {
        return false;
    }
    let seats = crate::carousel::seats(doc, source);
    let mut later = false;
    for layer in &doc.layers {
        if layer.kind != LayerKind::Text || !layer.props(source).visible {
            continue;
        }
        match seats.get(&layer.id).map(|s| s.0) {
            Some(Some(slide)) => later |= slide > 0,
            Some(None) => return false,
            None => {}
        }
    }
    later
}

/// The layers of carousel `source` that a format of `slides` slides has no
/// room for and so does not show. A format of one slide shows the cover.
pub(crate) fn beyond(doc: &Document, source: FormatId, slides: u32) -> BTreeSet<LayerId> {
    if slides >= doc.format(source).map_or(1, Format::slides) || !is_carousel(doc, source) {
        return BTreeSet::new();
    }
    let end = (slides * SLIDE_WIDTH) as f32;
    crate::carousel::seats(doc, source)
        .into_iter()
        .filter(|&(_, (slide, x))| slide.map_or(x >= end, |s| s >= slides))
        .map(|(id, _)| id)
        .collect()
}

/// How many slides of `source` are laid out one by one in `target`, if any.
fn slides_apart(doc: &Document, source: FormatId, target: &Format) -> Option<u32> {
    let slides = doc.format(source).map_or(1, Format::slides);
    let apart = slides > 1 && (target.slides() == slides || is_carousel(doc, source));
    apart.then(|| slides.min(target.slides()))
}

/// Lays the layers shown in format `source` out in format `target`, leaving out
/// `without`. Layers that are hidden or missing in `source` are not returned.
pub(crate) fn layout(
    doc: &Document,
    source: FormatId,
    target: &Format,
    without: &[LayerId],
) -> BTreeMap<LayerId, Laid> {
    let mut laid = match slides_apart(doc, source, target) {
        Some(slides) => slide_by_slide(doc, source, target, without, slides),
        None => one_canvas(doc, source, target, without),
    };
    for (&id, there) in &mut laid {
        reseat(doc, source, target.id, id, there);
    }
    laid
}

/// Text that sits in the middle or at the bottom of its box is laid out where
/// its lines are; this puts the box, grown as the letters were, round them.
fn reseat(doc: &Document, source: FormatId, target: FormatId, id: LayerId, laid: &mut Laid) {
    let Some(layer) = doc.layer(id).filter(|l| l.kind == LayerKind::Text) else {
        return;
    };
    let props = layer.props(target);
    let seat = props.seat();
    let Some(from) = layer.placements.get(&source).filter(|_| seat > 0.0) else {
        return;
    };
    let size = (props.font_size * laid.scale).max(1.0);
    let lines = with_text(|t| t.height(&props, size, laid.rect.w));
    let grown = match layer.props(source).seat() > 0.0 {
        true => from.rect.h * laid.scale / from.scale.max(f32::EPSILON),
        false => 0.0,
    };
    let height = grown.max(lines);
    laid.rect.y -= (height - lines) * seat;
    laid.rect.h = height;
}

/// One slide of `source` alone: a copy of the document where `source` is that
/// slide, and the layers that are not on it. A `cover` also takes its part of
/// what runs across into the next slide.
fn one_slide(
    doc: &Document,
    source: FormatId,
    slide: u32,
    cover: bool,
) -> (Document, Vec<LayerId>) {
    let seats = crate::carousel::seats(doc, source);
    let wide = SLIDE_WIDTH as f32;
    let start = slide as f32 * wide;
    let mut narrow = doc.clone();
    if let Some(format) = narrow.format_mut(source) {
        format.width = SLIDE_WIDTH;
    }
    let mut left_out = Vec::new();
    for layer in &mut narrow.layers {
        let original = doc.layer(layer.id).and_then(|l| l.placements.get(&source));
        let seat = seats.get(&layer.id).map(|s| s.0);
        match (seat, layer.placements.get_mut(&source), original) {
            (Some(Some(s)), Some(p), Some(was)) if s == slide => p.rect.x = was.rect.x - start,
            (Some(None), Some(p), Some(was)) if cover && was.rect.x < wide => {
                p.rect.x = was.rect.x.max(0.0);
                p.rect.w = (was.rect.right().min(wide) - p.rect.x).max(1.0);
            }
            _ => left_out.push(layer.id),
        }
    }
    (narrow, left_out)
}

/// Lays a carousel out slide by slide: each slide is its own design, so nothing
/// wanders onto a neighbour. In a format of as many slides, what runs across
/// them keeps its place along them and takes its share of the height.
fn slide_by_slide(
    doc: &Document,
    source: FormatId,
    target: &Format,
    without: &[LayerId],
    slides: u32,
) -> BTreeMap<LayerId, Laid> {
    let wide = SLIDE_WIDTH as f32;
    let cover = target.slides() == 1;
    let mut one = target.clone();
    if !cover {
        one.width = SLIDE_WIDTH;
    }
    let mut laid = BTreeMap::new();
    for slide in 0..slides {
        let (narrow, mut left_out) = one_slide(doc, source, slide, cover);
        left_out.extend_from_slice(without);
        for (id, mut there) in one_canvas(&narrow, source, &one, &left_out) {
            there.rect.x += slide as f32 * wide;
            laid.insert(id, there);
        }
    }
    let Some(from) = doc.format(source).filter(|_| !cover) else {
        return laid;
    };
    let seats = crate::carousel::seats(doc, source);
    let beyond = beyond(doc, source, slides);
    let ratio = target.height as f32 / from.height as f32;
    for layer in &doc.layers {
        let across = seats.get(&layer.id).is_some_and(|s| s.0.is_none());
        let Some(p) = layer.placements.get(&source) else {
            continue;
        };
        let out = without.contains(&layer.id) || beyond.contains(&layer.id);
        if !across || out || !layer.props(source).visible {
            continue;
        }
        // Words and lettering keep their shape; the rest fills as much of the
        // height as it did.
        let mut rect = p.rect;
        if layer.kind == LayerKind::Text {
            let props = layer.props(source);
            if props.seat() > 0.0 {
                let size = (props.font_size * p.scale).max(1.0);
                rect = with_text(|t| t.seated(&props, size, rect));
            }
            rect.y = (rect.y + rect.h / 2.0) * ratio - rect.h / 2.0;
        } else {
            rect.y *= ratio;
            rect.h *= ratio;
        }
        laid.insert(
            layer.id,
            Laid {
                rect,
                scale: p.scale,
                rotation: p.rotation,
            },
        );
    }
    laid
}

fn one_canvas(
    doc: &Document,
    source: FormatId,
    target: &Format,
    without: &[LayerId],
) -> BTreeMap<LayerId, Laid> {
    let Some((ids, turns, mut design)) = design_of(doc, source, without) else {
        return BTreeMap::new();
    };
    // Words laid over a photo go to the side away from its subject.
    if target.arrangement == LayoutOption::PictureBehind {
        for (element, &id) in design.elements.iter_mut().zip(&ids) {
            let engine::ElementKind::Image(spec) = &mut element.kind else {
                continue;
            };
            let asset = doc.layer(id).and_then(|l| l.props(source).asset);
            if let Some(asset) = asset.and_then(|a| doc.asset(a)) {
                let (x, y) = subject_of(asset, [spec.focal.0, spec.focal.1])
                    .head
                    .center();
                spec.focal = (x, y);
            }
        }
    }
    let options = engine::Options {
        measurer: &Shaper,
        variant: target.arrangement,
        ..engine::Options::default()
    };
    let adapted = engine::adapt_with(&design, &engine_format(target), options);
    let mut laid = placed(ids, turns, adapted);
    crate::shade::keep_off_the_face(doc, source, target, &mut laid);
    laid
}

/// The arrangements of `source`'s layers in `target` that differ enough to be
/// worth showing.
pub(crate) fn layout_options(
    doc: &Document,
    source: FormatId,
    target: &Format,
) -> Vec<LayoutOption> {
    let options = engine::Options {
        measurer: &Shaper,
        ..engine::Options::default()
    };
    let offered = |doc: &Document, without: &[LayerId], target: &Format| {
        let Some((_, _, design)) = design_of(doc, source, without) else {
            return Vec::new();
        };
        engine::alternatives(&design, &engine_format(target), options)
    };
    let Some(slides) = slides_apart(doc, source, target) else {
        let all = offered(doc, &[], target);
        return all.into_iter().map(|(option, _)| option).collect();
    };
    // Whatever differs on some slide is worth offering.
    let cover = target.slides() == 1;
    let mut one = target.clone();
    if !cover {
        one.width = SLIDE_WIDTH;
    }
    let mut all = Vec::new();
    for slide in 0..slides {
        let (narrow, left_out) = one_slide(doc, source, slide, cover);
        for (option, _) in offered(&narrow, &left_out, &one) {
            if !all.contains(&option) {
                all.push(option);
            }
        }
    }
    // The automatic one stays first.
    all.sort_by_key(|&option| option != LayoutOption::Automatic);
    all
}

/// Scale and rotation of each element in the format it is read from.
type Turns = Vec<(f32, f32)>;

/// The layers shown in format `source` as the engine sees them, with each
/// one's id, scale and rotation there.
fn design_of(
    doc: &Document,
    source: FormatId,
    without: &[LayerId],
) -> Option<(Vec<LayerId>, Turns, engine::Design)> {
    let from = doc.format(source)?;
    let mut ids = Vec::new();
    let mut turns = Vec::new();
    let mut elements = Vec::new();
    for layer in &doc.layers {
        let Some(placement) = layer.placements.get(&source) else {
            continue;
        };
        let props = layer.props(source);
        if without.contains(&layer.id) || !props.visible {
            continue;
        }
        let p = placement.rect;
        let mut rect = engine::Rect::new(p.x, p.y, p.w, p.h);
        let kind = match (layer.kind, props.asset) {
            // Text in a shape behaves like a shape with words: the same
            // proportions, scaled as a whole, its lines unchanged.
            (LayerKind::Text, _) if props.is_in_area() => engine::ElementKind::Lettering,
            (LayerKind::Text, _) => {
                let size = (props.font_size * placement.scale).max(1.0);
                // What is laid out is the lines, whatever height was stored.
                let lines = with_text(|t| t.seated(&props, size, p));
                (rect.y, rect.h) = (lines.y, lines.h);
                let mut spec = engine::TextSpec::new(props.text.clone(), size);
                spec.line_height = props.line_height.clamp(0.5, 4.0);
                spec.align = match props.align {
                    TextAlign::Left => engine::TextAlign::Left,
                    TextAlign::Center => engine::TextAlign::Center,
                    TextAlign::Right => engine::TextAlign::Right,
                };
                spec.style_key = style_key(&props);
                engine::ElementKind::Text(spec)
            }
            (LayerKind::Image, Some(asset)) => {
                // Words flattened to pixels, and cut-outs, lose letters or
                // limbs if their frame is cropped. What bleeds off a side is a
                // backdrop whatever it holds.
                let (cw, ch) = from.size();
                let backdrop = p.w >= 0.98 * cw || p.h >= 0.98 * ch;
                let clear = if backdrop {
                    0.0
                } else {
                    clear_share(doc, asset)
                };
                let logo = is_logo(doc, asset, p, from.size());
                // A small mark at the top or bottom is a signature; a long
                // line of it is more likely words.
                let middle = p.y + p.h / 2.0;
                let signature = (middle < 0.18 * ch || middle > 0.82 * ch) && p.w < 5.0 * p.h;
                if logo && signature {
                    engine::ElementKind::Logo
                } else if clear > 0.3 && p.w >= 1.5 * p.h {
                    engine::ElementKind::Lettering
                } else if logo || clear > 0.12 {
                    engine::ElementKind::Logo
                } else {
                    engine::ElementKind::Image(engine::ImageSpec {
                        // What a chosen crop leaves, and where it is looked at.
                        natural_size: doc.asset(asset).map(|a| {
                            let framed = photo::cropped(a.width(), a.height(), &props.framing);
                            let crop = framed.crop_or_full(a.width(), a.height());
                            (crop.w, crop.h)
                        }),
                        focal: (props.focus[0], props.focus[1]),
                        // A round crop keeps its shape, or it turns into a pill.
                        fit: if props.corner_radius * placement.scale >= 0.4 * p.w.min(p.h) {
                            engine::ImageFit::Contain
                        } else {
                            engine::ImageFit::Cover
                        },
                    })
                }
            }
            // A QR code must stay square to be read.
            _ if !props.qr.is_empty() => engine::ElementKind::Lettering,
            // Text turned into outlines (Figma does so on export) reads as
            // words: it must not be taken for a drawing next to the shapes.
            _ if props
                .outline
                .as_ref()
                .is_some_and(|o| o.subpaths.len() >= 3 && p.w >= 1.5 * p.h) =>
            {
                engine::ElementKind::Lettering
            }
            _ => engine::ElementKind::Shape,
        };
        // A large see-through shape of one colour cut by one edge of the
        // canvas is decoration that ran off it (a flattened file keeps only
        // what is inside). People and products have more than one colour.
        let ornament = matches!(kind, engine::ElementKind::Logo)
            && props.asset.is_some_and(|a| one_colour(doc, a))
            && !layer.name.to_lowercase().contains("logo")
            && cut_by_one_edge(rect, from.size());
        ids.push(layer.id);
        turns.push((placement.scale, placement.rotation));
        let mut element = engine::Element::new(layer.id.to_string(), rect, kind);
        if ornament {
            element.role = engine::Role::Decoration;
        }
        elements.push(element);
    }
    keep_lockups(doc, &ids, &mut elements, from.size());
    keep_drawings(doc, &ids, &mut elements, from.size());
    let design = engine::Design {
        format: engine_format(from),
        elements,
    };
    Some((ids, turns, design))
}

/// Whether everything solid in a picture is about the same colour.
fn one_colour(doc: &Document, asset: u64) -> bool {
    let Some(mip) = small_copy(doc, asset) else {
        return false;
    };
    let mut first = None;
    mip.pixels()
        .iter()
        .filter(|p| p.alpha() >= 64)
        .map(|p| p.demultiply())
        .all(|c| {
            let f: tiny_skia::ColorU8 = *first.get_or_insert(c);
            c.red().abs_diff(f.red()) <= 12
                && c.green().abs_diff(f.green()) <= 12
                && c.blue().abs_diff(f.blue()) <= 12
        })
}

/// Whether a large box runs up to exactly one edge of the canvas.
fn cut_by_one_edge(r: engine::Rect, (w, h): (f32, f32)) -> bool {
    let edges = [
        r.x <= 0.5,
        r.y <= 0.5,
        r.right() >= w - 0.5,
        r.bottom() >= h - 0.5,
    ];
    r.w * r.h >= 0.1 * w * h && edges.iter().filter(|&&e| e).count() == 1
}

/// A drawing that arrives as pictures of its parts (a flattened or layered
/// file) moves as one. Its parts are cut-outs that touch: see-through pictures
/// that are not named as logos.
fn keep_drawings(
    doc: &Document,
    ids: &[LayerId],
    elements: &mut [engine::Element],
    (w, h): (f32, f32),
) {
    let cut_out: Vec<bool> = ids
        .iter()
        .zip(elements.iter())
        .map(|(&id, e)| {
            matches!(e.kind, engine::ElementKind::Logo)
                && doc.layer(id).is_some_and(|l| {
                    l.kind == LayerKind::Image && !l.name.to_lowercase().contains("logo")
                })
        })
        .collect();
    let part = |i: usize| {
        let e = &elements[i];
        let drawn = matches!(
            e.kind,
            engine::ElementKind::Image(_) | engine::ElementKind::Shape
        );
        e.group.is_none() && (cut_out[i] || drawn) && e.rect.w * e.rect.h <= 0.15 * w * h
    };
    let reach = 0.03 * w.min(h);
    let touch = |a: engine::Rect, b: engine::Rect| {
        a.x - reach <= b.right()
            && b.x - reach <= a.right()
            && a.y - reach <= b.bottom()
            && b.y - reach <= a.bottom()
    };
    let parts: Vec<usize> = (0..elements.len()).filter(|&i| part(i)).collect();
    let mut seen = vec![false; elements.len()];
    let mut drawings = Vec::new();
    for &first in &parts {
        if seen[first] || !cut_out[first] {
            continue;
        }
        seen[first] = true;
        let mut drawing = vec![first];
        let mut next = 0;
        while next < drawing.len() {
            let a = drawing[next];
            next += 1;
            for &b in &parts {
                if !seen[b]
                    && (cut_out[a] || cut_out[b])
                    && touch(elements[a].rect, elements[b].rect)
                {
                    seen[b] = true;
                    drawing.push(b);
                }
            }
        }
        let all = drawing
            .iter()
            .map(|&i| elements[i].rect)
            .reduce(|a, b| a.union(&b));
        if drawing.iter().filter(|&&i| cut_out[i]).count() >= 2
            && all.is_some_and(|r| r.w * r.h <= 0.35 * w * h)
        {
            drawings.push(drawing);
        }
    }
    for (n, drawing) in drawings.into_iter().enumerate() {
        for i in drawing {
            elements[i].kind = engine::ElementKind::Shape;
            elements[i].group = Some(format!("drawing {n}"));
        }
    }
}

fn placed(
    ids: Vec<LayerId>,
    turns: Vec<(f32, f32)>,
    adapted: engine::Adaptation,
) -> BTreeMap<LayerId, Laid> {
    ids.into_iter()
        .zip(turns)
        .zip(adapted.placements)
        .filter_map(|((id, (scale, rotation)), p)| {
            let r = p.rect;
            let ok = [r.x, r.y, r.w, r.h, p.scale].iter().all(|v| v.is_finite());
            ok.then(|| {
                let rect = Rect::new(r.x, r.y, r.w, r.h);
                (
                    id,
                    Laid {
                        rect,
                        scale: scale * p.scale,
                        rotation,
                    },
                )
            })
        })
        .collect()
}

impl Laid {
    pub(crate) fn placement(self) -> crate::model::Placement {
        crate::model::Placement {
            rect: self.rect,
            scale: self.scale,
            rotation: self.rotation,
            custom: false,
            overrides: Overrides::default(),
            styled: Overrides::default(),
            around: Default::default(),
        }
    }
}

/// What a layer keeps its distance to, along one axis.
#[derive(Clone, Copy, PartialEq)]
enum Anchor {
    Start,
    Middle,
    End,
}

fn anchor(pos: f32, len: f32, from: f32) -> Anchor {
    let center = pos + len / 2.0;
    if center < from / 3.0 {
        Anchor::Start
    } else if center > from * 2.0 / 3.0 {
        Anchor::End
    } else {
        Anchor::Middle
    }
}

fn axis(pos: f32, len: f32, from: f32, to: f32, s: f32, anchor: Anchor) -> (f32, f32) {
    let start = pos;
    let end = from - (pos + len);
    // Full bleed elements keep their margins and stretch.
    if len >= from * 0.95 {
        let new_start = start * s;
        return (new_start, (to - new_start - end * s).max(1.0));
    }
    let new_len = len * s;
    let new_pos = match anchor {
        Anchor::Start => start * s,
        Anchor::End => to - end * s - new_len,
        // Offsets from the middle scale with the elements, so things composed
        // of several shapes stay together.
        Anchor::Middle => to / 2.0 + (pos + len / 2.0 - from / 2.0) * s - new_len / 2.0,
    };
    (new_pos, new_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: (f32, f32) = (1080.0, 1350.0);
    const STORY: (f32, f32) = (1080.0, 1920.0);

    #[test]
    fn same_size_is_identity() {
        let r = Rect::new(80.0, 90.0, 300.0, 200.0);
        assert_eq!(adapt(r, FEED, FEED), (r, 1.0));
    }

    #[test]
    fn edges_keep_their_margin() {
        let (logo, _) = adapt(Rect::new(60.0, 60.0, 200.0, 100.0), FEED, STORY);
        assert_eq!((logo.x, logo.y), (60.0, 60.0));
        let (cta, _) = adapt(Rect::new(340.0, 1180.0, 400.0, 110.0), FEED, STORY);
        assert_eq!(cta.bottom(), 1920.0 - (1350.0 - 1290.0));
    }

    #[test]
    fn widening_alone_does_not_grow_layers() {
        let headline = Rect::new(190.0, 130.0, 700.0, 220.0);
        let (wide, s) = adapt(headline, FEED, (3240.0, 1350.0));
        assert_eq!((s, wide.w, wide.h), (1.0, 700.0, 220.0));
        let (_, s) = adapt(headline, (1080.0, 1080.0), (2160.0, 2160.0));
        assert_eq!(s, 2.0);
    }

    #[test]
    fn background_fills_every_format() {
        let (bg, _) = adapt(Rect::new(0.0, 0.0, 1080.0, 1350.0), FEED, (1200.0, 628.0));
        assert_eq!(bg, Rect::new(0.0, 0.0, 1200.0, 628.0));
    }

    /// A picture above a headline, with a wide format beside the one it was made in.
    fn picture_and_headline() -> (crate::Document, FormatId, FormatId, LayerId) {
        let mut doc = crate::Document::default();
        let feed = doc.add_format("Feed", 1080, 1350);
        let picture = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(0.0, 0.0, 1080.0, 720.0),
            crate::Props::default(),
        );
        let headline = crate::Props {
            text: "Summer sale starts today".into(),
            font_size: 96.0,
            ..crate::Props::default()
        };
        doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(80.0, 800.0, 920.0, 240.0),
            headline,
        );
        let wide = doc.add_format("Wide", 1280, 720);
        (doc, feed, wide, picture)
    }

    #[test]
    fn a_chosen_layout_is_kept_and_later_layers_follow_it() {
        let (mut doc, feed, wide, picture) = picture_and_headline();
        assert!(doc.layout_options(feed).is_empty());
        let options = doc.layout_options(wide);
        assert!(options.contains(&LayoutOption::Swapped), "{options:?}");
        let left = |doc: &crate::Document| doc.layer(picture).unwrap().placements[&wide].rect.x;
        let before = left(&doc);

        doc.arrange_format(wide, LayoutOption::Swapped);
        let after = left(&doc);
        assert!((before - after).abs() > 300.0, "{before} {after}");

        let saved = serde_json::to_string(&doc).unwrap();
        let mut doc: crate::Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(doc.format(wide).unwrap().arrangement, LayoutOption::Swapped);
        doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(80.0, 1150.0, 300.0, 100.0),
            crate::Props::default(),
        );
        assert!((left(&doc) - after).abs() < 1.0);

        doc.arrange_format(wide, LayoutOption::Automatic);
        assert!(left(&doc) < 640.0);
    }
}
