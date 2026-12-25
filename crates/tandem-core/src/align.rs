//! Placing layers against the frame, its safe area or each other, format by
//! format.

use std::collections::BTreeMap;
use tandem_i18n::tr;

use serde::{Deserialize, Serialize};
use vector_tools::arrange::{Axis, distribute_spacing};
use vector_tools::kurbo::Rect as PathRect;

use crate::adapt::{unit, with_text};
use crate::geom::Rect;
use crate::groups::GroupId;
use crate::model::{Document, FormatId, LayerId, Scope};
use crate::presets::safe_insets;
use crate::render::layer_rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AlignX {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AlignY {
    Top,
    Middle,
    Bottom,
}

/// The direction layers are spaced along.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Spread {
    Horizontal,
    Vertical,
}

/// What layers are placed against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AlignTo {
    /// The edges of the format.
    #[default]
    Frame,
    /// The part of the format that the platform does not cover.
    SafeArea,
    /// The box around the named layers themselves.
    Layers,
}

#[derive(Clone, Copy, Debug)]
pub struct Alignment {
    pub horizontal: Option<AlignX>,
    pub vertical: Option<AlignY>,
    pub to: AlignTo,
    /// Distance from the edges of the frame or safe area, in design units.
    pub margin: f32,
    /// Move the layers as one block, keeping their arrangement.
    pub together: bool,
    /// The group whose layers are being arranged among themselves, if any.
    pub within: Option<GroupId>,
}

impl Alignment {
    /// How far to move a box to place it in `area`.
    fn offset(&self, shown: Rect, area: Rect) -> (f32, f32) {
        let dx = match self.horizontal {
            Some(AlignX::Left) => area.x - shown.x,
            Some(AlignX::Center) => area.center().0 - shown.center().0,
            Some(AlignX::Right) => area.right() - shown.right(),
            None => 0.0,
        };
        let dy = match self.vertical {
            Some(AlignY::Top) => area.y - shown.y,
            Some(AlignY::Middle) => area.center().1 - shown.center().1,
            Some(AlignY::Bottom) => area.bottom() - shown.bottom(),
            None => 0.0,
        };
        (dx, dy)
    }
}

/// A named layer as one format shows it.
struct Named {
    index: usize,
    shown: Rect,
    visible: bool,
    /// Not arranged by hand in this format, so the edit reaches it.
    follows: bool,
    free: bool,
    group: Option<usize>,
}

impl Document {
    /// `units`, where a locked layer need not be named for its group to count
    /// as whole, since it is not moved anyway.
    fn arranged_units(&self, ids: &[LayerId], within: Option<GroupId>) -> Vec<Vec<LayerId>> {
        let inside = self.group_chain(within);
        let locked = ids
            .iter()
            .flat_map(|id| self.group_path(*id))
            .flat_map(|group| self.group_members(group))
            .filter(|id| {
                self.layer(*id).is_some_and(|l| l.locked)
                    && self.group_path(*id).starts_with(&inside)
            });
        let mut reach = ids.to_vec();
        reach.extend(locked.filter(|id| !ids.contains(id)));
        self.units(&reach, within)
    }

