//! Builds a document from artboards, joining the layers they have in common so
//! that one edit reaches every format.

use std::sync::Arc;

use tandem_core::{
    Asset, Command, Document, FormatId, LayerId, LayerKind, Prop, Scope, Target, Value,
};

use crate::convert::{Board, Item};

/// One app layer, with its version on each artboard that has it.
struct Shared {
    boards: Vec<Option<Item>>,
}

impl Shared {
    fn first(&self) -> (usize, &Item) {
        self.boards
            .iter()
            .enumerate()
            .find_map(|(i, item)| item.as_ref().map(|item| (i, item)))
            .expect("made with one item")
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
    [
        "",
        "layer",
        "camada",
        "rectangle",
        "retângulo",
        "rect",
        "ellipse",
        "elipse",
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

fn same_layer(a: &Item, b: &Item) -> bool {
    if a.kind != b.kind || a.clipped != b.clipped {
        return false;
    }
    let named = a.name.eq_ignore_ascii_case(&b.name) && !generic(&a.name);
    match a.kind {
        LayerKind::Text => a.props.text.trim() == b.props.text.trim(),
        LayerKind::Image => named || a.image == b.image,
        LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path => named,
    }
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
    let stack = merge(&mut boards.to_vec());
    let mut mask: Option<&Shared> = None;
    stack.iter().all(|layer| {
        if !layer.first().1.clipped {
            mask = Some(layer);
            return true;
        }
        mask.is_some_and(|mask| {
            let mut pairs = layer.boards.iter().zip(&mask.boards);
            pairs.all(|(layer, mask)| layer.is_none() || mask.is_some())
        })
    })
}

struct Builder {
    doc: Document,
    formats: Vec<FormatId>,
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
        let created = command.apply(&mut self.doc, Target { format, scope })?;
        Ok(created.first().copied().unwrap_or_default())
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
        let shown = layer.props(format);
        let mut wanted = item.props.clone();
        // Lengths are stored in design units.
        wanted.font_size /= scale;
        wanted.stroke_width /= scale;
        wanted.corner_radius /= scale;
        for prop in Prop::ALL {
            // The picture is set when the layer is made; hiding comes last.
            if matches!(prop, Prop::Asset | Prop::Visible) {
                continue;
            }
            let value = wanted.get(*prop);
            if !close(&value, &shown.get(*prop)) {
                self.run(format, scope, Command::Set { id, value })?;
            }
        }
        if wanted.visible != shown.visible {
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
            Some(asset) => Command::AddImage { asset, rect, name },
            None => Command::AddLayer {
                kind: item.kind,
                rect,
                props: Box::new(item.props.clone()),
                name,
            },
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
        if item.clipped {
            let ids = vec![id];
            let clip = Command::SetClipped { ids, clipped: true };
            self.run(format, Scope::All, clip)?;
        }
        self.match_item(id, format, scope, item)?;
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
            if other.image != item.image
                && let Some(asset) = asset(other)?
            {
                self.run(format, Scope::Format, Command::ReplaceImage { id, asset })?;
            }
            self.match_item(id, format, Scope::Format, other)?;
        }
        Ok(())
    }
}

fn close(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::FontSize(a), Value::FontSize(b))
        | (Value::StrokeWidth(a), Value::StrokeWidth(b))
        | (Value::CornerRadius(a), Value::CornerRadius(b))
        | (Value::LineHeight(a), Value::LineHeight(b)) => (a - b).abs() < 0.05,
        _ => a == b,
    }
}

pub(crate) fn document(mut boards: Vec<Board>) -> Result<Document, String> {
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
        return Err("There is nothing to open in this file.".into());
    }
    let mut builder = Builder { doc, formats };
    for shared in merge(&mut boards) {
        builder.add(&shared)?;
    }
    Ok(builder.doc)
}
