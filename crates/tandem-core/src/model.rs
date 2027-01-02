//! The document: one stack of layers shared by several formats.
//!
//! Editing scope decides what an edit writes:
//! * `Scope::All` writes shared properties, and moves or resizes the touched
//!   placement together with every placement that has not been customised.
//! * `Scope::Format` writes only the touched format, as an override.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tandem_i18n::{fill, noop, tr, trf};

use raster_tools::{EditStack, Step};
use serde::{Deserialize, Serialize};

use crate::adapt::{
    Laid, LayoutOption, Part, adapt, adapt_slides, adapt_together, layout, layout_options, unit,
};
use crate::asset::{Asset, AssetRef};
use crate::geom::{Rect, wrap_degrees};
use crate::groups::{Group, GroupId};
use crate::guides::{Grid, Guide};
use crate::props::{FillStyle, OnPath, Overrides, Prop, Props, Rgba, Value};
use crate::review::{Comment, SavedVersion};
use crate::runs::{self, CharStyle, StyleRun};
use crate::styles::TextStyle;
use crate::swatches::Swatch;
use crate::symbols::{Link, Symbol};
use crate::textwrap::Around;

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
    /// Which way of arranging the design the format was given.
    #[serde(default, skip_serializing_if = "is_automatic")]
    pub arrangement: LayoutOption,
}

fn is_automatic(option: &LayoutOption) -> bool {
    *option == LayoutOption::Automatic
}

