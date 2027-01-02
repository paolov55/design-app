//! Symbols: a logo or other element used in several places of a design, changed
//! once for all of them.
//!
//! Each place is an instance, made of ordinary layers that carry a [`Link`], so
//! drawing and export know nothing of symbols. Updating the symbol from one
//! instance rewrites what the others show, while each keeps where it is, how
//! large it is in every format, its turn and its opacity.
//!
//! A symbol can also have variants, such as a pressed button or a card without
//! its price. A variant is what differs from the symbol, so showing one is only
//! a matter of the layers' own values, chosen for each instance and, if wanted,
//! for each format.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::numbered;
use serde::{Deserialize, Deserializer, Serialize};
use tandem_i18n::{noop, tr, trf};

use crate::geom::Rect;
use crate::groups::Group;
use crate::model::{Clip, Document, Format, FormatId, Layer, LayerId, Scope};
use crate::props::{Prop, Props, Value};
use crate::swatches::cleaned;

/// Ties a layer to the symbol it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub symbol: u64,
    /// The layers of one place share this.
    pub instance: u64,
    /// Which of the symbol's layers this one shows.
    pub part: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Symbol {
    pub id: u64,
    pub name: String,
    /// The layers as last saved, with the formats they were laid out in.
    pub layers: Vec<Layer>,
    pub formats: Vec<Format>,
    #[serde(default)]
    pub groups: Vec<(Group, bool)>,
    /// Other looks the instances can take. The symbol as saved is the default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<Variant>,
}

/// A named look of a symbol.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Variant {
    pub name: String,
    /// What each part shows differently from the symbol.
    #[serde(deserialize_with = "known_values")]
    pub parts: BTreeMap<u32, Vec<Value>>,
}

/// Leaves out values this version has no property for, so a design saved by a
/// newer one still opens.
fn known_values<'de, D: Deserializer<'de>>(from: D) -> Result<BTreeMap<u32, Vec<Value>>, D::Error> {
    let parts = BTreeMap::<u32, Vec<serde_json::Value>>::deserialize(from)?;
    let known = |v| serde_json::from_value::<Value>(v).ok();
    Ok((parts.into_iter())
        .map(|(part, values)| (part, values.into_iter().filter_map(known).collect()))
        .collect())
}

impl Symbol {
    pub fn variant(&self, name: &str) -> Option<&Variant> {
        self.variants.iter().find(|v| v.name == name)
    }

    /// The properties of a part that some variant changes.
    fn touched(&self, part: u32) -> BTreeSet<usize> {
        (self.variants.iter())
            .filter_map(|v| v.parts.get(&part))
            .flatten()
            .filter_map(|v| Prop::ALL.iter().position(|&p| p == v.prop()))
            .collect()
    }

    /// What a part looks like in the symbol itself, as laid out in `format`.
    fn base(&self, part: u32, format: FormatId) -> Option<Props> {
        let layer = (self.layers.iter()).find(|l| l.link.is_some_and(|k| k.part == part))?;
        let format = if layer.placements.contains_key(&format) {
            format
        } else {
            layer.home
        };
        Some(layer.props(format))
    }

    /// What `prop` of a part is in the variant of that name, or by default.
    fn wanted(&self, part: u32, format: FormatId, prop: Prop, name: Option<&str>) -> Option<Value> {
        name.and_then(|n| self.variant(n))
            .and_then(|v| v.parts.get(&part))
            .and_then(|values| values.iter().find(|v| v.prop() == prop))
            .cloned()
            .or_else(|| Some(self.base(part, format)?.get(prop)))
    }
}

fn union(rects: impl Iterator<Item = Rect>) -> Option<Rect> {
    rects.reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        let right = (a.x + a.w).max(b.x + b.w);
        let bottom = (a.y + a.h).max(b.y + b.h);
        Rect::new(x, y, right - x, bottom - y)
    })
}

/// `rect` moved as `from`'s centre moves to `to`'s, growing by `k` around it.
fn carried(rect: Rect, from: Rect, to: Rect, k: f32) -> Rect {
    let ((x, y), (fx, fy), (tx, ty)) = (rect.center(), from.center(), to.center());
    let (w, h) = (rect.w * k, rect.h * k);
    Rect::new(
        tx + (x - fx) * k - w / 2.0,
        ty + (y - fy) * k - h / 2.0,
        w,
        h,
    )
}

