//! Builds a document from artboards, joining the layers they have in common so
//! that one edit reaches every format.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use tandem_i18n::Lang;
use tandem_i18n::tr;

use tandem_core::FillStyle;
use tandem_core::groups::{GroupBlend, GroupLook};
use tandem_core::props::Blend;
use tandem_core::textwrap;
use tandem_core::vector_tools::{Path, Point};
use tandem_core::{
    Asset, Command, Document, FormatId, LayerId, LayerKind, Prop, Scope, Target, Value,
};

use crate::convert::{Board, Item};
use crate::styles;

/// One app layer, with its version on each artboard that has it.
struct Shared {
    /// The first artboard that has it. Kept, as it is asked for very often.
    home: usize,
    boards: Vec<Option<Item>>,
}

impl Shared {
    fn first(&self) -> (usize, &Item) {
        let item = self.boards[self.home].as_ref();
        (self.home, item.expect("made with one item"))
    }

    fn count(&self) -> usize {
        self.boards.iter().flatten().count()
    }
}

/// Names that programs give by themselves say nothing about what a layer is.
fn generic(name: &str) -> bool {
    let base = name
        .to_lowercase()
        .replace("copy", "")
        .replace("cópia", "")
        .replace("copia", "");
    let base = base.trim_matches(|c: char| !c.is_alphabetic());
    if translated_name(base) {
        return true;
    }
    [
        "",
        "layer",
        "camada",
        "rectangle",
        "retângulo",
        "rect",
        "ellipse",
        "elipse",
        "circle",
        "line",
        "polygon",
        "shape",
        "forma",
        "group",
        "grupo",
        "path",
        "image",
        "imagem",
        "text",
        "texto",
        "vector",
        "vetor",
        "frame",
        "clip path",
        "compound path",
    ]
    .contains(&base)
}

/// Whether `base` is what this app calls a new layer in one of its languages.
fn translated_name(base: &str) -> bool {
    static NAMES: LazyLock<HashSet<String>> = LazyLock::new(|| {
        let keys = [
            "Rectangle",
            "Rectangle {number}",
            "Ellipse",
            "Ellipse {number}",
            "Line",
            "Polygon",
            "Path",
            "Path {number}",
            "Image",
            "Image {number}",
            "Text",
            "Text {number}",
            "Group##layer",
            "Group {number}",
            "Frame",
        ];
        let texts = keys.iter().flat_map(|key| {
            Lang::ALL
                .into_iter()
                .filter_map(|lang| lang.texts().get(*key))
        });
        texts
            .map(|name| {
                let name = name.replace("{number}", "");
                let name = name.trim_matches(|c: char| !c.is_alphabetic());
                name.to_lowercase()
            })
            .collect()
    });
    NAMES.contains(base)
}

fn same_layer(a: &Item, b: &Item) -> bool {
    if a.kind != b.kind || a.clipped != b.clipped {
        return false;
    }
    // Asked last: a long document has very many pairs to compare.
    let named = || a.name.eq_ignore_ascii_case(&b.name) && !generic(&a.name);
    match a.kind {
        LayerKind::Text => a.props.text.trim() == b.props.text.trim(),
        LayerKind::Image => a.image == b.image || named(),
        // Most exports leave shapes unnamed, so their looks have to tell.
        LayerKind::Rect | LayerKind::Ellipse => {
            a.image == b.image && ((alike(a, b) && generic(&a.name) && generic(&b.name)) || named())
        }
        LayerKind::Adjustment => a.props.edits == b.props.edits || named(),
        LayerKind::Path => {
            a.image == b.image && (same_outline(&a.props.outline, &b.props.outline) || named())
        }
    }
}

/// Whether two shapes differ at most in where they are.
fn alike(a: &Item, b: &Item) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let same_looks = || {
        let mut looks = b.props.clone();
        looks.visible = a.props.visible;
        a.props == looks
    };
    near(a.rect.w, b.rect.w)
        && near(a.rect.h, b.rect.h)
        && near(a.rotation, b.rotation)
        && same_looks()
}

