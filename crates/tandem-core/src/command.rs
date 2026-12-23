//! Every edit, from a tool, a menu or an AI client, is one of these commands.
//!
//! A command runs against a `Target`: the format being looked at and the scope
//! (all formats, or only that one). Batches are atomic.

use raster_tools::Step;

use crate::geom::Rect;
use crate::model::{Clip, Document, FormatId, LayerId, LayerKind, Scope};
use crate::props::{Prop, Props, Rgba, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub format: FormatId,
    pub scope: Scope,
}

#[derive(Clone, Debug)]
pub enum Command {
    /// `rect` and the lengths in `props` are pixels of the target format. In
    /// `Scope::Format` the layer is hidden in every other format.
    AddLayer {
        kind: LayerKind,
        rect: Rect,
        props: Box<Props>,
        name: Option<String>,
    },
    /// Removes the layers, or hides them in the target format only.
    Delete {
        ids: Vec<LayerId>,
    },
    Set {
        id: LayerId,
        value: Value,
    },
    /// Moves or resizes to `rect`, in pixels of the target format.
    SetRect {
        id: LayerId,
        rect: Rect,
    },
    Translate {
        id: LayerId,
        dx: f32,
        dy: f32,
    },
    /// Replaces the shape of a path layer; `path` is in pixels of the target
    /// format.
    SetOutline {
        id: LayerId,
        path: Box<vector_tools::Path>,
    },
    /// Turns a rectangle or ellipse into an editable path.
    ConvertToPath {
        id: LayerId,
    },
    /// Multiplies font size, stroke width and corner radius.
    ScaleLengths {
        id: LayerId,
        factor: f32,
    },
    /// Adds an image edit (adjustment, filter...) and returns its id.
    AddEdit {
        id: LayerId,
        step: Box<Step>,
    },
    /// Replaces the edit that has the id of `step`.
    UpdateEdit {
        id: LayerId,
        step: Box<Step>,
    },
    RemoveEdit {
        id: LayerId,
        step: u64,
    },
    Rename {
        id: LayerId,
        name: String,
    },
    SetLocked {
        id: LayerId,
        locked: bool,
    },
    /// One step, or all the way, up or down the stack.
    Reorder {
        ids: Vec<LayerId>,
        up: bool,
        all_the_way: bool,
    },
    /// Index from the bottom of the stack.
    MoveLayer {
        id: LayerId,
        to: usize,
    },
    Paste {
        clip: Box<Clip>,
        offset: f32,
    },
    Duplicate {
        ids: Vec<LayerId>,
        offset: f32,
    },
    ResetToShared {
        id: LayerId,
    },
    ResetProp {
        id: LayerId,
        prop: Prop,
    },
    ApplyToAll {
        id: LayerId,
    },
    AddFormat {
        name: String,
        width: u32,
        height: u32,
    },
    DuplicateFormat {
        id: FormatId,
    },
    RemoveFormat {
        id: FormatId,
    },
    RenameFormat {
        id: FormatId,
        name: String,
    },
    ResizeFormat {
        id: FormatId,
        width: u32,
        height: u32,
    },
    /// Background of all formats, or of the target format only.
    SetBackground {
        color: Rgba,
    },
}