fn missing(id: u64) -> String {
    trf!("There is no symbol {id}.", id)
}

impl Document {
    pub fn symbol(&self, id: u64) -> Option<&Symbol> {
        self.symbols.iter().find(|s| s.id == id)
    }

    /// The layers of the instance that `layer` is part of, bottom to top; none
    /// if it is an ordinary layer.
    pub fn instance_of(&self, layer: LayerId) -> Vec<LayerId> {
        let Some(link) = self.layer(layer).and_then(|l| l.link) else {
            return Vec::new();
        };
        (self.layers.iter())
            .filter(|l| l.link.is_some_and(|k| k.instance == link.instance))
            .map(|l| l.id)
            .collect()
    }

    /// The layers of an instance as the symbol keeps them.
    fn parts(&self, ids: &[LayerId]) -> Vec<Layer> {
        (self.layers.iter())
            .filter(|l| ids.contains(&l.id))
            .map(|l| Layer {
                link: l.link,
                ..l.clone()
            })
            .collect()
    }

    fn define(&mut self, symbol: u64, ids: &[LayerId]) {
        let clip = self.copy(ids);
        let layers = self.parts(ids);
        if let Some(s) = self.symbols.iter_mut().find(|s| s.id == symbol) {
            s.layers = layers;
            s.formats = clip.formats;
            s.groups = clip.groups;
        }
    }

    /// Makes a symbol of the layers, which become its first instance, and
    /// returns its id. Several layers are grouped, to move as one.
    pub fn make_symbol(&mut self, ids: &[LayerId], name: &str) -> Result<u64, String> {
        let ids: Vec<LayerId> = (self.layers.iter())
            .filter(|l| ids.contains(&l.id))
            .map(|l| l.id)
            .collect();
        if ids.is_empty() {
            return Err(tr("Select the layers to make a symbol of.").into());
        }
        if ids.iter().any(|&id| !self.instance_of(id).is_empty()) {
            return Err(tr("Break the link of a symbol before making another of it.").into());
        }
        if ids.len() > 1 {
            let whole = self.whole_groups(&ids);
            let grouped = whole.len() == 1 && self.group_members(whole[0]).len() == ids.len();
            if !grouped {
                self.group_layers(&ids)?;
            }
        }
        let name = cleaned(name);
        let name = if name.is_empty() {
            numbered(noop("Symbol {number}"), self.symbols.len() + 1)
        } else {
            name
        };
        let symbol = self.take_id();
        let instance = self.take_id();
        let mut part = 0;
        for layer in &mut self.layers {
            if ids.contains(&layer.id) {
                layer.link = Some(Link {
                    symbol,
                    instance,
                    part,
                });
                part += 1;
            }
        }
        self.symbols.push(Symbol {
            id: symbol,
            name,
            layers: Vec::new(),
            formats: Vec::new(),
            groups: Vec::new(),
            variants: Vec::new(),
        });
        self.define(symbol, &ids);
        Ok(symbol)
    }

    /// Adds an instance of a symbol on top, `offset` from where the symbol was
    /// saved, and returns its layers.
    pub fn place_symbol(&mut self, id: u64, offset: f32) -> Result<Vec<LayerId>, String> {
        let symbol = self.symbol(id).ok_or_else(|| missing(id))?;
        let clip = Clip {
            layers: symbol.layers.clone(),
            assets: self.assets.clone(),
            formats: symbol.formats.clone(),
            groups: symbol.groups.clone(),
            text_styles: self.text_styles.clone(),
            symbols: vec![(id, symbol.name.clone())],
        };
        Ok(self.paste(&clip, offset))
    }

