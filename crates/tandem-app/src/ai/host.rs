//! Lets the AI bridge read and edit the open document, through the same commands
//! as the rest of the app.

use ai_bridge::model::{
    BlendMode, FormatInfo, LayerInfo, LayerKind as AiKind, Paint, PlacementInfo, Snapshot, Style,
    StylePatch, TextAlign as AiAlign,
};
use ai_bridge::{
    ApplyReport, Color, DesignHost, EditCommand, HostError, Rendered, Scope as AiScope,
};
use tandem_core::adapt::unit;
use tandem_core::render::{layer_rect, render_format};
use tandem_core::{
    Blend, Command, Document, FormatId, LayerId, LayerKind, Prop, Props, Rect, Rgba, Scope, Target,
    TextAlign, Value,
};

use crate::editor::Editor;

/// Names of the steps the AI made that are still on top of the undo history.
/// Any change by the person forgets them, so the AI never undoes their work.
#[derive(Default)]
pub struct AiHistory {
    undo: Vec<String>,
    redo: Vec<String>,
    /// The editor revision right after the AI's last operation.
    revision: u64,
}

impl AiHistory {
    fn sync(&mut self, editor: &Editor) {
        if self.revision != editor.revision {
            self.undo.clear();
            self.redo.clear();
            self.revision = editor.revision;
        }
    }
}

pub struct EditorHost<'a> {
    pub editor: &'a mut Editor,
    pub history: &'a mut AiHistory,
}

const PERSONS_STEP: &str = "a change by the person";

fn paint(color: Rgba) -> Paint {
    if color[3] == 0 {
        Paint::None
    } else {
        Paint::Solid(Color(color))
    }
}

fn rgba(paint: Paint) -> Rgba {
    match paint {
        Paint::None => [0, 0, 0, 0],
        Paint::Solid(color) => color.0,
    }
}

fn blend_out(blend: Blend) -> BlendMode {
    match blend {
        Blend::Normal => BlendMode::Normal,
        Blend::Multiply => BlendMode::Multiply,
        Blend::Screen => BlendMode::Screen,
        Blend::Overlay => BlendMode::Overlay,
        Blend::Darken => BlendMode::Darken,
        Blend::Lighten => BlendMode::Lighten,
        Blend::SoftLight => BlendMode::SoftLight,
        Blend::Difference => BlendMode::Difference,
    }
}

fn blend_in(blend: BlendMode) -> Blend {
    match blend {
        BlendMode::Normal => Blend::Normal,
        BlendMode::Multiply => Blend::Multiply,
        BlendMode::Screen => Blend::Screen,
        BlendMode::Overlay => Blend::Overlay,
        BlendMode::Darken => Blend::Darken,
        BlendMode::Lighten => Blend::Lighten,
        BlendMode::SoftLight => Blend::SoftLight,
        BlendMode::Difference => Blend::Difference,
    }
}

fn align_out(align: TextAlign) -> AiAlign {
    match align {
        TextAlign::Left => AiAlign::Left,
        TextAlign::Center => AiAlign::Center,
        TextAlign::Right => AiAlign::Right,
    }
}

fn align_in(align: AiAlign) -> TextAlign {
    match align {
        AiAlign::Left => TextAlign::Left,
        AiAlign::Center => TextAlign::Center,
        AiAlign::Right => TextAlign::Right,
    }
}