impl Format {
    pub fn size(&self) -> (f32, f32) {
        (self.width as f32, self.height as f32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum LayerKind {
    Rect,
    Ellipse,
    Text,
    Image,
    /// A vector path; its geometry is in `Props::outline`.
    Path,
    /// Changes the colours of everything below it, inside its box, by the
    /// adjustments in `Props::edits` (added with `add_edit`). Make one as big as
    /// the format to change the whole card.
    Adjustment,
}

/// What a new layer or group is called, from a text such as `Group {number}`,
/// in the app's language. Names saved in a design are never changed.
pub(crate) fn numbered(pattern: &str, number: impl std::fmt::Display) -> String {
    fill(tr(pattern), &[("number", number.to_string())])
}

impl LayerKind {
    /// What a new layer of this kind is called, before it is translated.
    fn new_name(self) -> &'static str {
        match self {
            LayerKind::Rect => noop("Rectangle {number}"),
            LayerKind::Ellipse => noop("Ellipse {number}"),
            LayerKind::Text => noop("Text {number}"),
            LayerKind::Image => noop("Image {number}"),
            LayerKind::Path => noop("Path {number}"),
            LayerKind::Adjustment => noop("Adjustment {number}"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LayerKind::Rect => "Rectangle",
            LayerKind::Ellipse => "Ellipse",
            LayerKind::Text => "Text",
            LayerKind::Image => "Image",
            LayerKind::Path => "Path",
            LayerKind::Adjustment => "Adjustment",
        }
    }
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub rect: Rect,
    /// Pixels per design unit, for font size, stroke and corner radius.
    pub scale: f32,
    /// Degrees clockwise about the centre of the layer's box.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f32,
    /// True once this format was laid out by hand. `Scope::All` leaves it alone.
    #[serde(default)]
    pub custom: bool,
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub overrides: Overrides,
    /// What the format's layout changes in the look here, such as light words
    /// over a photo. `overrides` come on top.
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub styled: Overrides,
    /// What a text keeps clear of here, worked out by `textwrap::refresh`.
    #[serde(skip)]
    pub around: Around,
}

/// The colours a layer can be marked with in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LayerColor {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Violet,
    Gray,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub kind: LayerKind,
    #[serde(default)]
    pub locked: bool,
    /// Tells layers apart in the list. It is no part of the design, and is
    /// shared by all formats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<LayerColor>,
    /// Shows only where the first unclipped layer below it has pixels. Shared
    /// by all formats, like the stacking order.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clipped: bool,
    /// The innermost group the layer is in; see `groups`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<GroupId>,
    /// The symbol the layer shows, if it is part of an instance of one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
    /// Which part of a chart the layer is; see `chart`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart_part: Option<String>,
    /// Which part of a table this is, such as "cell:1:2".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_part: Option<String>,
    pub shared: Props,
    /// The format that new formats adapt this layer from.
    pub home: FormatId,
    pub placements: BTreeMap<FormatId, Placement>,
}

impl Layer {
    /// Properties as they appear in one format.
    pub fn props(&self, format: FormatId) -> Props {
        match self.placements.get(&format) {
            Some(p) => {
                let mut props = self.shared.with(&p.styled).with(&p.overrides);
                if props.is_in_area() {
                    props.area.ratio = p.rect.h / p.rect.w.max(1.0);
                }
                props.around = p.around.clone();
                props
            }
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

/// Layers on the clipboard, or saved in the library.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clip {
    pub layers: Vec<Layer>,
    #[serde(default, deserialize_with = "crate::asset::decode_all")]
    pub assets: Vec<AssetRef>,
    pub formats: Vec<Format>,
    /// The groups the layers are in, and whether all of each was copied.
    pub groups: Vec<(Group, bool)>,
    /// The text styles the layers follow.
    #[serde(default)]
    pub text_styles: Vec<TextStyle>,
    /// The numbers and names of the symbols the layers show.
    #[serde(default)]
    pub symbols: Vec<(u64, String)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub formats: Vec<Format>,
    pub background: Rgba,
    /// Bottom to top, shared by every format.
    pub layers: Vec<Layer>,
    #[serde(default, deserialize_with = "crate::asset::decode_all")]
    pub assets: Vec<AssetRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<Guide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<Grid>,
    /// Name of the brand this design is made for. What the brand asks for is kept
    /// by the app, not in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand: Option<String>,
    /// Colours saved by name; see `swatches`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub swatches: Vec<Swatch>,
    /// Text styles saved by name; see `styles`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_styles: Vec<TextStyle>,
    /// Elements used in several places; see `symbols`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbols: Vec<Symbol>,
    /// Remarks pinned to points; see `review`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<Comment>,
    /// Kept apart from the rest by `io`, and left alone by undo.
    #[serde(skip)]
    pub versions: Vec<SavedVersion>,
    pub(crate) next_id: u64,
}

impl Default for Document {
    fn default() -> Self {
        Document {
            formats: Vec::new(),
            background: [255, 255, 255, 255],
            layers: Vec::new(),
            assets: Vec::new(),
            groups: Vec::new(),
            guides: Vec::new(),
            grid: None,
            brand: None,
            swatches: Vec::new(),
            text_styles: Vec::new(),
            symbols: Vec::new(),
            comments: Vec::new(),
            versions: Vec::new(),
            next_id: 1,
        }
    }
}

impl Document {
    /// A new document with an Instagram feed and story side by side.
    pub fn new_social() -> Self {
        let mut doc = Document::default();
        doc.add_format("Feed", 1080, 1350);
        doc.add_format("Story", 1080, 1920);
        doc
    }

    pub(crate) fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// An id that nothing else in this document uses.
    pub fn new_id(&mut self) -> u64 {
        self.take_id()
    }

    pub fn format(&self, id: FormatId) -> Option<&Format> {
        self.formats.iter().find(|f| f.id == id)
    }

    pub fn format_mut(&mut self, id: FormatId) -> Option<&mut Format> {
        self.formats.iter_mut().find(|f| f.id == id)
    }

    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        // From the top: ids are unique, and the layers just added (the ones
        // worked on most, above all while a big file is opened) are there.
        self.layers.iter().rfind(|l| l.id == id)
    }

    pub fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.iter_mut().rfind(|l| l.id == id)
    }

    pub fn layer_index(&self, id: LayerId) -> Option<usize> {
        self.layers.iter().rposition(|l| l.id == id)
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
            arrangement: LayoutOption::Automatic,
        };
        self.formats.push(format.clone());
        // One engine run for each format that layers come from.
        let mut runs: BTreeMap<FormatId, BTreeMap<LayerId, Laid>> = BTreeMap::new();
        for i in 0..self.layers.len() {
            let Some(source) = self.source_of(i, Some(id)) else {
                continue;
            };
            let laid = runs
                .entry(source)
                .or_insert_with(|| layout(self, source, &format, &[]))
                .get(&self.layers[i].id)
                .copied();
            // Layers hidden in their source still need a place.
            let placement = laid
                .map(Laid::placement)
                .or_else(|| self.adapted(i, &format, Some(id)));
            if let Some(placement) = placement {
                self.layers[i].placements.insert(id, placement);
            }
        }
        self.dress(id);
        id
    }

    /// The format that layer `index` is adapted from: its home, or else the
    /// first one that still follows it. `skip` is never chosen.
    pub(crate) fn source_of(&self, index: usize, skip: Option<FormatId>) -> Option<FormatId> {
        let layer = &self.layers[index];
        let usable = |id: &FormatId| Some(*id) != skip && layer.placements.contains_key(id);
        // A format with its own shape is not a good source for the others.
        let plain =
            |id: &FormatId| usable(id) && !layer.placements[id].overrides.has(Prop::Outline);
        Some(layer.home)
            .filter(|id| plain(id))
            .or_else(|| {
                layer
                    .placements
                    .iter()
                    .find(|(id, p)| plain(id) && !p.custom)
                    .map(|(id, _)| *id)
            })
            .or_else(|| layer.placements.keys().copied().find(|id| usable(id)))
    }

    /// Position of layer `index` alone, carried over to format `to` by its
    /// distance to the edges.
    fn adapted(&self, index: usize, to: &Format, skip: Option<FormatId>) -> Option<Placement> {
        let source = self.source_of(index, skip)?;
        let layer = &self.layers[index];
        let from = self.format(source)?;
        let p = &layer.placements[&source];
        let (rect, ratio) = adapt_slides(p.rect, from, to);
        Some(Placement {
            rect,
            scale: p.scale * ratio,
            rotation: p.rotation,
            custom: false,
            overrides: Overrides::default(),
            styled: Overrides::default(),
            around: Around::default(),
        })
    }

    /// The format most of the design is adapted to `format` from.
    pub(crate) fn main_source(&self, format: FormatId) -> Option<FormatId> {
        let mut count: BTreeMap<FormatId, usize> = BTreeMap::new();
        for i in 0..self.layers.len() {
            if let Some(source) = self.source_of(i, Some(format)) {
                *count.entry(source).or_default() += 1;
            }
        }
        count.into_iter().max_by_key(|c| c.1).map(|c| c.0)
    }

    /// Whether the design was made in `format`, which then has nothing to be
    /// arranged from.
    fn is_home(&self, format: FormatId) -> bool {
        self.layers.iter().any(|l| l.home == format)
    }

    /// The ways of arranging the design in `format` that are worth offering,
    /// the automatic one first. Empty for the format the design was made in.
    pub fn layout_options(&self, format: FormatId) -> Vec<LayoutOption> {
        let Some(target) = self.format(format).filter(|_| !self.is_home(format)) else {
            return Vec::new();
        };
        let Some(source) = self.main_source(format) else {
            return Vec::new();
        };
        let mut options = layout_options(self, source, target);
        // A photo behind the words only where they miss its subject.
        if options.contains(&LayoutOption::PictureBehind) {
            let mut tried = self.clone();
            tried.arrange_format(format, LayoutOption::PictureBehind);
            if tried.covers_subject(format) {
                options.retain(|&o| o != LayoutOption::PictureBehind);
            }
        }
        // The one in use is always listed.
        if !options.contains(&target.arrangement) {
            options.push(target.arrangement);
        }
        options
    }

    /// Whether something that can move was placed by hand in `format`.
    pub fn moved_by_hand(&self, format: FormatId) -> bool {
        self.layers
            .iter()
            .any(|l| !l.locked && l.placements.get(&format).is_some_and(|p| p.custom))
    }

    /// The other formats that are not arranged the way `format` is, leaving
    /// out the one the design was made in.
    pub fn unlike_layout(&self, format: FormatId) -> Vec<FormatId> {
        let Some(option) = self.format(format).map(|f| f.arrangement) else {
            return Vec::new();
        };
        self.formats
            .iter()
            .filter(|f| f.id != format && f.arrangement != option && !self.is_home(f.id))
            .map(|f| f.id)
            .collect()
    }

    /// Whether `format` can be given `option` without losing work: it offers
    /// it and nothing in it was moved by hand.
    pub fn takes_layout(&self, format: FormatId, option: LayoutOption) -> bool {
        !self.moved_by_hand(format) && self.layout_options(format).contains(&option)
    }

    /// Arranges `format` again in the way given. Layers go where that way puts
    /// them, hand-placed ones too; locked ones stay. What was typed or styled
    /// for this format is kept. Later changes to the design follow the choice.
    pub fn arrange_format(&mut self, format: FormatId, option: LayoutOption) {
        if self.is_home(format) {
            return;
        }
        let Some(target) = self.format_mut(format) else {
            return;
        };
        target.arrangement = option;
        let target = target.clone();
        let mut runs: BTreeMap<FormatId, BTreeMap<LayerId, Laid>> = BTreeMap::new();
        for i in 0..self.layers.len() {
            let Some(source) = self.source_of(i, Some(format)) else {
                continue;
            };
            let Some(laid) = runs
                .entry(source)
                .or_insert_with(|| layout(self, source, &target, &[]))
                .get(&self.layers[i].id)
                .copied()
            else {
                continue;
            };
            let layer = &mut self.layers[i];
            if layer.locked {
                continue;
            }
            let Some(p) = layer.placements.get_mut(&format) else {
                continue;
            };
            (p.rect, p.scale, p.rotation) = (laid.rect, laid.scale, laid.rotation);
            p.custom = false;
            // A chart scaled as a whole takes back the shape it has at home.
            if layer.chart_part.is_some() {
                p.overrides.clear(Prop::Outline);
            }
        }
        self.dress(format);
        crate::adapt::with_text(|text| self.lay_tables_in(format, text));
        // So that a copy made to preview this is drawn right too.
        crate::autolayout::restack_format(self, format);
        crate::textwrap::refresh(self);
    }

    pub fn remove_format(&mut self, id: FormatId) {
        if self.formats.len() <= 1 {
            return;
        }
        self.formats.retain(|f| f.id != id);
        self.comments.retain(|c| c.format != id);
        self.guides.retain(|g| g.format != Some(id));
        for group in &mut self.groups {
            group.own_look.remove(&id);
        }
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
        // A format left as automatic layout made it is laid out again.
        let follows = self.follows_layout(id);
        let Some(format) = self.format_mut(id) else {
            return;
        };
        let old = format.size();
        format.width = width.clamp(16, 16_000);
        format.height = height.clamp(16, 16_000);
        let new = format.size();
        if follows {
            let option = format.arrangement;
            self.arrange_format(id, option);
            return;
        }
        // Hidden layers move too, but tie nothing together.
        let (shown, hidden): (Vec<_>, Vec<_>) = self
            .layers
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                let rect = l.placements.get(&id)?.rect;
                Some((i, rect, l.props(id).visible))
            })
            .partition(|(_, _, visible)| *visible);
        let parts: Vec<_> = shown
            .iter()
            .map(|&(i, rect, _)| {
                let layer = &self.layers[i];
                Part {
                    rect,
                    group: self.group_chain(layer.group).first().copied(),
                    // Text in a shape is scaled like the shape around it.
                    text: layer.kind == LayerKind::Text && !layer.props(id).is_in_area(),
                }
            })
            .collect();
        let (moved, ratio) = adapt_together(&parts, old, new);
        let hidden = hidden
            .iter()
            .map(|&(i, rect, _)| (i, adapt(rect, old, new).0));
        for (i, rect) in shown.iter().map(|s| s.0).zip(moved).chain(hidden) {
            if let Some(p) = self.layers[i].placements.get_mut(&id) {
                p.rect = rect;
                p.scale *= ratio;
            }
        }
        self.dress(id);
        crate::adapt::with_text(|text| self.lay_tables_in(id, text));
    }

    /// Whether `format` shows the design where automatic layout puts it: it is
    /// not the one the design was made in and nothing was moved there since.
    /// Tables are left out, as they are laid out again within their room.
    pub(crate) fn follows_layout(&self, format: FormatId) -> bool {
        if self.is_home(format) || self.moved_by_hand(format) {
            return false;
        }
        let Some(target) = self.format(format) else {
            return false;
        };
        let mut runs: BTreeMap<FormatId, BTreeMap<LayerId, Laid>> = BTreeMap::new();
        let mut any = false;
        let same = (0..self.layers.len()).all(|i| {
            let layer = &self.layers[i];
            if layer.locked || layer.table_part.is_some() || !layer.props(format).visible {
                return true;
            }
            let Some(source) = self.source_of(i, Some(format)) else {
                return true;
            };
            let laid = runs
                .entry(source)
                .or_insert_with(|| layout(self, source, target, &[]));
            let Some((p, b)) = layer.placements.get(&format).zip(laid.get(&layer.id)) else {
                return true;
            };
            any = true;
            (p.rect.x - b.rect.x).abs() < 1.0
                && (p.rect.y - b.rect.y).abs() < 1.0
                && (p.rect.w - b.rect.w).abs() < 1.0
                // A text box takes its height from its lines, unless they sit
                // lower in it.
                && (layer.kind == LayerKind::Text && layer.props(format).seat() == 0.0
                    || (p.rect.h - b.rect.h).abs() < 1.0)
        });
        any && same
    }

    /// Adds a layer drawn at `rect` in `home`, and lays it out in every format.
    ///
    /// A format whose layers from `home` are still where automatic layout put
    /// them is laid out again as a whole, so the new layer gets room. In a
    /// format that was arranged by hand only the new layer is placed.
    pub fn add_layer(
        &mut self,
        kind: LayerKind,
        home: FormatId,
        rect: Rect,
        mut props: Props,
    ) -> LayerId {
        props.text = crate::text::clean(&props.text);
        let id = self.add_layer_here(kind, home, rect, props);
        // Until a carousel has words on a later slide it is laid out as one
        // wide picture, which would shrink what is put on its first slide. A
        // format of one slide keeps that as large as it is there.
        let slides = self.format(home).map_or(1, Format::slides);
        let cover = slides > 1
            && crate::carousel::slide_of(rect, slides) == Some(0)
            && !crate::adapt::is_carousel(self, home);
        for format in self.formats.clone() {
            if format.id != home {
                if !(cover && format.slides() == 1) {
                    self.make_room(&[id], home, &format);
                }
                self.dress(format.id);
            }
        }
        id
    }

    /// Places new layers in `format`, laying that format out again around
    /// them if it was still as automatic layout left it. Says whether it was.
    pub(crate) fn make_room(&mut self, new: &[LayerId], home: FormatId, format: &Format) -> bool {
        let followers: Vec<LayerId> = self
            .layers
            .iter()
            .filter(|l| !new.contains(&l.id) && l.home == home && l.props(home).visible)
            // What a format leaves out, such as a carousel's later slides.
            .filter(|l| l.props(format.id).visible)
            .filter(|l| l.placements.get(&format.id).is_some_and(|p| !p.custom))
            .map(|l| l.id)
            .collect();
        let with_new = layout(self, home, format, &[]);
        let mut placed: Vec<(LayerId, Laid)> = new
            .iter()
            .filter_map(|&id| Some((id, with_new.get(&id).copied()?)))
            .collect();
        if placed.is_empty() {
            return false;
        }
        let before = layout(self, home, format, new);
        let untouched = followers.iter().all(|id| {
            let now = self.layer(*id).and_then(|l| l.placements.get(&format.id));
            now.zip(before.get(id)).is_some_and(|(p, b)| {
                (p.rect.x - b.rect.x).abs() < 1.0
                    && (p.rect.y - b.rect.y).abs() < 1.0
                    && (p.rect.w - b.rect.w).abs() < 1.0
                    // A text box takes its height from its lines, unless they
                    // sit lower in it.
                    && (self.layer(*id).is_some_and(|l| {
                        l.kind == LayerKind::Text && l.props(format.id).seat() == 0.0
                    }) || (p.rect.h - b.rect.h).abs() < 1.0)
            })
        });
        if untouched {
            for id in followers {
                let laid = with_new.get(&id).copied();
                if let Some((laid, p)) = laid.zip(
                    self.layer_mut(id)
                        .and_then(|l| l.placements.get_mut(&format.id)),
                ) {
                    p.rect = laid.rect;
                    p.scale = laid.scale;
                }
            }
        } else if let [(id, laid)] = &mut placed[..]
            && let Some(beside) = self.next_to_its_partner(*id, home, format.id)
        {
            *laid = beside;
        }
        // Several new layers are one drawing: in a format arranged by hand
        // they stay as they were put.
        if untouched || new.len() == 1 {
            for (id, laid) in placed {
                if let Some(layer) = self.layer_mut(id) {
                    layer.placements.insert(format.id, laid.placement());
                }
            }
        }
        untouched
    }

    /// For a layer drawn on top of another one (a label on a button): the spot
    /// that keeps the two together wherever that other layer is now.
    fn next_to_its_partner(&self, new: LayerId, home: FormatId, format: FormatId) -> Option<Laid> {
        let layer = self.layer(new)?;
        let own = &layer.placements[&home];
        let r = own.rect;
        let canvas = self.format(home)?.size();
        let partner = self.layers.iter().rev().find(|l| {
            l.id != new
                && l.placements.get(&home).is_some_and(|p| {
                    let o = p.rect;
                    let w = (r.right().min(o.right()) - r.x.max(o.x)).max(0.0);
                    let h = (r.bottom().min(o.bottom()) - r.y.max(o.y)).max(0.0);
                    w * h >= 0.6 * r.w * r.h && o.w * o.h < 0.8 * canvas.0 * canvas.1
                })
        })?;
        let was = partner.placements.get(&home)?.rect;
        let is = partner.placements.get(&format)?.rect;
        let k = (is.w / was.w.max(1.0)).min(is.h / was.h.max(1.0));
        let (cx, cy) = r.center();
        let (wx, wy) = was.center();
        let (ix, iy) = is.center();
        Some(Laid {
            rect: Rect::new(
                ix + (cx - wx) * k - r.w * k / 2.0,
                iy + (cy - wy) * k - r.h * k / 2.0,
                r.w * k,
                r.h * k,
            ),
            scale: own.scale * k,
            rotation: own.rotation,
        })
    }

    /// Adds a layer without rearranging anything, for a layer that will only be
    /// shown in `home`.
    pub fn add_layer_here(
        &mut self,
        kind: LayerKind,
        home: FormatId,
        rect: Rect,
        mut props: Props,
    ) -> LayerId {
        let id = self.take_id();
        // One past the highest in use, so that no two layers get the same name
        // after some have been deleted.
        let (before, after) = tr(kind.new_name())
            .split_once("{number}")
            .unwrap_or_default();
        let number = self
            .layers
            .iter()
            .filter_map(|l| {
                let rest = l.name.strip_prefix(before)?;
                rest.strip_suffix(after)?.parse::<u32>().ok()
            })
            .max()
            .map_or(1, |n| n.saturating_add(1));
        let size = self.format(home).map_or((1080.0, 1080.0), Format::size);
        let scale = self.format(home).map_or(1.0, Format::unit);
        // New lengths are given in pixels of the home format.
        props.font_size /= scale;
        props.stroke_width /= scale;
        props.corner_radius /= scale;
        props.line.dash /= scale;
        props.line.gap /= scale;
        for extra in &mut props.appearance {
            extra.width /= scale;
            extra.offset = extra.offset.map(|v| v / scale);
        }
        let mut placements = BTreeMap::new();
        placements.insert(
            home,
            Placement {
                rect,
                scale,
                rotation: 0.0,
                custom: false,
                overrides: Overrides::default(),
                styled: Overrides::default(),
                around: Around::default(),
            },
        );
        for format in &self.formats {
            if format.id != home {
                let (r, ratio) = match self.format(home) {
                    Some(from) => adapt_slides(rect, from, format),
                    None => adapt(rect, size, format.size()),
                };
                placements.insert(
                    format.id,
                    Placement {
                        rect: r,
                        scale: scale * ratio,
                        rotation: 0.0,
                        custom: false,
                        overrides: Overrides::default(),
                        styled: Overrides::default(),
                        around: Around::default(),
                    },
                );
            }
        }
        self.layers.push(Layer {
            label: None,
            chart_part: None,
            table_part: None,
            id,
            name: numbered(kind.new_name(), number),
            kind,
            locked: false,
            clipped: false,
            group: None,
            link: None,
            shared: props,
            home,
            placements,
        });
        id
    }

    /// The pictures something in the design still shows or can show: its
    /// layers, and its symbols with their variants.
    pub(crate) fn pictures_in_use(&self) -> BTreeSet<u64> {
        let mut used = BTreeSet::new();
        let saved = self.symbols.iter().flat_map(|s| &s.layers);
        for layer in self.layers.iter().chain(saved) {
            used.extend(layer.shared.asset);
            used.extend(layer.shared.fill_style.asset());
            for p in layer.placements.values() {
                used.extend(p.overrides.asset.flatten());
                let fill = p.overrides.fill_style.as_ref();
                used.extend(fill.and_then(FillStyle::asset));
            }
        }
        let variants = self.symbols.iter().flat_map(|s| &s.variants);
        for value in variants.flat_map(|v| v.parts.values()).flatten() {
            match value {
                Value::Asset(id) => used.extend(*id),
                Value::FillStyle(style) => used.extend(style.asset()),
                _ => {}
            }
        }
        used
    }

    pub fn add_asset(&mut self, mut asset: Asset) -> u64 {
        asset.id = self.take_id();
        let id = asset.id;
        self.assets.push(AssetRef(Arc::new(asset)));
        id
    }

    /// Inserts copies of `clip` on top, shifted by `offset` design units, and
    /// returns their new ids. The clip may come from another document.
    pub fn paste(&mut self, clip: &Clip, offset: f32) -> Vec<LayerId> {
        let assets: BTreeMap<u64, u64> = clip
            .assets
            .iter()
            .map(|a| (a.0.id, self.adopt_asset(&a.0)))
            .collect();
        // As with layouts, a format's own values go where the format is the same.
        let same = |formats: &[Format], id: FormatId| {
            let here = formats.iter().find(|f| f.id == id);
            let there = clip.formats.iter().find(|f| f.id == id);
            matches!((here, there), (Some(a), Some(b)) if a.size() == b.size())
        };
        let formats = self.formats.clone();
        let groups = self.adopt_groups(&clip.groups, |id| same(&formats, id));
        let styles: BTreeMap<u64, u64> = self
            .adopt_text_styles(&clip.text_styles)
            .into_iter()
            .collect();
        let restyle = |id: u64| styles.get(&id).copied().unwrap_or(0);
        let mut ids = Vec::new();
        let mut sources = clip.layers.clone();
        self.adopt_links(&mut sources, &clip.symbols);
        for source in &sources {
            let mut layer = source.clone();
            layer.id = self.take_id();
            layer.group = layer.group.and_then(|g| groups.get(&g).copied().flatten());
            let remap = |a: &mut Option<u64>| {
                if let Some(id) = a {
                    *id = assets.get(id).copied().unwrap_or(*id);
                }
            };
            remap(&mut layer.shared.asset);
            let repoint = |style: &mut FillStyle| {
                if let FillStyle::Pattern(tile) = style {
                    tile.asset = assets.get(&tile.asset).copied().unwrap_or(tile.asset);
                }
            };
            repoint(&mut layer.shared.fill_style);
            layer.shared.text_style = restyle(layer.shared.text_style);
            for p in layer.placements.values_mut() {
                p.overrides.text_style = p.overrides.text_style.map(restyle);
                if let Some(asset) = &mut p.overrides.asset {
                    remap(asset);
                }
                if let Some(style) = &mut p.overrides.fill_style {
                    repoint(style);
                }
            }
            // Keep the layout of formats that are the same here as in the source.
            layer.placements.retain(|id, _| same(&self.formats, *id));
            if layer.placements.is_empty() {
                let Some((placement, from)) = source.placements.get(&source.home).zip(
                    clip.formats
                        .iter()
                        .find(|f| f.id == source.home)
                        .map(Format::size),
                ) else {
                    continue;
                };
                let first = &self.formats[0];
                let (rect, ratio) = adapt(placement.rect, from, first.size());
                let mut p = placement.clone();
                p.rect = rect;
                p.scale *= ratio;
                p.custom = false;
                layer.home = first.id;
                layer.placements.insert(first.id, p);
            } else if !layer.placements.contains_key(&layer.home) {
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
                    && let Some(p) = self.adapted(index, &f, None)
                {
                    self.layers[index].placements.insert(f.id, p);
                }
            }
        }
        ids
    }

    /// Copies layers and puts the copies right above the topmost original, as
    /// design apps do, rather than on top of everything.
    pub fn duplicate_layers(&mut self, ids: &[LayerId], offset: f32) -> Vec<LayerId> {
        let clip = self.copy(ids);
        let top = ids.iter().filter_map(|id| self.layer_index(*id)).max();
        // What is clipped to the topmost original stays with it.
        let at = top.map(|i| i + 1 + self.clipped_above(i));
        let made = self.paste(&clip, offset);
        if let Some(at) = at {
            let copies = self.layers.split_off(self.layers.len() - made.len());
            self.layers.splice(at..at, copies);
        }
        made
    }

    /// Copies the given layers, bottom to top, with the images they use.
    pub fn copy(&self, ids: &[LayerId]) -> Clip {
        let mut layers: Vec<Layer> = self
            .layers
            .iter()
            .filter(|l| ids.contains(&l.id))
            .cloned()
            .collect();
        // Only a whole instance stays an instance.
        for layer in &mut layers {
            if !self.instance_of(layer.id).iter().all(|i| ids.contains(i)) {
                layer.link = None;
            }
        }
        let symbols = (self.symbols.iter())
            .filter(|s| {
                layers
                    .iter()
                    .any(|l| l.link.is_some_and(|k| k.symbol == s.id))
            })
            .map(|s| (s.id, s.name.clone()))
            .collect();
        let used = |id: u64| {
            layers.iter().any(|l| {
                l.shared.asset == Some(id)
                    || l.shared.fill_style.asset() == Some(id)
                    || l.placements.values().any(|p| {
                        p.overrides.asset == Some(Some(id))
                            || p.overrides.fill_style.as_ref().and_then(FillStyle::asset)
                                == Some(id)
                    })
            })
        };
        let assets = self
            .assets
            .iter()
            .filter(|a| used(a.0.id))
            .cloned()
            .collect();
        let chains: Vec<GroupId> = layers
            .iter()
            .flat_map(|l| self.group_chain(l.group))
            .collect();
        let followed = |id: u64| {
            layers.iter().any(|l| {
                l.shared.text_style == id
                    || (l.placements.values()).any(|p| p.overrides.text_style == Some(id))
            })
        };
        let text_styles = (self.text_styles.iter())
            .filter(|s| followed(s.id))
            .cloned()
            .collect();
        let groups = self
            .groups
            .iter()
            .filter(|g| chains.contains(&g.id))
            .map(|g| {
                let whole = self.group_members(g.id).iter().all(|m| ids.contains(m));
                (g.clone(), whole)
            })
            .collect();
        Clip {
            text_styles,
            symbols,
            layers,
            assets,
            formats: self.formats.clone(),
            groups,
        }
    }

    fn adopt_asset(&mut self, asset: &Arc<Asset>) -> u64 {
        match self.assets.iter().find(|a| Arc::ptr_eq(&a.0, asset)) {
            Some(a) => a.0.id,
            None => self.add_asset((**asset).clone()),
        }
    }

    /// A second artboard with the same size and layout as `id`.
    pub fn duplicate_format(&mut self, id: FormatId) -> Option<FormatId> {
        let source = self.format(id)?.clone();
        let new = self.add_format(
            &trf!("{name} copy", name = source.name),
            source.width,
            source.height,
        );
        if let Some(f) = self.format_mut(new) {
            f.background = source.background;
            f.arrangement = source.arrangement;
        }
        for layer in &mut self.layers {
            if let Some(p) = layer.placements.get(&id).cloned() {
                layer.placements.insert(new, p);
            }
        }
        // Charts and tables have the same room in the copy.
        for group in &mut self.groups {
            if let Some(&own) = group.own_look.get(&id) {
                group.own_look.insert(new, own);
            }
            if let Some(auto) = &mut group.auto
                && let Some(&stack) = auto.own.get(&id)
            {
                auto.own.insert(new, stack);
            }
            if let Some(table) = &mut group.table
                && let Some(&room) = table.boxes.get(&id)
            {
                table.boxes.insert(new, room);
            }
            if let Some(chart) = &mut group.chart
                && let Some(&room) = chart.boxes.get(&id)
            {
                chart.boxes.insert(new, room);
            }
        }
        self.copy_guides(id, new);
        Some(new)
    }

    /// Makes everything about a layer in `format` the version for all formats:
    /// overridden properties become shared and the layout is adapted again.
    pub fn apply_to_all(&mut self, id: LayerId, format: FormatId) {
        let overridden: Vec<Prop> = match self.layer(id).and_then(|l| l.placements.get(&format)) {
            Some(p) => Prop::ALL
                .iter()
                .copied()
                .filter(|prop| p.overrides.has(*prop))
                .collect(),
            None => return,
        };
        for prop in overridden {
            self.apply_prop_to_all(id, format, prop);
        }
        let Some(index) = self.layer_index(id) else {
            return;
        };
        if !self.layers[index].placements[&format].custom {
            return;
        }
        self.layers[index].home = format;
        for f in self.formats.clone() {
            if f.id == format {
                continue;
            }
            // Adapted from the new home; property overrides elsewhere survive.
            if let Some(mut p) = self.adapted(index, &f, Some(f.id)) {
                if let Some(old) = self.layers[index].placements.get(&f.id) {
                    p.overrides = old.overrides.clone();
                }
                self.layers[index].placements.insert(f.id, p);
            }
        }
        if let Some(p) = self.layers[index].placements.get_mut(&format) {
            p.custom = false;
        }
    }

    /// Multiplies the font size, stroke and radius along with a resize.
    pub fn scale_lengths(&mut self, id: LayerId, format: FormatId, scope: Scope, factor: f32) {
        if let Some(layer) = self.layer_mut(id) {
            for (other, p) in layer.placements.iter_mut() {
                if *other == format || (scope == Scope::All && !p.custom) {
                    p.scale = (p.scale * factor).clamp(0.01, 100.0);
                }
            }
        }
    }

    pub fn remove_layers(&mut self, ids: &[LayerId]) {
        // Content left without its mask shows again rather than take a new one.
        self.release_masked_by(ids);
        self.layers.retain(|l| !ids.contains(&l.id));
    }

    /// Moves a layer to a given position in the stack.
    /// Moves the layer `id` to just above the layer `below`, into its group and
    /// clipping run.
    pub fn put_above(&mut self, id: LayerId, below: LayerId) {
        let (Some(from), Some(_)) = (self.layer_index(id), self.layer_index(below)) else {
            return;
        };
        if id == below {
            return;
        }
        let mut layer = self.layers.remove(from);
        let Some(mut at) = self.layer_index(below) else {
            return;
        };
        layer.group = self.layers[at].group;
        layer.clipped = self.layers[at].clipped;
        // Above what is clipped to it, which would otherwise clip to the new one.
        if !layer.clipped {
            at += self.clipped_above(at);
        }
        self.layers.insert(at + 1, layer);
    }

    pub fn move_layer(&mut self, id: LayerId, to: usize) {
        if let Some(from) = self.layer_index(id) {
            let layer = self.layers.remove(from);
            self.layers.insert(to.min(self.layers.len()), layer);
        }
    }

    pub fn set_prop(&mut self, id: LayerId, format: FormatId, scope: Scope, value: Value) {
        let value = match value {
            Value::Text(words) => Value::Text(crate::text::clean(&words)),
            value => value,
        };
        if let Some(layer) = self.layer_mut(id) {
            keep_runs(layer, format, scope, &value);
        }
        // Runs for a format that words the text its own way are its own too.
        let own_words = self.layer(id).is_some_and(|l| {
            let placement = l.placements.get(&format);
            placement.is_some_and(|p| p.overrides.text.is_some())
        });
        let scope = match value {
            Value::Runs(_) if own_words => Scope::Format,
            _ => scope,
        };
        // Choosing a plain colour replaces a gradient.
        if matches!(value, Value::Fill(_))
            && self
                .layer(id)
                .is_some_and(|l| l.props(format).fill_style != FillStyle::Solid)
        {
            self.set_prop(id, format, scope, Value::FillStyle(FillStyle::Solid));
        }
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        let prop = value.prop();
        match scope {
            Scope::All => {
                // The format being looked at must show the new value too.
                if let Some(p) = layer.placements.get_mut(&format) {
                    p.overrides.clear(prop);
                }
                layer.shared.set(value);
            }
            Scope::Format => {
                if let Some(p) = layer.placements.get_mut(&format) {
                    p.overrides.set(value);
                }
            }
        }
        // Where a layout looked in a picture is no longer where to look once
        // a person says otherwise or the picture is another one.
        if matches!(prop, Prop::Focus | Prop::Asset) {
            let formats: Vec<FormatId> = layer
                .placements
                .iter_mut()
                .filter(|(f, _)| scope == Scope::All || **f == format)
                .map(|(&f, p)| {
                    p.styled.focus = None;
                    f
                })
                .collect();
            if prop == Prop::Asset {
                for format in formats {
                    self.keep_in_view(format);
                }
            }
        }
    }

    /// Adds a picture clipped to the shape at `index`, laid out like the shape
    /// in every format.
    pub(crate) fn fill_shape(&mut self, index: usize, asset: u64, name: Option<String>) -> LayerId {
        let id = self.take_id();
        let number = self
            .layers
            .iter()
            .filter(|l| l.kind == LayerKind::Image)
            .count()
            + 1;
        let shape = &self.layers[index];
        let mut placements = shape.placements.clone();
        for placed in placements.values_mut() {
            placed.overrides = Overrides {
                visible: placed.overrides.visible,
                ..Overrides::default()
            };
        }
        let picture = Layer {
            label: None,
            chart_part: None,
            table_part: None,
            id,
            name: name.unwrap_or_else(|| numbered(LayerKind::Image.new_name(), number)),
            kind: LayerKind::Image,
            locked: false,
            clipped: true,
            group: shape.group,
            link: None,
            shared: Props {
                asset: Some(asset),
                visible: shape.shared.visible,
                ..Props::default()
            },
            home: shape.home,
            placements,
        };
        self.layers.insert(index + 1, picture);
        id
    }

    /// The font families that text layers are set in, in any format, each with
    /// the number of layers using it.
    pub fn font_families(&self) -> BTreeMap<String, usize> {
        let mut families = BTreeMap::new();
        for layer in self.layers.iter().filter(|l| l.kind == LayerKind::Text) {
            let own = layer
                .placements
                .values()
                .filter_map(|p| p.overrides.font_family.as_ref());
            let used: BTreeSet<_> = own.chain([&layer.shared.font_family]).collect();
            for family in used {
                *families.entry(family.clone()).or_default() += 1;
            }
        }
        families
    }

    pub(crate) fn replace_font(&mut self, from: &str, to: &str) {
        // Symbols too, or a variant would bring the old font back.
        let kept = self.symbols.iter_mut().flat_map(|s| {
            for value in (s.variants.iter_mut()).flat_map(|v| v.parts.values_mut().flatten()) {
                if matches!(value, Value::FontFamily(f) if f == from) {
                    *value = Value::FontFamily(to.to_string());
                }
            }
            &mut s.layers
        });
        // Only text shows a font, as `font_families` counts. Other layers are left
        // alone, so that a locked one does not stop an assistant's replacement.
        let layers = self.layers.iter_mut().chain(kept);
        for layer in layers.filter(|l| l.kind == LayerKind::Text) {
            if layer.shared.font_family == from {
                layer.shared.font_family = to.to_string();
            }
            for placed in layer.placements.values_mut() {
                if placed.overrides.font_family.as_deref() == Some(from) {
                    placed.overrides.font_family = Some(to.to_string());
                }
            }
        }
    }

    /// Forgets the crop and position chosen for a picture that is being replaced.
    /// Adjustments stay, and so does a format that shows a picture of its own.
    pub(crate) fn reset_framing(&mut self, id: LayerId, format: FormatId, scope: Scope) {
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        drop_placed_edits(layer, format, scope);
        let plain = Props::default();
        match scope {
            Scope::All => {
                layer.shared.framing = plain.framing;
                layer.shared.focus = plain.focus;
                layer.shared.mask = None;
                for (at, p) in &mut layer.placements {
                    if *at == format || p.overrides.asset.is_none() {
                        p.overrides.framing = None;
                        p.overrides.focus = None;
                        p.overrides.mask = None;
                    }
                }
            }
            Scope::Format => {
                if let Some(p) = layer.placements.get_mut(&format) {
                    p.overrides.framing = Some(plain.framing);
                    p.overrides.focus = Some(plain.focus);
                    p.overrides.mask = Some(None);
                }
            }
        }
    }

    /// Adds an image edit on top and returns its id. In `Scope::All` it also goes on
    /// top of every format's own edits, so those keep what is only theirs.
    pub fn add_edit(
        &mut self,
        id: LayerId,
        format: FormatId,
        scope: Scope,
        mut step: Step,
    ) -> Option<u64> {
        // Pasted layers can carry ids from another document.
        loop {
            step.id = self.take_id();
            let layer = self.layer(id)?;
            let used = |stack: &EditStack| stack.steps.iter().any(|s| s.id == step.id);
            let taken = used(&layer.shared.edits)
                || layer
                    .placements
                    .values()
                    .any(|p| p.overrides.edits.as_ref().is_some_and(used));
            if !taken {
                break;
            }
        }
        let new = step.id;
        let step = Arc::new(step);
        self.edit_stacks(id, format, scope, |stack, _| stack.steps.push(step.clone()));
        Some(new)
    }

    /// Replaces the edit with the id of `step`. In `Scope::All`, another format that
    /// had changed this very edit for itself keeps its version.
    pub fn update_edit(&mut self, id: LayerId, format: FormatId, scope: Scope, step: Step) -> bool {
        let Some(layer) = self.layer(id) else {
            return false;
        };
        let find = |stack: &EditStack| stack.steps.iter().find(|s| s.id == step.id).cloned();
        let seen = layer
            .placements
            .get(&format)
            .and_then(|p| p.overrides.edits.as_ref())
            .unwrap_or(&layer.shared.edits);
        if find(seen).is_none() {
            return false;
        }
        let before = find(&layer.shared.edits);
        let step = Arc::new(step);
        self.edit_stacks(id, format, scope, |stack, looked_at| {
            for s in &mut stack.steps {
                if s.id == step.id && (looked_at || before.as_ref() == Some(&*s)) {
                    *s = step.clone();
                }
            }
        });
        true
    }

    /// Removes an edit: everywhere in `Scope::All`, else from this format only.
    pub fn remove_edit(&mut self, id: LayerId, format: FormatId, scope: Scope, step: u64) {
        self.edit_stacks(id, format, scope, |stack, _| {
            stack.steps.retain(|s| s.id != step)
        });
    }

    /// Runs `change` on the stacks an edit reaches; the flag is true for the one
    /// that is being looked at.
    fn edit_stacks(
        &mut self,
        id: LayerId,
        format: FormatId,
        scope: Scope,
        mut change: impl FnMut(&mut EditStack, bool),
    ) {
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        match scope {
            Scope::All => {
                let own = layer
                    .placements
                    .get(&format)
                    .is_some_and(|p| p.overrides.edits.is_some());
                change(&mut layer.shared.edits, !own);
                for (other, p) in layer.placements.iter_mut() {
                    if let Some(stack) = &mut p.overrides.edits {
                        change(stack, *other == format);
                    }
                }
            }
            Scope::Format => {
                if let Some(p) = layer.placements.get_mut(&format) {
                    let shared = &layer.shared.edits;
                    change(
                        p.overrides.edits.get_or_insert_with(|| shared.clone()),
                        true,
                    );
                }
            }
        }
    }

    /// The properties that change together with `prop`: the words of a QR
    /// code and the squares that say them are one thing.
    fn with_partner(&self, id: LayerId, prop: Prop) -> Vec<Prop> {
        let code = self.layer(id).is_some_and(|l| !l.shared.qr.is_empty());
        match prop {
            Prop::Qr | Prop::Outline if code => vec![Prop::Qr, Prop::Outline],
            prop => vec![prop],
        }
    }

    /// Drops the override of one property in one format.
    pub fn reset_prop(&mut self, id: LayerId, format: FormatId, prop: Prop) {
        for prop in self.with_partner(id, prop) {
            self.reset_one(id, format, prop);
        }
    }

    fn reset_one(&mut self, id: LayerId, format: FormatId, prop: Prop) {
        let code = self.layer(id).is_some_and(|l| !l.shared.qr.is_empty());
        let mut changed = false;
        if let Some(p) = self
            .layer_mut(id)
            .and_then(|l| l.placements.get_mut(&format))
        {
            changed = p.overrides.has(prop);
            p.overrides.clear(prop);
        }
        // The box belonged to the dropped outline, so lay the shared one out.
        if prop == Prop::Outline
            && changed
            && !code
            && let Some(index) = self.layer_index(id)
            && let Some(to) = self.format(format).cloned()
            && let Some(mut fresh) = self.adapted(index, &to, Some(format))
            && let Some(p) = self.layers[index].placements.get_mut(&format)
        {
            if p.custom {
                fresh.rect = with_aspect(p.rect, fresh.rect);
                p.rect = fresh.rect;
            } else {
                p.rect = fresh.rect;
                p.scale = fresh.scale;
            }
        }
    }

    /// Replaces the geometry of a path layer with `path`, given in the pixels
    /// of `format`. The box follows the new shape; other formats showing the
    /// same outline change by the same proportions, keeping their own layout.
    pub fn set_outline(
        &mut self,
        id: LayerId,
        format: FormatId,
        scope: Scope,
        path: &vector_tools::Path,
    ) {
        let Some((unit_path, new)) = crate::outline::split(path) else {
            return;
        };
        let Some(old) = self
            .layer(id)
            .and_then(|l| l.placements.get(&format))
            .map(|p| p.rect)
        else {
            return;
        };
        // Words on a path have that path reshaped, and stay on it.
        let value = match self.layer(id) {
            Some(l) if l.kind == LayerKind::Text => Value::OnPath(OnPath {
                path: unit_path,
                ..l.props(format).on_path
            }),
            _ => Value::Outline(Some(unit_path)),
        };
        let prop = value.prop();
        self.set_prop(id, format, scope, value);
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        for (other, p) in layer.placements.iter_mut() {
            let before = p.rect;
            if *other == format {
                p.rect = new;
            } else if scope == Scope::All && !p.overrides.has(prop) {
                let sx = if old.w > 0.0 { p.rect.w / old.w } else { 1.0 };
                let sy = if old.h > 0.0 { p.rect.h / old.h } else { 1.0 };
                p.rect = Rect::new(
                    p.rect.x + (new.x - old.x) * sx,
                    p.rect.y + (new.y - old.y) * sy,
                    new.w * sx,
                    new.h * sy,
                );
            }
            p.rect = p.rect.pinned(&before, p.rotation);
        }
    }

    /// Makes one format's value the shared one, everywhere.
    pub fn apply_prop_to_all(&mut self, id: LayerId, format: FormatId, prop: Prop) {
        for prop in self.with_partner(id, prop) {
            self.spread_one(id, format, prop);
        }
    }

    fn spread_one(&mut self, id: LayerId, format: FormatId, prop: Prop) {
        if prop == Prop::Outline
            && let Some(layer) = self.layer_mut(id)
            && let Some(shape) = layer.placements.get(&format).map(|p| p.rect)
        {
            for (other, p) in layer.placements.iter_mut() {
                if *other != format {
                    p.rect = with_aspect(p.rect, shape);
                }
            }
        }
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
        let Some(size) = self.format(format).map(Format::slide_size) else {
            return;
        };
        let sizes: BTreeMap<FormatId, (f32, f32)> = self
            .formats
            .iter()
            .map(|f| (f.id, f.slide_size()))
            .collect();
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        let Some(old) = layer.placements.get(&format).map(|p| p.rect) else {
            return;
        };
        if old == new {
            return;
        }
        // A move alone is carried over with more care than a change of size.
        if (old.w, old.h) == (new.w, new.h) {
            if let Some(p) = layer.placements.get_mut(&format) {
                p.rect = new;
                p.custom |= scope == Scope::Format;
            }
            if scope == Scope::All {
                self.carry_move(&[id], format, (new.x - old.x, new.y - old.y));
            }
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
        if scope == Scope::All {
            self.keep_covering(id, format);
        }
    }

    /// A picture or shape stretched over all of `format`, or over one of its
    /// slides, covers the formats that follow too: where taking the change of
    /// size across left them short, they get the spot layout gives it.
    fn keep_covering(&mut self, id: LayerId, format: FormatId) {
        let Some(home) = self.format(format) else {
            return;
        };
        let Some(layer) = self.layer(id) else {
            return;
        };
        let backdrop = matches!(layer.kind, LayerKind::Image | LayerKind::Rect);
        let Some(new) = layer.placements.get(&format).map(|p| p.rect) else {
            return;
        };
        let covers = |r: Rect, over: Rect| {
            r.x <= over.x + 0.5
                && r.y <= over.y + 0.5
                && r.right() >= over.right() - 0.5
                && r.bottom() >= over.bottom() - 0.5
        };
        let canvas = |f: &Format| Rect::new(0.0, 0.0, f.size().0, f.size().1);
        let slide = |f: &Format, k: u32| {
            let (w, h) = f.slide_size();
            Rect::new(k as f32 * w, 0.0, w, h)
        };
        // None for the whole canvas.
        let over = if covers(new, canvas(home)) {
            None
        } else {
            match (0..home.slides()).find(|&k| covers(new, slide(home, k))) {
                Some(k) => Some(k),
                None => return,
            }
        };
        if !backdrop {
            return;
        }
        let short: Vec<Format> = (self.formats.iter())
            .filter(|f| f.id != format)
            .filter(|f| {
                let window = match over {
                    Some(k) if f.slides() > 1 => slide(f, k.min(f.slides() - 1)),
                    _ => canvas(f),
                };
                let placed = layer.placements.get(&f.id);
                placed.is_some_and(|p| !p.custom && !covers(p.rect, window))
            })
            .cloned()
            .collect();
        for target in short {
            let Some(laid) = layout(self, format, &target, &[]).get(&id).copied() else {
                continue;
            };
            let placed = self.layer_mut(id);
            if let Some(p) = placed.and_then(|l| l.placements.get_mut(&target.id)) {
                p.rect = laid.rect;
            }
        }
    }

    /// Moves layers together by the same amount, as seen in `format`.
    pub fn move_layers(
        &mut self,
        ids: &[LayerId],
        format: FormatId,
        scope: Scope,
        (dx, dy): (f32, f32),
    ) {
        if (dx, dy) == (0.0, 0.0) {
            return;
        }
        for &id in ids {
            let placed = self.layer_mut(id);
            if let Some(p) = placed.and_then(|l| l.placements.get_mut(&format)) {
                p.rect = p.rect.translated(dx, dy);
                p.custom |= scope == Scope::Format;
            }
        }
        if scope == Scope::All {
            self.carry_move(ids, format, (dx, dy));
        }
    }

    /// Takes a move made in `format` to the formats that follow: the same
    /// length in their design units, but never a larger share of their width
    /// or height, so that a nudge on a small format is not a leap on a large
    /// one. Layers that are still inside `format` are not pushed out of a
    /// format that held them; moved together, they stop together.
    fn carry_move(&mut self, ids: &[LayerId], format: FormatId, (dx, dy): (f32, f32)) {
        let Some(from) = self.format(format) else {
            return;
        };
        let ((w, h), (one, _)) = (from.size(), from.slide_size());
        let bounds = |doc: &Document, ids: &[LayerId], on: FormatId| {
            ids.iter()
                .filter_map(|&id| doc.layer(id)?.placements.get(&on).map(|p| p.rect))
                .reduce(|a, b| a.union(&b))
        };
        let inside = |r: Rect, (w, h): (f32, f32)| {
            r.x >= -0.5 && r.y >= -0.5 && r.x + r.w <= w + 0.5 && r.y + r.h <= h + 0.5
        };
        let stays = bounds(self, ids, format).is_some_and(|r| inside(r, (w, h)));
        let others: Vec<_> = (self.formats.iter())
            .filter(|f| f.id != format)
            .map(|f| (f.id, f.size(), f.slide_size()))
            .collect();
        for (other, size, slide) in others {
            let follows = |&id: &LayerId| {
                let placed = self.layer(id).and_then(|l| l.placements.get(&other));
                placed.is_some_and(|p| !p.custom)
            };
            let followers: Vec<LayerId> = ids.iter().copied().filter(follows).collect();
            let k = unit(slide) / unit((one, h));
            let (mut dx, mut dy) = (dx * k.min(slide.0 / one), dy * k.min(size.1 / h));
            if stays
                && let Some(r) = bounds(self, &followers, other)
                && inside(r, size)
            {
                dx = dx.clamp((-r.x).min(0.0), (size.0 - r.x - r.w).max(0.0));
                dy = dy.clamp((-r.y).min(0.0), (size.1 - r.y - r.h).max(0.0));
            }
            for id in followers {
                let placed = self.layer_mut(id);
                if let Some(p) = placed.and_then(|l| l.placements.get_mut(&other)) {
                    p.rect = p.rect.translated(dx, dy);
                }
            }
        }
    }

    /// Turns a layer to `degrees` as seen in `format`. Formats that follow it
    /// turn by the same amount, keeping any difference they already had.
    pub fn set_rotation(&mut self, id: LayerId, format: FormatId, scope: Scope, degrees: f32) {
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        let Some(old) = layer.placements.get(&format).map(|p| p.rotation) else {
            return;
        };
        let degrees = wrap_degrees(degrees);
        if old == degrees {
            return;
        }
        for (other, p) in layer.placements.iter_mut() {
            if *other == format {
                p.rotation = degrees;
                p.custom |= scope == Scope::Format;
            } else if scope == Scope::All && !p.custom {
                p.rotation = wrap_degrees(p.rotation + degrees - old);
            }
        }
    }

    /// Forgets everything that is specific to `format` for this layer.
    pub fn reset_to_shared(&mut self, id: LayerId, format: FormatId) {
        let Some(index) = self.layer_index(id) else {
            return;
        };
        let Some(to) = self.format(format).cloned() else {
            return;
        };
        let laid = self.source_of(index, Some(format)).and_then(|source| {
            let target = self.format(format)?;
            layout(self, source, target, &[]).get(&id).copied()
        });
        let placement = laid
            .map(Laid::placement)
            .or_else(|| self.adapted(index, &to, Some(format)));
        if let Some(p) = placement {
            self.layers[index].placements.insert(format, p);
        } else if let Some(p) = self.layers[index].placements.get_mut(&format) {
            p.custom = false;
            p.overrides = Overrides::default();
        }
        self.dress(format);
    }
}

