//! Keeps a design readable when its words grow all at once, as a translation
//! or a row of a spreadsheet does.
//!
//! In every format a longer text first shrinks a little to stay in its box.
//! If that is not enough it takes more lines, what is under it moves down
//! (using up spare space first) and, only when there is no space left, the new
//! words get smaller, all by the same part. A text that was smaller than
//! another never ends up bigger than it.

use crate::geom::Rect;
use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
use crate::props::{Props, TextAlign, Value};
use crate::runs;
use crate::text::TextEngine;

/// A shrunk text stops at this part of its size, so that it can still be read.
pub const SMALLEST: f32 = 0.6;
/// Down to this part a text shrinks before it takes more room.
const SLIGHTLY: f32 = 0.85;
/// How many times taller a text may get before its words shrink instead.
const TALLEST: f32 = 2.5;
const STEP: f32 = 0.05;

struct Item {
    id: LayerId,
    /// Where it was, a text as tall as its lines.
    old: Rect,
    /// Where it is now, before anything is moved.
    now: Rect,
    /// The top group it belongs to.
    group: Option<u64>,
    text: Option<Words>,
}

struct Words {
    was_size: f32,
    props: Props,
    scale: f32,
    /// New words that this module may resize.
    changed: bool,
    part: f32,
    /// The height of a box its lines sit lower in, which stays theirs.
    floor: f32,
}

impl Words {
    fn size(&self) -> f32 {
        self.props.font_size * self.part * self.scale
    }

    fn height(&self, engine: &mut TextEngine, width: f32) -> f32 {
        let mut props = self.props.clone();
        props.font_size *= self.part;
        engine.height(&props, self.size(), width).max(self.floor)
    }

    /// Whether no single word is wider than the box.
    fn words_fit(&self, engine: &mut TextEngine, width: f32) -> bool {
        let props = &self.props;
        !props.text.split_whitespace().any(|word| {
            let from = word.as_ptr() as usize - props.text.as_ptr() as usize;
            let from = props.text[..from].chars().count();
            let mut alone = props.clone();
            alone.text = word.to_string();
            alone.runs = runs::slice(&props.runs, from, word.chars().count());
            alone.font_size *= self.part;
            let wide: f32 = engine.glyphs(&alone, self.size()).iter().map(|g| g.0).sum();
            wide > width + 1.0
        })
    }
}

/// Makes room in `after` for the texts that differ from `before`. Returns the
/// texts that still do not fit, each with the formats where they don't.
pub fn make_room(
    before: &Document,
    after: &mut Document,
    engine: &mut TextEngine,
) -> Vec<(LayerId, Vec<FormatId>)> {
    let mut crowded: Vec<(LayerId, Vec<FormatId>)> = Vec::new();
    let formats: Vec<(FormatId, (f32, f32))> =
        after.formats.iter().map(|f| (f.id, f.size())).collect();
    for (format, size) in formats {
        let mut items = items(before, after, format, engine);
        if !items
            .iter()
            .any(|i| (i.text.as_ref()).is_some_and(|t| t.changed) || i.now.h > i.old.h + 1.0)
        {
            continue;
        }
        let (moved, short) = fit(&mut items, size, engine);
        for id in short {
            match crowded.iter_mut().find(|(layer, _)| *layer == id) {
                Some((_, formats)) => formats.push(format),
                None => crowded.push((id, vec![format])),
            }
        }
        for (item, rect) in items.iter().zip(moved) {
            let part = item.text.as_ref().map_or(1.0, |t| t.part);
            if part < 1.0 {
                let full = item.text.as_ref().map_or(0.0, |t| t.props.font_size);
                let value = Value::FontSize(full * part);
                after.set_prop(item.id, format, Scope::Format, value);
            }
            let changed = rect != item.now;
            let placement = after
                .layer_mut(item.id)
                .and_then(|l| l.placements.get_mut(&format));
            if let Some(placement) = placement.filter(|_| changed) {
                placement.rect = rect;
            }
        }
    }
    crate::textwrap::refresh(after);
    crowded
}

