//! Lets the AI bridge read and edit the open document, through the same commands
//! as the rest of the app.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tandem_i18n::trf;

use ai_bridge::model::{
    BlendMode, BrandKit, FormatInfo, GridInfo, GroupInfo, GuideInfo, GuidePosition, KeptColor,
    KeptStyle, LayerInfo, LayerKind as AiKind, Paint, PhotoPatch, PictureInfo, PictureSource,
    PlacementInfo, Snapshot, Style, StylePatch, SwatchInfo, SymbolInfo, TextAlign as AiAlign,
    TextStyleInfo, TextValign as AiValign,
};
use ai_bridge::{
    ApplyReport, Color, CommentInfo, DesignHost, EditCommand, Exported, HostError, Rendered,
    Scope as AiScope, TemplateInfo, Versions,
};
use serde_json::json;
use tandem_core::merge;
use tandem_core::raster_tools::Effect;
use tandem_core::render::{layer_rect, render, render_format};
use tandem_core::{
    Asset, Blend, Command, Document, FormatId, LayerId, LayerKind, Prop, Props, Rect, Rgba, Scope,
    Target, TextAlign, TextValign, Value,
};
use tandem_templates::Library;

use crate::app::library::Library as KeptAcrossDesigns;
use crate::app::{ExportOptions, export_for_ai, versions_for_ai};
use crate::editor::Editor;
use crate::looks::Looks;

use super::checks::{self, Problems};
use super::guard::{self, Size};
use super::photo;
use super::shares::{Shares, new_folder};

/// Paths with more points than this are summarised instead of listed.
const MAX_PROBLEM_NOTES: usize = 12;
const MAX_PROBLEMS_LISTED: usize = 4;
const MAX_LISTED_POINTS: usize = 2000;

/// Which design the assistant last read, and how often the person had changed it by then.
#[derive(Clone, Copy)]
pub struct LastRead {
    generation: u64,
    resets: u64,
}

const OTHER_DESIGN: &str = "Another design was opened in Kinwell Design since you last read it, \
     so the ids you have may mean other things. Call get_design again, and check with the \
     person that this is the design they want changed.";
const CHANGED_BY_HAND: &str = "The person changed the design by hand since you last read it. \
     Call get_design to see their changes before changing the same things again.";

/// Names of the steps the AI made that are still on top of the undo history.
/// Any change by the person forgets them, so the AI never undoes their work.
#[derive(Default)]
pub struct AiHistory {
    undo: Vec<String>,
    redo: Vec<String>,
    /// The editor revision right after the AI's last operation.
    revision: u64,
    /// How often the person's own changes have cleared the names.
    resets: u64,
}

impl AiHistory {
    fn sync(&mut self, editor: &Editor) {
        if self.revision != editor.revision {
            self.undo.clear();
            self.redo.clear();
            self.revision = editor.revision;
            self.resets += 1;
        }
    }

    /// How many AI steps are on top of the history, and how often that count
    /// has started again.
    pub(super) fn position(&mut self, editor: &Editor) -> (usize, u64) {
        self.sync(editor);
        (self.undo.len(), self.resets)
    }

    /// Takes back up to `steps` of the AI's own steps.
    pub(super) fn undo_last(&mut self, editor: &mut Editor, steps: usize) {
        self.sync(editor);
        for _ in 0..steps {
            let Some(label) = self.undo.pop() else {
                break;
            };
            editor.undo();
            self.redo.push(label);
        }
        self.revision = editor.revision;
    }
}

pub struct EditorHost<'a> {
    pub editor: &'a mut Editor,
    pub history: &'a mut AiHistory,
    /// When the assistant last read the design. Outlives the design, unlike `history`.
    pub read: &'a mut Option<LastRead>,
    pub shares: &'a Shares,
    /// Built on first use, as laying the templates out takes a moment.
    pub templates: &'a mut Option<Library>,
    /// What the person wrote about their brand, if anything.
    pub brand_notes: Option<&'a str>,
    /// Where colours and text styles are kept across designs.
    pub kept: Option<&'a Path>,
    /// Set when the canvas should show the whole design again.
    pub fit: &'a mut bool,
}

/// The app command in `asked`, taking colours written as get_design shows them.
fn app_command(asked: &serde_json::Value) -> Result<Command, String> {
    serde_json::from_value(asked.clone())
        .or_else(|first| {
            let mut listed = asked.clone();
            colors_as_lists(&mut listed);
            serde_json::from_value(listed).map_err(|_| first)
        })
        .map_err(|e| format!("That is not one of the app's commands: {e}."))
}