    /// Makes the symbol and all its instances show what the instance holding
    /// `layer` shows.
    pub fn update_symbol(&mut self, layer: LayerId) -> Result<(), String> {
        let link = (self.layer(layer).and_then(|l| l.link))
            .ok_or(tr("That layer is not part of a symbol."))?;
        let source_ids = self.instance_of(layer);
        let source = self.parts(&source_ids);
        let mut others: Vec<u64> = (self.layers.iter())
            .filter_map(|l| l.link)
            .filter(|k| k.symbol == link.symbol && k.instance != link.instance)
            .map(|k| k.instance)
            .collect();
        others.sort_unstable();
        others.dedup();
        // Each keeps the variant it shows, and the symbol stays the default.
        let formats: Vec<FormatId> = self.formats.iter().map(|f| f.id).collect();
        let mut shown = Vec::new();
        for &instance in others.iter().chain([&link.instance]) {
            for &format in &formats {
                if let Some(Some(name)) = self.variant_shown(instance, format) {
                    shown.push((instance, format, name));
                }
            }
        }
        for &(instance, format, _) in shown.iter().filter(|s| s.0 == link.instance) {
            self.wear(instance, format, None);
        }
        let source = if shown.is_empty() {
            source
        } else {
            self.parts(&source_ids)
        };
        for instance in others {
            self.follow(&source, instance);
        }
        self.define(link.symbol, &source_ids);
        for (instance, format, name) in shown {
            self.wear(instance, format, Some(&name));
        }
        Ok(())
    }

    fn instance_link(&self, instance: u64) -> Option<Link> {
        (self.layers.iter())
            .filter_map(|l| l.link)
            .find(|k| k.instance == instance)
    }

    /// The variant an instance shows in a format: `Some(None)` for the
    /// default, `None` if it was changed into something that is neither.
    fn variant_shown(&self, instance: u64, format: FormatId) -> Option<Option<String>> {
        let symbol = self.symbol(self.instance_link(instance)?.symbol)?;
        let shows = |name: Option<&str>| {
            (self.layers.iter())
                .filter_map(|l| Some((l, l.link.filter(|k| k.instance == instance)?)))
                .all(|(layer, link)| {
                    let props = layer.props(format);
                    (symbol.touched(link.part).into_iter()).all(|i| {
                        let prop = Prop::ALL[i];
                        symbol
                            .wanted(link.part, format, prop, name)
                            .is_none_or(|w| w == props.get(prop))
                    })
                })
        };
        if shows(None) {
            return Some(None);
        }
        (symbol.variants.iter())
            .find(|v| shows(Some(&v.name)))
            .map(|v| Some(v.name.clone()))
    }

    /// The variant the instance holding `layer` shows in a format, as
    /// `variant_shown`.
    pub fn shown_variant(&self, layer: LayerId, format: FormatId) -> Option<Option<String>> {
        let link = self.layer(layer)?.link?;
        self.variant_shown(link.instance, format)
    }

    /// Gives the parts of an instance the look of a variant in one format.
    fn wear(&mut self, instance: u64, format: FormatId, name: Option<&str>) {
        let Some(symbol) = (self.instance_link(instance))
            .and_then(|k| self.symbol(k.symbol))
            .cloned()
        else {
            return;
        };
        for layer in &mut self.layers {
            let Some(link) = layer.link.filter(|k| k.instance == instance) else {
                continue;
            };
            let Some(place) = layer.placements.get_mut(&format) else {
                continue;
            };
            let own = layer.shared.with(&place.styled);
            for i in symbol.touched(link.part) {
                let prop = Prop::ALL[i];
                let Some(wanted) = symbol.wanted(link.part, format, prop, name) else {
                    continue;
                };
                if own.get(prop) == wanted {
                    place.overrides.clear(prop);
                } else {
                    place.overrides.set(wanted);
                }
            }
        }
    }