fn items(
    before: &Document,
    after: &Document,
    format: FormatId,
    engine: &mut TextEngine,
) -> Vec<Item> {
    let mut items = Vec::new();
    let mut inks = Vec::new();
    for layer in &after.layers {
        let (Some(old_layer), Some(placement)) =
            (before.layer(layer.id), layer.placements.get(&format))
        else {
            continue;
        };
        let (Some(old_placement), true) = (
            old_layer.placements.get(&format),
            layer.props(format).visible,
        ) else {
            continue;
        };
        let (mut old, mut now) = (old_placement.rect, placement.rect);
        let mut text = None;
        if layer.kind == LayerKind::Text {
            let (was, props) = (old_layer.props(format), layer.props(format));
            let was_size = was.font_size * old_placement.scale;
            old = engine.boxed(&was, was_size, old);
            now = engine.boxed(&props, props.font_size * placement.scale, now);
            let floor = match props.seat() > 0.0 {
                true => placement.rect.h,
                false => 0.0,
            };
            // An auto layout makes its own room.
            let stacked = after
                .group_path(layer.id)
                .iter()
                .any(|&g| after.group(g).is_some_and(|g| g.auto.is_some()));
            let loose =
                !stacked && !props.is_on_path() && !props.is_in_area() && placement.rotation == 0.0;
            let changed = loose && was.text != props.text;
            if changed {
                inks.push((items.len(), ink(engine, &was, was_size, old), was.align));
            }
            text = Some(Words {
                was_size,
                scale: placement.scale,
                props,
                changed,
                part: 1.0,
                floor,
            });
        }
        items.push(Item {
            id: layer.id,
            old,
            now,
            group: after.group_path(layer.id).last().copied(),
            text,
        });
    }
    let (w, h) = after.format(format).map_or((1.0, 1.0), |f| f.size());
    for (i, ink, align) in inks {
        items[i].now = clear_box(&items, i, ink, align, (w, h));
    }
    items
}

/// Where across its box the words of a text were.
fn ink(engine: &mut TextEngine, props: &Props, size: f32, area: Rect) -> (f32, f32) {
    let wide = props
        .text
        .split('\n')
        .map(|line| {
            let mut alone = props.clone();
            alone.text = line.to_string();
            alone.runs.clear();
            engine.glyphs(&alone, size).iter().map(|g| g.0).sum::<f32>()
        })
        .fold(0.0, f32::max)
        .min(area.w);
    let left = match props.align {
        TextAlign::Left => area.x,
        TextAlign::Center => area.x + (area.w - wide) / 2.0,
        TextAlign::Right => area.right() - wide,
    };
    (left, left + wide)
}

/// The box of a text less the sides where the old words stayed clear and the
/// longer ones must too: under something above it, or off the plate below.
fn clear_box(
    items: &[Item],
    i: usize,
    (from, to): (f32, f32),
    align: TextAlign,
    canvas: (f32, f32),
) -> Rect {
    let area = items[i].now;
    let (mut left, mut right) = (area.x, area.right());
    for above in items[i + 1..].iter() {
        let over = above.now;
        if above.text.is_some()
            || role(above, canvas) == Role::Ground
            || overlap(over.y, over.h, area.y, area.h) <= 1.0
        {
            continue;
        }
        if over.x >= to - 1.0 && over.x < right {
            right = over.x;
        }
        if over.right() <= from + 1.0 && over.right() > left {
            left = over.right();
        }
    }
    // Words on a badge or a button stay inside it.
    for plate in items[..i].iter().map(|p| (p, p.now)).filter_map(|(p, r)| {
        let holds = p.text.is_none() && role(p, canvas) != Role::Ground;
        (holds && r.x <= from && r.right() >= to && contains_centre(r, area)).then_some(r)
    }) {
        let pad = (from - plate.x).min(plate.right() - to).min(0.05 * plate.w);
        left = left.max(plate.x + pad);
        right = right.min(plate.right() - pad);
    }
    let (lost_left, lost_right) = (left - area.x, area.right() - right);
    let (x, w) = match align {
        TextAlign::Left => (left, right - left),
        TextAlign::Right => (left, right - left),
        TextAlign::Center => {
            let lost = lost_left.max(lost_right);
            (area.x + lost, area.w - 2.0 * lost)
        }
    };
    if w < (to - from) - 1.0 {
        return area;
    }
    Rect { x, w, ..area }
}

fn overlap(a: f32, a_len: f32, b: f32, b_len: f32) -> f32 {
    (a + a_len).min(b + b_len) - a.max(b)
}

fn contains_centre(a: Rect, b: Rect) -> bool {
    let (x, y) = b.center();
    a.contains(x, y)
}

/// What an item is for the items around it.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// Fills most of the canvas: nothing has to keep off it.
    Ground,
    /// Large, or against the bottom edge: it stays where it is.
    Wall,
    Free,
}