/// Turns every "#RRGGBB" or "#RRGGBBAA" into [r, g, b, a].
fn colors_as_lists(value: &mut serde_json::Value) {
    use serde_json::Value;
    match value {
        Value::String(text) => {
            let color = text
                .starts_with('#')
                .then(|| serde_json::from_value::<ai_bridge::Color>(Value::String(text.clone())))
                .and_then(Result::ok);
            if let Some(ai_bridge::Color(channels)) = color {
                *value = json!(channels);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(colors_as_lists),
        Value::Object(map) => map.values_mut().for_each(colors_as_lists),
        _ => {}
    }
}

/// The fonts `after` uses that `before` did not and this computer does not have.
fn missing_fonts(before: &Document, after: &Document, here: &[String]) -> Vec<String> {
    fn used(doc: &Document) -> BTreeSet<&str> {
        doc.layers
            .iter()
            .filter(|layer| layer.kind == LayerKind::Text)
            .flat_map(|layer| {
                let own = layer.placements.values();
                own.filter_map(|p| p.overrides.font_family.as_deref())
                    .chain([layer.shared.font_family.as_str()])
            })
            .collect()
    }
    let before = used(before);
    used(after)
        .into_iter()
        .filter(|name| !before.contains(name))
        .filter(|name| !here.iter().any(|f| f.eq_ignore_ascii_case(name)))
        .map(str::to_owned)
        .collect()
}

/// One of every layer effect with its starting settings, so the assistant knows
/// their names and fields.
fn effect_defaults() -> [Effect; 8] {
    [
        Effect::DropShadow(Default::default()),
        Effect::InnerShadow(Default::default()),
        Effect::OuterGlow(Default::default()),
        Effect::InnerGlow(Default::default()),
        Effect::Stroke(Default::default()),
        Effect::ColorOverlay(Default::default()),
        Effect::GradientOverlay(Default::default()),
        Effect::BevelEmboss(Default::default()),
    ]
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
        Blend::Dissolve => BlendMode::Dissolve,
        Blend::Darken => BlendMode::Darken,
        Blend::Multiply => BlendMode::Multiply,
        Blend::ColorBurn => BlendMode::ColorBurn,
        Blend::LinearBurn => BlendMode::LinearBurn,
        Blend::DarkerColor => BlendMode::DarkerColor,
        Blend::Lighten => BlendMode::Lighten,
        Blend::Screen => BlendMode::Screen,
        Blend::ColorDodge => BlendMode::ColorDodge,
        Blend::LinearDodge => BlendMode::LinearDodge,
        Blend::LighterColor => BlendMode::LighterColor,
        Blend::Overlay => BlendMode::Overlay,
        Blend::SoftLight => BlendMode::SoftLight,
        Blend::HardLight => BlendMode::HardLight,
        Blend::VividLight => BlendMode::VividLight,
        Blend::LinearLight => BlendMode::LinearLight,
        Blend::PinLight => BlendMode::PinLight,
        Blend::HardMix => BlendMode::HardMix,
        Blend::Difference => BlendMode::Difference,
        Blend::Exclusion => BlendMode::Exclusion,
        Blend::Subtract => BlendMode::Subtract,
        Blend::Divide => BlendMode::Divide,
        Blend::Hue => BlendMode::Hue,
        Blend::Saturation => BlendMode::Saturation,
        Blend::Color => BlendMode::Color,
        Blend::Luminosity => BlendMode::Luminosity,
    }
}

fn blend_in(blend: BlendMode) -> Blend {
    match blend {
        BlendMode::Normal => Blend::Normal,
        BlendMode::Dissolve => Blend::Dissolve,
        BlendMode::Darken => Blend::Darken,
        BlendMode::Multiply => Blend::Multiply,
        BlendMode::ColorBurn => Blend::ColorBurn,
        BlendMode::LinearBurn => Blend::LinearBurn,
        BlendMode::DarkerColor => Blend::DarkerColor,
        BlendMode::Lighten => Blend::Lighten,
        BlendMode::Screen => Blend::Screen,
        BlendMode::ColorDodge => Blend::ColorDodge,
        BlendMode::LinearDodge => Blend::LinearDodge,
        BlendMode::LighterColor => Blend::LighterColor,
        BlendMode::Overlay => Blend::Overlay,
        BlendMode::SoftLight => Blend::SoftLight,
        BlendMode::HardLight => Blend::HardLight,
        BlendMode::VividLight => Blend::VividLight,
        BlendMode::LinearLight => Blend::LinearLight,
        BlendMode::PinLight => Blend::PinLight,
        BlendMode::HardMix => Blend::HardMix,
        BlendMode::Difference => Blend::Difference,
        BlendMode::Exclusion => Blend::Exclusion,
        BlendMode::Subtract => Blend::Subtract,
        BlendMode::Divide => Blend::Divide,
        BlendMode::Hue => Blend::Hue,
        BlendMode::Saturation => Blend::Saturation,
        BlendMode::Color => Blend::Color,
        BlendMode::Luminosity => Blend::Luminosity,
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

fn valign_out(valign: TextValign) -> AiValign {
    match valign {
        TextValign::Top => AiValign::Top,
        TextValign::Middle => AiValign::Middle,
        TextValign::Bottom => AiValign::Bottom,
    }
}

fn valign_in(valign: AiValign) -> TextValign {
    match valign {
        AiValign::Top => TextValign::Top,
        AiValign::Middle => TextValign::Middle,
        AiValign::Bottom => TextValign::Bottom,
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
        p.weight.map(Value::Weight),
        p.width.map(Value::Stretch),
        p.italic.map(Value::Italic),
        p.underline.map(Value::Underline),
        p.strikethrough.map(Value::Strikethrough),
        p.align.map(|v| Value::Align(align_in(v))),
        p.valign.map(|v| Value::Valign(valign_in(v))),
        p.line_height.map(Value::LineHeight),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Commands collected for one undo step. Each is tried on a copy of the document
/// first, so a later command can refer to what an earlier one made.
struct Batch<'a> {
    shares: &'a Shares,
    looks: &'a Looks,
    size: Size,
    doc: Document,
    active: FormatId,
    commands: Vec<(Target, Command)>,
    report: ApplyReport,
}

impl Batch<'_> {
    fn push(
        &mut self,
        format: FormatId,
        scope: Scope,
        command: Command,
    ) -> Result<Vec<u64>, String> {
        let target = Target { format, scope };
        let created = command.apply(&mut self.doc, target)?;
        self.size.check_growth(&self.doc)?;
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
        self.change(id, prop, Command::Set { id, value }, scope, format)
    }

    /// Runs a command that changes `prop` of a layer.
    fn change(
        &mut self,
        id: LayerId,
        prop: Prop,
        command: Command,
        scope: AiScope,
        format: Option<FormatId>,
    ) -> Result<(), String> {
        let own: Vec<FormatId> = self
            .doc
            .layer(id)
            .ok_or(format!("There is no layer {id}."))?
            .placements
            .iter()
            .filter(|(_, p)| p.overrides.has(prop))
            .map(|(f, _)| *f)
            .collect();
        if scope == AiScope::One {
            let format = format.ok_or("A format is needed.")?;
            self.push(format, Scope::Format, command)?;
            return Ok(());
        }
        let from = format.unwrap_or_else(|| self.source(id, prop));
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

    /// Says which other formats an all-formats move leaves alone.
    fn note_kept_positions(&mut self, layers: &[LayerId], from: FormatId) {
        let kept: Vec<FormatId> = layers
            .iter()
            .filter_map(|id| self.doc.layer(*id))
            .flat_map(|l| &l.placements)
            .filter(|(f, p)| **f != from && p.custom)
            .map(|(f, _)| *f)
            .collect();
        for other in kept {
            if let Some(f) = self.doc.format(other) {
                self.note(format!("{} kept its own position.", f.name));
            }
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
                    self.note_kept_positions(&[*layer], *format);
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
                let k = self
                    .doc
                    .format(*format)
                    .ok_or(format!("There is no format {format}."))?
                    .unit();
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
            EditCommand::AddImage {
                picture,
                format,
                scope,
                x,
                y,
                width,
                height,
                name,
            } => {
                let size = self
                    .doc
                    .format(*format)
                    .ok_or(format!("There is no format {format}."))?
                    .size();
                let (asset, stored) = self.picture(*picture)?;
                let (iw, ih) = (asset.width() as f32, asset.height() as f32);
                let (w, h) = match (*width, *height) {
                    (Some(w), Some(h)) => (w, h),
                    (Some(w), None) => (w, w * ih / iw),
                    (None, Some(h)) => (h * iw / ih, h),
                    (None, None) => {
                        let fit = (size.0 * 0.8 / iw).min(size.1 * 0.8 / ih).min(1.0);
                        ((iw * fit).round(), (ih * fit).round())
                    }
                };
                let rect = Rect::new(
                    x.unwrap_or(((size.0 - w) / 2.0).round()),
                    y.unwrap_or(((size.1 - h) / 2.0).round()),
                    w,
                    h,
                );
                let name = name.clone().or_else(|| {
                    std::path::Path::new(&asset.name)
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                });
                let command = match stored {
                    Some(id) => Command::AddLayer {
                        kind: LayerKind::Image,
                        rect,
                        props: Box::new(Props {
                            asset: Some(id),
                            ..Props::default()
                        }),
                        name,
                    },
                    None => Command::AddImage { asset, rect, name },
                };
                let created = self.push(*format, to_core(*scope), command)?;
                self.report.created_layers.extend(created);
            }
            EditCommand::ReplaceImage {
                layer,
                picture,
                scope,
                format,
            } => {
                let (asset, stored) = self.picture(*picture)?;
                let command = match stored {
                    Some(id) => Command::Set {
                        id: *layer,
                        value: Value::Asset(Some(id)),
                    },
                    None => Command::ReplaceImage { id: *layer, asset },
                };
                self.change(*layer, Prop::Asset, command, *scope, *format)?;
            }
            EditCommand::AdjustPhoto {
                layer,
                scope,
                format,
                photo,
            } => self.adjust_photo(*layer, *scope, *format, photo)?,
            EditCommand::App {
                format,
                scope,
                command,
            } => {
                self.check_unlocked(command)?;
                let command = app_command(command)?;
                let adds_formats = matches!(
                    command,
                    Command::AddFormat { .. } | Command::DuplicateFormat { .. }
                );
                if let Command::Align { ids, .. } | Command::Distribute { ids, .. } = &command
                    && *scope == AiScope::All
                {
                    self.note_kept_positions(ids, *format);
                }
                let grouping = matches!(command, Command::Group { .. });
                let created = self.push(*format, to_core(*scope), command)?;
                if grouping {
                    // What comes back is the group, not a new layer.
                    for id in created {
                        self.note(format!("Made group {id}."));
                    }
                } else if adds_formats {
                    self.report.created_formats.extend(created);
                } else {
                    self.report.created_layers.extend(created);
                }
            }
        }
        Ok(())
    }

    fn adjust_photo(
        &mut self,
        id: LayerId,
        scope: AiScope,
        format: Option<FormatId>,
        patch: &PhotoPatch,
    ) -> Result<(), String> {
        // A look goes on first, so that the values given with it adjust it.
        let mut values = patch.clone();
        if let Some(name) = &patch.look {
            self.give_look(id, scope, format, name, patch.reset)?;
            values.reset = false;
        }
        for prop in [Prop::Edits, Prop::Framing, Prop::Focus] {
            // Read the picture as the format that the change starts from sees it.
            let from = match (scope, format) {
                (AiScope::One, format) => format.ok_or("A format is needed.")?,
                (AiScope::All, _) => self.source(id, prop),
            };
            let layer = self
                .doc
                .layer(id)
                .ok_or(format!("There is no layer {id}."))?;
            let props = layer.props(from);
            let asset = props
                .asset
                .and_then(|a| self.doc.asset(a))
                .ok_or(format!("Layer {id} has no picture."))?
                .clone();
            let commands = match prop {
                Prop::Edits => photo::edits(id, &props, &values)?,
                Prop::Framing => photo::framing(&props, &asset, patch)
                    .map(|framing| Command::Set {
                        id,
                        value: Value::Framing(framing),
                    })
                    .into_iter()
                    .collect(),
                _ => photo::focus(&props, &asset, patch)
                    .map(|focus| Command::Set {
                        id,
                        value: Value::Focus(focus),
                    })
                    .into_iter()
                    .collect(),
            };
            for command in commands {
                self.change(id, prop, command, scope, Some(from))?;
            }
        }
        Ok(())
    }

    fn give_look(
        &mut self,
        id: LayerId,
        scope: AiScope,
        format: Option<FormatId>,
        name: &str,
        reset: bool,
    ) -> Result<(), String> {
        let from = match scope {
            AiScope::One => format.ok_or("A format is needed.")?,
            AiScope::All => self.source(id, Prop::Edits),
        };
        let layer = self.doc.layer(id);
        let mut props = layer.ok_or(format!("There is no layer {id}."))?.props(from);
        let mut commands = Vec::new();
        if reset {
            let steps = props.edits.steps.iter();
            commands.extend(steps.map(|s| Command::RemoveEdit { id, step: s.id }));
            props.edits = Default::default();
        }
        commands.extend(
            self.looks
                .commands(name, id, &props)
                .ok_or(format!("There is no look {name:?}; get_design lists them."))?,
        );
        for command in commands {
            self.change(id, Prop::Edits, command, scope, Some(from))?;
        }
        Ok(())
    }

    /// A format to make an all-formats change of `prop` from: the active one,
    /// unless it has a value of its own.
    fn source(&self, id: LayerId, prop: Prop) -> FormatId {
        let layer = self.doc.layer(id);
        let own = |f: &FormatId| {
            layer
                .and_then(|l| l.placements.get(f))
                .is_some_and(|p| p.overrides.has(prop))
        };
        let preferred = self.any_format();
        std::iter::once(preferred)
            .chain(self.doc.formats.iter().map(|f| f.id))
            .find(|f| !own(f))
            .unwrap_or(preferred)
    }

    /// A picture the AI may use, with its id in the design if it is stored there.
    fn picture(&self, id: u64) -> Result<(Arc<Asset>, Option<u64>), String> {
        if let Some(asset) = self.doc.asset(id) {
            return Ok((asset.clone(), Some(id)));
        }
        let shared = self
            .shares
            .picture(id)
            .ok_or(format!("There is no picture {id}."))?;
        // Placed before: use the copy the design already has.
        let stored = self.doc.assets.iter().find(|a| a.0.data == shared.data);
        Ok((shared.clone(), stored.map(|a| a.0.id)))
    }

    fn check_unlocked(&self, command: &serde_json::Value) -> Result<(), String> {
        let ids = command.get("ids").and_then(|ids| ids.as_array());
        let named = ids.into_iter().flatten().chain(command.get("id"));
        for id in named.filter_map(|id| id.as_u64()) {
            if let Some(layer) = self.doc.layer(id).filter(|l| l.locked) {
                return Err(format!(
                    "Layer {:?} is locked; the person has to unlock it.",
                    layer.name
                ));
            }
        }
        Ok(())
    }
}

/// Tells the AI what its edit broke, so it can put it right.
/// Whether the commands rewrite words and arrange nothing themselves.
fn only_words(commands: &[(Target, Command)]) -> bool {
    let mut words = false;
    for (_, command) in commands {
        match command {
            Command::Set {
                value: Value::Text(_),
                ..
            }
            | Command::ReplaceText { .. }
            | Command::ChangeCase { .. } => words = true,
            Command::Set {
                value: Value::FontSize(_),
                ..
            }
            | Command::SetRect { .. }
            | Command::Translate { .. }
            | Command::Align { .. }
            | Command::Distribute { .. }
            | Command::Scale { .. }
            | Command::ScaleLengths { .. }
            | Command::SetRotation { .. }
            | Command::AddLayer { .. }
            | Command::AddImage { .. }
            | Command::AddFormat { .. }
            | Command::ResizeFormat { .. }
            | Command::ArrangeFormat { .. } => return false,
            _ => {}
        }
    }
    words
}

/// A text on top of a crowd overlaps each of them, which would make a large
/// design many times larger to read.
fn listed(mut problems: Vec<String>) -> Vec<String> {
    let more = problems.len().saturating_sub(MAX_PROBLEMS_LISTED);
    if more > 1 {
        problems.truncate(MAX_PROBLEMS_LISTED);
        problems.push(format!("and {more} more problems like these"));
    }
    problems
}

fn note_new_problems(report: &mut ApplyReport, doc: &Document, before: &Problems, after: Problems) {
    let mut new = Vec::new();
    for ((layer, format), problems) in after {
        let old = before.get(&(layer, format));
        let (Some(name), Some(at)) = (doc.layer(layer).map(|l| &l.name), doc.format(format)) else {
            continue;
        };
        for problem in problems {
            if !old.is_some_and(|old| old.contains(&problem)) {
                new.push(format!("In {}, \"{name}\" {problem}.", at.name));
            }
        }
    }
    let more = new.len().saturating_sub(MAX_PROBLEM_NOTES);
    new.truncate(MAX_PROBLEM_NOTES);
    report.notes.extend(new);
    if more > 0 {
        report
            .notes
            .push(format!("{more} more text problems; see get_design."));
    }
}

fn encode(pixmap: &tiny_skia::Pixmap) -> Result<Rendered, HostError> {
    let png = pixmap
        .encode_png()
        .map_err(|e| HostError::Rejected(e.to_string()))?;
    Ok(Rendered {
        png,
        width: pixmap.width(),
        height: pixmap.height(),
    })
}

fn to_core(scope: AiScope) -> Scope {
    match scope {
        AiScope::All => Scope::All,
        AiScope::One => Scope::Format,
    }
}

/// What both ways of exporting start from.
struct ExportJob {
    doc: Document,
    options: ExportOptions,
    stem: String,
    /// The folder the person chose for the AI.
    parent: PathBuf,
}

impl EditorHost<'_> {
    /// What the person keeps for the design's brand, or for every design.
    fn brand_kit(&self) -> Option<BrandKit> {
        let folder = self.kept?.to_path_buf();
        let kit = KeptAcrossDesigns::load(Some(folder)).kit(self.editor.doc.brand.as_deref());
        let colors: Vec<_> = kit
            .swatches
            .into_iter()
            .map(|s| KeptColor {
                name: s.name,
                color: Color(s.color),
            })
            .collect();
        let text_styles: Vec<_> = kit
            .text_styles
            .into_iter()
            .map(|s| KeptStyle {
                name: s.name,
                font_family: s.font_family,
                font_size: s.font_size,
                bold: s.bold,
                color: Color(s.color),
            })
            .collect();
        (!colors.is_empty() || !text_styles.is_empty()).then_some(BrandKit {
            colors,
            text_styles,
        })
    }

    fn export_job(
        &self,
        formats: &[FormatId],
        settings: Option<&serde_json::Value>,
    ) -> Result<ExportJob, HostError> {
        let mut options: ExportOptions = match settings {
            Some(settings) => serde_json::from_value(settings.clone())
                .map_err(|e| HostError::Rejected(format!("those are not export settings: {e}")))?,
            None => ExportOptions::default(),
        };
        let says = |name| settings.is_some_and(|s| s.get(name).is_some());
        let cut_by_default = !says("slides") && !says("slide_width");
        let parent = self.shares.export_folder.clone().ok_or_else(|| {
            HostError::Rejected(
                "the person has not chosen an export folder; ask them to pick one in Kinwell Design's \
                 AI assistant window"
                    .into(),
            )
        })?;
        let mut doc = self.editor.doc.clone();
        if !formats.is_empty() {
            if let Some(id) = formats.iter().find(|id| doc.format(**id).is_none()) {
                return Err(HostError::Rejected(format!("there is no format {id}")));
            }
            doc.formats.retain(|f| formats.contains(&f.id));
        }
        // Unasked, a carousel comes out slide by slide, as from the export window.
        if cut_by_default {
            options.cut_carousels(&doc);
        }
        Ok(ExportJob {
            doc,
            options,
            stem: self.editor.stem(),
            parent,
        })
    }

    /// Tells the person where the files are, and the AI only their names: the
    /// full path is the person's business.
    fn exported(&mut self, folder: &Path, files: Vec<String>, notes: Vec<String>) -> Exported {
        self.editor.say(trf!(
            "The AI exported to {folder}",
            folder = folder.display()
        ));
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Exported {
            files: files.iter().map(|f| format!("{name}/{f}")).collect(),
            notes,
        }
    }
}

/// The most rows one call makes, so that the app is not held up for long.
const MAX_VERSIONS: usize = 25;
const MAX_CELL: usize = 2000;

/// The rows as the app's spreadsheet versions take them.
fn table_of(asked: &Versions) -> Result<merge::Table, String> {
    let columns = asked.columns.len();
    if columns == 0 || columns > 100 {
        return Err("give 1 to 100 columns".into());
    }
    if asked.rows.is_empty() || asked.rows.len() > MAX_VERSIONS {
        return Err(format!(
            "give 1 to {MAX_VERSIONS} rows a call; call again for more"
        ));
    }
    let cells = asked.columns.iter().chain(asked.rows.iter().flatten());
    if cells.clone().any(|c| c.chars().count() > MAX_CELL) {
        return Err(format!("a cell holds at most {MAX_CELL} characters"));
    }
    if asked.rows.iter().any(|row| row.len() > columns) {
        return Err("a row has more cells than there are columns".into());
    }
    let rows = asked.rows.iter().map(|row| {
        let mut row = row.clone();
        row.resize(columns, String::new());
        row
    });
    Ok(merge::Table {
        columns: asked.columns.clone(),
        rows: rows.collect(),
    })
}

/// A picture the AI may use, by the name `pictures` gives it, with or without
/// its ending, or by its id. Never a file.
fn picture_named(doc: &Document, shares: &Shares, cell: &str) -> Result<Arc<Asset>, String> {
    let wanted = cell.trim().to_lowercase();
    let stem = |name: &str| {
        name.rsplit_once('.')
            .map_or(name, |(stem, _)| stem)
            .to_owned()
    };
    let allowed = doc.assets.iter().map(|a| (a.0.id, &a.0));
    let allowed = allowed.chain(shares.pictures().iter().map(|(id, a)| (*id, a)));
    let named = |exact: bool| {
        allowed.clone().find(|(id, a)| {
            let name = a.name.to_lowercase();
            if exact {
                name == wanted || id.to_string() == wanted
            } else {
                stem(&name) == wanted
            }
        })
    };
    named(true)
        .or_else(|| named(false))
        .map(|(_, a)| a.clone())
        .ok_or_else(|| format!("there is no picture called {cell:?} among `pictures`"))
}

/// A pin on a busy spot can have many layers under it; the top few say enough.
const MAX_UNDER: usize = 6;

fn comment_infos(editor: &mut Editor) -> Vec<CommentInfo> {
    let comments = editor.doc.comments.clone();
    comments
        .into_iter()
        .map(|c| {
            let mut on = editor.layers_under(c.format, c.x, c.y);
            on.truncate(MAX_UNDER);
            CommentInfo {
                id: c.id,
                format: c.format,
                x: c.x,
                y: c.y,
                text: c.text,
                done: c.done,
                on,
            }
        })
        .collect()
}

impl DesignHost for EditorHost<'_> {
    fn design_read(&mut self) {
        let (_, resets) = self.history.position(self.editor);
        *self.read = Some(LastRead {
            generation: self.editor.generation,
            resets,
        });
    }

    fn same_design(&mut self) -> Result<(), HostError> {
        match self.read {
            Some(read) if read.generation != self.editor.generation => {
                Err(HostError::Rejected(OTHER_DESIGN.into()))
            }
            _ => Ok(()),
        }
    }

    fn snapshot(&mut self) -> Snapshot {
        self.history.sync(self.editor);
        let editor = &mut *self.editor;
        let comments = comment_infos(editor);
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
                slides: Some(f.slides()).filter(|&n| n > 1),
            })
            .collect();
        let mut problems = checks::text_problems(&editor.doc, &mut editor.text);
        let mut layers = Vec::with_capacity(editor.doc.layers.len());
        // Charts already told about.
        let mut charted = std::collections::HashSet::new();
        let mut stacked = std::collections::HashSet::new();
        let mut looked = std::collections::HashSet::new();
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
                weight: s.weight,
                width: s.stretch,
                italic: s.italic,
                underline: s.underline,
                strikethrough: s.strikethrough,
                align: align_out(s.align),
                valign: valign_out(s.valign),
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
                        rotation: p.rotation,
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
                            weight: o.weight,
                            width: o.stretch,
                            italic: o.italic,
                            underline: o.underline,
                            strikethrough: o.strikethrough,
                            align: o.align.map(align_out),
                            valign: o.valign.map(valign_out),
                            line_height: o.line_height,
                        },
                        text_override: o.text.clone(),
                        problems: listed(problems.remove(&(layer.id, f.id)).unwrap_or_default()),
                    })
                })
                .collect();
            layers.push(LayerInfo {
                id: layer.id,
                name: layer.name.clone(),
                kind,
                locked: layer.locked,
                label: layer.label.and_then(|label| {
                    let written = serde_json::to_value(label).ok()?;
                    written.as_str().map(str::to_string)
                }),
                style,
                placements,
                groups: editor
                    .doc
                    .group_chain(layer.group)
                    .into_iter()
                    .filter_map(|id| editor.doc.group(id))
                    .map(|g| GroupInfo {
                        id: g.id,
                        name: g.name.clone(),
                        chart: g
                            .chart
                            .as_ref()
                            .filter(|_| charted.insert(g.id))
                            .and_then(|c| serde_json::to_value(&c.chart).ok()),
                        table: g
                            .table
                            .as_ref()
                            .filter(|_| charted.insert(g.id))
                            .and_then(|_| editor.doc.table(g.id))
                            .and_then(|t| serde_json::to_value(&t).ok()),
                        auto_layout: g
                            .auto
                            .as_ref()
                            .filter(|_| stacked.insert(g.id))
                            .and_then(|a| serde_json::to_value(a).ok()),
                        look: (!g.look.is_plain() || !g.own_look.is_empty())
                            .then(|| looked.insert(g.id))
                            .filter(|first| *first)
                            .and_then(|_| {
                                Some(json!({
                                    "opacity": g.look.opacity,
                                    "blend": serde_json::to_value(g.look.blend).ok()?,
                                    "formats": serde_json::to_value(&g.own_look).ok()?,
                                }))
                            }),
                    })
                    .collect(),
                picture: layer
                    .shared
                    .asset
                    .filter(|_| layer.kind == LayerKind::Image),
                qr: Some(layer.shared.qr.clone()).filter(|q| !q.is_empty()),
            });
        }
        let picture = |id: u64, asset: &Asset, source| PictureInfo {
            id,
            name: asset.name.clone(),
            width: asset.width(),
            height: asset.height(),
            source,
        };
        let pictures: Vec<_> = editor
            .doc
            .assets
            .iter()
            .map(|a| picture(a.0.id, &a.0, PictureSource::Design))
            .chain(
                self.shares
                    .pictures()
                    .iter()
                    .map(|(id, a)| picture(*id, a, PictureSource::SharedByPerson)),
            )
            .collect();
        // Only worth telling when there is a picture to give one to.
        let looks = if pictures.is_empty() {
            Vec::new()
        } else {
            editor.looks.names().map(str::to_owned).collect()
        };
        let guides = editor
            .doc
            .guides
            .iter()
            .map(|g| GuideInfo {
                id: g.id,
                vertical: g.vertical,
                positions: editor
                    .doc
                    .formats
                    .iter()
                    .filter(|f| g.format.is_none_or(|only| only == f.id))
                    .map(|f| GuidePosition {
                        format: f.id,
                        at: g.position(f.size()),
                    })
                    .collect(),
            })
            .collect();
        let grid = editor.doc.grid.map(|g| GridInfo {
            columns: g.columns,
            rows: g.rows,
            gutter: g.gutter,
            margin: g.margin,
        });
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
            pictures,
            looks,
            guides,
            grid,
            swatches: (editor.doc.swatches.iter())
                .map(|s| SwatchInfo {
                    id: s.id,
                    name: s.name.clone(),
                    color: Color(s.color),
                })
                .collect(),
            text_styles: (editor.doc.text_styles.iter())
                .map(|s| TextStyleInfo {
                    id: s.id,
                    name: s.name.clone(),
                    font_family: s.font_family.clone(),
                    font_size: s.font_size,
                    bold: s.bold,
                    color: Color(s.color),
                })
                .collect(),
            symbols: (editor.doc.symbols.iter())
                .map(|s| {
                    let mut instances = std::collections::BTreeMap::<u64, Vec<_>>::new();
                    for layer in &editor.doc.layers {
                        if let Some(link) = layer.link.filter(|k| k.symbol == s.id) {
                            instances.entry(link.instance).or_default().push(layer.id);
                        }
                    }
                    SymbolInfo {
                        id: s.id,
                        name: s.name.clone(),
                        instances: instances.into_values().collect(),
                        variants: s.variants.iter().map(|v| v.name.clone()).collect(),
                    }
                })
                .collect(),
            brand_notes: self.brand_notes.map(str::to_owned),
            brand_kit: self.brand_kit(),
            comments,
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
        encode(&pixmap)
    }

    fn render_slide(
        &mut self,
        format: FormatId,
        slide: u32,
        max_side: u32,
    ) -> Result<Rendered, HostError> {
        let gone = || HostError::Rejected(format!("there is no format {format}"));
        let size = self.editor.doc.format(format).ok_or_else(gone)?;
        let (slides, height) = (size.slides(), size.height);
        if slide >= slides {
            let last = slides - 1;
            return Err(HostError::Rejected(format!(
                "that format has slides 0 to {last}"
            )));
        }
        let width = size.width / slides;
        let factor = (max_side as f32 / width.max(height).max(1) as f32).min(1.0);
        let scaled = |side: u32| (side as f32 * factor).round().max(1.0) as u32;
        let mut pixmap = tiny_skia::Pixmap::new(scaled(width), scaled(height))
            .ok_or_else(|| HostError::Rejected("the format is too large to draw".into()))?;
        let view = tiny_skia::Transform::from_scale(factor, factor)
            .pre_translate(-((slide * width) as f32), 0.0);
        render(
            &self.editor.doc,
            format,
            &mut self.editor.text,
            &mut pixmap.as_mut(),
            view,
        );
        encode(&pixmap)
    }

    fn apply(&mut self, commands: &[EditCommand], label: &str) -> Result<ApplyReport, HostError> {
        self.history.sync(self.editor);
        let looks = self.editor.looks.clone();
        let mut batch = Batch {
            shares: self.shares,
            looks: &looks,
            size: Size::of(&self.editor.doc),
            doc: self.editor.doc.clone(),
            active: self.editor.active,
            commands: Vec::new(),
            report: ApplyReport::default(),
        };
        // Commands run on a copy first, so even a fault in one leaves the design alone.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            commands
                .iter()
                .enumerate()
                .try_for_each(|(index, command)| {
                    // A command that finds nothing to work on succeeds without a word.
                    let was = match command {
                        EditCommand::App { command, .. } => {
                            let name = command["command"].as_str().unwrap_or_default().to_owned();
                            Some((name, batch.doc.clone()))
                        }
                        _ => None,
                    };
                    batch.add(command)?;
                    if let Some((name, was)) = was
                        && was == batch.doc
                    {
                        batch.note(format!(
                            "Command {index}, {name}, changed nothing: check its names, colours \
                         and ids against get_design."
                        ));
                    }
                    Ok::<(), String>(())
                })?;
            guard::check_result(&self.editor.doc, &batch.doc)
        }))
        .unwrap_or_else(|_| Err("Kinwell Design could not carry that out.".into()))
        .map_err(HostError::Rejected)?;
        let before = checks::text_problems(&self.editor.doc, &mut self.editor.text);
        let was = only_words(&batch.commands).then(|| self.editor.doc.clone());
        // A step that changed nothing would only make undo seem broken.
        let changed = !batch.commands.is_empty() && batch.doc != self.editor.doc;
        if !changed {
            batch.note("Nothing in the design changed, so there is nothing to undo.".into());
        }
        let missing = missing_fonts(&self.editor.doc, &batch.doc, self.editor.text.families());
        for name in missing {
            batch.note(format!(
                "The font \"{name}\" is not on this computer, so its text is drawn in another. \
                 Bundled with the app: Inter, Poppins, Anton, DM Serif Display."
            ));
        }
        // The copy already holds the result. Running the commands again on the
        // design would double the wait on a large one.
        if changed {
            self.editor.replace_in_one_step(batch.doc);
        }
        // Rewriting, a translation say, leaves the arranging to the app.
        if let Some(was) = was {
            self.editor.amend(|doc, text| {
                tandem_core::makeroom::make_room(&was, doc, text);
            });
        }
        let after = checks::text_problems(&self.editor.doc, &mut self.editor.text);
        note_new_problems(&mut batch.report, &self.editor.doc, &before, after);
        if self
            .read
            .is_some_and(|read| read.resets != self.history.resets)
        {
            batch.report.notes.push(CHANGED_BY_HAND.into());
        }
        if changed {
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
        self.editor.say(trf!("Undone: {label}", label));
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
        self.editor.say(trf!("Redone: {label}", label));
        self.history.undo.push(label);
        self.history.revision = self.editor.revision;
        Ok(())
    }

    fn app_commands(&mut self) -> Option<serde_json::Value> {
        let doc = &self.editor.doc;
        // The format the design was made in has no choices.
        let choices: Vec<_> = doc
            .formats
            .iter()
            .filter_map(|f| {
                let options = doc.layout_options(f.id);
                (!options.is_empty()).then(|| {
                    json!({
                        "format": f.id,
                        "name": f.name,
                        "now": f.arrangement,
                        "choices": options,
                    })
                })
            })
            .collect();
        Some(json!({
            "how": "Send as edit_design's operation {\"op\": \"app\", \"format\": id, \
                    \"scope\": \"all\" or \"one\", \"command\": ...}. Colours are [r, g, b, a] or \"#RRGGBB\". \
                    add_image, replace_image and paste are not sent this way.",
            "command": tandem_core::command::schema(),
            "export_settings": schemars::schema_for!(ExportOptions).to_value(),
            "photo_filters": photo::filter_tools(),
            "photo_filter_data": photo::data_settings(),
            "layout_choices": {
                "how": "Command {\"command\": \"arrange_format\", \"id\": format, \"option\": \
                        choice} lays that format out again. Render it to compare.",
                "formats": choices,
            },
            "layer_effects": {
                "how": "Command {\"command\": \"set\", \"id\": layer, \"value\": {\"effects\": \
                        [...]}}. The list replaces the layer's effects, which get_layer shows. \
                        A field left out takes the value shown here.",
                "types": effect_defaults(),
            },
        }))
    }

    fn layer_details(&mut self, layer: LayerId) -> Result<serde_json::Value, HostError> {
        let doc = &self.editor.doc;
        let found = doc
            .layer(layer)
            .ok_or_else(|| HostError::Rejected(format!("there is no layer {layer}")))?;
        let shape = |path: &tandem_core::vector_tools::Path| match guard::points(path) {
            n if n > MAX_LISTED_POINTS => json!(format!("{n} points, too many to list")),
            _ => json!(path),
        };
        let mut shared = json!(found.shared);
        if let Some(outline) = &found.shared.outline {
            shared["outline"] = shape(outline);
        }
        let formats: Vec<_> = found
            .placements
            .iter()
            .map(|(&format, p)| {
                let mut overrides = json!(p.overrides);
                if let Some(outline) = &p.overrides.outline {
                    overrides["outline"] = json!(outline.as_ref().map(shape));
                }
                let mut entry = json!({
                    "format": format,
                    "rect": p.rect,
                    "scale": p.scale,
                    "rotation": p.rotation,
                    "custom_position": p.custom,
                    "overrides": overrides,
                });
                if found.kind == LayerKind::Path
                    && let Some(path) = doc.outline_in(layer, format)
                {
                    entry["outline_in_pixels"] = shape(&path);
                }
                entry
            })
            .collect();
        Ok(json!({
            "id": layer,
            "name": found.name,
            "kind": found.kind.label(),
            "locked": found.locked,
            "label": found.label,
            "note": "shared lengths are design units and shared.outline is relative to the box \
                     (0 to 1). set_outline takes pixels, as in outline_in_pixels.",
            "shared": shared,
            "formats": formats,
        }))
    }

    fn picture(&mut self, picture: u64, max_side: u32) -> Result<Rendered, HostError> {
        let asset = self
            .editor
            .doc
            .asset(picture)
            .or_else(|| self.shares.picture(picture))
            .ok_or_else(|| HostError::Rejected(format!("there is no picture {picture}")))?;
        let source = asset.full();
        let side = source.width().max(source.height()).max(1);
        let factor = (max_side as f32 / side as f32).min(1.0);
        let size = |v: u32| ((v as f32 * factor).round() as u32).max(1);
        let mut small = tiny_skia::Pixmap::new(size(source.width()), size(source.height()))
            .ok_or_else(|| HostError::Rejected("the picture cannot be drawn".into()))?;
        let paint = tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        };
        let scale = tiny_skia::Transform::from_scale(factor, factor);
        small.draw_pixmap(0, 0, (*source).as_ref(), &paint, scale, None);
        encode(&small)
    }

    fn export(
        &mut self,
        formats: &[FormatId],
        settings: Option<&serde_json::Value>,
    ) -> Result<Exported, HostError> {
        let job = self.export_job(formats, settings)?;
        let folder = new_folder(&job.parent, &format!("{} AI export", job.stem))
            .map_err(HostError::Rejected)?;
        let exported = export_for_ai(job.doc, &job.stem, &job.options, folder.clone());
        let exported = exported.map_err(|error| {
            // Nothing went into the folder that was just made.
            let _ = std::fs::remove_dir(&folder);
            HostError::Rejected(error)
        })?;
        Ok(self.exported(&folder, exported.files, exported.notes))
    }

    fn make_versions(&mut self, asked: &Versions) -> Result<Exported, HostError> {
        let table = table_of(asked).map_err(HostError::Rejected)?;
        let job = self.export_job(&asked.formats, asked.settings.as_ref())?;
        let plan = merge::plan(&job.doc, &table);
        if plan.used.is_empty() {
            return Err(HostError::Rejected(
                "nothing in the design takes these columns: write {{column}} in a text, or give \
                 a layer the column's name"
                    .into(),
            ));
        }
        let folder = new_folder(&job.parent, &format!("{} AI versions", job.stem))
            .map_err(HostError::Rejected)?;
        let (doc, shares) = (&self.editor.doc, self.shares);
        let mut pictures = |cell: &str| picture_named(doc, shares, cell);
        let shrink = asked.shrink.unwrap_or(true);
        let made = versions_for_ai(
            &job.doc,
            &table,
            job.options,
            &job.stem,
            &folder,
            shrink,
            &mut pictures,
        );
        let made = made.map_err(|error| {
            let _ = std::fs::remove_dir(&folder);
            HostError::Rejected(error)
        })?;
        let mut notes = made.problems;
        for (columns, what) in [
            (&plan.unused, "Columns that filled nothing"),
            (&plan.missing, "Written as {{name}} with no column"),
        ] {
            if !columns.is_empty() {
                notes.push(format!("{what}: {}.", columns.join(", ")));
            }
        }
        let files = (made.files.iter())
            .map(|f| {
                let inside = f.strip_prefix(&folder).unwrap_or(f);
                inside.to_string_lossy().replace('\\', "/")
            })
            .collect();
        Ok(self.exported(&folder, files, notes))
    }

    fn templates(&mut self) -> Result<Vec<TemplateInfo>, HostError> {
        let library = self
            .templates
            .get_or_insert_with(|| Library::in_language(tandem_i18n::current().code()));
        Ok(library
            .list()
            .map(|info| TemplateInfo {
                name: info.slug.into(),
                title: info.title.into(),
                about: info.about.into(),
                slides: (info.slides > 1).then_some(info.slides),
            })
            .collect())
    }

    fn start_from_template(&mut self, template: &str, label: &str) -> Result<(), HostError> {
        self.history.sync(self.editor);
        if !self.editor.doc.layers.is_empty() {
            return Err(HostError::Rejected(
                "the design already has layers; ask the person to start a new one first".into(),
            ));
        }
        let library = self
            .templates
            .get_or_insert_with(|| Library::in_language(tandem_i18n::current().code()));
        let mut doc = library
            .document(template)
            .ok_or_else(|| HostError::Rejected(format!("there is no template {template:?}")))?;
        doc.brand = self.editor.doc.brand.clone();
        self.editor.replace_in_one_step(doc);
        self.editor.say(label);
        *self.fit = true;
        self.history.undo.push(label.to_string());
        self.history.redo.clear();
        self.history.revision = self.editor.revision;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use ai_bridge::commands::{NewLayerKind, Scope as S};
    use tandem_core::TextEngine;

    use super::*;
    use tandem_core::raster_tools::Framing;

    fn editor() -> Editor {
        Editor::new(Document::new_social(), TextEngine::bundled_only())
    }

    /// The parts of a host that most tests leave empty.
    #[derive(Default)]
    struct Rest {
        shares: Shares,
        templates: Option<Library>,
        read: Option<LastRead>,
        kept: Option<PathBuf>,
        fit: bool,
    }

    impl Rest {
        fn host<'a>(
            &'a mut self,
            editor: &'a mut Editor,
            history: &'a mut AiHistory,
        ) -> EditorHost<'a> {
            EditorHost {
                editor,
                history,
                read: &mut self.read,
                shares: &self.shares,
                templates: &mut self.templates,
                brand_notes: None,
                kept: self.kept.as_deref(),
                fit: &mut self.fit,
            }
        }
    }

    #[test]
    fn a_large_crowded_design_stays_readable() {
        let mut editor = editor();
        let (mut history, mut rest) = Default::default();
        let mut host = Rest::host(&mut rest, &mut editor, &mut history);
        let format = host.snapshot().formats[0].id;
        let many: Vec<_> = (0..20).map(|_| headline(format)).collect();
        host.apply(&many, "AI: many").unwrap();

        // One step, even though it is one change of the design.
        assert_eq!(host.editor.doc.layers.len(), 20);
        let snapshot = host.snapshot();
        let problems = &snapshot.layers[0].placements[0].problems;
        assert_eq!(problems.len(), MAX_PROBLEMS_LISTED + 1, "{problems:?}");
        assert!(problems.last().unwrap().contains("more problems"));

        let json = serde_json::to_value(&snapshot.layers[0]).unwrap();
        assert_eq!(json["style"]["font_size"], 100.0);
        assert!(json["style"].get("stroke_width").is_none(), "{json}");
        assert!(json["placements"][0].get("custom_geometry").is_none());
        let read: LayerInfo = serde_json::from_value(json).unwrap();
        assert_eq!(read.style, snapshot.layers[0].style);

        host.undo().unwrap();
        assert!(host.editor.doc.layers.is_empty());
    }

    #[test]
    fn an_assistant_must_read_again_after_another_design_is_opened() {
        let mut editor = editor();
        let (mut history, mut rest) = Default::default();
        let mut host = Rest::host(&mut rest, &mut editor, &mut history);
        // Nothing read yet: nothing to be stale.
        host.same_design().unwrap();
        host.design_read();
        let format = host.snapshot().formats[0].id;
        host.apply(&[headline(format)], "AI: headline").unwrap();
        host.same_design().unwrap();

        host.editor.replace_document(Document::new_social(), None);
        // As the app does on a new design.
        *host.history = AiHistory::default();
        let refused = host.same_design().unwrap_err().to_string();
        assert!(refused.contains("Call get_design again"), "{refused}");
        host.design_read();
        host.same_design().unwrap();
    }

    #[test]
    fn an_assistant_is_told_of_changes_made_by_hand() {
        let mut editor = editor();
        let (mut history, mut rest) = Default::default();
        let mut host = Rest::host(&mut rest, &mut editor, &mut history);
        host.design_read();
        let format = host.snapshot().formats[0].id;
        let told = |report: &ApplyReport| report.notes.iter().any(|n| n == CHANGED_BY_HAND);
        let report = host.apply(&[headline(format)], "AI: headline").unwrap();
        assert!(!told(&report));

        host.editor.undo();
        let report = host.apply(&[headline(format)], "AI: again").unwrap();
        assert!(told(&report), "{:?}", report.notes);

        host.design_read();
        let report = host.apply(&[headline(format)], "AI: more").unwrap();
        assert!(!told(&report), "{:?}", report.notes);
    }

    #[test]
    fn a_carousel_can_be_seen_slide_by_slide() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        let feed = editor.doc.formats[0].id;
        let mut host = rest.host(&mut editor, &mut history);
        assert_eq!(host.snapshot().formats[0].slides, None);
        let add = EditCommand::App {
            format: feed,
            scope: S::One,
            command: json!({"command": "add_slide"}),
        };
        host.apply(std::slice::from_ref(&add), "AI: slide").unwrap();
        assert_eq!(host.snapshot().formats[0].slides, Some(2));

        let whole = host.render(feed, 1024).unwrap();
        let slide = host.render_slide(feed, 1, 1024).unwrap();
        assert_eq!((whole.width, whole.height), (1024, 640));
        assert_eq!((slide.width, slide.height), (819, 1024));
        assert!(host.render_slide(feed, 2, 1024).is_err());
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
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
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
    fn the_snapshot_lists_guides_and_the_grid() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        editor.run_step([
            Command::AddGuide {
                vertical: true,
                at: 100.0,
            },
            Command::SetGrid {
                grid: Some(Default::default()),
            },
        ]);
        let mut rest = Rest::default();
        let snapshot = rest.host(&mut editor, &mut history).snapshot();
        let guide = &snapshot.guides[0];
        assert_eq!(guide.positions.len(), 2);
        assert_eq!(
            guide.positions[0],
            GuidePosition {
                format: feed,
                at: 100.0
            }
        );
        assert_eq!(snapshot.grid.unwrap().columns, 6);
    }

    #[test]
    fn a_change_by_the_person_stops_the_ai_from_undoing() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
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
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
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
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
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

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut pixmap = tiny_skia::Pixmap::new(width, height).unwrap();
        pixmap.fill(tiny_skia::Color::from_rgba8(200, 40, 40, 255));
        pixmap.encode_png().unwrap()
    }

    fn adjust(
        layer: LayerId,
        scope: S,
        format: Option<FormatId>,
        photo: PhotoPatch,
    ) -> EditCommand {
        EditCommand::AdjustPhoto {
            layer,
            scope,
            format,
            photo,
        }
    }

    #[test]
    fn the_ai_edits_photos_with_the_same_edits_as_the_sliders() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let (feed, story) = (editor.doc.formats[0].id, editor.doc.formats[1].id);
        let id = editor.add_image("photo.png", png(40, 20), None).unwrap();
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
        let mut change = |editor_scope, format, photo| {
            host.apply(&[adjust(id, editor_scope, format, photo)], "AI: photo")
                .unwrap();
        };
        let brighter = PhotoPatch {
            brightness: Some(20.0),
            black_and_white: Some(true),
            ..PhotoPatch::default()
        };
        change(S::All, None, brighter.clone());
        // Contrast shares its step with brightness, and black and white is not doubled.
        change(
            S::All,
            None,
            PhotoPatch {
                contrast: Some(10.0),
                black_and_white: Some(true),
                ..PhotoPatch::default()
            },
        );
        change(
            S::One,
            Some(story),
            PhotoPatch {
                saturation: Some(-50.0),
                crop: Some([0.5, 0.0, 0.5, 1.0]),
                straighten: Some(3.0),
                ..PhotoPatch::default()
            },
        );
        let layer = editor.doc.layer(id).unwrap();
        let steps = |f| layer.props(f).edits.steps.len();
        assert_eq!((steps(feed), steps(story)), (2, 3));
        let sliders = serde_json::to_string(&layer.props(feed).edits).unwrap();
        assert!(
            sliders.contains("\"brightness\":20.0,\"contrast\":10.0"),
            "{sliders}"
        );
        assert_eq!(layer.props(story).framing.angle, 3.0);
        assert_eq!(layer.props(story).framing.crop.unwrap().x, 20.0);
        assert_eq!(layer.props(feed).framing, Framing::default());

        let mut host = rest.host(&mut editor, &mut history);
        let reset = PhotoPatch {
            reset: true,
            ..PhotoPatch::default()
        };
        host.apply(&[adjust(id, S::All, None, reset)], "AI: reset")
            .unwrap();
        assert!(editor.doc.layer(id).unwrap().props(feed).edits.is_empty());
    }

    #[test]
    fn one_undo_takes_back_everything_a_request_changed() {
        use super::super::review::{Baseline, Review};
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let mut rest = Rest::default();
        let from = Baseline::take(&editor, &mut history);
        let mut host = rest.host(&mut editor, &mut history);
        let id = host
            .apply(&[headline(feed)], "AI: add")
            .unwrap()
            .created_layers[0];
        host.apply(&[fill(id, S::All, None, "#336699")], "AI: colour")
            .unwrap();
        let review = Review::new(&mut editor, &mut history, &from).unwrap();
        assert!(review.is_current(&editor));
        review.undo(&mut editor, &mut history);
        assert!(editor.doc.layers.is_empty());
        // The assistant can still bring its steps back.
        let mut host = rest.host(&mut editor, &mut history);
        host.redo().unwrap();
        assert_eq!(editor.doc.layers.len(), 1);

        // Nothing to review when nothing changed, or when the person joined in.
        let from = Baseline::take(&editor, &mut history);
        assert!(Review::new(&mut editor, &mut history, &from).is_none());
        let from = Baseline::take(&editor, &mut history);
        let mut host = rest.host(&mut editor, &mut history);
        host.apply(&[headline(feed)], "AI: add").unwrap();
        editor.undo();
        assert!(Review::new(&mut editor, &mut history, &from).is_none());
    }

    #[test]
    fn a_connected_assistants_changes_add_up_until_the_person_edits() {
        use super::super::review::{Baseline, Review};
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let mut rest = Rest::default();
        let from = Baseline::take(&editor, &mut history);
        assert!(from.holds(&editor, &mut history));
        assert!(!from.changed(&editor, &mut history));
        for label in ["AI: one", "AI: two"] {
            let mut host = rest.host(&mut editor, &mut history);
            host.apply(&[headline(feed)], label).unwrap();
        }
        assert!(from.changed(&editor, &mut history));
        let review = Review::new(&mut editor, &mut history, &from).unwrap();
        review.undo(&mut editor, &mut history);
        assert!(editor.doc.layers.is_empty());
        // Nothing left to show, and the next change counts from the same start.
        assert!(from.holds(&editor, &mut history));
        assert!(!from.changed(&editor, &mut history));
        let mut host = rest.host(&mut editor, &mut history);
        host.apply(&[headline(feed)], "AI: three").unwrap();
        assert!(from.changed(&editor, &mut history));

        editor.run_step([Command::SetBrand {
            brand: Some("Acme".into()),
        }]);
        assert!(!from.holds(&editor, &mut history));
        assert!(Review::new(&mut editor, &mut history, &from).is_none());
    }

    #[test]
    fn qr_codes_auto_layout_and_layout_choices_are_told_and_can_be_used() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        let feed = editor.doc.formats[0].id;
        let story = editor.doc.formats[1].id;
        let mut host = rest.host(&mut editor, &mut history);
        let app = |command: serde_json::Value| EditCommand::App {
            format: feed,
            scope: S::All,
            command,
        };
        let created = host
            .apply(
                &[
                    headline(feed),
                    app(json!({"command": "add_qr", "text": "https://example.com",
                               "rect": {"x": 390.0, "y": 800.0, "w": 300.0, "h": 300.0}})),
                ],
                "AI: add",
            )
            .unwrap()
            .created_layers;
        let group = app(json!({"command": "group", "ids": created}));
        let grouped = host.apply(&[group], "AI: group").unwrap().notes;
        let group: u64 = grouped
            .iter()
            .find_map(|n| {
                n.strip_prefix("Made group ")?
                    .strip_suffix('.')?
                    .parse()
                    .ok()
            })
            .unwrap();
        let stack = app(json!({"command": "set_auto_layout", "group": group,
                               "layout": {"direction": "column", "gap": 24.0}}));
        host.apply(&[stack], "AI: stack").unwrap();

        let snapshot = host.snapshot();
        let codes: Vec<_> = (snapshot.layers.iter())
            .filter_map(|l| l.qr.as_deref())
            .collect();
        assert_eq!(codes, ["https://example.com"]);
        let stacks: Vec<_> = (snapshot.layers.iter())
            .flat_map(|l| &l.groups)
            .filter_map(|g| g.auto_layout.as_ref())
            .collect();
        assert_eq!(stacks.len(), 1, "given once per group");
        assert_eq!(stacks[0]["stack"]["direction"], "column");

        // Feed is where the layers were made, so only other formats have choices.
        let choices = host.app_commands().unwrap()["layout_choices"]["formats"].clone();
        let listed = choices.as_array().unwrap();
        assert!(listed.iter().all(|c| c["format"] != feed), "{choices}");
        let other = listed.iter().find(|c| c["format"] == story).unwrap();
        for choice in other["choices"].as_array().unwrap() {
            let arrange = app(json!({"command": "arrange_format", "id": story, "option": choice}));
            host.apply(&[arrange], "AI: arrange").unwrap();
            let now = host.app_commands().unwrap()["layout_choices"]["formats"].clone();
            let now = now
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["format"] == story);
            assert_eq!(&now.unwrap()["now"], choice);
        }
    }

    #[test]
    fn a_look_goes_on_by_name_and_takes_the_place_of_the_earlier_one() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let id = editor.add_image("photo.png", png(8, 8), None).unwrap();
        let mut rest = Rest::default();
        let listed = rest.host(&mut editor, &mut history).snapshot().looks;
        assert!(listed.iter().any(|l| l == "Faded film"), "{listed:?}");
        let look = |name: &str| PhotoPatch {
            look: Some(name.into()),
            ..PhotoPatch::default()
        };
        let apply = |editor: &mut Editor, history: &mut AiHistory, patch| {
            let mut rest = Rest::default();
            rest.host(editor, history)
                .apply(&[adjust(id, S::All, None, patch)], "AI: look")
                .map(|_| {
                    serde_json::to_string(&editor.doc.layer(id).unwrap().props(feed).edits).unwrap()
                })
        };
        // A blur is not part of any look, so it stays through both.
        let blurred = PhotoPatch {
            blur: Some(4.0),
            ..PhotoPatch::default()
        };
        apply(&mut editor, &mut history, blurred).unwrap();
        let film = apply(&mut editor, &mut history, look("faded FILM")).unwrap();
        assert!(
            film.contains("curves") && film.contains("add_noise"),
            "{film}"
        );
        // The next look replaces it, and a value given with it goes on top.
        let mut cool = look("Cool");
        cool.brightness = Some(12.0);
        let cool = apply(&mut editor, &mut history, cool).unwrap();
        assert!(!cool.contains("add_noise"), "{cool}");
        assert!(cool.contains("gaussian_blur"), "{cool}");
        assert!(cool.contains("\"brightness\":12.0"), "{cool}");
        assert!(cool.contains("\"contrast\":8.0"), "{cool}");
        // Starting over keeps only the look.
        let mut fresh = look("Warm");
        fresh.reset = true;
        let warm = apply(&mut editor, &mut history, fresh).unwrap();
        assert!(!warm.contains("gaussian_blur"), "{warm}");
        assert!(warm.contains("temperature"), "{warm}");
        assert!(apply(&mut editor, &mut history, look("Sparkle")).is_err());
    }

    #[test]
    fn every_setting_the_list_only_calls_data_is_described() {
        use tandem_core::raster_tools::Kind;
        let described = photo::data_settings();
        for tool in photo::filter_tools() {
            if tool.params.iter().any(|p| matches!(p.kind, Kind::Data)) {
                assert!(described.get(tool.id).is_some(), "{}", tool.id);
            }
        }
    }

    #[test]
    fn a_version_is_made_for_each_row_and_only_from_allowed_pictures() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        editor.add_image("Photo.png", png(8, 8), None).unwrap();
        let mut rest = Rest::default();
        let out = std::env::temp_dir().join(format!("kinwell-versions-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        // A real file the AI names by its path, which must not be read.
        let outside = out.join("outside.png");
        std::fs::write(&outside, png(8, 8)).unwrap();
        rest.shares.add_picture("Ana.png", png(4, 4)).unwrap();
        let mut host = rest.host(&mut editor, &mut history);
        let mut greeting = headline(feed);
        if let EditCommand::AddLayer { text, .. } = &mut greeting {
            *text = Some("Meet {{name}}".into());
        }
        host.apply(&[greeting], "AI: add").unwrap();
        let before = host.editor.doc.clone();
        let asked = |columns: &[&str], rows: &[&[&str]]| Versions {
            columns: columns.iter().map(|c| c.to_string()).collect(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|c| c.to_string()).collect())
                .collect(),
            formats: vec![feed],
            ..Versions::default()
        };
        let rows: &[&[&str]] = &[&["Ana", "ana"], &["Bruno", outside.to_str().unwrap()]];
        let named = asked(&["name", "Photo"], rows);
        assert!(host.make_versions(&named).is_err(), "no folder chosen yet");
        rest.shares.export_folder = Some(out.clone());
        let mut host = rest.host(&mut editor, &mut history);
        let made = host.make_versions(&named).unwrap();
        assert_eq!(made.files.len(), 2, "{:?}", made.files);
        assert!(made.files[0].ends_with(".png") && made.files[0].contains("Ana"));
        assert!(out.join(&made.files[1]).is_file(), "{:?}", made.files);
        let refused: Vec<_> = (made.notes.iter())
            .filter(|n| n.contains("no picture called"))
            .collect();
        assert_eq!(refused.len(), 1, "{:?}", made.notes);
        let same = host.editor.doc.layers == before.layers && host.editor.can_undo();
        assert!(same, "the design stays as it was");
        // Columns nothing takes, too many rows and ragged rows are turned down.
        assert!(host.make_versions(&asked(&["price"], &[&["1"]])).is_err());
        assert!(
            host.make_versions(&asked(&["name"], &[&["a", "b"]]))
                .is_err()
        );
        let many = vec![&["x"][..]; MAX_VERSIONS + 1];
        assert!(host.make_versions(&asked(&["name"], &many)).is_err());
        let _ = std::fs::remove_dir_all(&out);
    }

    #[test]
    fn any_filter_in_the_apps_list_can_be_set_and_removed() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let id = editor.add_image("photo.png", png(8, 8), None).unwrap();
        let mut rest = Rest::default();
        let filters = |value: serde_json::Value| PhotoPatch {
            filters: serde_json::from_value(value).unwrap(),
            ..PhotoPatch::default()
        };
        let apply = |rest: &mut Rest, editor: &mut Editor, history: &mut AiHistory, patch| {
            rest.host(editor, history)
                .apply(&[adjust(id, S::All, None, patch)], "AI: filter")
                .map(|_| serde_json::to_string(&editor.doc.layer(id).unwrap().props(feed).edits))
        };
        let mut run = |patch| apply(&mut rest, &mut editor, &mut history, patch);

        let listed = photo::filter_tools();
        for tool in &listed {
            let given = match tool.id {
                "gradient_map" => json!({ "stops": [[0.0, [0, 0, 0]], [1.0, [255, 0, 0]]] }),
                _ => json!({}),
            };
            let on = filters(json!({ (tool.id): given }));
            assert!(run(on).is_ok(), "{}", tool.id);
            run(filters(json!({ (tool.id): null }))).unwrap().unwrap();
        }
        assert!(listed.iter().any(|t| t.id == "pixelate"));
        assert!(!listed.iter().any(|t| t.id == "color_lookup"));
        // Structured settings, each as `data_settings` describes them.
        let duotone = run(filters(json!({
            "gradient_map": {"stops": [[0.0, [20, 30, 80]], [1.0, [250, 220, 180]]]},
            "levels": {"rgb": {"in_black": 20.0}},
            "curves": {"rgb": [[0, 0], [128, 150], [255, 255]]},
            "color_balance": {"shadows": [-10, 0, 20]},
            "channel_mixer": {"red": [80, 20, 0, 0]},
            "black_and_white": {"tint": [120, 90, 60]},
            "hue_saturation": {"ranges": [[0,0,0], [0,0,0], [0,0,0], [0,0,0], [0,30,0], [0,0,0]]},
        })))
        .unwrap()
        .unwrap();
        for tool in [
            "gradient_map",
            "levels",
            "curves",
            "color_balance",
            "channel_mixer",
        ] {
            assert!(duotone.contains(tool), "{tool}: {duotone}");
        }
        // A setting that is not given stays, for structured ones too.
        let steps = run(filters(json!({"gradient_map": {"reverse": true}})))
            .unwrap()
            .unwrap();
        assert!(steps.contains("[20,30,80]"), "{steps}");
        assert!(steps.contains("\"reverse\":true"), "{steps}");
        run(filters(json!({
            "gradient_map": null, "levels": null, "curves": null,
            "color_balance": null, "channel_mixer": null, "black_and_white": null,
            "hue_saturation": null,
        })))
        .unwrap()
        .unwrap();
        // A gradient map that has no colours yet needs them.
        assert!(run(filters(json!({"gradient_map": {"reverse": true}}))).is_err());
        run(filters(json!({"motion_blur": {"angle": 30}})))
            .unwrap()
            .unwrap();
        let steps = run(filters(json!({"motion_blur": {"distance": 80}})))
            .unwrap()
            .unwrap();
        assert!(
            steps.contains("\"angle\":30.0,\"distance\":80.0"),
            "{steps}"
        );
        for wrong in [
            json!({"sparkle": {}}),
            json!({"motion_blur": {"distance": 1e9}}),
        ] {
            assert!(run(filters(wrong)).is_err());
        }
        let both = PhotoPatch {
            blur: Some(2.0),
            ..filters(json!({"gaussian_blur": {"radius": 3}}))
        };
        assert!(run(both).is_err());
    }

    fn app(format: FormatId, command: serde_json::Value) -> EditCommand {
        EditCommand::App {
            format,
            scope: S::All,
            command,
        }
    }

    #[test]
    fn gradients_and_path_shapes_go_through_the_apps_own_commands() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        let feed = editor.doc.formats[0].id;
        let mut host = rest.host(&mut editor, &mut history);
        let commands = host.app_commands().unwrap().to_string();
        for name in ["set_outline", "combine", "reshape", "fill_style"] {
            assert!(commands.contains(name), "{name}");
        }
        assert!(!commands.contains("add_image\""));
        // Newer features, and not the one that takes a picture from a file.
        for name in ["save_variant", "show_variant", "make_symbol"] {
            assert!(commands.contains(name), "{name}");
        }
        assert!(!commands.contains("update_picture"));

        let anchor = |x: f32, y: f32| json!({"pos": {"x": x, "y": y}, "kind": "Corner"});
        let triangle = |top: f32| {
            json!({"fill_rule": "NonZero", "subpaths": [{
                "closed": true,
                "anchors": [anchor(100.0, 400.0), anchor(300.0, top), anchor(500.0, 400.0)],
            }]})
        };
        let rect = json!({"x": 100, "y": 100, "w": 400, "h": 300});
        let path = host
            .apply(
                &[app(
                    feed,
                    json!({"command": "add_layer", "kind": "Rect", "rect": rect}),
                )],
                "AI: a",
            )
            .unwrap()
            .created_layers[0];
        let gradient = json!({"Gradient": {
            "kind": {"Linear": {"from": {"x": 0, "y": 0}, "to": {"x": 0, "y": 1}}},
            "spread": "Pad",
            "stops": [{"offset": 0, "color": [0, 0, 0, 255]},
                      {"offset": 1, "color": [255, 255, 255, 255]}],
        }});
        host.apply(
            &[
                app(feed, json!({"command": "convert_to_path", "id": path})),
                app(
                    feed,
                    json!({"command": "set_outline", "id": path, "path": triangle(100.0)}),
                ),
                app(
                    feed,
                    json!({"command": "set", "id": path, "value": {"fill_style": gradient}}),
                ),
            ],
            "AI: b",
        )
        .unwrap();
        let details = host.layer_details(path).unwrap();
        assert_eq!(details["kind"], "Path");
        assert_eq!(
            details["shared"]["fill_style"]["Gradient"]["stops"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let listed = &details["formats"][0]["outline_in_pixels"]["subpaths"][0]["anchors"];
        assert_eq!(listed.as_array().unwrap().len(), 3);
        assert!(host.render(feed, 200).is_ok());

        // Rotation arrived after the AI code; its command needed no work here.
        let turn = json!({"command": "set_rotation", "id": path, "degrees": 30});
        host.apply(&[app(feed, turn)], "AI: c").unwrap();
        let turned = host.snapshot();
        assert_eq!(turned.layer(path).unwrap().placements[0].rotation, 30.0);
    }

    #[test]
    fn the_ai_is_told_when_its_text_does_not_fit() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
        let report = host.apply(&[headline(feed)], "AI: add").unwrap();
        let id = report.created_layers[0];
        assert!(report.notes.is_empty(), "{:?}", report.notes);

        let too_low = EditCommand::SetGeometry {
            layer: id,
            format: feed,
            scope: S::One,
            x: None,
            y: Some(5000.0),
            width: Some(120.0),
            height: None,
        };
        let notes = host.apply(&[too_low], "AI: move").unwrap().notes.join("\n");
        assert!(
            notes.contains("\"Headline\" runs outside the format"),
            "{notes}"
        );
        assert!(notes.contains("word wider than its box"), "{notes}");

        // Said once: the same problem is not repeated by the next edit.
        let colour = fill(id, S::All, None, "#336699");
        assert!(
            host.apply(&[colour], "AI: colour")
                .unwrap()
                .notes
                .is_empty()
        );
        let snapshot = host.snapshot();
        let placed = &snapshot.layer(id).unwrap().placements;
        assert!(
            !placed
                .iter()
                .find(|p| p.format == feed)
                .unwrap()
                .problems
                .is_empty()
        );
        assert!(
            placed
                .iter()
                .any(|p| p.format != feed && p.problems.is_empty())
        );

        let second = host
            .apply(&[headline(feed), headline(feed)], "AI: more")
            .unwrap();
        assert!(
            second
                .notes
                .join("\n")
                .contains("overlaps the text \"Headline\"")
        );
    }

    #[test]
    fn the_ai_can_group_layers_and_sees_the_groups() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
        let ids = host
            .apply(&[headline(feed), headline(feed)], "AI: add")
            .unwrap()
            .created_layers;
        let group = json!({"command": "group", "ids": ids});
        let report = host.apply(&[app(feed, group)], "AI: group").unwrap();
        assert!(report.created_layers.is_empty());
        assert!(report.notes.iter().any(|n| n.starts_with("Made group")));
        let snapshot = host.snapshot();
        let of = |id| snapshot.layer(id).unwrap().groups.clone();
        assert_eq!(of(ids[0]).len(), 1);
        assert_eq!(of(ids[0]), of(ids[1]));

        let group = of(ids[0])[0].id;
        let fade = json!({"command": "set_group_look", "id": group, "opacity": 0.5,
            "blend": "Multiply"});
        host.apply(&[app(feed, fade)], "AI: fade").unwrap();
        let snapshot = host.snapshot();
        let groups = &snapshot.layer(ids[0]).unwrap().groups;
        let look = groups[0].look.clone().unwrap();
        assert_eq!(
            (&look["opacity"], &look["blend"]),
            (&json!(0.5), &json!("Multiply"))
        );
        // Said once, on one layer of the group.
        assert!(snapshot.layer(ids[1]).unwrap().groups[0].look.is_none());
    }

    #[test]
    fn the_ai_reads_the_numbers_of_a_chart_and_changes_them() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
        let data = json!([{"label": "Yes", "value": 7}, {"label": "No", "value": 3}]);
        let add = json!({
            "command": "add_chart",
            "chart": {"kind": "Pie", "data": data},
            "rect": {"x": 100, "y": 100, "w": 800, "h": 500},
        });
        let ids = host
            .apply(&[app(feed, add)], "AI: chart")
            .unwrap()
            .created_layers;
        let snapshot = host.snapshot();
        let group = |id| snapshot.layer(id).unwrap().groups[0].clone();
        let mut chart = group(ids[0]).chart.unwrap();
        assert_eq!(chart["data"][0]["value"], 7.0);
        assert!(group(ids[1]).chart.is_none());

        chart["data"][0]["value"] = json!(1);
        let edit = json!({"command": "edit_chart", "group": group(ids[0]).id, "chart": chart});
        host.apply(&[app(feed, edit)], "AI: numbers").unwrap();
        let snapshot = host.snapshot();
        let now = snapshot.layer(ids[0]).unwrap().groups[0].chart.clone();
        assert_eq!(now.unwrap()["data"][0]["value"], 1.0);
    }

    #[test]
    fn one_align_command_centres_a_layer_in_every_format() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let (feed, story) = (editor.doc.formats[0].id, editor.doc.formats[1].id);
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
        let id = host
            .apply(&[headline(feed)], "AI: add")
            .unwrap()
            .created_layers[0];
        let right = json!({"command": "align", "ids": [id], "horizontal": "right"});
        host.apply(&[app(story, right)], "AI: right").unwrap();
        let centre = json!({"command": "align", "ids": [id], "horizontal": "center"});
        host.apply(&[app(feed, centre)], "AI: centre").unwrap();
        for format in [feed, story] {
            let width = editor.doc.format(format).unwrap().size().0;
            let rect = editor.doc.layer(id).unwrap().placements[&format].rect;
            assert!((rect.center().0 - width / 2.0).abs() < 0.01);
        }
    }

    #[test]
    fn the_assistant_can_set_a_label_in_the_middle_of_its_box() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
        let feed = host.snapshot().formats[0].id;
        let mut label = headline(feed);
        if let EditCommand::AddLayer { height, style, .. } = &mut label {
            *height = 300.0;
            style.get_or_insert_default().valign = Some(AiValign::Middle);
        }
        host.apply(&[label], "AI: add").unwrap();
        let read = &host.snapshot().layers[0];
        assert_eq!(read.style.valign, AiValign::Middle);
        let placed = read.placements.iter().find(|p| p.format == feed).unwrap();
        assert_eq!((placed.y, placed.height), (500.0, 300.0));
    }

    #[test]
    fn the_assistant_reads_what_the_person_wrote_about_their_brand() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
        assert_eq!(host.snapshot().brand_notes, None);
        host.brand_notes = Some("Write in Portuguese.");
        assert_eq!(
            host.snapshot().brand_notes.as_deref(),
            Some("Write in Portuguese.")
        );
    }

    #[test]
    fn every_layer_effect_listed_for_the_assistant_can_be_set_and_read_back() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        let feed = editor.doc.formats[0].id;
        let mut host = rest.host(&mut editor, &mut history);
        let layer = host
            .apply(&[headline(feed)], "AI: a")
            .unwrap()
            .created_layers[0];
        let listed = host.app_commands().unwrap()["layer_effects"]["types"].clone();
        let set = json!({"command": "set", "id": layer, "value": {"effects": listed}});
        host.apply(&[app(feed, set)], "AI: effects").unwrap();
        let effects = host.layer_details(layer).unwrap()["shared"]["effects"].clone();
        assert_eq!(effects, listed);
        assert_eq!(effects.as_array().unwrap().len(), 8);
        // Fields may be left out, as the note says.
        let short = json!({"command": "set", "id": layer,
            "value": {"effects": [{"type": "stroke", "width": 8}]}});
        host.apply(&[app(feed, short)], "AI: stroke").unwrap();
        let effects = host.layer_details(layer).unwrap()["shared"]["effects"].clone();
        assert_eq!(effects[0]["position"], "outside");
        assert_eq!(effects[0]["width"], 8.0);
    }

    #[test]
    fn app_commands_cannot_touch_locked_layers_or_grow_without_end() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        let feed = editor.doc.formats[0].id;
        let mut host = rest.host(&mut editor, &mut history);
        let layer = host
            .apply(&[headline(feed)], "AI: a")
            .unwrap()
            .created_layers[0];
        host.editor.run_step([Command::SetLocked {
            id: layer,
            locked: true,
        }]);
        let before = host.editor.doc.layers.clone();
        for command in [
            json!({"command": "set_locked", "id": layer, "locked": false}),
            json!({"command": "delete", "ids": [layer]}),
            json!({"command": "set", "id": layer, "value": {"text": "x"}}),
        ] {
            assert!(host.apply(&[app(feed, command)], "AI: b").is_err());
        }
        assert_eq!(host.editor.doc.layers, before);

        let rect = json!({"x": 0, "y": 0, "w": 100, "h": 100});
        let add = json!({"command": "add_layer", "kind": "Ellipse", "rect": rect});
        let shape = host
            .apply(&[app(feed, add)], "AI: c")
            .unwrap()
            .created_layers[0];
        let double = json!({"command": "reshape", "id": shape, "op": "AddPoints"});
        let many: Vec<_> = (0..40).map(|_| app(feed, double.clone())).collect();
        let error = host.apply(&many, "AI: d").unwrap_err().to_string();
        assert!(error.contains("too many points"), "{error}");

        let huge = json!({"command": "set", "id": shape, "value": {"opacity": 7}});
        assert!(host.apply(&[app(feed, huge)], "AI: e").is_err());
        let no_picture = json!({"command": "set", "id": shape, "value": {"asset": 999}});
        assert!(host.apply(&[app(feed, no_picture)], "AI: f").is_err());
    }

    #[test]
    fn pictures_come_only_from_the_design_and_what_the_person_shared() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        let red = rest.shares.add_picture("logo.png", png(400, 200)).unwrap();
        let wide = rest.shares.add_picture("wide.png", png(900, 100)).unwrap();
        let feed = editor.doc.formats[0].id;
        let mut host = rest.host(&mut editor, &mut history);
        let add = |picture| EditCommand::AddImage {
            picture,
            format: feed,
            scope: S::All,
            x: None,
            y: None,
            width: Some(200.0),
            height: None,
            name: None,
        };
        assert!(host.apply(&[add(12345)], "AI: a").is_err());
        let report = host.apply(&[add(red), add(red)], "AI: b").unwrap();
        // Placed twice, stored once.
        assert_eq!(host.editor.doc.assets.len(), 1);
        let snapshot = host.snapshot();
        let layer = snapshot.layer(report.created_layers[0]).unwrap();
        assert_eq!(layer.name, "logo");
        assert_eq!(layer.placements[0].height, 100.0);
        let stored = layer.picture.unwrap();
        assert_eq!(snapshot.pictures.len(), 3);
        assert_eq!(snapshot.pictures[0].id, stored);
        assert_eq!(host.picture(wide, 450).unwrap().width, 450);

        host.apply(
            &[EditCommand::ReplaceImage {
                layer: layer.id,
                picture: wide,
                scope: S::All,
                format: None,
            }],
            "AI: c",
        )
        .unwrap();
        assert_ne!(
            host.snapshot().layer(layer.id).unwrap().picture,
            Some(stored)
        );
    }

    #[test]
    fn exports_go_to_the_chosen_folder_without_overwriting() {
        let folder = std::env::temp_dir().join(format!("tandem-ai-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut editor = editor();
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        let feed = editor.doc.formats[0].id;
        let mut host = rest.host(&mut editor, &mut history);
        assert!(host.export(&[], None).is_err());
        rest.shares.export_folder = Some(folder.clone());
        let mut host = rest.host(&mut editor, &mut history);
        host.apply(&[headline(feed)], "AI: a").unwrap();
        let first = host.export(&[feed], None).unwrap().files;
        let second = host.export(&[], None).unwrap().files;
        assert_eq!((first.len(), second.len()), (1, 2));
        assert_ne!(first[0], second[0]);
        assert!(folder.join(&first[0]).is_file());

        // The export window's own settings.
        let settings = json!({"png": false, "jpg": true, "pdf": true, "quality": 70});
        let files = host.export(&[], Some(&settings)).unwrap().files;
        assert_eq!(
            files.iter().filter(|f| f.ends_with(".jpg")).count(),
            2,
            "{files:?}"
        );
        assert_eq!(files.iter().filter(|f| f.ends_with(".pdf")).count(), 1);
        let commands = host.app_commands().unwrap();
        let offered = &commands["export_settings"]["properties"];
        assert!(offered.get("quality").is_some());
        // A PowerPoint file can be asked for too.
        assert!(offered.get("pptx").is_some());
        let slides = json!({"png": false, "pptx": true});
        let files = host.export(&[], Some(&slides)).unwrap().files;
        assert!(files.iter().any(|f| f.ends_with(".pptx")), "{files:?}");
        // Where files go and what they are called stay with the person.
        for own in ["folder", "pattern", "on_existing"] {
            assert!(offered.get(own).is_none(), "{own}");
            let settings = json!({ own: "x" });
            assert!(host.export(&[], Some(&settings)).is_err(), "{own}");
        }
        let too_much = json!({"quality": 200});
        assert!(host.export(&[], Some(&too_much)).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_carousel_is_warned_about_cut_words_and_exported_slide_by_slide() {
        let folder = std::env::temp_dir().join(format!("tandem-ai-slides-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut editor = editor();
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        rest.shares.export_folder = Some(folder.clone());
        let feed = editor.doc.formats[0].id;
        let formats = editor.doc.formats.len();
        let mut host = rest.host(&mut editor, &mut history);
        let add_slide = EditCommand::App {
            format: feed,
            scope: S::All,
            command: json!({"command": "add_slide"}),
        };
        host.apply(&[add_slide], "AI: a").unwrap();
        let across = EditCommand::AddLayer {
            kind: NewLayerKind::Text,
            format: feed,
            scope: S::All,
            x: 800.0,
            y: 500.0,
            width: 600.0,
            height: 100.0,
            name: Some("Across".into()),
            text: Some("Swipe to see more".into()),
            style: None,
        };
        let notes = host.apply(&[across], "AI: b").unwrap().notes;
        assert!(
            notes.iter().any(|n| n.contains("cut between two slides")),
            "{notes:?}"
        );
        let files = host.export(&[], None).unwrap().files;
        assert_eq!(files.len(), formats * 2, "{files:?}");
        let whole = json!({"slides": false});
        let files = host.export(&[], Some(&whole)).unwrap().files;
        assert_eq!(files.len(), formats, "{files:?}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn no_carousel_template_has_words_on_a_cut() {
        let library = Library::new();
        let mut engine = TextEngine::bundled_only();
        let carousels: Vec<_> = library.list().filter(|t| t.slides > 1).collect();
        assert!(!carousels.is_empty());
        for template in carousels {
            let doc = library.document(template.slug).unwrap();
            let cut: Vec<_> = crate::ai::checks::text_problems(&doc, &mut engine)
                .into_iter()
                .filter(|(_, said)| said.iter().any(|s| s == crate::ai::checks::CUT))
                .collect();
            assert!(cut.is_empty(), "{}: {cut:?}", template.slug);
        }
    }

    #[test]
    fn a_change_that_changes_nothing_is_said_and_is_no_step() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        let feed = editor.doc.formats[0].id;
        let app = |command| EditCommand::App {
            format: feed,
            scope: S::All,
            command,
        };
        let mut host = rest.host(&mut editor, &mut history);
        host.apply(&[headline(feed)], "AI: a").unwrap();
        // Colours are taken as the design shows them.
        let recolor = json!({"command": "replace_color", "from": "#141414", "to": "#0B7A75"});
        let report = host.apply(&[app(recolor)], "AI: b").unwrap();
        assert!(report.notes.is_empty(), "{:?}", report.notes);

        let nothing = json!({"command": "replace_font", "from": "Nobody", "to": "Anton"});
        let report = host.apply(&[app(nothing)], "AI: c").unwrap();
        assert!(
            report.notes[0].starts_with("Command 0, replace_font, changed nothing"),
            "{:?}",
            report.notes
        );
        assert_eq!(host.snapshot().undo_label.as_deref(), Some("AI: b"));

        let font = json!({"command": "replace_font", "from": "Poppins", "to": "Nobody Sans"});
        let report = host.apply(&[app(font)], "AI: d").unwrap();
        assert!(
            report
                .notes
                .iter()
                .any(|n| n.contains("\"Nobody Sans\" is not on this computer")),
            "{:?}",
            report.notes
        );
    }

    #[test]
    fn the_assistant_reads_what_is_kept_for_the_brand() {
        let folder = std::env::temp_dir().join(format!("tandem-ai-kit-{}", std::process::id()));
        let mut kept = KeptAcrossDesigns::load(Some(folder.clone()));
        let navy = tandem_core::swatches::Swatch {
            id: 1,
            name: "Navy".into(),
            color: [31, 58, 95, 255],
        };
        kept.keep(Some("Acme"), &[navy], &[]);
        let mut editor = editor();
        let mut history = AiHistory::default();
        let mut rest = Rest {
            kept: Some(folder.clone()),
            ..Rest::default()
        };
        // One client's colours are not offered to another's design.
        assert_eq!(
            rest.host(&mut editor, &mut history).snapshot().brand_kit,
            None
        );
        editor.run_step([Command::SetBrand {
            brand: Some("Acme".into()),
        }]);
        let kit = rest.host(&mut editor, &mut history).snapshot().brand_kit;
        let colors = kit.expect("the brand has a colour").colors;
        assert_eq!(colors[0].name, "Navy");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_template_fills_an_empty_design_as_one_step() {
        let mut editor = editor();
        editor.run_step([Command::SetBrand {
            brand: Some("Acme".into()),
        }]);
        let mut history = AiHistory::default();
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
        let name = host.templates().unwrap()[0].name.clone();
        host.start_from_template(&name, "AI: new from template")
            .unwrap();
        assert!(!host.editor.doc.layers.is_empty());
        assert_eq!(host.editor.doc.brand.as_deref(), Some("Acme"));
        assert!(host.start_from_template(&name, "AI: again").is_err());
        host.undo().unwrap();
        assert!(host.editor.doc.layers.is_empty());
        assert!(rest.fit);
    }

    #[test]
    fn a_translation_makes_room_and_is_one_step() {
        let mut editor = editor();
        let mut history = AiHistory::default();
        let feed = editor.doc.formats[0].id;
        let mut rest = Rest::default();
        let mut host = rest.host(&mut editor, &mut history);
        let below = EditCommand::AddLayer {
            kind: NewLayerKind::Text,
            format: feed,
            scope: S::All,
            x: 90.0,
            y: 640.0,
            width: 900.0,
            height: 60.0,
            name: Some("Details".into()),
            text: Some("Ends on Sunday".into()),
            style: Some(StylePatch {
                font_size: Some(40.0),
                ..StylePatch::default()
            }),
        };
        let report = host.apply(&[headline(feed), below], "AI: texts").unwrap();
        let [title, details] = report.created_layers[..] else {
            panic!("two layers");
        };
        let top = |host: &EditorHost, id: LayerId| {
            host.editor.doc.layer(id).unwrap().placements[&feed].rect.y
        };
        let was = top(&host, details);
        let words = EditCommand::SetText {
            layer: title,
            scope: S::All,
            format: None,
            text: "Grande liquidação de verão em toda a loja".into(),
        };
        let report = host.apply(&[words], "AI: translate").unwrap();
        assert!(top(&host, details) > was);
        assert!(
            !report.notes.iter().any(|n| n.contains("overlaps")),
            "{:?}",
            report.notes
        );
        host.undo().unwrap();
        assert_eq!(top(&host, details), was);
    }
}