    /// Saves what the instance holding `layer` shows in `format` as a variant
    /// of its symbol, replacing one of the same name.
    pub fn save_variant(
        &mut self,
        layer: LayerId,
        format: FormatId,
        name: &str,
    ) -> Result<(), String> {
        let link = (self.layer(layer).and_then(|l| l.link))
            .ok_or(tr("That layer is not part of a symbol."))?;
        let name = cleaned(name);
        if name.is_empty() {
            return Err(tr("Give the variant a name.").into());
        }
        let symbol = self
            .symbol(link.symbol)
            .ok_or_else(|| missing(link.symbol))?;
        let mut parts = BTreeMap::new();
        for layer in &self.layers {
            let Some(k) = layer.link.filter(|k| k.instance == link.instance) else {
                continue;
            };
            let Some(base) = symbol.base(k.part, format) else {
                continue;
            };
            let now = layer.props(format);
            let changed: Vec<Value> = (Prop::ALL.iter())
                .map(|&p| (now.get(p), base.get(p)))
                .filter(|(now, base)| now != base)
                .map(|(now, _)| now)
                .collect();
            if !changed.is_empty() {
                parts.insert(k.part, changed);
            }
        }
        if parts.is_empty() {
            return Err(tr("Change how this copy looks first, then save it as a variant.").into());
        }
        let symbol = self.symbols.iter_mut().find(|s| s.id == link.symbol);
        let variants = &mut symbol.ok_or_else(|| missing(link.symbol))?.variants;
        let variant = Variant { name, parts };
        match variants.iter_mut().find(|v| v.name == variant.name) {
            Some(old) => *old = variant,
            None => variants.push(variant),
        }
        Ok(())
    }

    /// Shows a variant, or with no name the default, in the instance holding
    /// `layer`: in every format, or in `format` alone.
    pub fn show_variant(
        &mut self,
        layer: LayerId,
        format: FormatId,
        scope: Scope,
        name: Option<&str>,
    ) -> Result<(), String> {
        let link = (self.layer(layer).and_then(|l| l.link))
            .ok_or(tr("That layer is not part of a symbol."))?;
        let symbol = (self.symbol(link.symbol))
            .ok_or_else(|| missing(link.symbol))?
            .clone();
        if let Some(name) = name
            && symbol.variant(name).is_none()
        {
            return Err(trf!("There is no variant called {name}.", name));
        }
        let formats: Vec<FormatId> = match scope {
            Scope::All => self.formats.iter().map(|f| f.id).collect(),
            Scope::Format => vec![format],
        };
        if scope == Scope::All {
            // Back to one value for all formats, where they agree on it.
            for layer in &mut self.layers {
                let Some(k) = layer.link.filter(|k| k.instance == link.instance) else {
                    continue;
                };
                for i in symbol.touched(k.part) {
                    if let Some(wanted) = symbol.wanted(k.part, format, Prop::ALL[i], name) {
                        layer.shared.set(wanted);
                    }
                }
            }
        }
        for format in formats {
            self.wear(link.instance, format, name);
        }
        Ok(())
    }

    pub fn delete_variant(&mut self, id: u64, name: &str) -> Result<(), String> {
        let symbol = self.symbols.iter_mut().find(|s| s.id == id);
        let symbol = symbol.ok_or_else(|| missing(id))?;
        symbol.variants.retain(|v| v.name != name);
        Ok(())
    }

    /// Rewrites one instance to show what `source` shows.
    fn follow(&mut self, source: &[Layer], instance: u64) {
        let mine = |l: &Layer| l.link.is_some_and(|k| k.instance == instance);
        let part = |l: &Layer| l.link.map(|k| k.part);
        let old: Vec<Layer> = self.layers.iter().filter(|l| mine(l)).cloned().collect();
        // The lowest layer both have stands for where the instance is.
        let Some((from, to)) = source.iter().find_map(|s| {
            let t = old.iter().find(|t| part(t) == part(s))?;
            Some((s, t.clone()))
        }) else {
            return;
        };
        let new: Vec<Layer> = source
            .iter()
            .map(|s| {
                let kept = old.iter().find(|t| part(t) == part(s));
                let of = kept.unwrap_or(&to);
                let mut layer = s.clone();
                layer.id = match kept {
                    Some(t) => t.id,
                    None => self.take_id(),
                };
                layer.link = s.link.map(|k| Link { instance, ..k });
                layer.group = of.group;
                layer.locked = of.locked;
                layer.label = of.label;
                layer.home = of.home;
                if let Some(t) = kept {
                    layer.shared.opacity = t.shared.opacity;
                    layer.shared.visible = t.shared.visible;
                }
                layer.placements = (of.placements.iter())
                    .map(|(&format, place)| {
                        let mut placed = place.clone();
                        let (Some(here), Some(a), Some(b)) = (
                            s.placements.get(&format),
                            from.placements.get(&format),
                            to.placements.get(&format),
                        ) else {
                            return (format, placed);
                        };
                        let k = if a.rect.w > 0.0 && b.rect.w > 0.0 {
                            b.rect.w / a.rect.w
                        } else {
                            1.0
                        };
                        placed.rect = carried(here.rect, a.rect, b.rect, k);
                        placed.scale = here.scale * k;
                        placed.overrides = here.overrides.clone();
                        if kept.is_some() {
                            placed.overrides.opacity = place.overrides.opacity;
                            placed.overrides.visible = place.overrides.visible;
                        } else {
                            placed.rotation = here.rotation;
                        }
                        (format, placed)
                    })
                    .collect();
                layer
            })
            .collect();
        let at = self.layers.iter().position(mine).unwrap_or(0);
        self.layers.retain(|l| !mine(l));
        let at = at.min(self.layers.len());
        self.layers.splice(at..at, new);
    }