/// Puts the artboards' layers in one stack without changing the order any
/// artboard shows them in.
fn merge(boards: &mut [Board]) -> Vec<Shared> {
    let count = boards.len();
    let mut stack: Vec<Shared> = Vec::new();
    for (b, board) in boards.iter_mut().enumerate() {
        let mut next = 0;
        for item in std::mem::take(&mut board.items) {
            let found = (next..stack.len())
                .find(|&i| stack[i].boards[b].is_none() && same_layer(stack[i].first().1, &item));
            let at = found.unwrap_or_else(|| {
                let empty = Shared {
                    home: b,
                    boards: vec![None; count],
                };
                stack.insert(next, empty);
                next
            });
            stack[at].boards[b] = Some(item);
            next = at + 1;
        }
    }
    stack
}

/// Whether every clipped layer still has its own mask below it, on every board,
/// once the boards share one stack.
pub(crate) fn clips_hold(boards: &[Board]) -> bool {
    // Stacking them is slow for a long document, and only clips need it.
    if !boards
        .iter()
        .flat_map(|b| &b.items)
        .any(|item| item.clipped)
    {
        return true;
    }
    let stack = merge(&mut boards.to_vec());
    let mut mask: Option<&Shared> = None;
    stack.iter().all(|layer| {
        let item = layer.first().1;
        if !item.clipped {
            // An adjustment layer has no pixels to mask by.
            mask = (item.kind != LayerKind::Adjustment).then_some(layer);
            return true;
        }
        mask.is_some_and(|mask| {
            let mut pairs = layer.boards.iter().zip(&mask.boards);
            pairs.all(|(layer, mask)| layer.is_none() || mask.is_some())
        })
    })
}

struct Builder {
    /// Pattern tiles already added, by their bytes.
    tiles: Vec<(Arc<Vec<u8>>, u64)>,
    doc: Document,
    formats: Vec<FormatId>,
    /// The layers of each group of the source file.
    groups: Vec<SourceGroup>,
}

struct SourceGroup {
    /// The ids of the groups from the outermost down to this one.
    path: Vec<u32>,
    name: String,
    look: GroupLook,
    solid: bool,
    layers: Vec<LayerId>,
}

/// The item's picture, ready for the document.
fn asset(item: &Item) -> Result<Option<Arc<Asset>>, String> {
    item.image
        .as_ref()
        .map(|data| Asset::decode(&item.name, data.to_vec()).map(Arc::new))
        .transpose()
}

impl Builder {
    fn run(&mut self, format: FormatId, scope: Scope, command: Command) -> Result<u64, String> {
        let created = command.apply_unwrapped(&mut self.doc, Target { format, scope })?;
        Ok(created.first().copied().unwrap_or_default())
    }

    /// The design's copy of the picture a pattern fill repeats.
    fn tile(&mut self, item: &Item) -> Result<u64, String> {
        let Some(data) = &item.image else {
            return Ok(0);
        };
        if let Some((_, id)) = self.tiles.iter().find(|(known, _)| known == data) {
            return Ok(*id);
        }
        let asset = Asset::decode(&item.name, data.to_vec())?;
        let id = self.doc.add_asset(asset);
        self.tiles.push((data.clone(), id));
        Ok(id)
    }

    /// Gives one format's version of a layer the look of `item`.
    fn match_item(
        &mut self,
        id: LayerId,
        format: FormatId,
        scope: Scope,
        item: &Item,
    ) -> Result<(), String> {
        let Some(layer) = self.doc.layer(id) else {
            return Ok(());
        };
        let Some(scale) = layer.placements.get(&format).map(|p| p.scale) else {
            return Ok(());
        };
        let mut wanted = item.props.clone();
        if let FillStyle::Pattern(tile) = &mut wanted.fill_style {
            tile.asset = self.tile(item)?;
            tile.scale /= scale;
        }
        // Lengths are stored in design units.
        wanted.font_size /= scale;
        wanted.stroke_width /= scale;
        wanted.corner_radius /= scale;
        wanted.line.dash /= scale;
        wanted.line.gap /= scale;
        styles::scale(&mut wanted.effects, 1.0 / scale);
        for prop in Prop::ALL {
            // The picture is set when the layer is made; hiding comes last.
            if matches!(prop, Prop::Asset | Prop::Visible) {
                continue;
            }
            let value = wanted.get(*prop);
            // Read each time: setting a plain color also clears a gradient.
            let shown = self.doc.layer(id).map(|l| l.props(format).get(*prop));
            if shown.is_some_and(|shown| !close(&value, &shown)) {
                self.run(format, scope, Command::Set { id, value })?;
            }
        }
        let visible = self.doc.layer(id).map(|l| l.props(format).visible);
        if visible != Some(wanted.visible) {
            let value = Value::Visible(wanted.visible);
            self.run(format, scope, Command::Set { id, value })?;
        }
        Ok(())
    }