fn role(item: &Item, (w, h): (f32, f32)) -> Role {
    let area = item.old.w * item.old.h / (w * h);
    if item.text.is_some() {
        Role::Free
    } else if area >= 0.5 {
        Role::Ground
    } else if area > 0.15 || item.old.bottom() >= h - 1.0 {
        Role::Wall
    } else {
        Role::Free
    }
}

/// Items that move together: a label and its plate, the pieces of a row.
fn units(items: &[Item], roles: &[Role], canvas_h: f32) -> Vec<Vec<usize>> {
    let free: Vec<usize> = (0..items.len())
        .filter(|&i| roles[i] == Role::Free)
        .collect();
    let together = |a: &Item, b: &Item| {
        let (p, q) = (a.old, b.old);
        let across = overlap(p.x, p.w, q.x, q.w);
        let down = overlap(p.y, p.h, q.y, q.h);
        let shared = across.max(0.0) * down.max(0.0);
        let on_top = shared >= 0.5 * (p.w * p.h).min(q.w * q.h);
        let small = p.h.max(q.h) < 0.15 * canvas_h;
        let level = down >= 0.7 * p.h.min(q.h);
        let side_by_side = level && (small || (a.group.is_some() && a.group == b.group));
        on_top || side_by_side
    };
    let mut units: Vec<Vec<usize>> = Vec::new();
    for i in free {
        let (mut joined, rest): (Vec<_>, Vec<_>) = units
            .into_iter()
            .partition(|u| u.iter().any(|&j| together(&items[i], &items[j])));
        let mut unit: Vec<usize> = joined.drain(..).flatten().collect();
        unit.push(i);
        units = rest;
        units.push(unit);
    }
    units
}

/// The height each item takes with the texts at their present parts.
fn heights(items: &[Item], roles: &[Role], engine: &mut TextEngine) -> Vec<f32> {
    let grown: Vec<f32> = items
        .iter()
        .map(|i| match &i.text {
            Some(t) if t.changed || t.part < 1.0 => t.height(engine, i.now.w),
            _ => i.now.h,
        })
        .collect();
    (0..items.len())
        .map(|i| {
            if items[i].text.is_some() {
                return grown[i];
            }
            // A plate grows with the words on it; a panel or a picture does not.
            if roles[i] != Role::Free {
                return items[i].now.h;
            }
            let more = items
                .iter()
                .zip(&grown)
                .filter(|(t, _)| t.text.is_some() && contains_centre(items[i].old, t.old))
                .filter(|(t, _)| t.old.h <= items[i].old.h)
                .map(|(t, &h)| h - t.old.h)
                .fold(0.0, f32::max);
            items[i].now.h + more
        })
        .collect()
}

/// Moves what is under a grown text down. Returns where everything goes and
/// the units that run out of room, as indices into `units`.
fn solve(
    items: &[Item],
    roles: &[Role],
    units: &[Vec<usize>],
    heights: &[f32],
    (_, canvas_h): (f32, f32),
) -> (Vec<Rect>, Vec<usize>) {
    let old: Vec<Rect> = units
        .iter()
        .map(|u| {
            let all = u.iter().map(|&i| items[i].old);
            all.reduce(|a, b| a.union(&b)).unwrap_or_default()
        })
        .collect();
    let grow: Vec<f32> = units
        .iter()
        .zip(&old)
        .map(|(u, all)| {
            u.iter()
                .map(|&i| items[i].now.y + heights[i] - all.bottom())
                .fold(0.0, f32::max)
        })
        .collect();
    // Half the margin under the lowest thing is the least that is kept.
    let margin = old
        .iter()
        .map(|r| canvas_h - r.bottom())
        .fold(f32::MAX, f32::min)
        .clamp(0.0, 0.08 * canvas_h);
    let floor = canvas_h - 0.5 * margin;
    let across = |a: Rect, b: Rect| overlap(a.x, a.w, b.x, b.w) > 1.0;
    let keep = |gap: f32| gap.max(0.0).min((0.5 * gap).max(0.008 * canvas_h));

    let mut order: Vec<usize> = (0..units.len()).collect();
    order.sort_by(|&a, &b| old[a].y.total_cmp(&old[b].y));
    let mut shift = vec![0.0f32; units.len()];
    let mut short = Vec::new();
    for (at, &u) in order.iter().enumerate() {
        for &p in &order[..at] {
            // Piece by piece: a unit can reach lower than the piece that is
            // over another one.
            for &i in &units[p] {
                let above = items[i].old;
                let lower = items[i].now.y + heights[i];
                if shift[p] <= 0.0 && lower <= above.bottom() + 0.5 {
                    continue;
                }
                for &j in &units[u] {
                    let below = items[j].old;
                    // Only what was wholly above pushes.
                    let gap = below.y - above.bottom();
                    if gap > -0.25 * above.h.min(below.h) && across(above, below) {
                        let top = lower + shift[p] + keep(gap);
                        shift[u] = shift[u].max(top - below.y);
                    }
                }
            }
        }
        if shift[u] <= 0.5 && grow[u] <= 0.5 {
            continue;
        }
        let mut limit = floor;
        for (w, item) in items.iter().enumerate() {
            if roles[w] != Role::Wall || !across(item.old, old[u]) {
                continue;
            }
            if contains_centre(item.old, old[u]) {
                let pad = item.old.bottom() - old[u].bottom();
                limit = limit.min(item.old.bottom() - keep(pad));
            } else {
                let gap = item.old.y - old[u].bottom();
                if gap >= 0.0 {
                    limit = limit.min(item.old.y - keep(gap));
                }
            }
        }
        if old[u].bottom() + shift[u] + grow[u] > limit.max(old[u].bottom()) + 0.5 {
            short.push(u);
        }
    }

    let mut moved: Vec<Rect> = items
        .iter()
        .zip(heights)
        .map(|(i, &h)| Rect { h, ..i.now })
        .collect();
    for (u, unit) in units.iter().enumerate() {
        for &i in unit {
            moved[i].y += shift[u];
        }
    }
    (moved, short)
}