impl Command {
    /// Runs one command and returns the ids of what it created.
    pub fn apply(&self, doc: &mut Document, target: Target) -> Result<Vec<u64>, String> {
        let Target { format, scope } = target;
        if doc.format(format).is_none() {
            return Err(format!("There is no format {format}."));
        }
        let need = |doc: &Document, id: LayerId| {
            doc.layer(id)
                .map(|_| ())
                .ok_or(format!("There is no layer {id}."))
        };
        let image = |doc: &Document, id: LayerId| match doc.layer(id) {
            Some(l) if l.kind == LayerKind::Image => Ok(()),
            Some(_) => Err("Only images can be edited this way.".to_string()),
            None => Err(format!("There is no layer {id}.")),
        };
        let need_format = |doc: &Document, id: FormatId| {
            doc.format(id)
                .map(|_| ())
                .ok_or(format!("There is no format {id}."))
        };
        let finite = |r: &Rect| {
            if [r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()) && r.w >= 0.0 && r.h >= 0.0 {
                Ok(())
            } else {
                Err("The size or position is not a valid number.".to_string())
            }
        };
        let created = match self {
            Command::AddLayer {
                kind,
                rect,
                props,
                name,
            } => {
                finite(rect)?;
                let id = doc.add_layer(*kind, format, *rect, (**props).clone());
                if let (Some(name), Some(layer)) = (name, doc.layer_mut(id)) {
                    layer.name = name.clone();
                }
                if scope == Scope::Format {
                    doc.set_prop(id, format, Scope::All, Value::Visible(false));
                    doc.set_prop(id, format, Scope::Format, Value::Visible(true));
                }
                vec![id]
            }
            Command::Delete { ids } => {
                for id in ids {
                    need(doc, *id)?;
                }
                match scope {
                    Scope::All => doc.remove_layers(ids),
                    Scope::Format => {
                        for id in ids {
                            doc.set_prop(*id, format, scope, Value::Visible(false));
                        }
                    }
                }
                Vec::new()
            }
            Command::Set { id, value } => {
                need(doc, *id)?;
                doc.set_prop(*id, format, scope, value.clone());
                Vec::new()
            }
            Command::SetRect { id, rect } => {
                need(doc, *id)?;
                finite(rect)?;
                doc.set_rect(*id, format, scope, *rect);
                Vec::new()
            }
            Command::Translate { id, dx, dy } => {
                need(doc, *id)?;
                let rect = doc.layer(*id).and_then(|l| l.placements.get(&format));
                if let Some(rect) = rect.map(|p| p.rect.translated(*dx, *dy)) {
                    finite(&rect)?;
                    doc.set_rect(*id, format, scope, rect);
                }
                Vec::new()
            }
            Command::SetOutline { id, path } => {
                need(doc, *id)?;
                if doc.layer(*id).is_some_and(|l| l.kind != LayerKind::Path) {
                    return Err("Only paths have a shape to edit.".into());
                }
                if !path.is_finite() || path.bounds().is_none() {
                    return Err("The path is empty or not a valid shape.".into());
                }
                doc.set_outline(*id, format, scope, path);
                Vec::new()
            }
            Command::ConvertToPath { id } => {
                need(doc, *id)?;
                doc.convert_to_path(*id)?;
                Vec::new()
            }
            Command::ScaleLengths { id, factor } => {
                need(doc, *id)?;
                if !factor.is_finite() || *factor <= 0.0 {
                    return Err("The scale factor must be above zero.".into());
                }
                doc.scale_lengths(*id, format, scope, *factor);
                Vec::new()
            }
            Command::AddEdit { id, step } => {
                image(doc, *id)?;
                doc.add_edit(*id, format, scope, (**step).clone())
                    .into_iter()
                    .collect()
            }
            Command::UpdateEdit { id, step } => {
                image(doc, *id)?;
                if !doc.update_edit(*id, format, scope, (**step).clone()) {
                    return Err(format!("There is no edit {}.", step.id));
                }
                Vec::new()
            }
            Command::RemoveEdit { id, step } => {
                image(doc, *id)?;
                doc.remove_edit(*id, format, scope, *step);
                Vec::new()
            }
            Command::Rename { id, name } => {
                need(doc, *id)?;
                if let Some(layer) = doc.layer_mut(*id) {
                    layer.name = name.clone();
                }
                Vec::new()
            }
            Command::SetLocked { id, locked } => {
                need(doc, *id)?;
                if let Some(layer) = doc.layer_mut(*id) {
                    layer.locked = *locked;
                }
                Vec::new()
            }
            Command::Reorder {
                ids,
                up,
                all_the_way,
            } => {
                doc.reorder(ids, *up, *all_the_way);
                Vec::new()
            }
            Command::MoveLayer { id, to } => {
                need(doc, *id)?;
                doc.move_layer(*id, *to);
                Vec::new()
            }
            Command::Paste { clip, offset } => doc.paste(clip, *offset),
            Command::Duplicate { ids, offset } => {
                let clip = doc.copy(ids);
                doc.paste(&clip, *offset)
            }
            Command::ResetToShared { id } => {
                need(doc, *id)?;
                doc.reset_to_shared(*id, format);
                Vec::new()
            }
            Command::ResetProp { id, prop } => {
                need(doc, *id)?;
                doc.reset_prop(*id, format, *prop);
                Vec::new()
            }
            Command::ApplyToAll { id } => {
                need(doc, *id)?;
                doc.apply_to_all(*id, format);
                Vec::new()
            }
            Command::AddFormat {
                name,
                width,
                height,
            } => vec![doc.add_format(name, *width, *height)],
            Command::DuplicateFormat { id } => {
                need_format(doc, *id)?;
                doc.duplicate_format(*id).into_iter().collect()
            }
            Command::RemoveFormat { id } => {
                need_format(doc, *id)?;
                if doc.formats.len() <= 1 {
                    return Err("A document needs at least one format.".into());
                }
                doc.remove_format(*id);
                Vec::new()
            }
            Command::RenameFormat { id, name } => {
                need_format(doc, *id)?;
                if let Some(f) = doc.format_mut(*id) {
                    f.name = name.clone();
                }
                Vec::new()
            }
            Command::ResizeFormat { id, width, height } => {
                need_format(doc, *id)?;
                doc.resize_format(*id, *width, *height);
                Vec::new()
            }
            Command::SetBackground { color } => {
                match scope {
                    Scope::All => {
                        doc.background = *color;
                        if let Some(f) = doc.format_mut(format) {
                            f.background = None;
                        }
                    }
                    Scope::Format => {
                        if let Some(f) = doc.format_mut(format) {
                            f.background = Some(*color);
                        }
                    }
                }
                Vec::new()
            }
        };
        Ok(created)
    }
}

/// Runs a batch. If any command fails, the document is left as it was.
pub fn apply_all(doc: &mut Document, commands: &[(Target, Command)]) -> Result<Vec<u64>, String> {
    let mut next = doc.clone();
    let mut created = Vec::new();
    for (target, command) in commands {
        created.extend(command.apply(&mut next, *target)?);
    }
    *doc = next;
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_batch_changes_nothing() {
        let mut doc = Document::new_social();
        let target = Target {
            format: doc.formats[0].id,
            scope: Scope::All,
        };
        let add = Command::AddLayer {
            kind: LayerKind::Rect,
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            props: Box::default(),
            name: None,
        };
        let bad = Command::Delete { ids: vec![999] };
        assert!(apply_all(&mut doc, &[(target, add.clone()), (target, bad)]).is_err());
        assert!(doc.layers.is_empty());
        assert_eq!(apply_all(&mut doc, &[(target, add)]).unwrap().len(), 1);
    }
}