    fn add(&mut self, shared: &Shared) -> Result<(), String> {
        let single_board = self.formats.len() == 1;
        let (home, item) = shared.first();
        let format = self.formats[home];
        let rect = item.rect;
        let name = Some(item.name.clone());
        let add = match asset(item)? {
            Some(asset) if item.kind == LayerKind::Image => Command::AddImage { asset, rect, name },
            _ => {
                let mut props = item.props.clone();
                if let FillStyle::Pattern(tile) = &mut props.fill_style {
                    tile.asset = self.tile(item)?;
                }
                Command::AddLayer {
                    kind: item.kind,
                    rect,
                    props: Box::new(props),
                    name,
                }
            }
        };
        // Added for its own format only, so that nothing placed before it is
        // laid out again to make room.
        let id: LayerId = self.run(format, Scope::Format, add)?;
        // A layer of one artboard stays hidden in the other formats.
        let scope = if single_board || shared.count() > 1 {
            let value = Value::Visible(true);
            self.run(format, Scope::All, Command::Set { id, value })?;
            Scope::All
        } else {
            Scope::Format
        };
        // Turned first for every format, then each artboard sets its own.
        if item.rotation != 0.0 {
            let degrees = item.rotation;
            let turn = Command::SetRotation { id, degrees };
            self.run(format, Scope::All, turn)?;
        }
        if item.clipped {
            let ids = vec![id];
            let clip = Command::SetClipped { ids, clipped: true };
            self.run(format, Scope::All, clip)?;
        }
        self.match_item(id, format, scope, item)?;
        for depth in 1..=item.groups.len() {
            let path: Vec<u32> = item.groups[..depth].iter().map(|g| g.id).collect();
            match self.groups.iter_mut().find(|g| g.path == path) {
                Some(group) => group.layers.push(id),
                None => self.groups.push(SourceGroup {
                    path,
                    name: item.groups[depth - 1].name.clone(),
                    look: item.groups[depth - 1].look,
                    solid: item.groups[depth - 1].solid,
                    layers: vec![id],
                }),
            }
        }
        if item.locked {
            self.run(format, Scope::All, Command::SetLocked { id, locked: true })?;
        }
        if scope == Scope::Format || single_board {
            return Ok(());
        }
        for (b, other) in shared.boards.iter().enumerate() {
            if b == home {
                continue;
            }
            let format = self.formats[b];
            let Some(other) = other else {
                let value = Value::Visible(false);
                self.run(format, Scope::Format, Command::Set { id, value })?;
                continue;
            };
            let rect = other.rect;
            self.run(format, Scope::Format, Command::SetRect { id, rect })?;
            if other.kind == LayerKind::Image
                && other.image != item.image
                && let Some(asset) = asset(other)?
            {
                self.run(format, Scope::Format, Command::ReplaceImage { id, asset })?;
            }
            if other.rotation != item.rotation {
                let degrees = other.rotation;
                self.run(format, Scope::Format, Command::SetRotation { id, degrees })?;
            }
            self.match_item(id, format, Scope::Format, other)?;
        }
        Ok(())
    }

    /// Makes the source file's groups, innermost first. A group whose layers
    /// ended up apart in the shared stack is left out, since grouping would
    /// change what covers what. Unless they are `folders`, a group of one
    /// layer, or of the same layers as one inside it, is just a wrapper.
    fn group(&mut self, folders: bool) {
        let mut groups = std::mem::take(&mut self.groups);
        groups.sort_by_key(|g| std::cmp::Reverse(g.path.len()));
        let places: HashMap<LayerId, usize> = self
            .doc
            .layers
            .iter()
            .enumerate()
            .map(|(i, layer)| (layer.id, i))
            .collect();
        let mut made = HashSet::new();
        let mut runs = Vec::new();
        for group in groups {
            let at: Vec<usize> = group
                .layers
                .iter()
                .filter_map(|id| places.get(id).copied())
                .collect();
            let (Some(&low), Some(&high)) = (at.iter().min(), at.iter().max()) else {
                continue;
            };
            let wrapper = !folders && (at.len() < 2 || !made.insert((low, high)));
            if wrapper || high - low + 1 != at.len() {
                self.hand_down(&group);
                continue;
            }
            runs.push((group, low..high + 1));
        }
        // Thousands of groups would make every later edit slow. The outer ones
        // are kept.
        let extra = runs.len().saturating_sub(MAX_GROUPS);
        for (group, _) in runs.drain(..extra) {
            self.hand_down(&group);
        }
        let first = self.doc.groups.len();
        let looks: Vec<(GroupLook, bool)> = runs.iter().map(|(g, _)| (g.look, g.solid)).collect();
        let runs = runs.into_iter().map(|(group, run)| (group.name, run));
        self.doc.group_runs(runs.collect());
        for (group, (look, solid)) in self.doc.groups[first..].iter_mut().zip(looks) {
            group.look = look;
            group.solid = solid;
        }
    }

