//! Auto layout: a group whose members stack in a row or a column, spaced and
//! padded, and stack again when a text grows or a member changes size.
//!
//! The rectangles in the placements stay the truth. They are worked out again
//! only when what goes into them changes (sizes, words, settings), so that
//! moving things never undoes itself; a member dragged along the stack takes
//! its new place when it is let go (`Document::settle_auto_layout`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::adapt::with_text;
use crate::geom::Rect;
use crate::groups::GroupId;
use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
use crate::props::{Props, TextAlign};
use crate::runs;
use crate::text::TextEngine;
use tandem_i18n::tr;

/// Which way the members follow each other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Direction {
    Row,
    #[default]
    Column,
}

/// Where members sit across the stack, and which edge of the whole stays put
/// when it grows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum StackAlign {
    Start,
    #[default]
    Center,
    End,
}

/// How a group is stacked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Stack {
    pub direction: Direction,
    /// Space between one member and the next.
    pub gap: f32,
    /// Space left and right between the members and the background.
    pub pad_x: f32,
    /// Space above and below them.
    pub pad_y: f32,
    pub align: StackAlign,
    /// Texts take the width of their words, breaking lines only where typed.
    pub hug: bool,
}

/// The auto layout of a group. Lengths are design units: each format
/// multiplies them by the scale of its members.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoLayout {
    pub stack: Stack,
    /// The member at the bottom is a background, sized round the others.
    #[serde(default)]
    pub framed: bool,
    /// Formats spaced their own way.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub own: BTreeMap<FormatId, Stack>,
}

impl AutoLayout {
    pub fn stack_in(&self, format: FormatId) -> Stack {
        *self.own.get(&format).unwrap_or(&self.stack)
    }
}

const MAX_LENGTH: f32 = 4000.0;

impl Stack {
    fn scaled(self, by: f32) -> Stack {
        Stack {
            gap: self.gap * by,
            pad_x: self.pad_x * by,
            pad_y: self.pad_y * by,
            ..self
        }
    }

    fn checked(self) -> Stack {
        let fit = |v: f32, low: f32| {
            if v.is_finite() {
                v.clamp(low, MAX_LENGTH)
            } else {
                0.0
            }
        };
        Stack {
            gap: fit(self.gap, -MAX_LENGTH),
            pad_x: fit(self.pad_x, 0.0),
            pad_y: fit(self.pad_y, 0.0),
            ..self
        }
    }

    /// Whether two stacks would arrange the same members visibly differently.
    fn differs(self, other: Stack) -> bool {
        let far = |a: f32, b: f32| (a - b).abs() > 2.0;
        self.direction != other.direction
            || self.align != other.align
            || self.hug != other.hug
            || far(self.gap, other.gap)
            || far(self.pad_x, other.pad_x)
            || far(self.pad_y, other.pad_y)
    }

    /// Takes over what changed from `old` to `new`, keeping the rest.
    fn take(&mut self, old: Stack, new: Stack) {
        let changed = |a: f32, b: f32| (a - b).abs() > 0.01;
        if new.direction != old.direction {
            self.direction = new.direction;
        }
        if changed(new.gap, old.gap) {
            self.gap = new.gap;
        }
        if changed(new.pad_x, old.pad_x) {
            self.pad_x = new.pad_x;
        }
        if changed(new.pad_y, old.pad_y) {
            self.pad_y = new.pad_y;
        }
        if new.align != old.align {
            self.align = new.align;
        }
        if new.hug != old.hug {
            self.hug = new.hug;
        }
    }
}

/// One thing in a stack: a layer, or a whole group inside the group.
struct Unit {
    layers: Vec<LayerId>,
    inner: Option<GroupId>,
    rect: Rect,
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let right = (a.x + a.w).max(b.x + b.w);
    let bottom = (a.y + a.h).max(b.y + b.h);
    Rect::new(x, y, right - x, bottom - y)
}

/// The members of a group that show in `format`, bottom to top.
fn units(doc: &Document, group: GroupId, format: FormatId) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    for id in doc.group_members(group) {
        let Some(layer) = doc.layer(id) else {
            continue;
        };
        let Some(placement) = layer.placements.get(&format) else {
            continue;
        };
        if !layer.props(format).visible {
            continue;
        }
        let chain = doc.group_chain(layer.group);
        let inner = chain
            .iter()
            .position(|&g| g == group)
            .and_then(|at| chain.get(at + 1).copied());
        match units
            .iter_mut()
            .find(|u| inner.is_some() && u.inner == inner)
        {
            Some(unit) => {
                unit.layers.push(id);
                unit.rect = union(unit.rect, placement.rect);
            }
            None => units.push(Unit {
                layers: vec![id],
                inner,
                rect: placement.rect,
            }),
        }
    }
    units
}