/// The new values a style patch asks for.
fn values(patch: &StylePatch) -> Vec<Value> {
    let p = patch.clone();
    [
        p.fill.map(|v| Value::Fill(rgba(v))),
        p.stroke.map(|v| Value::Stroke(rgba(v))),
        p.stroke_width.map(Value::StrokeWidth),
        p.corner_radius.map(Value::CornerRadius),
        p.opacity.map(Value::Opacity),
        p.blend.map(|v| Value::BlendMode(blend_in(v))),
        p.font_family.map(Value::FontFamily),
        p.font_size.map(Value::FontSize),
        p.bold.map(Value::Bold),
        p.italic.map(Value::Italic),
        p.align.map(|v| Value::Align(align_in(v))),
        p.line_height.map(Value::LineHeight),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Commands collected for one undo step. Each is tried on a copy of the document
/// first, so a later command can refer to what an earlier one made.
struct Batch {
    doc: Document,
    active: FormatId,
    commands: Vec<(Target, Command)>,
    report: ApplyReport,
}

impl Batch {
    fn push(
        &mut self,
        format: FormatId,
        scope: Scope,
        command: Command,
    ) -> Result<Vec<u64>, String> {
        let target = Target { format, scope };
        let created = command.apply(&mut self.doc, target)?;
        self.commands.push((target, command));
        Ok(created)
    }

    fn note(&mut self, note: String) {
        if !self.report.notes.contains(&note) {
            self.report.notes.push(note);
        }
    }

    /// The format a command runs against when the AI did not name one.
    fn any_format(&self) -> FormatId {
        if self.doc.format(self.active).is_some() {
            self.active
        } else {
            self.doc.formats[0].id
        }
    }

    /// Sets a property. For all formats, the command still runs "from" one format
    /// and drops that format's own value, so pick one that has none.
    fn set(
        &mut self,
        id: LayerId,
        value: Value,
        scope: AiScope,
        format: Option<FormatId>,
    ) -> Result<(), String> {
        let prop = value.prop();
        let own: Vec<FormatId> = self
            .doc
            .layer(id)
            .ok_or(format!("There is no layer {id}."))?
            .placements
            .iter()
            .filter(|(_, p)| p.overrides.has(prop))
            .map(|(f, _)| *f)
            .collect();
        let command = Command::Set { id, value };
        if scope == AiScope::One {
            let format = format.ok_or("A format is needed.")?;
            self.push(format, Scope::Format, command)?;
            return Ok(());
        }
        let preferred = self.any_format();
        let from = format.unwrap_or_else(|| {
            std::iter::once(preferred)
                .chain(self.doc.formats.iter().map(|f| f.id))
                .find(|f| !own.contains(f))
                .unwrap_or(preferred)
        });
        self.push(from, Scope::All, command)?;
        for other in own.into_iter().filter(|f| *f != from) {
            self.note_kept(other, prop);
        }
        Ok(())
    }

    fn note_kept(&mut self, format: FormatId, prop: Prop) {
        if let Some(f) = self.doc.format(format) {
            let what = format!("{prop:?}").to_lowercase();
            self.note(format!("{} kept its own {what}.", f.name));
        }
    }

    fn add(&mut self, command: &EditCommand) -> Result<(), String> {
        match command {
            EditCommand::SetGeometry {
                layer,
                format,
                scope,
                x,
                y,
                width,
                height,
            } => {
                let placed = self
                    .doc
                    .layer(*layer)
                    .and_then(|l| l.placements.get(format))
                    .ok_or(format!("Layer {layer} is not in format {format}."))?;
                let old = placed.rect;
                let rect = Rect::new(
                    x.unwrap_or(old.x),
                    y.unwrap_or(old.y),
                    width.unwrap_or(old.w),
                    height.unwrap_or(old.h),
                );
                if *scope == AiScope::All {
                    let kept: Vec<FormatId> = self
                        .doc
                        .layer(*layer)
                        .into_iter()
                        .flat_map(|l| &l.placements)
                        .filter(|(f, p)| *f != format && p.custom)
                        .map(|(f, _)| *f)
                        .collect();
                    for other in kept {
                        if let Some(f) = self.doc.format(other) {
                            self.note(format!("{} kept its own position.", f.name));
                        }
                    }
                }
                let scope = to_core(*scope);
                self.push(*format, scope, Command::SetRect { id: *layer, rect })?;
            }
            EditCommand::SetStyle {
                layer,
                scope,
                format,
                style,
            } => {
                for value in values(style) {
                    self.set(*layer, value, *scope, *format)?;
                }
            }
            EditCommand::SetText {
                layer,
                scope,
                format,
                text,
            } => self.set(*layer, Value::Text(text.clone()), *scope, *format)?,
            EditCommand::SetVisibility {
                layer,
                visible,
                scope,
                format,
            } => self.set(*layer, Value::Visible(*visible), *scope, *format)?,
            EditCommand::AddLayer {
                kind,
                format,
                scope,
                x,
                y,
                width,
                height,
                name,
                text,
                style,
            } => {
                let size = self
                    .doc
                    .format(*format)
                    .ok_or(format!("There is no format {format}."))?
                    .size();
                let kind = match kind {
                    ai_bridge::commands::NewLayerKind::Rect => LayerKind::Rect,
                    ai_bridge::commands::NewLayerKind::Ellipse => LayerKind::Ellipse,
                    ai_bridge::commands::NewLayerKind::Text => LayerKind::Text,
                };
                let mut props = Props {
                    text: text.clone().unwrap_or_default(),
                    ..Props::default()
                };
                if kind == LayerKind::Text {
                    props.fill = [20, 20, 20, 255];
                }
                for value in style.iter().flat_map(values) {
                    props.set(value);
                }
                // The command takes lengths in pixels of this format; the AI, like the
                // rest of the document, gives them in design units.
                let k = unit(size);
                props.font_size *= k;
                props.stroke_width *= k;
                props.corner_radius *= k;
                let command = Command::AddLayer {
                    kind,
                    rect: Rect::new(*x, *y, *width, *height),
                    props: Box::new(props),
                    name: name.clone(),
                };
                let created = self.push(*format, to_core(*scope), command)?;
                self.report.created_layers.extend(created);
            }
            EditCommand::DeleteLayer {
                layer,
                scope,
                format,
            } => {
                let format = format.unwrap_or_else(|| self.any_format());
                let command = Command::Delete { ids: vec![*layer] };
                self.push(format, to_core(*scope), command)?;
            }
            EditCommand::Reorder { layer, to } => {
                use ai_bridge::commands::Reorder;
                let command = Command::Reorder {
                    ids: vec![*layer],
                    up: matches!(to, Reorder::Front | Reorder::Forward),
                    all_the_way: matches!(to, Reorder::Front | Reorder::Back),
                };
                self.push(self.any_format(), Scope::All, command)?;
            }
            EditCommand::RenameLayer { layer, name } => {
                let command = Command::Rename {
                    id: *layer,
                    name: name.clone(),
                };
                self.push(self.any_format(), Scope::All, command)?;
            }
            EditCommand::AddFormat {
                name,
                width,
                height,
                background,
            } => {
                let command = Command::AddFormat {
                    name: name.clone(),
                    width: *width,
                    height: *height,
                };
                let created = self.push(self.any_format(), Scope::All, command)?;
                if let (Some(color), Some(&id)) = (background, created.first()) {
                    let command = Command::SetBackground { color: color.0 };
                    self.push(id, Scope::Format, command)?;
                }
                self.report.created_formats.extend(created);
            }
            EditCommand::UpdateFormat {
                format,
                name,
                width,
                height,
            } => {
                let old = self
                    .doc
                    .format(*format)
                    .ok_or(format!("There is no format {format}."))?;
                let (w, h) = (old.width, old.height);
                if let Some(name) = name {
                    let command = Command::RenameFormat {
                        id: *format,
                        name: name.clone(),
                    };
                    self.push(*format, Scope::All, command)?;
                }
                if width.is_some() || height.is_some() {
                    let command = Command::ResizeFormat {
                        id: *format,
                        width: width.unwrap_or(w),
                        height: height.unwrap_or(h),
                    };
                    self.push(*format, Scope::All, command)?;
                }
            }
            EditCommand::DeleteFormat { format } => {
                let command = Command::RemoveFormat { id: *format };
                self.push(*format, Scope::All, command)?;
            }
            EditCommand::SetBackground {
                color,
                scope,
                format,
            } => {
                let command = Command::SetBackground { color: color.0 };
                if *scope == AiScope::One {
                    let format = format.ok_or("A format is needed.")?;
                    self.push(format, Scope::Format, command)?;
                } else {
                    let preferred = self.any_format();
                    let from = format.unwrap_or_else(|| {
                        std::iter::once(preferred)
                            .chain(self.doc.formats.iter().map(|f| f.id))
                            .find(|f| self.doc.format(*f).is_some_and(|f| f.background.is_none()))
                            .unwrap_or(preferred)
                    });
                    self.push(from, Scope::All, command)?;
                    let kept: Vec<String> = self
                        .doc
                        .formats
                        .iter()
                        .filter(|f| f.background.is_some())
                        .map(|f| format!("{} kept its own background.", f.name))
                        .collect();
                    kept.into_iter().for_each(|note| self.note(note));
                }
            }
            EditCommand::ResetToShared { layer, format } => {
                let command = Command::ResetToShared { id: *layer };
                self.push(*format, Scope::All, command)?;
            }
            EditCommand::ApplyToAll { layer, format } => {
                let command = Command::ApplyToAll { id: *layer };
                self.push(*format, Scope::All, command)?;
            }
        }
        Ok(())
    }
}

fn to_core(scope: AiScope) -> Scope {
    match scope {
        AiScope::All => Scope::All,
        AiScope::One => Scope::Format,
    }
}

impl DesignHost for EditorHost<'_> {
    fn snapshot(&mut self) -> Snapshot {
        self.history.sync(self.editor);
        let editor = &mut *self.editor;
        let formats = editor
            .doc
            .formats
            .iter()
            .map(|f| FormatInfo {
                id: f.id,
                name: f.name.clone(),
                width: f.width,
                height: f.height,
                background: Color(editor.doc.background_of(f.id)),
            })
            .collect();
        let mut layers = Vec::with_capacity(editor.doc.layers.len());
        for layer in &editor.doc.layers {
            #[allow(unreachable_patterns)]
            let kind = match layer.kind {
                LayerKind::Rect => AiKind::Rect,
                LayerKind::Ellipse => AiKind::Ellipse,
                LayerKind::Text => AiKind::Text {
                    text: layer.shared.text.clone(),
                },
                LayerKind::Image => AiKind::Image,
                // Kinds added later stay readable until they get commands of their own.
                _ => AiKind::Other {
                    description: layer.kind.label().into(),
                },
            };
            let s = &layer.shared;
            let style = Style {
                fill: paint(s.fill),
                stroke: if s.stroke_width > 0.0 {
                    paint(s.stroke)
                } else {
                    Paint::None
                },
                stroke_width: s.stroke_width,
                corner_radius: s.corner_radius,
                opacity: s.opacity,
                blend: blend_out(s.blend),
                font_family: s.font_family.clone(),
                font_size: s.font_size,
                bold: s.bold,
                italic: s.italic,
                align: align_out(s.align),
                line_height: s.line_height,
            };
            let placements = editor
                .doc
                .formats
                .iter()
                .filter_map(|f| {
                    let p = layer.placements.get(&f.id)?;
                    // Text boxes are as tall as their words.
                    let rect = layer_rect(&mut editor.text, layer, f.id)?;
                    let o = &p.overrides;
                    Some(PlacementInfo {
                        format: f.id,
                        x: rect.x,
                        y: rect.y,
                        width: rect.w,
                        height: rect.h,
                        scale: p.scale,
                        visible: layer.props(f.id).visible,
                        custom_geometry: p.custom,
                        style_overrides: StylePatch {
                            fill: o.fill.map(paint),
                            stroke: o.stroke.map(paint),
                            stroke_width: o.stroke_width,
                            corner_radius: o.corner_radius,
                            opacity: o.opacity,
                            blend: o.blend.map(blend_out),
                            font_family: o.font_family.clone(),
                            font_size: o.font_size,
                            bold: o.bold,
                            italic: o.italic,
                            align: o.align.map(align_out),
                            line_height: o.line_height,
                        },
                        text_override: o.text.clone(),
                    })
                })
                .collect();
            layers.push(LayerInfo {
                id: layer.id,
                name: layer.name.clone(),
                kind,
                locked: layer.locked,
                style,
                placements,
            });
        }
        let undo_label = self.history.undo.last().cloned();
        Snapshot {
            revision: editor.revision,
            formats,
            layers,
            active_format: Some(editor.active),
            selected_layers: editor.selection.clone(),
            undo_label: if editor.can_undo() {
                undo_label.or_else(|| Some(PERSONS_STEP.into()))
            } else {
                None
            },
            redo_label: self
                .history
                .redo
                .last()
                .cloned()
                .filter(|_| editor.can_redo()),
        }
    }

    fn render(&mut self, format: FormatId, max_side: u32) -> Result<Rendered, HostError> {
        let size = self
            .editor
            .doc
            .format(format)
            .ok_or_else(|| HostError::Rejected(format!("there is no format {format}")))?;
        let factor = (max_side as f32 / size.width.max(size.height).max(1) as f32).min(1.0);
        let pixmap = render_format(&self.editor.doc, format, &mut self.editor.text, factor)
            .ok_or_else(|| HostError::Rejected("the format is too large to draw".into()))?;
        let png = pixmap
            .encode_png()
            .map_err(|e| HostError::Rejected(e.to_string()))?;
        Ok(Rendered {
            png,
            width: pixmap.width(),
            height: pixmap.height(),
        })
    }

    fn apply(&mut self, commands: &[EditCommand], label: &str) -> Result<ApplyReport, HostError> {
        self.history.sync(self.editor);
        let mut batch = Batch {
            doc: self.editor.doc.clone(),
            active: self.editor.active,
            commands: Vec::new(),
            report: ApplyReport::default(),
        };
        for command in commands {
            batch.add(command).map_err(HostError::Rejected)?;
        }
        self.editor
            .apply_batch(&batch.commands)
            .map_err(HostError::Rejected)?;
        if !batch.commands.is_empty() {
            self.history.undo.push(label.to_string());
            self.history.redo.clear();
            self.history.revision = self.editor.revision;
            self.editor.say(label);
        }
        batch.report.revision = self.editor.revision;
        Ok(batch.report)
    }

    fn undo(&mut self) -> Result<(), HostError> {
        self.history.sync(self.editor);
        let label = self
            .history
            .undo
            .pop()
            .ok_or_else(|| HostError::Rejected("there is no AI step to undo".into()))?;
        self.editor.undo();
        self.editor.say(format!("Undone: {label}"));
        self.history.redo.push(label);
        self.history.revision = self.editor.revision;
        Ok(())
    }

    fn redo(&mut self) -> Result<(), HostError> {
        self.history.sync(self.editor);
        let label = self
            .history
            .redo
            .pop()
            .ok_or_else(|| HostError::Rejected("there is no AI step to redo".into()))?;
        self.editor.redo();
        self.editor.say(format!("Redone: {label}"));
        self.history.undo.push(label);
        self.history.revision = self.editor.revision;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use ai_bridge::commands::{NewLayerKind, Scope as S};
    use tandem_core::TextEngine;

    use super::*;

    fn editor() -> Editor {
        Editor::new(Document::new_social(), TextEngine::bundled_only())
    }

    fn headline(format: FormatId) -> EditCommand {
        EditCommand::AddLayer {
            kind: NewLayerKind::Text,
            format,
            scope: S::All,
            x: 90.0,
            y: 500.0,
            width: 900.0,
            height: 100.0,
            name: Some("Headline".into()),
            text: Some("Summer sale".into()),
            style: Some(StylePatch {
                font_size: Some(100.0),
                ..StylePatch::default()
            }),
        }
    }

    fn fill(layer: LayerId, scope: S, format: Option<FormatId>, color: &str) -> EditCommand {
        EditCommand::SetStyle {
            layer,
            scope,
            format,
            style: StylePatch {
                fill: Color::parse(color).map(Paint::Solid),
                ..StylePatch::default()
            },
        }
    }

    #[test]
    fn a_batch_is_one_step_that_the_ai_can_undo_and_redo() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let mut host = EditorHost {
            editor: &mut editor,
            history: &mut history,
        };
        let report = host
            .apply(
                &[
                    headline(feed),
                    EditCommand::AddFormat {
                        name: "Square".into(),
                        width: 1080,
                        height: 1080,
                        background: Color::parse("#102030"),
                    },
                ],
                "AI: headline",
            )
            .unwrap();
        assert_eq!(report.created_layers.len(), 1);
        let square = report.created_formats[0];
        let snapshot = host.snapshot();
        assert_eq!(snapshot.format(square).unwrap().background.hex(), "#102030");
        assert_eq!(snapshot.layers[0].placements.len(), 3);
        assert_eq!(snapshot.layers[0].style.font_size, 100.0);
        assert_eq!(snapshot.undo_label.as_deref(), Some("AI: headline"));
        host.undo().unwrap();
        assert!(host.editor.doc.layers.is_empty());
        assert_eq!(host.snapshot().redo_label.as_deref(), Some("AI: headline"));
        host.redo().unwrap();
        assert_eq!(host.editor.doc.formats.len(), 3);
    }

    #[test]
    fn a_change_by_the_person_stops_the_ai_from_undoing() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let mut host = EditorHost {
            editor: &mut editor,
            history: &mut history,
        };
        host.apply(&[headline(feed)], "AI: headline").unwrap();
        host.editor.add_layer(
            LayerKind::Rect,
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Props::default(),
        );
        assert_eq!(host.snapshot().undo_label.as_deref(), Some(PERSONS_STEP));
        assert!(host.undo().is_err());
        assert_eq!(host.editor.doc.layers.len(), 2);
    }

    #[test]
    fn an_all_formats_edit_keeps_what_one_format_has_of_its_own() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let (feed, story) = (editor.doc.formats[0].id, editor.doc.formats[1].id);
        let mut host = EditorHost {
            editor: &mut editor,
            history: &mut history,
        };
        let layer = host
            .apply(&[headline(feed)], "AI: a")
            .unwrap()
            .created_layers[0];
        // The person is looking at the story, which gets a color of its own.
        host.editor.active = story;
        host.apply(&[fill(layer, S::One, Some(story), "#FF0000")], "AI: b")
            .unwrap();
        let report = host
            .apply(
                &[
                    fill(layer, S::All, None, "#0000FF"),
                    EditCommand::SetGeometry {
                        layer,
                        format: story,
                        scope: S::One,
                        x: None,
                        y: Some(900.0),
                        width: None,
                        height: None,
                    },
                    EditCommand::SetGeometry {
                        layer,
                        format: feed,
                        scope: S::All,
                        x: Some(120.0),
                        y: None,
                        width: None,
                        height: None,
                    },
                ],
                "AI: c",
            )
            .unwrap();
        assert_eq!(
            report.notes,
            ["Story kept its own fill.", "Story kept its own position."]
        );
        let placed = &host.editor.doc.layer(layer).unwrap();
        assert_eq!(placed.props(story).fill, [255, 0, 0, 255]);
        assert_eq!(placed.props(feed).fill, [0, 0, 255, 255]);
        assert_eq!(placed.placements[&feed].rect.x, 120.0);
        assert_eq!(placed.placements[&story].rect.x, 90.0);
        assert_eq!(placed.placements[&story].rect.y, 900.0);
    }

    #[test]
    fn a_rejected_batch_changes_nothing_and_a_picture_is_returned() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let mut host = EditorHost {
            editor: &mut editor,
            history: &mut history,
        };
        let bad = EditCommand::RenameLayer {
            layer: 999,
            name: "x".into(),
        };
        assert!(host.apply(&[headline(feed), bad], "AI: d").is_err());
        assert!(host.editor.doc.layers.is_empty());
        let picture = host.render(feed, 540).unwrap();
        assert_eq!((picture.width, picture.height), (432, 540));
        assert!(picture.png.starts_with(b"\x89PNG"));
    }
}