    /// Gives an instance another symbol, fitted into the room it takes.
    pub fn swap_symbol(&mut self, layer: LayerId, id: u64) -> Result<Vec<LayerId>, String> {
        let old = self.instance_of(layer);
        let Some(&lowest) = old.first() else {
            return Err(tr("That layer is not part of a symbol.").into());
        };
        if self.symbol(id).is_none() {
            return Err(missing(id));
        }
        let formats: Vec<FormatId> = self.formats.iter().map(|f| f.id).collect();
        let room = |doc: &Document, ids: &[LayerId], format| {
            union(
                (ids.iter()).filter_map(|&l| doc.layer(l)?.placements.get(&format).map(|p| p.rect)),
            )
        };
        let rooms: Vec<_> = formats.iter().map(|&f| room(self, &old, f)).collect();
        // The group around the instance, if it is in one of its own.
        let chain = self.group_path(lowest);
        let outer = (chain.iter().rev())
            .find(|&&g| self.group_members(g).len() > old.len())
            .copied();
        let new = self.place_symbol(id, 0.0)?;
        for (&format, to) in formats.iter().zip(rooms) {
            let (Some(to), Some(from)) = (to, room(self, &new, format)) else {
                continue;
            };
            let k = (to.w / from.w.max(0.001)).min(to.h / from.h.max(0.001));
            for &l in &new {
                if let Some(p) = self
                    .layer_mut(l)
                    .and_then(|l| l.placements.get_mut(&format))
                {
                    p.rect = carried(p.rect, from, to, k);
                    p.scale *= k;
                }
            }
        }
        let at = self.layer_index(lowest).unwrap_or(0);
        let made: Vec<Layer> = self.layers.split_off(self.layers.len() - new.len());
        self.layers.splice(at..at, made);
        self.layers.retain(|l| !old.contains(&l.id));
        // Keep it where it was among the groups.
        match self.group_path(new[0]).first().copied() {
            Some(top) => {
                if let Some(g) = self.groups.iter_mut().find(|g| g.id == top) {
                    g.parent = outer;
                }
            }
            None => {
                for &l in &new {
                    if let Some(l) = self.layer_mut(l) {
                        l.group = outer;
                    }
                }
            }
        }
        self.tidy_groups();
        Ok(new)
    }

    /// Makes the instances holding these layers ordinary layers.
    pub fn detach_symbol(&mut self, ids: &[LayerId]) {
        let instances: Vec<u64> = (ids.iter())
            .filter_map(|&id| self.layer(id)?.link.map(|k| k.instance))
            .collect();
        for layer in &mut self.layers {
            if layer.link.is_some_and(|k| instances.contains(&k.instance)) {
                layer.link = None;
            }
        }
    }

    pub fn rename_symbol(&mut self, id: u64, name: &str) -> Result<(), String> {
        let name = cleaned(name);
        let symbol = self.symbols.iter_mut().find(|s| s.id == id);
        let symbol = symbol.ok_or_else(|| missing(id))?;
        if !name.is_empty() {
            symbol.name = name;
        }
        Ok(())
    }