    /// Makes the gaps between layers equal in `format`, or with `Scope::All`
    /// in every format from where they sit in that format. The outer two stay,
    /// a group moves as one and locked layers stay put. Other formats where a
    /// layer was placed by hand keep it there.
    pub fn distribute(
        &mut self,
        ids: &[LayerId],
        format: FormatId,
        scope: Scope,
        axis: Spread,
        within: Option<GroupId>,
    ) -> Result<(), String> {
        let units = self.arranged_units(ids, within);
        if units.len() < 3 {
            return Err(tr("Select three or more layers or groups to space them evenly.").into());
        }
        let axis = match axis {
            Spread::Horizontal => Axis::Horizontal,
            Spread::Vertical => Axis::Vertical,
        };
        let formats: Vec<FormatId> = self
            .formats
            .iter()
            .filter(|f| scope == Scope::All || f.id == format)
            .map(|f| f.id)
            .collect();
        for at in formats {
            // The box around what each unit shows here, and who in it moves.
            let mut boxes = Vec::new();
            let mut movers = Vec::new();
            for unit in &units {
                let mut around: Option<Rect> = None;
                let mut free = Vec::new();
                for id in unit {
                    let Some(index) = self.layer_index(*id) else {
                        continue;
                    };
                    let layer = &self.layers[index];
                    let Some(p) = layer.placements.get(&at) else {
                        continue;
                    };
                    if !layer.props(at).visible {
                        continue;
                    }
                    let Some(rect) = with_text(|text| layer_rect(text, layer, at)) else {
                        continue;
                    };
                    let shown = rect.turned_bounds(p.rotation);
                    around = Some(around.map_or(shown, |a| a.union(&shown)));
                    if !layer.locked && (at == format || !p.custom) {
                        free.push(index);
                    }
                }
                if let Some(r) = around {
                    boxes.push(PathRect::new(
                        f64::from(r.x),
                        f64::from(r.y),
                        f64::from(r.right()),
                        f64::from(r.bottom()),
                    ));
                    movers.push(free);
                }
            }
            let moves = distribute_spacing(&boxes, axis, None, None);
            for (layers, by) in movers.iter().zip(moves) {
                let (dx, dy) = (by.x as f32, by.y as f32);
                if (dx, dy) == (0.0, 0.0) {
                    continue;
                }
                for &index in layers {
                    if let Some(p) = self.layers[index].placements.get_mut(&at) {
                        p.rect = p.rect.translated(dx, dy);
                        p.custom |= scope == Scope::Format;
                    }
                }
            }
        }
        Ok(())
    }