fn centre(r: Rect, axis: Direction) -> f32 {
    match axis {
        Direction::Row => r.x + r.w / 2.0,
        Direction::Column => r.y + r.h / 2.0,
    }
}

/// Which way units are spread now.
fn spread(units: &[Unit]) -> Direction {
    let range = |axis| {
        let centres = units.iter().map(|u| centre(u.rect, axis));
        let low = centres.clone().fold(f32::MAX, f32::min);
        centres.fold(f32::MIN, f32::max) - low
    };
    if range(Direction::Row) > range(Direction::Column) {
        Direction::Row
    } else {
        Direction::Column
    }
}

fn scale_of(doc: &Document, units: &[Unit], format: FormatId) -> f32 {
    units
        .first()
        .and_then(|u| doc.layer(*u.layers.first()?))
        .and_then(|l| l.placements.get(&format))
        .map(|p| p.scale)
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(1.0)
}

/// The width of the longest line of a text as typed.
fn words_width(text: &mut TextEngine, props: &Props, size: f32) -> f32 {
    let mut from = 0;
    let mut widest = 0.0_f32;
    for line in props.text.split('\n') {
        let letters = line.chars().count();
        let mut alone = props.clone();
        alone.text = line.to_string();
        alone.runs = runs::slice(&props.runs, from, letters);
        from += letters + 1;
        let wide: f32 = text.glyphs(&alone, size).iter().map(|g| g.0).sum();
        widest = widest.max(wide);
    }
    widest
}

/// The room a unit takes. A plain text is measured; anything else keeps its
/// box. With `hug`, a text is as wide as its words, up to that width.
fn size_of(doc: &Document, unit: &Unit, format: FormatId, hug: Option<f32>) -> (f32, f32) {
    let kept = (unit.rect.w, unit.rect.h);
    let [id] = unit.layers[..] else {
        return kept;
    };
    let Some(layer) = doc.layer(id) else {
        return kept;
    };
    let props = layer.props(format);
    let plain = layer.kind == LayerKind::Text && !props.is_on_path() && !props.is_in_area();
    let Some(placement) = layer.placements.get(&format).filter(|_| plain) else {
        return kept;
    };
    let size = props.font_size * placement.scale;
    with_text(|text| {
        let mut width = placement.rect.w;
        if let Some(most) = hug {
            let unbroken = text.height(&props, size, MAX_LENGTH * 4.0);
            width = words_width(text, &props, size) + 1.0 + size * 0.02;
            // Indents and the like take room the letters do not show.
            for _ in 0..12 {
                if text.height(&props, size, width) <= unbroken + 0.5 {
                    break;
                }
                width += size * 0.5;
            }
            width = width.min(most);
        }
        let mut height = text.height(&props, size, width);
        // Lines that sit lower in their box keep the box.
        if props.seat() > 0.0 {
            height = height.max(placement.rect.h);
        }
        (width, height)
    })
}

/// The part of a unit's box its words fill: a text box may be far wider.
fn words_box(doc: &Document, unit: &Unit, format: FormatId) -> Rect {
    let (width, height) = size_of(doc, unit, format, Some(MAX_LENGTH * 4.0));
    let aside = match doc.layer(unit.layers[0]).map(|l| l.props(format).align) {
        Some(TextAlign::Center) => 0.5,
        Some(TextAlign::Right) => 1.0,
        _ => 0.0,
    };
    let x = unit.rect.x + (unit.rect.w - width) * aside;
    Rect::new(x, unit.rect.y, width, height)
}

/// Where the whole stack is: its background, or all of its members.
fn frame_of(doc: &Document, group: GroupId, format: FormatId) -> Option<Rect> {
    let framed = doc.group(group)?.auto.as_ref()?.framed;
    let units = units(doc, group, format);
    match &units[..] {
        [back, _, ..] if framed => Some(back.rect),
        units => units.iter().map(|u| u.rect).reduce(union),
    }
}

/// What the members of a stack fill as they lie, texts counted by their words
/// rather than their boxes; or the background, where there is one. Turning auto
/// layout on holds the stack there.
fn seen(doc: &Document, group: GroupId, format: FormatId) -> Option<Rect> {
    let auto = doc.group(group)?.auto.as_ref()?;
    let hug = auto.stack_in(format).hug;
    let units = units(doc, group, format);
    match &units[..] {
        [back, _, ..] if auto.framed => Some(back.rect),
        units => units
            .iter()
            .map(|u| lies(doc, u, format, hug))
            .reduce(union),
    }
}

