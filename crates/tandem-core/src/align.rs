//! Placing layers against the frame, its safe area or each other, format by
//! format.

use serde::{Deserialize, Serialize};

use crate::adapt::unit;
use crate::geom::Rect;
use crate::model::{Document, FormatId, LayerId, Scope};
use crate::presets::safe_insets;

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

impl Document {
    /// Aligns layers in `format`, or with `Scope::All` in every format by that
    /// format's own size. Other formats where a layer was placed by hand keep
    /// it there. A group whose every layer is named moves as one; naming one
    /// group alone with `AlignTo::Layers` lines up what is in it.
    pub fn align(
        &mut self,
        ids: &[LayerId],
        format: FormatId,
        scope: Scope,
        how: Alignment,
    ) -> Result<(), String> {
        if how.horizontal.is_none() && how.vertical.is_none() {
            return Err("Say which way to align: horizontal, vertical or both.".into());
        }
        if !how.margin.is_finite() {
            return Err("The margin is not a number.".into());
        }
        let mut units = self.units(ids, None);
        if how.to == AlignTo::Layers && units.len() == 1 && units[0].len() > 1 {
            let group = self.whole_groups(ids).first().copied();
            units = self.units(ids, group);
        }
        let formats: Vec<_> = self
            .formats
            .iter()
            .filter(|f| scope == Scope::All || f.id == format)
            .map(|f| (f.id, f.name.clone(), f.width, f.height, f.size()))
            .collect();
        for (at, name, width, height, size) in formats {
            let moves = |custom: bool| at == format || !custom;
            // The named layers this format shows, a group to a unit: the box,
            // whether it is visible and whether it may move.
            let boxes: Vec<Vec<(usize, Rect, bool, bool)>> = units
                .iter()
                .map(|unit| {
                    unit.iter()
                        .filter_map(|id| {
                            let index = self.layer_index(*id)?;
                            let layer = &self.layers[index];
                            let p = layer.placements.get(&at)?;
                            let shown = p.rect.turned_bounds(p.rotation);
                            Some((index, shown, layer.props(at).visible, moves(p.custom)))
                        })
                        .collect()
                })
                .collect();
            let around = |only_moving: bool| {
                boxes
                    .iter()
                    .flatten()
                    .filter(|(_, _, visible, free)| *visible && (*free || !only_moving))
                    .map(|b| b.1)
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
            for members in &boxes {
                // What shows decides where a unit is; hidden layers go along.
                let of = |hidden: bool| {
                    members
                        .iter()
                        .filter(|(_, _, visible, free)| *free && (*visible || hidden))
                        .map(|b| b.1)
                        .reduce(|a, b| a.union(&b))
                };
                let Some(shown) = of(false).or_else(|| of(true)) else {
                    continue;
                };
                let (dx, dy) = block.unwrap_or_else(|| how.offset(shown, area));
                if (dx, dy) == (0.0, 0.0) {
                    continue;
                }
                for &(index, _, _, free) in members {
                    if !free {
                        continue;
                    }
                    if let Some(p) = self.layers[index].placements.get_mut(&at) {
                        p.rect = p.rect.translated(dx, dy);
                        p.custom |= scope == Scope::Format;
                    }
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
    fn a_group_moves_as_one() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let a = add(&mut doc, Rect::new(100.0, 100.0, 200.0, 50.0));
        let b = add(&mut doc, Rect::new(160.0, 200.0, 400.0, 50.0));
        let c = add(&mut doc, Rect::new(500.0, 300.0, 100.0, 50.0));
        doc.group_layers(&[a, b]).unwrap();

        let left = how(Some(AlignX::Left), None);
        doc.align(&[a, b], feed, Scope::All, left).unwrap();
        assert_eq!(shown(&doc, a, feed).x, 0.0);
        assert_eq!(shown(&doc, b, feed).x, 60.0);

        let to_each_other = Alignment {
            to: AlignTo::Layers,
            ..how(Some(AlignX::Right), None)
        };
        doc.align(&[a, b, c], feed, Scope::All, to_each_other)
            .unwrap();
        assert_eq!(shown(&doc, b, feed).right(), 600.0);
        assert_eq!(shown(&doc, b, feed).x - shown(&doc, a, feed).x, 60.0);

        // The group named alone: its layers line up with each other.
        doc.align(&[a, b], feed, Scope::All, to_each_other).unwrap();
        assert_eq!(shown(&doc, a, feed).right(), shown(&doc, b, feed).right());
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
}