/// Takes out the edits that were made at places in a layer's picture, such as a
/// clone stroke or an adjustment inside a selection, as another picture is about
/// to take its place. Adjustments and filters over all of it stay.
fn drop_placed_edits(layer: &mut Layer, format: FormatId, scope: Scope) {
    let keep = |edits: &EditStack| EditStack {
        steps: (edits.steps.iter())
            .filter(|s| !s.tied_to_picture())
            .cloned()
            .collect(),
    };
    match scope {
        Scope::All => {
            layer.shared.edits = keep(&layer.shared.edits);
            for (at, p) in &mut layer.placements {
                if (*at == format || p.overrides.asset.is_none())
                    && let Some(own) = &mut p.overrides.edits
                {
                    *own = keep(own);
                }
            }
        }
        Scope::Format => {
            let edits = layer.props(format).edits;
            let kept = keep(&edits);
            if kept != edits
                && let Some(p) = layer.placements.get_mut(&format)
            {
                p.overrides.edits = Some(kept);
            }
        }
    }
}

/// `r` with the height that gives it the proportions of `like`, same centre.
fn with_aspect(r: Rect, like: Rect) -> Rect {
    if like.w <= 0.0 {
        return r;
    }
    let h = r.w * like.h / like.w;
    Rect::new(r.x, r.y + (r.h - h) / 2.0, r.w, h)
}