/// Where a unit's content is.
fn lies(doc: &Document, unit: &Unit, format: FormatId, hug: bool) -> Rect {
    if hug {
        return words_box(doc, unit, format);
    }
    let height = size_of(doc, unit, format, None).1;
    Rect::new(unit.rect.x, unit.rect.y, unit.rect.w, height)
}

/// Stacks one group in one format, keeping the order the members have along
/// `axis`. The whole stays where `anchor` was, or else where it is.
fn restack(
    doc: &mut Document,
    group: GroupId,
    format: FormatId,
    axis: Option<Direction>,
    anchor: Option<Rect>,
) {
    let Some(auto) = doc.group(group).and_then(|g| g.auto.as_deref()) else {
        return;
    };
    let (framed, stack) = (auto.framed, auto.stack_in(format));
    let mut units = units(doc, group, format);
    let back = (framed && units.len() > 1).then(|| units.remove(0));
    if units.is_empty() {
        return;
    }
    let stack = stack.scaled(scale_of(doc, &units, format));
    let (pad_x, pad_y) = match back {
        Some(_) => (stack.pad_x, stack.pad_y),
        None => (0.0, 0.0),
    };
    // Words that outgrow the format break instead of running off it.
    let across = doc.format(format).map_or(MAX_LENGTH, |f| f.size().0);
    let most = (across * 0.9 - 2.0 * pad_x).max(across * 0.2);
    let axis = axis.unwrap_or_else(|| spread(&units));
    units.sort_by(|a, b| centre(a.rect, axis).total_cmp(&centre(b.rect, axis)));
    let sizes: Vec<(f32, f32)> = units
        .iter()
        .map(|u| size_of(doc, u, format, stack.hug.then_some(most)))
        .collect();
    let row = stack.direction == Direction::Row;
    let along = |s: &(f32, f32)| if row { s.0 } else { s.1 };
    let across = |s: &(f32, f32)| if row { s.1 } else { s.0 };
    let gaps = stack.gap * (sizes.len() - 1) as f32;
    let main = (sizes.iter().map(along).sum::<f32>() + gaps).max(1.0);
    let cross = sizes.iter().map(across).fold(1.0, f32::max);
    let (w, h) = if row { (main, cross) } else { (cross, main) };
    let (w, h) = (w + 2.0 * pad_x, h + 2.0 * pad_y);
    let old = anchor.unwrap_or_else(|| match &back {
        Some(back) => back.rect,
        None => units.iter().map(|u| u.rect).reduce(union).unwrap(),
    });
    let share = match stack.align {
        StackAlign::Start => 0.0,
        StackAlign::Center => 0.5,
        StackAlign::End => 1.0,
    };
    let mut frame = Rect::new(
        old.x + (old.w - w) * share,
        old.y + (old.h - h) * share,
        w,
        h,
    );
    // Growing does not push what was on the canvas off it.
    if let Some((wide, high)) = doc.format(format).map(|f| f.size()) {
        let keep = |at: f32, size: f32, was: f32, had: f32, room: f32| {
            if was >= 0.0 && was + had <= room && size <= room {
                at.clamp(0.0, room - size)
            } else {
                at
            }
        };
        frame.x = keep(frame.x, frame.w, old.x, old.w, wide);
        frame.y = keep(frame.y, frame.h, old.y, old.h, high);
    }
    let mut next = 0.0;
    for (unit, size) in units.iter().zip(&sizes) {
        let aside = (cross - across(size)) * share;
        let (dx, dy) = if row { (next, aside) } else { (aside, next) };
        let (x, y) = (frame.x + pad_x + dx, frame.y + pad_y + dy);
        next += along(size) + stack.gap;
        let alone = unit.layers.len() == 1;
        for &id in &unit.layers {
            if let Some(p) = doc
                .layer_mut(id)
                .and_then(|l| l.placements.get_mut(&format))
            {
                p.rect = if alone {
                    Rect::new(x, y, size.0, size.1)
                } else {
                    p.rect.translated(x - unit.rect.x, y - unit.rect.y)
                };
            }
        }
    }
    if let Some(back) = back {
        for id in back.layers {
            if let Some(p) = doc
                .layer_mut(id)
                .and_then(|l| l.placements.get_mut(&format))
            {
                p.rect = frame;
            }
        }
    }
}

