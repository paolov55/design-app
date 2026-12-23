//! Builds a document from artboards, joining the layers they have in common so
//! that one edit reaches every format.

use std::collections::HashMap;
use std::sync::Arc;

use tandem_core::{
    Asset, Command, Document, FormatId, LayerId, LayerKind, Prop, Props, Scope, Target, Value,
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
    if a.kind != b.kind {
        return false;
    }
    let named = a.name.eq_ignore_ascii_case(&b.name) && !generic(&a.name);
    match a.kind {
        LayerKind::Text => a.props.text.trim() == b.props.text.trim(),
        LayerKind::Image => named || a.image == b.image,
        LayerKind::Rect | LayerKind::Ellipse => named,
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

struct Builder {
    doc: Document,
    formats: Vec<FormatId>,
    assets: HashMap<Arc<Vec<u8>>, u64>,
}

impl Builder {
    fn run(&mut self, format: FormatId, scope: Scope, command: Command) -> Result<u64, String> {
        let created = command.apply(&mut self.doc, Target { format, scope })?;
        Ok(created.first().copied().unwrap_or_default())
    }

    /// The item's properties, with its picture added to the document.
    fn props(&mut self, item: &Item) -> Result<Props, String> {
        let mut props = item.props.clone();
        if let Some(data) = &item.image {
            let id = match self.assets.get(data) {
                Some(id) => *id,
                None => {
                    // Part of building the new document, before anyone edits it.
                    let id = self
                        .doc
                        .add_asset(Asset::decode(&item.name, data.to_vec())?);
                    self.assets.insert(data.clone(), id);
                    id
                }
            };
            props.asset = Some(id);
        }
        Ok(props)
    }

    fn add(&mut self, shared: &Shared) -> Result<(), String> {
        let single_board = self.formats.len() == 1;
        let (home, item) = shared.first();
        let format = self.formats[home];
        let props = self.props(item)?;
        // A layer of one artboard is hidden in the other formats.
        let scope = if single_board || shared.count() > 1 {
            Scope::All
        } else {
            Scope::Format
        };
        let id: LayerId = self.run(
            format,
            scope,
            Command::AddLayer {
                kind: item.kind,
                rect: item.rect,
                props: Box::new(props.clone()),
                name: Some(item.name.clone()),
            },
        )?;
        if scope == Scope::Format && !props.visible {
            let value = Value::Visible(false);
            self.run(format, Scope::Format, Command::Set { id, value })?;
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
            let mut wanted = self.props(other)?;
            let Some(layer) = self.doc.layer(id) else {
                continue;
            };
            let Some(scale) = layer.placements.get(&format).map(|p| p.scale) else {
                continue;
            };
            // Lengths are stored in design units.
            wanted.font_size /= scale;
            wanted.stroke_width /= scale;
            wanted.corner_radius /= scale;
            let shown = layer.props(format);
            for prop in Prop::ALL {
                let value = wanted.get(*prop);
                if !close(&value, &shown.get(*prop)) {
                    self.run(format, Scope::Format, Command::Set { id, value })?;
                }
            }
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
    let mut builder = Builder {
        doc,
        formats,
        assets: HashMap::new(),
    };
    for shared in merge(&mut boards) {
        builder.add(&shared)?;
    }
    Ok(builder.doc)
}