    /// Aligns layers in `format`, or with `Scope::All` in every format by that
    /// format's own size. Other formats where a layer was placed by hand keep
    /// it there. A group named in full moves as one, keeping its arrangement,
    /// and a locked layer lined up with others stays put.
    pub fn align(
        &mut self,
        ids: &[LayerId],
        format: FormatId,
        scope: Scope,
        how: Alignment,
    ) -> Result<(), String> {
        if how.horizontal.is_none() && how.vertical.is_none() {
            return Err(tr("Say which way to align: horizontal, vertical or both.").into());
        }
        if !how.margin.is_finite() {
            return Err(tr("The margin is not a number.").into());
        }
        // Which group, if any, each named layer moves with.
        let units = self.arranged_units(ids, how.within);
        let unit_of: BTreeMap<LayerId, usize> = units
            .iter()
            .enumerate()
            .filter(|(_, unit)| unit.len() > 1)
            .flat_map(|(at, unit)| unit.iter().map(move |id| (*id, at)))
            .collect();
        let formats: Vec<_> = self
            .formats
            .iter()
            .filter(|f| scope == Scope::All || f.id == format)
            .map(|f| (f.id, f.name.clone(), f.width, f.height, f.size()))
            .collect();
        for (at, name, width, height, size) in formats {
            let moves = |custom: bool| at == format || !custom;
            // Every named layer this format shows. Text is measured, since its
            // stored height is not what it shows.
            let boxes: Vec<Named> = ids
                .iter()
                .filter_map(|id| {
                    let index = self.layer_index(*id)?;
                    let layer = &self.layers[index];
                    let p = layer.placements.get(&at)?;
                    let rect = with_text(|text| layer_rect(text, layer, at))?;
                    let follows = moves(p.custom);
                    let anchor = layer.locked && how.to == AlignTo::Layers;
                    Some(Named {
                        index,
                        shown: rect.turned_bounds(p.rotation),
                        visible: layer.props(at).visible,
                        follows,
                        free: follows && !anchor,
                        group: unit_of.get(id).copied(),
                    })
                })
                .collect();
            let around = |only_moving: bool| {
                boxes
                    .iter()
                    .filter(|b| b.visible && (b.free || !only_moving))
                    .map(|b| b.shown)
                    .reduce(|a, b| a.union(&b))
            };
            let area = match how.to {
                AlignTo::Layers => match around(false) {
                    Some(area) => area,
                    None => continue,
                },
                AlignTo::Frame | AlignTo::SafeArea => {
                    let safe = safe_insets(&name, width, height);
                    let (top, right, bottom, left) = if how.to == AlignTo::SafeArea {
                        (safe.top, safe.right, safe.bottom, safe.left)
                    } else {
                        (0.0, 0.0, 0.0, 0.0)
                    };
                    let margin = how.margin * unit(size);
                    Rect::new(
                        left + margin,
                        top + margin,
                        size.0 - left - right - 2.0 * margin,
                        size.1 - top - bottom - 2.0 * margin,
                    )
                }
            };
            let block = how
                .together
                .then(|| around(true))
                .flatten()
                .map(|shown| how.offset(shown, area));
            // One offset for each group, from the box around what it shows.
            let in_group: BTreeMap<usize, (f32, f32)> = (0..units.len())
                .filter_map(|group| {
                    let around = |hidden: bool| {
                        boxes
                            .iter()
                            .filter(|b| b.group == Some(group) && b.follows)
                            .filter(|b| b.visible || hidden)
                            .map(|b| b.shown)
                            .reduce(|a, b| a.union(&b))
                    };
                    let shown = around(false).or_else(|| around(true))?;
                    Some((group, how.offset(shown, area)))
                })
                .collect();
            for named in boxes.iter().filter(|b| b.free) {
                let (dx, dy) = block
                    .or_else(|| named.group.and_then(|g| in_group.get(&g).copied()))
                    .unwrap_or_else(|| how.offset(named.shown, area));
                if (dx, dy) == (0.0, 0.0) {
                    continue;
                }
                if let Some(p) = self.layers[named.index].placements.get_mut(&at) {
                    p.rect = p.rect.translated(dx, dy);
                    p.custom |= scope == Scope::Format;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, LayerKind, Target};

    fn add(doc: &mut Document, rect: Rect) -> LayerId {
        let format = doc.formats[0].id;
        let add = Command::AddLayer {
            kind: LayerKind::Rect,
            rect,
            props: Box::default(),
            name: None,
        };
        let target = Target {
            format,
            scope: Scope::All,
        };
        add.apply(doc, target).unwrap()[0]
    }

    fn shown(doc: &Document, id: LayerId, format: FormatId) -> Rect {
        doc.layer(id).unwrap().placements[&format].rect
    }

    fn how(horizontal: Option<AlignX>, vertical: Option<AlignY>) -> Alignment {
        Alignment {
            horizontal,
            vertical,
            to: AlignTo::Frame,
            margin: 0.0,
            together: false,
            within: None,
        }
    }

    #[test]
    fn every_format_is_aligned_by_its_own_size() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let id = add(&mut doc, Rect::new(10.0, 20.0, 200.0, 100.0));
        let corner = Alignment {
            margin: 40.0,
            ..how(Some(AlignX::Right), Some(AlignY::Bottom))
        };
        doc.align(&[id], feed, Scope::All, corner).unwrap();
        for format in [feed, story] {
            let (width, height) = doc.format(format).unwrap().size();
            let rect = shown(&doc, id, format);
            let margin = 40.0 * unit((width, height));
            assert!((rect.right() - (width - margin)).abs() < 0.01);
            assert!((rect.bottom() - (height - margin)).abs() < 0.01);
            assert!(!doc.layer(id).unwrap().placements[&format].custom);
        }
    }

    #[test]
    fn a_format_arranged_by_hand_keeps_its_position() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let id = add(&mut doc, Rect::new(10.0, 20.0, 200.0, 100.0));
        let centre = how(Some(AlignX::Center), None);
        doc.align(&[id], story, Scope::Format, centre).unwrap();
        assert!(doc.layer(id).unwrap().placements[&story].custom);
        let by_hand = shown(&doc, id, story);

        let left = how(Some(AlignX::Left), None);
        doc.align(&[id], feed, Scope::All, left).unwrap();
        assert_eq!(shown(&doc, id, feed).x, 0.0);
        assert_eq!(shown(&doc, id, story), by_hand);
    }

    #[test]
    fn layers_move_as_a_block_or_line_up_with_each_other() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let a = add(&mut doc, Rect::new(100.0, 100.0, 200.0, 50.0));
        let b = add(&mut doc, Rect::new(160.0, 200.0, 400.0, 50.0));
        let lined_up = Alignment {
            to: AlignTo::Layers,
            ..how(Some(AlignX::Left), None)
        };
        doc.align(&[a, b], feed, Scope::Format, lined_up).unwrap();
        assert_eq!(shown(&doc, b, feed).x, 100.0);

        let block = Alignment {
            together: true,
            ..how(None, Some(AlignY::Middle))
        };
        doc.align(&[a, b], feed, Scope::Format, block).unwrap();
        let (a, b) = (shown(&doc, a, feed), shown(&doc, b, feed));
        assert_eq!(b.y - a.y, 100.0);
        let height = doc.format(feed).unwrap().size().1;
        assert!(((a.y + b.bottom()) / 2.0 - height / 2.0).abs() < 0.01);
    }