/// The groups with auto layout, inner ones first.
fn stacked(doc: &Document) -> Vec<GroupId> {
    let mut groups: Vec<GroupId> = doc
        .groups
        .iter()
        .filter(|g| g.auto.is_some())
        .map(|g| g.id)
        .collect();
    groups.sort_by_key(|&g| std::cmp::Reverse(doc.group_chain(Some(g)).len()));
    groups
}

/// What goes into the stacks, to tell what changed.
pub(crate) type Watch =
    BTreeMap<(GroupId, FormatId), (Stack, Vec<(LayerId, f32, f32, f32, Props)>)>;

pub(crate) fn watch(doc: &Document) -> Watch {
    let mut watch = Watch::new();
    for group in stacked(doc) {
        let Some(auto) = doc.group(group).and_then(|g| g.auto.as_deref()) else {
            continue;
        };
        for format in &doc.formats {
            let members = units(doc, group, format.id)
                .iter()
                .flat_map(|u| u.layers.clone())
                .filter_map(|id| {
                    let layer = doc.layer(id)?;
                    let p = layer.placements.get(&format.id)?;
                    Some((id, p.rect.w, p.rect.h, p.scale, layer.props(format.id)))
                })
                .collect();
            watch.insert((group, format.id), (auto.stack_in(format.id), members));
        }
    }
    watch
}

/// Stacks again what changed since `before` was watched.
pub(crate) fn refresh(doc: &mut Document, before: &Watch) {
    let now = watch(doc);
    let formats: Vec<FormatId> = doc.formats.iter().map(|f| f.id).collect();
    for group in stacked(doc) {
        for &format in &formats {
            let was = before.get(&(group, format));
            if was != now.get(&(group, format)) {
                let axis = was.map(|(stack, _)| stack.direction);
                let anchor = was.is_none().then(|| seen(doc, group, format)).flatten();
                restack(doc, group, format, axis, anchor);
            }
        }
    }
}

/// Stacks every group of one format again.
pub(crate) fn restack_format(doc: &mut Document, format: FormatId) {
    for group in stacked(doc) {
        restack(doc, group, format, None, None);
    }
}