    /// Gives a group's layers its opacity and blend mode, for a group the
    /// design cannot have.
    fn hand_down(&mut self, group: &SourceGroup) {
        let GroupLook { opacity, blend } = group.look;
        if group.look.is_plain() {
            return;
        }
        for id in &group.layers {
            let Some(layer) = self.doc.layer_mut(*id) else {
                continue;
            };
            let overrides = layer.placements.values_mut().map(|p| &mut p.overrides);
            for own in overrides.filter_map(|o| o.opacity.as_mut()) {
                *own *= opacity;
            }
            layer.shared.opacity *= opacity;
            if let GroupBlend::Mode(mode) = blend
                && mode != Blend::Normal
            {
                layer.shared.blend = mode;
            }
        }
    }
}

/// Most groups kept from one file.
const MAX_GROUPS: usize = 1000;

fn close(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::FontSize(a), Value::FontSize(b))
        | (Value::StrokeWidth(a), Value::StrokeWidth(b))
        | (Value::CornerRadius(a), Value::CornerRadius(b))
        | (Value::LineHeight(a), Value::LineHeight(b)) => (a - b).abs() < 0.05,
        (Value::Outline(a), Value::Outline(b)) => same_outline(a, b),
        _ => a == b,
    }
}

/// The same path in unit boxes, give or take rounding.
fn same_outline(a: &Option<Path>, b: &Option<Path>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return a.is_none() && b.is_none();
    };
    let near = |a: Point, b: Point| (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3;
    let handle = |a: Option<Point>, b: Option<Point>| match (a, b) {
        (Some(a), Some(b)) => near(a, b),
        (a, b) => a.is_none() && b.is_none(),
    };
    a.fill_rule == b.fill_rule
        && a.subpaths.len() == b.subpaths.len()
        && a.subpaths.iter().zip(&b.subpaths).all(|(a, b)| {
            a.closed == b.closed
                && a.anchors.len() == b.anchors.len()
                && a.anchors.iter().zip(&b.anchors).all(|(a, b)| {
                    near(a.pos, b.pos)
                        && handle(a.handle_in, b.handle_in)
                        && handle(a.handle_out, b.handle_out)
                })
        })
}

/// `folders` says the groups are Photoshop folders, each worth keeping.
pub(crate) fn document(mut boards: Vec<Board>, folders: bool) -> Result<Document, String> {
    let mut doc = Document::default();
    let mut formats = Vec::new();
    // A background all artboards have is the design's own.
    let shared = boards
        .first()
        .and_then(|b| b.background)
        .filter(|color| boards.iter().all(|b| b.background == Some(*color)));
    if let Some(color) = shared {
        doc.background = color;
    }
    for board in &boards {
        let id = doc.add_format(&board.name, board.width, board.height);
        formats.push(id);
        if let Some(color) = board.background.filter(|_| shared.is_none()) {
            let target = Target {
                format: id,
                scope: Scope::Format,
            };
            Command::SetBackground { color }.apply(&mut doc, target)?;
        }
    }
    if formats.is_empty() {
        return Err(tr("There is nothing to open in this file.").into());
    }
    let mut builder = Builder {
        doc,
        formats,
        groups: Vec::new(),
        tiles: Vec::new(),
    };
    for shared in merge(&mut boards) {
        builder.add(&shared)?;
    }
    builder.group(folders);
    textwrap::refresh(&mut builder.doc);
    // A lone canvas shares its guides with formats added later, each keeping
    // its distance to the nearest edge or the middle.
    let scope = if boards.len() == 1 {
        Scope::All
    } else {
        Scope::Format
    };
    for (board, id) in boards.iter().zip(&builder.formats) {
        for &(vertical, at) in &board.guides {
            builder.doc.add_guide(*id, scope, vertical, at);
        }
    }
    Ok(builder.doc)
}