    #[test]
    fn a_whole_group_moves_as_one() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let a = add(&mut doc, Rect::new(100.0, 100.0, 200.0, 50.0));
        let b = add(&mut doc, Rect::new(160.0, 200.0, 400.0, 50.0));
        let lone = add(&mut doc, Rect::new(300.0, 400.0, 100.0, 50.0));
        doc.group_layers(&[a, b]).unwrap();
        let left = how(Some(AlignX::Left), None);
        doc.align(&[a, b, lone], feed, Scope::Format, left).unwrap();
        assert_eq!(shown(&doc, a, feed).x, 0.0);
        assert_eq!(shown(&doc, b, feed).x, 60.0);
        assert_eq!(shown(&doc, lone, feed).x, 0.0);
    }

    #[test]
    fn the_safe_area_leaves_room_for_what_the_platform_covers() {
        let mut doc = Document::new_social();
        let story = doc.formats[1].id;
        let id = add(&mut doc, Rect::new(10.0, 20.0, 200.0, 100.0));
        let top = Alignment {
            to: AlignTo::SafeArea,
            ..how(None, Some(AlignY::Top))
        };
        doc.align(&[id], story, Scope::Format, top).unwrap();
        let format = doc.format(story).unwrap();
        let safe = safe_insets(&format.name, format.width, format.height);
        assert!(safe.top > 0.0);
        assert!((shown(&doc, id, story).y - safe.top).abs() < 0.01);
    }

    #[test]
    fn text_is_aligned_by_the_height_it_shows() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let props = crate::Props {
            text: "One\nTwo\nThree".into(),
            font_size: 100.0,
            ..Default::default()
        };
        let add = Command::AddLayer {
            kind: LayerKind::Text,
            // Stored much shorter than the three lines it shows.
            rect: Rect::new(100.0, 100.0, 600.0, 20.0),
            props: Box::new(props),
            name: None,
        };
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        let id = add.apply(&mut doc, target).unwrap()[0];
        let bottom = how(None, Some(AlignY::Bottom));
        doc.align(&[id], feed, Scope::All, bottom).unwrap();
        let layer = doc.layer(id).unwrap();
        let rect = with_text(|text| layer_rect(text, layer, feed)).unwrap();
        let height = doc.format(feed).unwrap().size().1;
        assert!((rect.bottom() - height).abs() < 0.01, "{rect:?}");
    }

    #[test]
    fn a_locked_layer_holds_still_while_others_come_to_it() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let a = add(&mut doc, Rect::new(100.0, 100.0, 200.0, 50.0));
        let b = add(&mut doc, Rect::new(300.0, 300.0, 200.0, 50.0));
        doc.layers[0].locked = true;
        let each_other = Alignment {
            to: AlignTo::Layers,
            ..how(Some(AlignX::Right), None)
        };
        doc.align(&[a, b], feed, Scope::All, each_other).unwrap();
        assert_eq!(shown(&doc, a, feed).x, 100.0);
        assert_eq!(shown(&doc, b, feed).x, 300.0);
        let left = Alignment {
            to: AlignTo::Layers,
            ..how(Some(AlignX::Left), None)
        };
        doc.align(&[a, b], feed, Scope::All, left).unwrap();
        assert_eq!(shown(&doc, b, feed).x, 100.0);
    }

    #[test]
    fn a_group_with_a_locked_layer_still_moves_as_one() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let a = add(&mut doc, Rect::new(100.0, 100.0, 200.0, 50.0));
        let b = add(&mut doc, Rect::new(160.0, 200.0, 400.0, 50.0));
        let c = add(&mut doc, Rect::new(300.0, 300.0, 100.0, 50.0));
        doc.group_layers(&[a, b, c]).unwrap();
        let index = doc.layer_index(c).unwrap();
        doc.layers[index].locked = true;
        let left = how(Some(AlignX::Left), None);
        doc.align(&[a, b], feed, Scope::All, left).unwrap();
        assert_eq!(shown(&doc, a, feed).x, 0.0);
        assert_eq!(shown(&doc, b, feed).x, 60.0);
        assert_eq!(shown(&doc, c, feed).x, 300.0);
    }

    /// Three boxes down the page, spaced unevenly.
    fn stack(doc: &mut Document) -> [LayerId; 3] {
        [100.0, 250.0, 900.0].map(|y| add(doc, Rect::new(100.0, y, 200.0, 100.0)))
    }

    fn gaps(doc: &Document, ids: [LayerId; 3], format: FormatId) -> (f32, f32) {
        let [a, b, c] = ids.map(|id| shown(doc, id, format));
        (b.y - a.bottom(), c.y - b.bottom())
    }

    #[test]
    fn every_format_is_spaced_from_its_own_layout() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let ids = stack(&mut doc);
        // The story holds the bottom box much lower than the feed does.
        let low = doc.layer_mut(ids[2]).unwrap().placements.get_mut(&story);
        low.unwrap().rect.y += 500.0;
        let outer = |doc: &Document| [0, 2].map(|i| shown(doc, ids[i], story));
        let before = outer(&doc);
        doc.distribute(&ids, feed, Scope::All, Spread::Vertical, None)
            .unwrap();
        for format in [feed, story] {
            let (above, below) = gaps(&doc, ids, format);
            assert!((above - below).abs() < 0.01, "{above} {below}");
        }
        assert_eq!(outer(&doc), before);
    }

    #[test]
    fn spacing_leaves_hand_placed_and_locked_layers_alone() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let ids = stack(&mut doc);
        let middle = doc.layer_mut(ids[1]).unwrap().placements.get_mut(&story);
        middle.unwrap().custom = true;
        let by_hand = shown(&doc, ids[1], story);
        doc.distribute(&ids, feed, Scope::All, Spread::Vertical, None)
            .unwrap();
        assert_eq!(shown(&doc, ids[1], story), by_hand);
        assert_ne!(shown(&doc, ids[1], feed), by_hand);

        doc.layer_mut(ids[1]).unwrap().locked = true;
        let held = shown(&doc, ids[1], feed).translated(0.0, -50.0);
        let locked = doc.layer_mut(ids[1]).unwrap().placements.get_mut(&feed);
        locked.unwrap().rect = held;
        doc.distribute(&ids, feed, Scope::All, Spread::Vertical, None)
            .unwrap();
        assert_eq!(shown(&doc, ids[1], feed), held);
        let two = doc.distribute(&ids[..2], feed, Scope::All, Spread::Vertical, None);
        assert!(two.is_err());
    }
}