impl Document {
    /// Puts a rounded shape behind a text, round its words in every format,
    /// in the colour that sets them off. Makes a label into a button.
    pub fn add_backing(&mut self, text: LayerId, format: FormatId) -> Result<LayerId, String> {
        let missing = || tr("Select the layers to group first.").to_string();
        let layer = self.layer(text).filter(|l| l.kind == LayerKind::Text);
        let layer = layer.cloned().ok_or_else(missing)?;
        let rounds: Vec<(FormatId, Rect, f32)> = layer
            .placements
            .iter()
            .map(|(&format, p)| {
                let props = layer.props(format);
                let size = props.font_size * p.scale;
                let (width, lines) = with_text(|t| {
                    let width = words_width(t, &props, size).min(p.rect.w);
                    (width, t.seated(&props, size, p.rect))
                });
                let aside = match props.align {
                    TextAlign::Left => 0.0,
                    TextAlign::Center => 0.5,
                    TextAlign::Right => 1.0,
                };
                let x = p.rect.x + (p.rect.w - width) * aside;
                let round = Rect::new(
                    x - size * 0.7,
                    lines.y - size * 0.35,
                    width + size * 1.4,
                    lines.h + size * 0.7,
                );
                (format, round, p.scale)
            })
            .collect();
        let (_, rect, scale) = *rounds
            .iter()
            .find(|(f, ..)| *f == format)
            .ok_or_else(missing)?;
        let [r, g, b, _] = layer.props(format).fill;
        let light = u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b) > 1400;
        let props = Props {
            fill: if light {
                [34, 34, 34, 255]
            } else {
                [235, 235, 235, 255]
            },
            corner_radius: rect.h / scale.max(0.01) / 2.0,
            ..Props::default()
        };
        let back = self.add_layer_here(LayerKind::Rect, format, rect, props);
        let at = self.layer_index(back).ok_or_else(missing)?;
        let mut made = self.layers.remove(at);
        made.name = tr("Button").into();
        made.group = layer.group;
        for (format, round, scale) in rounds {
            if let Some(p) = made.placements.get_mut(&format) {
                (p.rect, p.scale) = (round, scale);
            }
        }
        let under = self.layer_index(text).ok_or_else(missing)?;
        self.layers.insert(under, made);
        Ok(back)
    }

    /// The auto layout of a group as it is in `format`, lengths in its pixels,
    /// and whether it has a background.
    pub fn auto_layout_in(&self, group: GroupId, format: FormatId) -> Option<(Stack, bool)> {
        let auto = self.group(group)?.auto.as_deref()?;
        let mut units = units(self, group, format);
        if auto.framed && units.len() > 1 {
            units.remove(0);
        }
        let scale = scale_of(self, &units, format);
        Some((auto.stack_in(format).scaled(scale), auto.framed))
    }

    /// Puts members that were moved back in line: the order along the stack is
    /// the one they were left in, and the whole stays where it was in `before`.
    /// Moving every member, or the background, moves the whole.
    pub fn settle_auto_layout(&mut self, before: &Document, moved: &[LayerId]) {
        let around: Vec<GroupId> = moved.iter().flat_map(|&id| self.group_path(id)).collect();
        let formats: Vec<FormatId> = self.formats.iter().map(|f| f.id).collect();
        for group in stacked(self) {
            if around.contains(&group) {
                let members = self.group_members(group);
                let framed = self.group(group).and_then(|g| g.auto.as_deref());
                let whole = members.iter().all(|id| moved.contains(id))
                    || framed.is_some_and(|a| a.framed)
                        && members.first().is_some_and(|id| moved.contains(id));
                for &format in &formats {
                    let anchor = (!whole).then(|| frame_of(before, group, format)).flatten();
                    restack(self, group, format, None, anchor);
                }
            }
        }
    }

    /// The stack a group looks like it already has, in pixels of `format`, and
    /// whether its bottom member is a background.
    pub fn suggest_stack(&self, group: GroupId, format: FormatId) -> Option<(Stack, bool)> {
        let mut units = units(self, group, format);
        if units.is_empty() {
            return None;
        }
        // A shape at the bottom that reaches round the middles of the rest.
        let framed = units.len() > 1 && {
            let back = &units[0];
            let shape = back.inner.is_none()
                && self
                    .layer(back.layers[0])
                    .is_some_and(|l| !matches!(l.kind, LayerKind::Text | LayerKind::Adjustment));
            let r = back.rect;
            shape
                && units[1..].iter().all(|u| {
                    let (x, y) = words_box(self, u, format).center();
                    x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h
                })
        };
        let back = framed.then(|| units.remove(0).rect);
        let direction = spread(&units);
        let texts = units.iter().filter(|u| {
            let text = |id: &LayerId| self.layer(*id).is_some_and(|l| l.kind == LayerKind::Text);
            u.layers.iter().any(text)
        });
        // A label on a button, or tags in a line, are as wide as their words.
        let hug = direction == Direction::Row || (framed && texts.count() == 1 && units.len() <= 2);
        // Boxes may be wider or taller than what shows, and the stack goes by
        // the words.
        for unit in &mut units {
            unit.rect = lies(self, unit, format, hug);
        }
        units.sort_by(|a, b| centre(a.rect, direction).total_cmp(&centre(b.rect, direction)));
        let row = direction == Direction::Row;
        let mut gaps: Vec<f32> = units
            .windows(2)
            .map(|pair| {
                let (a, b) = (pair[0].rect, pair[1].rect);
                if row {
                    b.x - a.x - a.w
                } else {
                    b.y - a.y - a.h
                }
            })
            .collect();
        gaps.sort_by(f32::total_cmp);
        let gap = gaps
            .get(gaps.len() / 2)
            .map_or(16.0, |g| g.max(0.0).round());
        let content = units.iter().map(|u| u.rect).reduce(union)?;
        let (pad_x, pad_y) = back.map_or((0.0, 0.0), |b| {
            let x = (content.x - b.x).min(b.x + b.w - content.x - content.w);
            let y = (content.y - b.y).min(b.y + b.h - content.y - content.h);
            (x.max(0.0).round(), y.max(0.0).round())
        });
        // The edge the members share most closely.
        let off = |share: f32| {
            let edge = |r: Rect| {
                if row {
                    r.y + r.h * share
                } else {
                    r.x + r.w * share
                }
            };
            let low = units.iter().map(|u| edge(u.rect)).fold(f32::MAX, f32::min);
            units.iter().map(|u| edge(u.rect)).fold(f32::MIN, f32::max) - low
        };
        let align = if off(0.5) <= off(0.0).min(off(1.0)) + 1.0 {
            StackAlign::Center
        } else if off(0.0) <= off(1.0) {
            StackAlign::Start
        } else {
            StackAlign::End
        };
        let stack = Stack {
            direction,
            gap,
            pad_x,
            pad_y,
            align,
            hug,
        };
        Some((stack, framed))
    }

    /// Gives a group auto layout, changes it, or takes it away. Lengths are in
    /// pixels of `format`.
    pub(crate) fn set_auto_layout(
        &mut self,
        group: GroupId,
        stack: Option<Stack>,
        format: FormatId,
        scope: Scope,
    ) -> Result<(), String> {
        let missing = || tr("There is no group to lay out.").to_string();
        self.group(group).ok_or_else(missing)?;
        let framed = match self.group(group).and_then(|g| g.auto.as_deref()) {
            Some(auto) => auto.framed,
            None => self.suggest_stack(group, format).is_some_and(|s| s.1),
        };
        let mine = units(self, group, format);
        let first = usize::from(framed && mine.len() > 1);
        let scale = scale_of(self, &mine[first..], format);
        // Turned on as the members lie: each other format keeps its own
        // arrangement and spacing too.
        let mut own = BTreeMap::new();
        let new = self.group(group).is_some_and(|g| g.auto.is_none());
        if let Some(asked) = stack
            && new
            && scope == Scope::All
            && self
                .suggest_stack(group, format)
                .is_some_and(|(found, _)| !found.differs(asked))
        {
            let shared = asked.scaled(1.0 / scale);
            for other in self.formats.iter().map(|f| f.id).filter(|&f| f != format) {
                let Some((found, back)) = self.suggest_stack(group, other) else {
                    continue;
                };
                let k = scale_of(self, &units(self, group, other)[first..], other);
                let found = found.scaled(1.0 / k);
                if back == framed && found.differs(shared) {
                    own.insert(other, found);
                }
            }
        }
        let stack = stack.map(|s| s.checked().scaled(1.0 / scale));
        let group = self.groups.iter_mut().find(|g| g.id == group);
        let group = group.ok_or_else(missing)?;
        let Some(stack) = stack else {
            group.auto = None;
            return Ok(());
        };
        match &mut group.auto {
            Some(auto) if scope == Scope::Format => {
                auto.own.insert(format, stack);
            }
            Some(auto) => {
                // What was changed reaches every format; the rest of a format's
                // own arrangement stays.
                let old = auto.stack_in(format);
                auto.stack.take(old, stack);
                let shared = auto.stack;
                for theirs in auto.own.values_mut() {
                    theirs.take(old, stack);
                }
                auto.own.retain(|_, theirs| *theirs != shared);
            }
            None => {
                group.auto = Some(Box::new(AutoLayout { stack, framed, own }));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::props::Value;

    fn run(doc: &mut Document, format: FormatId, scope: Scope, command: Command) -> Vec<u64> {
        let target = Target { format, scope };
        command.apply(doc, target).unwrap()
    }

    fn rect(doc: &Document, id: LayerId, format: FormatId) -> Rect {
        doc.layer(id).unwrap().placements[&format].rect
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.6
    }

    /// A label on a background, as a button.
    fn button() -> (Document, FormatId, FormatId, GroupId, LayerId, LayerId) {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let back = doc.add_layer_here(
            LayerKind::Rect,
            feed,
            Rect::new(340.0, 600.0, 400.0, 120.0),
            Props::default(),
        );
        let label = Props {
            text: "Buy".into(),
            font_size: 48.0,
            ..Props::default()
        };
        let words = doc.add_layer_here(
            LayerKind::Text,
            feed,
            Rect::new(440.0, 630.0, 200.0, 60.0),
            label,
        );
        let group = doc.group_layers(&[back, words]).unwrap();
        (doc, feed, story, group, back, words)
    }

    #[test]
    fn a_button_grows_with_its_words_and_stays_centred() {
        let (mut doc, feed, story, group, back, words) = button();
        let (mut stack, framed) = doc.suggest_stack(group, feed).unwrap();
        assert!(framed && stack.hug);
        assert_eq!(stack.align, StackAlign::Center);
        (stack.pad_x, stack.pad_y) = (40.0, 20.0);
        let command = Command::SetAutoLayout {
            group,
            layout: Some(stack),
        };
        run(&mut doc, feed, Scope::All, command);
        let middle = |doc: &Document, f| rect(doc, back, f).center();
        let before: Vec<_> = [feed, story]
            .map(|f| (middle(&doc, f), rect(&doc, back, f).w))
            .into_iter()
            .collect();
        let value = Value::Text("Buy the whole collection".into());
        run(
            &mut doc,
            feed,
            Scope::All,
            Command::Set { id: words, value },
        );
        for (i, format) in [feed, story].into_iter().enumerate() {
            let (frame, inside) = (rect(&doc, back, format), rect(&doc, words, format));
            let scale = doc.layer(words).unwrap().placements[&format].scale;
            assert!(frame.w > before[i].1 + 100.0, "{frame:?}");
            assert!(
                close(inside.x - frame.x, 40.0 * scale),
                "{frame:?} {inside:?}"
            );
            assert!(close(frame.w - inside.w, 80.0 * scale));
            assert!(close(frame.h - inside.h, 40.0 * scale));
            assert!(close(frame.center().0, before[i].0.0));
            assert!(close(frame.center().1, before[i].0.1));
        }

        // Saving, opening and unrelated edits move nothing.
        let was = [rect(&doc, back, feed), rect(&doc, words, story)];
        let saved = serde_json::to_string(&doc).unwrap();
        let mut opened: Document = serde_json::from_str(&saved).unwrap();
        let value = Value::Fill([1, 2, 3, 255]);
        run(
            &mut opened,
            feed,
            Scope::All,
            Command::Set { id: back, value },
        );
        let now = [rect(&opened, back, feed), rect(&opened, words, story)];
        for (a, b) in was.iter().zip(now) {
            assert!(close(a.x, b.x) && close(a.y, b.y) && close(a.w, b.w) && close(a.h, b.h));
        }

        // A new format gets the button, padded to its own size.
        let new = Command::AddFormat {
            name: "Square".into(),
            width: 1080,
            height: 1080,
        };
        let square = run(&mut doc, feed, Scope::All, new)[0];
        let (frame, inside) = (rect(&doc, back, square), rect(&doc, words, square));
        let scale = doc.layer(words).unwrap().placements[&square].scale;
        assert!(
            close(frame.w - inside.w, 80.0 * scale),
            "{frame:?} {inside:?}"
        );
    }

    #[test]
    fn a_label_gets_a_button_with_room_on_every_side() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let props = Props {
            text: "Shop now".into(),
            font_size: 48.0,
            ..Props::default()
        };
        let box_wider_than_words = Rect::new(140.0, 600.0, 800.0, 60.0);
        let words = doc.add_layer_here(LayerKind::Text, feed, box_wider_than_words, props);
        let back = doc.add_backing(words, feed).unwrap();
        let group = doc.group_layers(&[back, words]).unwrap();
        assert_eq!(doc.group_members(group), [back, words]);
        let (stack, framed) = doc.suggest_stack(group, feed).unwrap();
        assert!(framed && stack.hug);
        // Seven tenths of the size at the sides, a little over a third above.
        assert!((stack.pad_x - 33.6).abs() < 2.0, "{stack:?}");
        assert!((stack.pad_y - 16.8).abs() < 1.0, "{stack:?}");
        let on = Command::SetAutoLayout {
            group,
            layout: Some(stack),
        };
        run(&mut doc, feed, Scope::All, on);
        for format in [feed, story] {
            let (frame, inside) = (rect(&doc, back, format), rect(&doc, words, format));
            assert!(
                frame.w < 500.0 && inside.x > frame.x + 20.0,
                "{frame:?} {inside:?}"
            );
            assert!(close(frame.center().0, inside.center().0));
        }
    }

    #[test]
    fn words_too_long_for_the_format_break_inside_the_button() {
        let (mut doc, feed, story, group, back, words) = button();
        let (stack, _) = doc.suggest_stack(group, feed).unwrap();
        let on = Command::SetAutoLayout {
            group,
            layout: Some(stack),
        };
        run(&mut doc, feed, Scope::All, on);
        let low = rect(&doc, back, feed).h;
        // Near the left edge: growing from the middle would leave the canvas.
        for id in [back, words] {
            let left = Command::Translate {
                id,
                dx: -300.0,
                dy: 0.0,
            };
            run(&mut doc, feed, Scope::All, left);
        }
        let value = Value::Text("Shop the whole winter collection ".repeat(3));
        run(
            &mut doc,
            feed,
            Scope::All,
            Command::Set { id: words, value },
        );
        for format in [feed, story] {
            let (frame, width) = (
                rect(&doc, back, format),
                doc.format(format).unwrap().size().0,
            );
            assert!(frame.x >= 0.0 && frame.x + frame.w <= width, "{frame:?}");
        }
        assert!(rect(&doc, back, feed).h > low * 1.5);
    }

    #[test]
    fn turning_it_on_leaves_every_format_as_it_lay() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        // Two texts in boxes much taller than their words, one above the other
        // in the feed and side by side in the story.
        let ids: Vec<LayerId> = [("Big sale", 80.0), ("This week only", 420.0)]
            .map(|(words, y)| {
                let props = Props {
                    text: words.into(),
                    font_size: 60.0,
                    ..Props::default()
                };
                let rect = Rect::new(100.0, y, 500.0, 300.0);
                doc.add_layer_here(LayerKind::Text, feed, rect, props)
            })
            .into();
        for (&id, x) in ids.iter().zip([40.0, 600.0]) {
            doc.set_rect(id, story, Scope::Format, Rect::new(x, 500.0, 440.0, 200.0));
        }
        let before: Vec<_> = [feed, story]
            .map(|f| ids.iter().map(|&id| rect(&doc, id, f)).collect::<Vec<_>>())
            .into();
        let group = doc.group_layers(&ids).unwrap();
        let (stack, _) = doc.suggest_stack(group, feed).unwrap();
        let on = Command::SetAutoLayout {
            group,
            layout: Some(stack),
        };
        run(&mut doc, feed, Scope::All, on);
        let still = |doc: &Document| {
            for (f, was) in [feed, story].into_iter().zip(&before) {
                for (&id, was) in ids.iter().zip(was) {
                    let now = rect(doc, id, f);
                    assert!(
                        close(now.x, was.x) && close(now.y, was.y),
                        "{was:?} {now:?}"
                    );
                }
            }
        };
        still(&doc);
        let auto = doc.group(group).unwrap().auto.clone().unwrap();
        assert_eq!(auto.stack_in(story).direction, Direction::Row);

        // A change of spacing reaches the story, which stays a row.
        let wider = Command::SetAutoLayout {
            group,
            layout: Some(Stack { gap: 40.0, ..stack }),
        };
        run(&mut doc, feed, Scope::All, wider);
        let auto = doc.group(group).unwrap().auto.clone().unwrap();
        assert_eq!(auto.stack_in(story).direction, Direction::Row);
        assert_eq!(auto.stack_in(story).gap, auto.stack.gap);
    }

    #[test]
    fn a_column_keeps_its_gap_and_takes_a_dragged_member() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let ids: Vec<LayerId> = [(100.0, 50.0), (170.0, 80.0), (290.0, 60.0)]
            .map(|(y, h)| {
                doc.add_layer_here(
                    LayerKind::Rect,
                    feed,
                    Rect::new(100.0, y, 300.0, h),
                    Props::default(),
                )
            })
            .into();
        let group = doc.group_layers(&ids).unwrap();
        let (stack, framed) = doc.suggest_stack(group, feed).unwrap();
        assert!(!framed && !stack.hug);
        assert_eq!((stack.direction, stack.gap), (Direction::Column, 40.0));
        let set = |gap| Command::SetAutoLayout {
            group,
            layout: Some(Stack { gap, ..stack }),
        };
        run(&mut doc, feed, Scope::All, set(10.0));
        let tops = |doc: &Document, f| ids.iter().map(|&id| rect(doc, id, f).y).collect::<Vec<_>>();
        let feed_tops = tops(&doc, feed);
        assert!(close(feed_tops[1], feed_tops[0] + 60.0));
        assert!(close(feed_tops[2], feed_tops[1] + 90.0));

        // The story spaced its own way; the feed stays.
        run(&mut doc, story, Scope::Format, set(100.0));
        assert_eq!(tops(&doc, feed), feed_tops);
        let s = tops(&doc, story);
        let scale = doc.layer(ids[0]).unwrap().placements[&story].scale;
        let height = rect(&doc, ids[0], story).h;
        assert!(close(s[1] - s[0], height + 100.0 * scale), "{s:?}");

        // Moving a member does not undo itself; letting go puts it in line.
        let drag = Command::Translate {
            id: ids[0],
            dx: 30.0,
            dy: 400.0,
        };
        let before = doc.clone();
        run(&mut doc, feed, Scope::Format, drag);
        assert!(rect(&doc, ids[0], feed).x > 120.0);
        doc.settle_auto_layout(&before, &ids[..1]);
        let after = tops(&doc, feed);
        assert!(after[1] < after[2] && after[2] < after[0], "{after:?}");
        assert!(close(rect(&doc, ids[0], feed).x, 100.0));

        // Hiding one closes the gap it leaves.
        let hide = Command::Set {
            id: ids[2],
            value: Value::Visible(false),
        };
        run(&mut doc, feed, Scope::All, hide);
        let shown = tops(&doc, feed);
        assert!(close(shown[0] - shown[1], 90.0), "{shown:?}");

        let off = Command::SetAutoLayout {
            group,
            layout: None,
        };
        run(&mut doc, feed, Scope::All, off);
        assert!(doc.group(group).unwrap().auto.is_none());
    }
}