/// Keeps the styles on single words right as `value` is about to be set:
/// they move with their words when the text changes, and give way when the
/// whole layer is made bold, italic, lined or another colour.
pub(crate) fn keep_runs(layer: &mut Layer, format: FormatId, scope: Scope, value: &Value) {
    let shared = layer.shared.clone();
    let Some(here) = layer
        .placements
        .get(&format)
        .map(|p| shared.with(&p.overrides))
    else {
        return;
    };
    let styled = !shared.runs.is_empty()
        || layer
            .placements
            .values()
            .any(|p| p.overrides.runs.is_some());
    if !styled {
        return;
    }
    let clear: fn(&mut CharStyle) = match value {
        Value::Bold(_) => |s| s.bold = None,
        Value::Italic(_) => |s| s.italic = None,
        Value::Underline(_) => |s| s.underline = None,
        Value::Strikethrough(_) => |s| s.strikethrough = None,
        Value::Fill(_) => |s| s.fill = None,
        // A new size for the layer keeps the words in proportion to it.
        Value::FontFamily(_) => |s| s.font = None,
        Value::Text(new) => {
            match scope {
                Scope::All => {
                    let runs = runs::shifted(&here.runs, &here.text, new);
                    for (other, p) in &mut layer.placements {
                        if *other == format {
                            p.overrides.clear(Prop::Runs);
                            continue;
                        }
                        match (&p.overrides.text, &p.overrides.runs) {
                            // Its words stay, and so do the styles on them.
                            (Some(_), None) => p.overrides.runs = Some(shared.runs.clone()),
                            (None, Some(own)) => {
                                let own = runs::shifted(own, &shared.text, new);
                                p.overrides.runs = Some(own);
                            }
                            _ => {}
                        }
                    }
                    layer.shared.runs = runs;
                }
                Scope::Format => {
                    let runs = runs::shifted(&here.runs, &here.text, new);
                    if let Some(p) = layer.placements.get_mut(&format) {
                        p.overrides.runs = Some(runs);
                    }
                }
            }
            return;
        }
        Value::Runs(_) => {
            // Formats with words of their own keep the styles they show.
            if scope == Scope::All && here.text == shared.text {
                for (other, p) in &mut layer.placements {
                    if *other != format && p.overrides.text.is_some() && p.overrides.runs.is_none()
                    {
                        p.overrides.runs = Some(shared.runs.clone());
                    }
                }
            }
            return;
        }
        _ => return,
    };
    let strip = |runs: &[StyleRun], text: &str| runs::restyled(runs, text, 0, usize::MAX, clear);
    if scope == Scope::All {
        layer.shared.runs = strip(&shared.runs, &shared.text);
    }
    let Some(p) = layer.placements.get_mut(&format) else {
        return;
    };
    let stripped = strip(&here.runs, &here.text);
    let own = p.overrides.runs.is_some();
    if own || (scope == Scope::Format && stripped != here.runs) {
        p.overrides.runs = Some(stripped);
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
    fn a_new_layer_never_takes_a_name_that_is_in_use() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let add = |doc: &mut Document| {
            let rect = Rect::new(10.0, 10.0, 100.0, 100.0);
            doc.add_layer(LayerKind::Rect, feed, rect, Props::default())
        };
        let first = add(&mut doc);
        let second = add(&mut doc);
        doc.layers.retain(|l| l.id != first);
        let third = add(&mut doc);
        let name = |id| doc.layer(id).unwrap().name.clone();
        assert_eq!(name(second), "Rectangle 2");
        assert_eq!(name(third), "Rectangle 3");
    }

    #[test]
    fn widening_a_format_keeps_touching_parts_together() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let add = |doc: &mut Document, r| doc.add_layer(LayerKind::Rect, feed, r, Props::default());
        // A glow, a cup and its handle, then a badge alone in a corner.
        let glow = add(&mut doc, Rect::new(610.0, 250.0, 660.0, 660.0));
        let cup = add(&mut doc, Rect::new(340.0, 680.0, 360.0, 270.0));
        let handle = add(&mut doc, Rect::new(650.0, 720.0, 150.0, 150.0));
        let badge = add(&mut doc, Rect::new(900.0, 40.0, 140.0, 140.0));
        // A headline that clips the glow is not part of it.
        let headline = Rect::new(90.0, 110.0, 900.0, 294.0);
        let headline = doc.add_layer(LayerKind::Text, feed, headline, Props::default());
        doc.resize_format(feed, 3240, 1350);

        let (g, c, h) = (
            rect(&doc, glow, feed),
            rect(&doc, cup, feed),
            rect(&doc, handle, feed),
        );
        // The canvas is no taller, so nothing on it grows.
        assert!((h.x - c.x - 310.0).abs() < 0.01, "{c:?} {h:?}");
        assert!((g.x - c.x - 270.0).abs() < 0.01, "{c:?} {g:?}");
        assert!((rect(&doc, badge, feed).right() - (3240.0 - 40.0)).abs() < 0.01);
        assert!((rect(&doc, headline, feed).y - 110.0).abs() < 0.01);
    }

    #[test]
    fn new_layers_appear_in_every_format() {
        let (doc, _, story, layer) = setup();
        let r = rect(&doc, layer, story);
        assert_eq!((r.x, r.w, r.h), (100.0, 300.0, 200.0));
        // Below the part of a story that the social app covers.
        assert!(r.y >= 268.0, "{r:?}");
    }

    #[test]
    fn all_scope_moves_followers_and_leaves_custom_ones() {
        let (mut doc, feed, story, layer) = setup();
        let square = doc.add_format("Square", 1080, 1080);
        doc.set_rect(
            layer,
            square,
            Scope::Format,
            Rect::new(5.0, 5.0, 300.0, 200.0),
        );
        let before = rect(&doc, layer, story);
        doc.set_rect(
            layer,
            feed,
            Scope::All,
            Rect::new(150.0, 120.0, 300.0, 200.0),
        );
        assert_eq!(rect(&doc, layer, story).x, before.x + 50.0);
        assert_eq!(rect(&doc, layer, story).y, before.y + 20.0);
        assert_eq!(rect(&doc, layer, square).x, 5.0);
    }

    #[test]
    fn a_move_on_a_small_format_does_not_throw_the_layer_off_the_others() {
        let (mut doc, feed, story, layer) = setup();
        let link = doc.add_format("Link preview", 1200, 628);
        let start = rect(&doc, layer, link);
        let (on_feed, on_story) = (rect(&doc, layer, feed), rect(&doc, layer, story));
        // All the way to the left edge of the small one.
        doc.move_layers(&[layer], link, Scope::All, (-start.x, 0.0));
        for (format, before) in [(feed, on_feed), (story, on_story)] {
            let now = rect(&doc, layer, format);
            assert!(now.x >= 0.0, "{now:?}");
            // No further than the same share of the width.
            assert!(before.x - now.x <= start.x * 1080.0 / 1200.0 + 0.01);
        }

        // A long way down stops at the bottom of every format.
        let at = rect(&doc, layer, link);
        doc.move_layers(&[layer], link, Scope::All, (0.0, 628.0 - at.y - at.h));
        for format in [feed, story] {
            let now = rect(&doc, layer, format);
            let height = doc.format(format).unwrap().size().1;
            assert!(now.y + now.h <= height + 0.5, "{now:?}");
        }

        // Pushed over the edge on purpose, the others may go over too.
        doc.move_layers(&[layer], feed, Scope::All, (-2000.0, 0.0));
        assert!(rect(&doc, layer, story).x < 0.0);
    }

    #[test]
    fn layers_moved_together_stop_together() {
        let (mut doc, feed, story, layer) = setup();
        let link = doc.add_format("Link preview", 1200, 628);
        let other = doc.add_layer(
            LayerKind::Rect,
            link,
            Rect::new(900.0, 100.0, 100.0, 100.0),
            Props::default(),
        );
        let ids = [layer, other];
        let gap = |doc: &Document, format| rect(doc, other, format).x - rect(doc, layer, format).x;
        let gaps = [feed, story].map(|f| gap(&doc, f));
        let left = rect(&doc, layer, link).x;
        doc.move_layers(&ids, link, Scope::All, (-left, 0.0));
        assert_eq!([feed, story].map(|f| gap(&doc, f)), gaps);
    }

    #[test]
    fn format_scope_only_touches_one_format() {
        let (mut doc, feed, story, layer) = setup();
        let before = rect(&doc, layer, story);
        doc.set_rect(layer, story, Scope::Format, Rect::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(rect(&doc, layer, feed).x, 100.0);
        assert!(doc.layer(layer).unwrap().is_custom(story));
        doc.reset_to_shared(layer, story);
        assert_eq!(rect(&doc, layer, story), before);
    }

    /// A title, a photo and a button with its label, added one by one.
    fn card(doc: &mut Document, home: FormatId) -> [LayerId; 4] {
        let text = |t: &str, size: f32| Props {
            text: t.into(),
            font_size: size,
            align: crate::props::TextAlign::Center,
            ..Props::default()
        };
        let mut add = |kind, r, props| doc.add_layer(kind, home, r, props);
        [
            add(
                LayerKind::Text,
                Rect::new(80.0, 120.0, 920.0, 140.0),
                text("Summer sale", 96.0),
            ),
            add(
                LayerKind::Rect,
                Rect::new(80.0, 320.0, 920.0, 700.0),
                Props::default(),
            ),
            add(
                LayerKind::Rect,
                Rect::new(340.0, 1120.0, 400.0, 110.0),
                Props::default(),
            ),
            add(
                LayerKind::Text,
                Rect::new(390.0, 1145.0, 300.0, 60.0),
                text("Shop now", 40.0),
            ),
        ]
    }

    #[test]
    fn a_wide_format_is_laid_out_as_a_whole() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let [title, photo, button, label] = card(&mut doc, feed);
        let wide = doc.add_format("Link preview", 1200, 628);
        for id in [title, photo, button, label] {
            let r = rect(&doc, id, wide);
            assert!(
                r.x >= 0.0 && r.y >= 0.0 && r.right() <= 1201.0 && r.bottom() <= 629.0,
                "{r:?}"
            );
        }
        assert!(rect(&doc, title, wide).bottom() <= rect(&doc, button, wide).y);
        let (b, l) = (rect(&doc, button, wide), rect(&doc, label, wide));
        assert!(b.contains(l.center().0, l.center().1), "{b:?} {l:?}");
    }

    #[test]
    fn layers_added_one_by_one_match_a_format_added_later() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let story = doc.formats[1].id;
        let ids = card(&mut doc, feed);
        let second = doc.add_format("Story 2", 1080, 1920);
        for id in ids {
            let (a, b) = (rect(&doc, id, story), rect(&doc, id, second));
            // "Story 2" has the story margins too.
            assert!(
                (a.x - b.x).abs() < 1.0 && (a.y - b.y).abs() < 1.0,
                "{a:?} {b:?}"
            );
        }
    }

    #[test]
    fn adding_a_layer_does_not_move_a_hand_arranged_format() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let story = doc.formats[1].id;
        let [title, _, button, _] = card(&mut doc, feed);
        // Dragged by hand in "All formats" scope, so nothing is marked custom.
        let moved = rect(&doc, button, story).translated(0.0, 90.0);
        doc.set_rect(button, story, Scope::All, moved);
        let kept = [rect(&doc, title, story), rect(&doc, button, story)];
        // The drag moved the feed button too; draw a small mark on it there.
        let on = rect(&doc, button, feed);
        let tag = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(on.x + 20.0, on.y + 20.0, 40.0, 40.0),
            Props::default(),
        );
        assert_eq!(kept, [rect(&doc, title, story), rect(&doc, button, story)]);
        // The new mark sits on the button, where the button is now.
        let (b, t) = (rect(&doc, button, story), rect(&doc, tag, story));
        assert!(b.contains(t.center().0, t.center().1), "{b:?} {t:?}");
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
    fn apply_to_all_spreads_a_custom_format() {
        let (mut doc, feed, story, layer) = setup();
        doc.set_prop(layer, story, Scope::Format, Value::Opacity(0.5));
        doc.set_rect(
            layer,
            story,
            Scope::Format,
            Rect::new(40.0, 40.0, 300.0, 200.0),
        );
        doc.apply_to_all(layer, story);
        assert_eq!(rect(&doc, layer, feed).x, 40.0);
        assert_eq!(doc.layer(layer).unwrap().shared.opacity, 0.5);
        assert!(!doc.layer(layer).unwrap().is_custom(story));
        assert!(!doc.layer(layer).unwrap().is_custom(feed));
    }

    #[test]
    fn a_missing_font_is_replaced_in_every_format() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let text = Props {
            font_family: "Gone".into(),
            ..Props::default()
        };
        let id = doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(0.0, 0.0, 100.0, 40.0),
            text,
        );
        doc.set_prop(
            id,
            story,
            Scope::Format,
            Value::FontFamily("Gone Condensed".into()),
        );
        let shape = Props {
            font_family: "Gone".into(),
            ..Props::default()
        };
        let shape = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(0.0, 60.0, 100.0, 40.0),
            shape,
        );
        assert_eq!(
            doc.font_families().into_iter().collect::<Vec<_>>(),
            [("Gone".to_string(), 1), ("Gone Condensed".to_string(), 1)]
        );

        doc.replace_font("Gone", "Inter");
        doc.replace_font("Gone Condensed", "Anton");
        let layer = doc.layer(id).unwrap();
        assert_eq!(layer.props(feed).font_family, "Inter");
        assert_eq!(layer.props(story).font_family, "Anton");
        assert_eq!(doc.layer(shape).unwrap().shared.font_family, "Gone");
    }

    #[test]
    fn paste_works_into_a_different_document() {
        let (doc, _, _, layer) = setup();
        let clip = doc.copy(&[layer]);
        let mut other = Document::default();
        let only = other.add_format("Wide", 1920, 1080);
        let ids = other.paste(&clip, 0.0);
        assert_eq!(ids.len(), 1);
        assert!(other.layer(ids[0]).unwrap().placements.contains_key(&only));
    }

    #[test]
    fn image_edits_follow_the_scope() {
        use raster_tools::Adjustment;
        let (mut doc, feed, story, _) = setup();
        let photo = doc.add_layer(LayerKind::Image, feed, Rect::default(), Props::default());
        let steps = |d: &Document, f| {
            d.layer(photo)
                .unwrap()
                .props(f)
                .edits
                .steps
                .iter()
                .map(|s| (s.id, s.opacity))
                .collect::<Vec<_>>()
        };
        let invert = || Step::from(Adjustment::Invert);
        let a = doc.add_edit(photo, feed, Scope::All, invert()).unwrap();
        let b = doc.add_edit(photo, story, Scope::Format, invert()).unwrap();
        assert_ne!(a, b);
        assert_eq!(steps(&doc, feed), vec![(a, 1.0)]);
        assert_eq!(steps(&doc, story), vec![(a, 1.0), (b, 1.0)]);

        // A shared edit added later reaches the format that has its own list.
        let c = doc.add_edit(photo, feed, Scope::All, invert()).unwrap();
        assert_eq!(steps(&doc, story), vec![(a, 1.0), (b, 1.0), (c, 1.0)]);

        // Changing a shared edit leaves a format's own version of it alone.
        let faded = |id, opacity| Step {
            id,
            opacity,
            ..invert()
        };
        assert!(doc.update_edit(photo, story, Scope::Format, faded(a, 0.2)));
        assert!(doc.update_edit(photo, feed, Scope::All, faded(a, 0.7)));
        assert_eq!(steps(&doc, feed)[0], (a, 0.7));
        assert_eq!(steps(&doc, story)[0], (a, 0.2));
        assert!(!doc.update_edit(photo, feed, Scope::All, faded(b, 0.5)));

        doc.remove_edit(photo, feed, Scope::All, a);
        assert_eq!(steps(&doc, feed), vec![(c, 1.0)]);
        assert_eq!(steps(&doc, story), vec![(b, 1.0), (c, 1.0)]);
        doc.reset_prop(photo, story, Prop::Edits);
        assert_eq!(steps(&doc, story), steps(&doc, feed));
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