/// Chooses the sizes of the changed texts and where everything goes. Returns
/// the places and the texts that still have no room.
fn fit(
    items: &mut [Item],
    canvas: (f32, f32),
    engine: &mut TextEngine,
) -> (Vec<Rect>, Vec<LayerId>) {
    let roles: Vec<Role> = items.iter().map(|i| role(i, canvas)).collect();
    let units = units(items, &roles, canvas.1);

    // Words on a button or a card shrink further before the plate has to grow.
    let plated: Vec<bool> = items
        .iter()
        .enumerate()
        .map(|(t, text)| {
            items[..t].iter().zip(&roles).any(|(plate, &role)| {
                plate.text.is_none()
                    && role == Role::Free
                    && plate.old.h >= text.old.h
                    && contains_centre(plate.old, text.old)
            })
        })
        .collect();

    // A little smaller and still in its own box.
    let mut roomy = Vec::new();
    for (i, item) in items.iter_mut().enumerate() {
        let least = if plated[i] { SMALLEST } else { SLIGHTLY };
        let (width, room) = (item.now.w, item.old.h + 1.0);
        let Some(words) = item.text.as_mut().filter(|t| t.changed) else {
            continue;
        };
        while words.part > least && !fits(words, engine, width, room) {
            words.part = (words.part - STEP).max(least);
        }
        if !fits(words, engine, width, room) {
            words.part = 1.0;
            roomy.push(i);
        }
    }

    // The rest take more room, all shrinking by the same part until they do.
    let mut part = 1.0f32;
    let (mut moved, short) = loop {
        let mut tall = false;
        for &i in &roomy {
            let (width, room) = (items[i].now.w, items[i].old.h * TALLEST);
            if let Some(words) = items[i].text.as_mut() {
                words.part = part;
                // One long word can ask for more than the others do.
                while words.part > SMALLEST && !words.words_fit(engine, width) {
                    words.part = (words.part - STEP).max(SMALLEST);
                }
                tall |= !fits(words, engine, width, room + 1.0);
            }
        }
        keep_order(items);
        let heights = heights(items, &roles, engine);
        let (moved, short) = solve(items, &roles, &units, &heights, canvas);
        if (!tall && short.is_empty()) || part <= SMALLEST || roomy.is_empty() {
            break (moved, short);
        }
        part = (part - STEP).max(SMALLEST);
    };

    let mut crowded = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let Some(words) = item.text.as_ref().filter(|t| t.changed) else {
            continue;
        };
        let room = item.old.h * TALLEST + 1.0;
        let no_room = units
            .iter()
            .enumerate()
            .any(|(u, unit)| short.contains(&u) && unit.contains(&i));
        // What is pushed out of room was pushed by the texts that grew.
        let pushes = roomy.contains(&i) && !short.is_empty();
        if no_room || pushes || !fits(words, engine, item.now.w, room) {
            crowded.push(item.id);
        }
        moved[i].h = words.height(engine, item.now.w);
    }
    (moved, crowded)
}

