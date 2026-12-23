//! The document: one stack of layers shared by several formats.
//!
//! Editing scope decides what an edit writes:
//! * `Scope::All` writes shared properties, and moves or resizes the touched
//!   placement together with every placement that has not been customised.
//! * `Scope::Format` writes only the touched format, as an override.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::adapt::{adapt, unit};
use crate::asset::{Asset, AssetRef};
use crate::geom::Rect;
use crate::props::{Overrides, Prop, Props, Rgba, Value};

pub type FormatId = u64;
pub type LayerId = u64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Format,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Format {
    pub id: FormatId,
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Overrides the document background when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Rgba>,
}

impl Format {
    pub fn size(&self) -> (f32, f32) {
        (self.width as f32, self.height as f32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayerKind {
    Rect,
    Ellipse,
    Text,
    Image,
}

impl LayerKind {
    pub fn label(self) -> &'static str {
        match self {
            LayerKind::Rect => "Rectangle",
            LayerKind::Ellipse => "Ellipse",
            LayerKind::Text => "Text",
            LayerKind::Image => "Image",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub rect: Rect,
    /// Pixels per design unit, for font size, stroke and corner radius.
    pub scale: f32,
    /// True once this format was laid out by hand. `Scope::All` leaves it alone.
    #[serde(default)]
    pub custom: bool,
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub overrides: Overrides,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub kind: LayerKind,
    #[serde(default)]
    pub locked: bool,
    pub shared: Props,
    /// The format that new formats adapt this layer from.
    pub home: FormatId,
    pub placements: BTreeMap<FormatId, Placement>,
}

impl Layer {
    /// Properties as they appear in one format.
    pub fn props(&self, format: FormatId) -> Props {
        match self.placements.get(&format) {
            Some(p) => self.shared.with(&p.overrides),
            None => self.shared.clone(),
        }
    }

    /// True when the format differs from the shared layer in any way.
    pub fn is_custom(&self, format: FormatId) -> bool {
        self.placements
            .get(&format)
            .is_some_and(|p| p.custom || !p.overrides.is_empty())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Document {
    pub formats: Vec<Format>,
    pub background: Rgba,
    /// Bottom to top, shared by every format.
    pub layers: Vec<Layer>,
    #[serde(default)]
    pub assets: Vec<AssetRef>,
    next_id: u64,
}

impl Default for Document {
    fn default() -> Self {
        Document {
            formats: Vec::new(),
            background: [255, 255, 255, 255],
            layers: Vec::new(),
            assets: Vec::new(),
            next_id: 1,
        }
    }
}

impl Document {
    /// A new document with an Instagram feed and story side by side.
    pub fn new_social() -> Self {
        let mut doc = Document::default();
        doc.add_format("Feed 4:5", 1080, 1350);
        doc.add_format("Story 9:16", 1080, 1920);
        doc
    }

    fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn format(&self, id: FormatId) -> Option<&Format> {
        self.formats.iter().find(|f| f.id == id)
    }

    pub fn format_mut(&mut self, id: FormatId) -> Option<&mut Format> {
        self.formats.iter_mut().find(|f| f.id == id)
    }

    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    pub fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    pub fn layer_index(&self, id: LayerId) -> Option<usize> {
        self.layers.iter().position(|l| l.id == id)
    }

    pub fn asset(&self, id: u64) -> Option<&Arc<Asset>> {
        self.assets.iter().find(|a| a.0.id == id).map(|a| &a.0)
    }

    pub fn background_of(&self, format: FormatId) -> Rgba {
        self.format(format)
            .and_then(|f| f.background)
            .unwrap_or(self.background)
    }

    /// Adds an artboard and lays every existing layer out in it.
    pub fn add_format(&mut self, name: &str, width: u32, height: u32) -> FormatId {
        let id = self.take_id();
        let format = Format {
            id,
            name: name.to_string(),
            width: width.clamp(16, 16_000),
            height: height.clamp(16, 16_000),
            background: None,
        };
        let to = format.size();
        self.formats.push(format);
        for i in 0..self.layers.len() {
            if let Some(placement) = self.adapted(i, to, None) {
                self.layers[i].placements.insert(id, placement);
            }
        }
        id
    }

    /// Layout of layer `index` for a format of size `to`, taken from its home
    /// format, or else from the first format that still follows it.
    fn adapted(&self, index: usize, to: (f32, f32), skip: Option<FormatId>) -> Option<Placement> {
        let layer = &self.layers[index];
        let usable = |id: &FormatId| Some(*id) != skip && layer.placements.contains_key(id);
        let source = Some(layer.home)
            .filter(|id| usable(id))
            .or_else(|| {
                layer
                    .placements
                    .iter()
                    .find(|(id, p)| usable(id) && !p.custom)
                    .map(|(id, _)| *id)
            })
            .or_else(|| layer.placements.keys().copied().find(|id| usable(id)))?;
        let from = self.format(source)?.size();
        let p = &layer.placements[&source];
        let (rect, ratio) = adapt(p.rect, from, to);
        Some(Placement {
            rect,
            scale: p.scale * ratio,
            custom: false,
            overrides: Overrides::default(),
        })
    }

    pub fn remove_format(&mut self, id: FormatId) {
        if self.formats.len() <= 1 {
            return;
        }
        self.formats.retain(|f| f.id != id);
        let fallback = self.formats[0].id;
        for layer in &mut self.layers {
            layer.placements.remove(&id);
            if layer.home == id {
                layer.home = fallback;
            }
        }
    }

    /// Changes the size of an artboard and lays out its untouched layers again.
    pub fn resize_format(&mut self, id: FormatId, width: u32, height: u32) {
        let Some(format) = self.format_mut(id) else {
            return;
        };
        let old = format.size();
        format.width = width.clamp(16, 16_000);
        format.height = height.clamp(16, 16_000);
        let new = format.size();
        for layer in &mut self.layers {
            if let Some(p) = layer.placements.get_mut(&id) {
                let (rect, ratio) = adapt(p.rect, old, new);
                p.rect = rect;
                p.scale *= ratio;
            }
        }
    }

    /// Adds a layer drawn at `rect` in `home`, and places it in every format.
    pub fn add_layer(
        &mut self,
        kind: LayerKind,
        home: FormatId,
        rect: Rect,
        mut props: Props,
    ) -> LayerId {
        let id = self.take_id();
        let number = self.layers.iter().filter(|l| l.kind == kind).count() + 1;
        let size = self.format(home).map_or((1080.0, 1080.0), Format::size);
        let scale = unit(size);
        // New lengths are given in pixels of the home format.
        props.font_size /= scale;
        props.stroke_width /= scale;
        props.corner_radius /= scale;
        let mut placements = BTreeMap::new();
        placements.insert(
            home,
            Placement {
                rect,
                scale,
                custom: false,
                overrides: Overrides::default(),
            },
        );
        for format in &self.formats {
            if format.id != home {
                let (r, ratio) = adapt(rect, size, format.size());
                placements.insert(
                    format.id,
                    Placement {
                        rect: r,
                        scale: scale * ratio,
                        custom: false,
                        overrides: Overrides::default(),
                    },
                );
            }
        }
        self.layers.push(Layer {
            id,
            name: format!("{} {number}", kind.label()),
            kind,
            locked: false,
            shared: props,
            home,
            placements,
        });
        id
    }

    pub fn add_asset(&mut self, mut asset: Asset) -> u64 {
        asset.id = self.take_id();
        let id = asset.id;
        self.assets.push(AssetRef(Arc::new(asset)));
        id
    }

    /// Inserts copies of `layers` (possibly from another document state) on top,
    /// shifted by `offset` design units, and returns their new ids.
    pub fn paste_layers(&mut self, layers: &[Layer], offset: f32) -> Vec<LayerId> {
        let mut ids = Vec::new();
        for source in layers {
            let mut layer = source.clone();
            layer.id = self.take_id();
            // Drop formats that no longer exist, then fill in the missing ones.
            layer
                .placements
                .retain(|id, _| self.formats.iter().any(|f| f.id == *id));
            if layer.placements.is_empty() {
                continue;
            }
            if !layer.placements.contains_key(&layer.home) {
                layer.home = *layer.placements.keys().next().expect("not empty");
            }
            for p in layer.placements.values_mut() {
                p.rect = p.rect.translated(offset * p.scale, offset * p.scale);
            }
            ids.push(layer.id);
            self.layers.push(layer);
            let index = self.layers.len() - 1;
            for f in self.formats.clone() {
                if !self.layers[index].placements.contains_key(&f.id)
                    && let Some(p) = self.adapted(index, f.size(), None)
                {
                    self.layers[index].placements.insert(f.id, p);
                }
            }
        }
        ids
    }

    pub fn remove_layers(&mut self, ids: &[LayerId]) {
        self.layers.retain(|l| !ids.contains(&l.id));
    }

    /// Moves the given layers one step, or all the way, up or down the stack.
    pub fn reorder(&mut self, ids: &[LayerId], up: bool, all_the_way: bool) {
        let selected = |l: &Layer| ids.contains(&l.id);
        if all_the_way {
            // Stable sort keeps the relative order inside each group.
            self.layers.sort_by_key(|l| selected(l) == up);
            return;
        }
        let n = self.layers.len();
        for step in 1..n {
            let i = if up { n - 1 - step } else { step };
            let j = if up { i + 1 } else { i - 1 };
            if selected(&self.layers[i]) && !selected(&self.layers[j]) {
                self.layers.swap(i, j);
            }
        }
    }

    /// Moves a layer to a given position in the stack.
    pub fn move_layer(&mut self, id: LayerId, to: usize) {
        if let Some(from) = self.layer_index(id) {
            let layer = self.layers.remove(from);
            self.layers.insert(to.min(self.layers.len()), layer);
        }
    }

    pub fn set_prop(&mut self, id: LayerId, format: FormatId, scope: Scope, value: Value) {
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        match scope {
            Scope::All => {
                // The format being looked at must show the new value too.
                if let Some(p) = layer.placements.get_mut(&format) {
                    p.overrides.clear(value.prop());
                }
                layer.shared.set(value);
            }
            Scope::Format => {
                if let Some(p) = layer.placements.get_mut(&format) {
                    p.overrides.set(value);
                }
            }
        }
    }

    /// Drops the override of one property in one format.
    pub fn reset_prop(&mut self, id: LayerId, format: FormatId, prop: Prop) {
        if let Some(p) = self
            .layer_mut(id)
            .and_then(|l| l.placements.get_mut(&format))
        {
            p.overrides.clear(prop);
        }
    }

    /// Makes one format's value the shared one, everywhere.
    pub fn apply_prop_to_all(&mut self, id: LayerId, format: FormatId, prop: Prop) {
        if let Some(layer) = self.layer_mut(id) {
            let value = layer.props(format).get(prop);
            layer.shared.set(value);
            for p in layer.placements.values_mut() {
                p.overrides.clear(prop);
            }
        }
    }

    /// Moves or resizes a layer, as seen in `format`, to `new`.
    pub fn set_rect(&mut self, id: LayerId, format: FormatId, scope: Scope, new: Rect) {
        let Some(size) = self.format(format).map(Format::size) else {
            return;
        };
        let sizes: BTreeMap<FormatId, (f32, f32)> =
            self.formats.iter().map(|f| (f.id, f.size())).collect();
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        let Some(old) = layer.placements.get(&format).map(|p| p.rect) else {
            return;
        };
        if old == new {
            return;
        }
        for (other, p) in layer.placements.iter_mut() {
            if *other == format {
                p.rect = new;
                p.custom |= scope == Scope::Format;
            } else if scope == Scope::All && !p.custom {
                let Some(other_size) = sizes.get(other) else {
                    continue;
                };
                let k = unit(*other_size) / unit(size);
                let rw = if old.w > 0.0 { new.w / old.w } else { 1.0 };
                let rh = if old.h > 0.0 { new.h / old.h } else { 1.0 };
                p.rect = Rect::new(
                    p.rect.x + (new.x - old.x) * k,
                    p.rect.y + (new.y - old.y) * k,
                    p.rect.w * rw,
                    p.rect.h * rh,
                );
            }
        }
    }

    /// Forgets everything that is specific to `format` for this layer.
    pub fn reset_to_shared(&mut self, id: LayerId, format: FormatId) {
        let Some(index) = self.layer_index(id) else {
            return;
        };
        let Some(size) = self.format(format).map(Format::size) else {
            return;
        };
        if let Some(p) = self.adapted(index, size, Some(format)) {
            self.layers[index].placements.insert(format, p);
        } else if let Some(p) = self.layers[index].placements.get_mut(&format) {
            p.custom = false;
            p.overrides = Overrides::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Document, FormatId, FormatId, LayerId) {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let story = doc.formats[1].id;
        let layer = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(100.0, 100.0, 300.0, 200.0),
            Props::default(),
        );
        (doc, feed, story, layer)
    }

    fn rect(doc: &Document, layer: LayerId, format: FormatId) -> Rect {
        doc.layer(layer).unwrap().placements[&format].rect
    }

    #[test]
    fn new_layers_appear_in_every_format() {
        let (doc, _, story, layer) = setup();
        assert_eq!(rect(&doc, layer, story), Rect::new(100.0, 100.0, 300.0, 200.0));
    }

    #[test]
    fn all_scope_moves_followers_and_leaves_custom_ones() {
        let (mut doc, feed, story, layer) = setup();
        let square = doc.add_format("Square", 1080, 1080);
        doc.set_rect(layer, square, Scope::Format, Rect::new(5.0, 5.0, 300.0, 200.0));
        doc.set_rect(layer, feed, Scope::All, Rect::new(150.0, 120.0, 300.0, 200.0));
        assert_eq!(rect(&doc, layer, story).x, 150.0);
        assert_eq!(rect(&doc, layer, story).y, 120.0);
        assert_eq!(rect(&doc, layer, square).x, 5.0);
    }

    #[test]
    fn format_scope_only_touches_one_format() {
        let (mut doc, feed, story, layer) = setup();
        doc.set_rect(layer, story, Scope::Format, Rect::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(rect(&doc, layer, feed).x, 100.0);
        assert!(doc.layer(layer).unwrap().is_custom(story));
        doc.reset_to_shared(layer, story);
        assert_eq!(rect(&doc, layer, story), rect(&doc, layer, feed));
    }

    #[test]
    fn overrides_win_until_the_overridden_format_is_edited_for_all() {
        let (mut doc, feed, story, layer) = setup();
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        doc.set_prop(layer, story, Scope::Format, Value::Fill(red));
        doc.set_prop(layer, feed, Scope::All, Value::Fill(blue));
        assert_eq!(doc.layer(layer).unwrap().props(story).fill, red);
        assert_eq!(doc.layer(layer).unwrap().props(feed).fill, blue);
        doc.set_prop(layer, story, Scope::All, Value::Fill(blue));
        assert!(!doc.layer(layer).unwrap().is_custom(story));
    }

    #[test]
    fn lengths_scale_with_the_format() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let wide = doc.add_format("Link", 1200, 628);
        let t = doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(100.0, 600.0, 800.0, 100.0),
            Props {
                font_size: 100.0,
                ..Props::default()
            },
        );
        let layer = doc.layer(t).unwrap();
        let px = layer.shared.font_size * layer.placements[&wide].scale;
        assert!((px - 100.0 * 628.0 / 1080.0).abs() < 0.01);
    }

    #[test]
    fn reorder_moves_selection() {
        let (mut doc, feed, _, a) = setup();
        let b = doc.add_layer(LayerKind::Rect, feed, Rect::default(), Props::default());
        let c = doc.add_layer(LayerKind::Rect, feed, Rect::default(), Props::default());
        let order = |d: &Document| d.layers.iter().map(|l| l.id).collect::<Vec<_>>();
        doc.reorder(&[a], true, false);
        assert_eq!(order(&doc), vec![b, a, c]);
        doc.reorder(&[c], false, true);
        assert_eq!(order(&doc), vec![c, b, a]);
    }
}