    /// Forgets a symbol; its instances stay as ordinary layers.
    pub fn delete_symbol(&mut self, id: u64) -> Result<(), String> {
        if self.symbol(id).is_none() {
            return Err(missing(id));
        }
        self.symbols.retain(|s| s.id != id);
        for layer in &mut self.layers {
            if layer.link.is_some_and(|k| k.symbol == id) {
                layer.link = None;
            }
        }
        Ok(())
    }

    /// Settles the links of pasted layers: a symbol this design has under that
    /// name gets a new instance; otherwise they are ordinary layers.
    pub(crate) fn adopt_links(&mut self, layers: &mut [Layer], symbols: &[(u64, String)]) {
        let mut instances = std::collections::BTreeMap::new();
        for layer in layers {
            let Some(link) = layer.link else { continue };
            let known = (symbols.iter())
                .find(|s| s.0 == link.symbol)
                .is_some_and(|s| self.symbol(s.0).is_some_and(|here| here.name == s.1));
            layer.link = known.then(|| Link {
                instance: *instances
                    .entry(link.instance)
                    .or_insert_with(|| self.take_id()),
                ..link
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LayerColor;
    use crate::command::{Command, Target};
    use crate::model::{LayerKind, Scope};
    use crate::props::{Props, Value};

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    /// A badge: a square with a label on it, in the feed and the story.
    fn design() -> (Document, FormatId, FormatId, Vec<LayerId>) {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let square = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(100.0, 100.0, 200.0, 200.0),
            Props {
                fill: RED,
                ..Props::default()
            },
        );
        let label = doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(150.0, 180.0, 100.0, 40.0),
            Props {
                text: "New".into(),
                ..Props::default()
            },
        );
        (doc, feed, story, vec![square, label])
    }

    fn run(doc: &mut Document, format: FormatId, command: Command) -> Vec<u64> {
        let target = Target {
            format,
            scope: Scope::All,
        };
        command.apply(doc, target).expect("a command that works")
    }

    fn rect(doc: &Document, layer: LayerId, format: FormatId) -> Rect {
        doc.layer(layer).unwrap().placements[&format].rect
    }

    #[test]
    fn updating_one_instance_changes_the_others_where_they_are() {
        let (mut doc, feed, story, ids) = design();
        let make = Command::MakeSymbol {
            ids: ids.clone(),
            name: "Badge".into(),
        };
        let symbol = run(&mut doc, feed, make)[0];
        assert_eq!(doc.instance_of(ids[1]), ids);
        assert!(doc.layer(ids[0]).unwrap().group.is_some());

        let place = Command::PlaceSymbol {
            symbol,
            offset: 0.0,
        };
        let copy = run(&mut doc, feed, place);
        assert_eq!(doc.instance_of(copy[0]), copy);
        // Move the copy and make it half as large, in the feed only.
        for (&l, r) in copy.iter().zip([
            Rect::new(500.0, 500.0, 100.0, 100.0),
            Rect::new(525.0, 540.0, 50.0, 20.0),
        ]) {
            doc.set_rect(l, feed, Scope::Format, r);
        }
        doc.set_prop(copy[0], feed, Scope::All, Value::Opacity(0.5));
        // Each instance keeps its own colour in the list, as it keeps its lock.
        let mark = Command::SetLabel {
            ids: vec![copy[0]],
            label: Some(LayerColor::Red),
        };
        run(&mut doc, feed, mark);

        // Change the colour and the words of the first and push the label down.
        doc.set_prop(ids[0], feed, Scope::All, Value::Fill(BLUE));
        doc.set_prop(ids[1], feed, Scope::All, Value::Text("Now".into()));
        doc.set_rect(
            ids[1],
            feed,
            Scope::Format,
            Rect::new(150.0, 220.0, 100.0, 40.0),
        );
        let before = rect(&doc, copy[0], story);
        run(&mut doc, feed, Command::UpdateSymbol { layer: ids[0] });

        let square = doc.layer(copy[0]).unwrap().props(feed);
        assert_eq!((square.fill, square.opacity), (BLUE, 0.5));
        assert_eq!(doc.layer(copy[0]).unwrap().label, Some(LayerColor::Red));
        assert_eq!(doc.layer(copy[1]).unwrap().props(story).text, "Now");
        assert_eq!(
            rect(&doc, copy[0], feed),
            Rect::new(500.0, 500.0, 100.0, 100.0)
        );
        assert_eq!(
            rect(&doc, copy[1], feed),
            Rect::new(525.0, 560.0, 50.0, 20.0)
        );
        assert_eq!(rect(&doc, copy[0], story), before);

        // A part removed from one, then updated from it, goes from all.
        run(&mut doc, feed, Command::Delete { ids: vec![ids[1]] });
        run(&mut doc, feed, Command::UpdateSymbol { layer: ids[0] });
        assert_eq!(doc.instance_of(copy[0]), [copy[0]]);
        assert!(doc.layer(copy[1]).is_none());
        // And comes back when the symbol gets it again from a placed one.
        let fresh = doc.place_symbol(symbol, 0.0).unwrap();
        assert_eq!(fresh.len(), 1);
    }

    #[test]
    fn links_follow_copies_only_when_whole() {
        let (mut doc, feed, _, ids) = design();
        let symbol = doc.make_symbol(&ids, "Badge").unwrap();
        let copy = doc.duplicate_layers(&ids, 10.0);
        assert_eq!(doc.instance_of(copy[0]), copy);
        assert_ne!(
            doc.layer(copy[0]).unwrap().link.unwrap().instance,
            doc.layer(ids[0]).unwrap().link.unwrap().instance
        );
        let part = doc.duplicate_layers(&ids[..1], 10.0);
        assert_eq!(doc.layer(part[0]).unwrap().link, None);

        let mut other = Document::new_social();
        let there = other.paste(&doc.copy(&ids), 0.0);
        assert_eq!(other.layer(there[0]).unwrap().link, None);

        run(&mut doc, feed, Command::DetachSymbol { ids: vec![copy[1]] });
        assert!(doc.instance_of(copy[0]).is_empty());
        assert_eq!(doc.instance_of(ids[0]), ids);
        run(&mut doc, feed, Command::DeleteSymbol { symbol });
        assert!(doc.instance_of(ids[0]).is_empty());
        assert_eq!(doc.layers.len(), 5);
    }

    #[test]
    fn a_variant_shows_per_instance_and_format_and_survives_updates() {
        let (mut doc, feed, story, ids) = design();
        let symbol = doc.make_symbol(&ids, "Badge").unwrap();
        let copy = doc.place_symbol(symbol, 10.0).unwrap();

        // Nothing differs yet, so there is nothing to save.
        assert!(doc.save_variant(ids[0], feed, "Plain").is_err());
        // Without its words, and blue: saved as a variant, then put back.
        doc.set_prop(ids[1], feed, Scope::All, Value::Visible(false));
        doc.set_prop(ids[0], feed, Scope::All, Value::Fill(BLUE));
        run(
            &mut doc,
            feed,
            Command::SaveVariant {
                layer: ids[0],
                name: "Plain".into(),
            },
        );
        let show = |doc: &mut Document, layer, format, scope, name: Option<&str>| {
            let command = Command::ShowVariant {
                layer,
                name: name.map(Into::into),
            };
            command.apply(doc, Target { format, scope }).unwrap();
        };
        show(&mut doc, ids[0], feed, Scope::All, None);
        let looks = |doc: &Document, ids: &[LayerId], format| {
            let fill = doc.layer(ids[0]).unwrap().props(format).fill;
            let words = doc.layer(ids[1]).unwrap().props(format).visible;
            (fill, words)
        };
        assert_eq!(looks(&doc, &ids, feed), (RED, true));
        assert_eq!(looks(&doc, &ids, story), (RED, true));
        assert_eq!(doc.shown_variant(ids[1], story), Some(None));

        // The copy shows it in the story alone.
        show(&mut doc, copy[0], story, Scope::Format, Some("Plain"));
        assert_eq!(looks(&doc, &copy, story), (BLUE, false));
        assert_eq!(looks(&doc, &copy, feed), (RED, true));
        assert_eq!(
            doc.shown_variant(copy[0], story),
            Some(Some("Plain".into()))
        );

        // New words, sent to all copies, leave each on its variant.
        doc.set_prop(ids[1], feed, Scope::All, Value::Text("Sale".into()));
        run(&mut doc, feed, Command::UpdateSymbol { layer: ids[0] });
        assert_eq!(doc.layer(copy[1]).unwrap().props(feed).text, "Sale");
        assert_eq!(looks(&doc, &copy, story), (BLUE, false));
        assert_eq!(looks(&doc, &copy, feed), (RED, true));
        // Updating from the copy that shows it in one format does not make it
        // the default.
        run(&mut doc, feed, Command::UpdateSymbol { layer: copy[0] });
        assert_eq!(looks(&doc, &ids, story), (RED, true));
        assert_eq!(looks(&doc, &copy, story), (BLUE, false));

        show(&mut doc, copy[0], feed, Scope::All, None);
        assert_eq!(looks(&doc, &copy, story), (RED, true));
        run(
            &mut doc,
            feed,
            Command::DeleteVariant {
                symbol,
                name: "Plain".into(),
            },
        );
        assert!(doc.symbol(symbol).unwrap().variants.is_empty());
    }

    #[test]
    fn variants_are_saved_with_the_design_and_follow_colour_changes() {
        let (mut doc, feed, _, ids) = design();
        let symbol = doc.make_symbol(&ids, "Badge").unwrap();
        doc.set_prop(ids[0], feed, Scope::All, Value::Fill(BLUE));
        doc.save_variant(ids[0], feed, "Blue").unwrap();
        doc.show_variant(ids[0], feed, Scope::All, None).unwrap();
        // The brand's blue turns green, in the variant too.
        let green = [0, 255, 0, 255];
        doc.replace_color(BLUE, green, feed, Scope::All);
        doc.replace_color(RED, BLUE, feed, Scope::All);
        doc.show_variant(ids[0], feed, Scope::All, Some("Blue"))
            .unwrap();
        assert_eq!(doc.layer(ids[0]).unwrap().props(feed).fill, green);
        doc.show_variant(ids[0], feed, Scope::All, None).unwrap();
        assert_eq!(doc.layer(ids[0]).unwrap().props(feed).fill, BLUE);

        let mut saved = serde_json::to_value(doc.symbol(symbol).unwrap()).unwrap();
        // A property from some later version is passed over.
        let values = &mut saved["variants"][0]["parts"]["0"];
        let values = values.as_array_mut().unwrap();
        values.push(serde_json::json!({ "sparkle": 3 }));
        let read: Symbol = serde_json::from_value(saved).unwrap();
        assert_eq!(read.variants, doc.symbol(symbol).unwrap().variants);
    }

    #[test]
    fn a_swapped_instance_takes_the_room_of_the_old_one() {
        let (mut doc, feed, story, ids) = design();
        doc.make_symbol(&ids, "Badge").unwrap();
        let dot = doc.add_layer(
            LayerKind::Ellipse,
            feed,
            Rect::new(600.0, 600.0, 50.0, 100.0),
            Props::default(),
        );
        let other = doc.make_symbol(&[dot], "Dot").unwrap();
        let rooms: Vec<Rect> = [feed, story]
            .map(|f| union(ids.iter().map(|&l| rect(&doc, l, f))).unwrap())
            .to_vec();
        let swap = Command::SwapSymbol {
            layer: ids[0],
            symbol: other,
        };
        let new = run(&mut doc, feed, swap);
        assert_eq!(new.len(), 1);
        assert_eq!(doc.layers[0].id, new[0]);
        assert!(ids.iter().all(|&l| doc.layer(l).is_none()));
        for (format, room) in [feed, story].into_iter().zip(rooms) {
            let got = rect(&doc, new[0], format);
            // The dot is twice as tall as wide and keeps that shape.
            let height = room.h.min(room.w * 2.0);
            assert!((got.h - height).abs() < 0.01 && (got.w - height / 2.0).abs() < 0.01);
            assert!((got.center().0 - room.center().0).abs() < 0.01);
        }
    }
}