fn fits(words: &Words, engine: &mut TextEngine, width: f32, room: f32) -> bool {
    words.height(engine, width) <= room && words.words_fit(engine, width)
}

/// A text that was bigger than another stays at least as big.
fn keep_order(items: &mut [Item]) {
    let mut sizes: Vec<(f32, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| item.text.as_ref().map(|t| (t.was_size, i)))
        .collect();
    sizes.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut cap = f32::MAX;
    let mut bigger: Vec<(f32, f32)> = Vec::new();
    for (was, i) in sizes {
        for &(size, now) in &bigger {
            if size > was * 1.05 && now < size * 0.999 {
                cap = cap.min(now);
            }
        }
        let Some(words) = items[i].text.as_mut() else {
            continue;
        };
        if words.size() > cap {
            let full = words.props.font_size * words.scale;
            words.part = (cap / full.max(1.0)).max(SMALLEST);
        }
        bigger.push((was, words.size()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(doc: &mut Document, y: f32, size: f32, words: &str) -> LayerId {
        let feed = doc.formats[0].id;
        let props = Props {
            text: words.into(),
            font_size: size,
            ..Props::default()
        };
        let area = Rect::new(80.0, y, 900.0, size * 1.2);
        doc.add_layer(LayerKind::Text, feed, area, props)
    }

    /// Every text `times` over, then given room.
    fn grown(doc: &Document, times: usize) -> (Document, Vec<(LayerId, Vec<FormatId>)>) {
        let mut after = doc.clone();
        for layer in &doc.layers {
            if layer.kind == LayerKind::Text {
                for format in &doc.formats {
                    let words = vec![layer.props(format.id).text; times].join(" ");
                    after.set_prop(layer.id, format.id, Scope::Format, Value::Text(words));
                }
            }
        }
        let short = make_room(doc, &mut after, &mut TextEngine::bundled_only());
        (after, short)
    }

    /// Where a text is and how big its letters are, in the first format.
    fn measured(doc: &Document, id: LayerId) -> (Rect, f32) {
        let layer = doc.layer(id).unwrap();
        let feed = doc.formats[0].id;
        let (props, at) = (layer.props(feed), &layer.placements[&feed]);
        let size = props.font_size * at.scale;
        let mut area = at.rect;
        area.h = TextEngine::bundled_only().height(&props, size, area.w);
        (area, size)
    }

    #[test]
    fn longer_texts_push_what_is_under_them_and_keep_their_order() {
        let mut doc = Document::new_social();
        let title = text(&mut doc, 200.0, 90.0, "Summer sale");
        let line = text(&mut doc, 360.0, 50.0, "Everything for the garden");
        let small = text(&mut doc, 460.0, 32.0, "Until Sunday in all our shops");
        for times in [2, 4, 8] {
            let (after, _) = grown(&doc, times);
            let [a, b, c] = [title, line, small].map(|id| measured(&after, id));
            assert!(a.0.bottom() <= b.0.y + 0.5, "{times}: {a:?} {b:?}");
            assert!(b.0.bottom() <= c.0.y + 0.5, "{times}: {b:?} {c:?}");
            assert!(a.1 >= b.1 && b.1 >= c.1, "{times}: {} {} {}", a.1, b.1, c.1);
        }
    }

    #[test]
    fn a_button_keeps_its_size_when_smaller_words_fit_it() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let pill = Rect::new(300.0, 900.0, 480.0, 100.0);
        let button = doc.add_layer(LayerKind::Rect, feed, pill, Props::default());
        let label = doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(330.0, 928.0, 420.0, 44.0),
            Props {
                text: "Get your tickets here".into(),
                font_size: 36.0,
                align: TextAlign::Center,
                ..Props::default()
            },
        );
        let mut after = doc.clone();
        let words = Value::Text("Garanta já os seus ingressos".into());
        after.set_prop(label, feed, Scope::Format, words);
        let short = make_room(&doc, &mut after, &mut TextEngine::bundled_only());
        assert_eq!(short, []);
        assert_eq!(after.layer(button).unwrap().placements[&feed].rect, pill);
        let (area, size) = measured(&after, label);
        assert!(size < 36.0 && area.h < 60.0, "{size} {area:?}");
    }
}
