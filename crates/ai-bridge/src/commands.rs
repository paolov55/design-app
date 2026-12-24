//! The edits an AI can ask for. One batch is one undo step, applied entirely or not at all.

use std::collections::HashSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{Color, FormatId, LayerId, LayerKind, PhotoPatch, Snapshot, StylePatch};

pub const MAX_COMMANDS: usize = 200;
pub const MIN_FORMAT_SIDE: u32 = 16;
pub const MAX_FORMAT_SIDE: u32 = 8192;
const MAX_TEXT_CHARS: usize = 20_000;
const MAX_COORDINATE: f32 = 100_000.0;
/// Items inside one app command, such as the anchors of a path.
const MAX_APP_VALUES: usize = 40_000;

/// Which formats an edit reaches. Matches the "All formats" / "This format" switch in the app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Every format. Values already set for one format alone are kept.
    #[default]
    All,
    /// Only the format given in `format`.
    One,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NewLayerKind {
    Rect,
    Ellipse,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reorder {
    Front,
    Back,
    Forward,
    Backward,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditCommand {
    /// Move or resize a layer. x, y, width, height are pixels of `format`,
    /// measured from its top left; leave out what should not change. With scope "all"
    /// the same relative change is made in every format that has no position of its own.
    SetGeometry {
        layer: LayerId,
        format: FormatId,
        #[serde(default)]
        scope: Scope,
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        width: Option<f32>,
        #[serde(default)]
        height: Option<f32>,
    },
    /// Change colors, typography and other appearance. `format` is required with scope "one".
    SetStyle {
        layer: LayerId,
        #[serde(default)]
        scope: Scope,
        #[serde(default)]
        format: Option<FormatId>,
        style: StylePatch,
    },
    /// Change the words of a text layer. `format` is required with scope "one",
    /// for example a shorter headline in a story.
    SetText {
        layer: LayerId,
        #[serde(default)]
        scope: Scope,
        #[serde(default)]
        format: Option<FormatId>,
        text: String,
    },
    /// Add a rectangle, ellipse or text on top. Geometry is in pixels of `format`.
    /// With scope "all" it is adapted into the other formats; with "one" it shows only there.
    AddLayer {
        kind: NewLayerKind,
        format: FormatId,
        #[serde(default)]
        scope: Scope,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        name: Option<String>,
        /// Required for kind "text".
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        style: Option<StylePatch>,
    },
    /// With scope "all" the layer is removed; with "one" it is only hidden in `format`.
    DeleteLayer {
        layer: LayerId,
        #[serde(default)]
        scope: Scope,
        #[serde(default)]
        format: Option<FormatId>,
    },
    SetVisibility {
        layer: LayerId,
        visible: bool,
        #[serde(default)]
        scope: Scope,
        #[serde(default)]
        format: Option<FormatId>,
    },
    /// Change stacking order, which is shared by all formats.
    Reorder {
        layer: LayerId,
        to: Reorder,
    },
    RenameLayer {
        layer: LayerId,
        name: String,
    },
    /// Add a format; existing layers are adapted into it.
    AddFormat {
        name: String,
        width: u32,
        height: u32,
        #[serde(default)]
        background: Option<Color>,
    },
    /// Rename or resize a format.
    UpdateFormat {
        format: FormatId,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
    },
    DeleteFormat {
        format: FormatId,
    },
    SetBackground {
        color: Color,
        #[serde(default)]
        scope: Scope,
        #[serde(default)]
        format: Option<FormatId>,
    },
    /// Drop what is specific to `format` for this layer, so it follows the shared values again.
    ResetToShared {
        layer: LayerId,
        format: FormatId,
    },
    /// Make this layer's look, text and position in `format` the shared one, replacing what
    /// other formats had of their own. Use only when the person asks for exactly that.
    ApplyToAll {
        layer: LayerId,
        format: FormatId,
    },
    /// Put a picture from `pictures` on a new image layer. Without a position it is
    /// centred in `format`, and without a size it fits inside it; give only width or
    /// only height to keep its shape.
    AddImage {
        picture: u64,
        format: FormatId,
        #[serde(default)]
        scope: Scope,
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        width: Option<f32>,
        #[serde(default)]
        height: Option<f32>,
        #[serde(default)]
        name: Option<String>,
    },
    /// Show another picture from `pictures` on an image layer. `format` is required
    /// with scope "one".
    ReplaceImage {
        layer: LayerId,
        picture: u64,
        #[serde(default)]
        scope: Scope,
        #[serde(default)]
        format: Option<FormatId>,
    },
    /// Adjust, crop, straighten or mirror the photo on an image layer. With scope
    /// "one" the change shows only in `format`.
    AdjustPhoto {
        layer: LayerId,
        #[serde(default)]
        scope: Scope,
        #[serde(default)]
        format: Option<FormatId>,
        photo: PhotoPatch,
    },
    /// Any other command of the app, such as gradients, path shapes or combining
    /// shapes: call list_app_commands for the forms `command` can take. It acts
    /// from `format`, with `scope`.
    App {
        format: FormatId,
        #[serde(default)]
        scope: Scope,
        command: serde_json::Value,
    },
}

/// Keeps a free-form command within sizes the app can handle.
fn app_values_ok(value: &serde_json::Value, budget: &mut usize) -> Result<(), String> {
    use serde_json::Value;
    *budget = budget
        .checked_sub(1)
        .ok_or("the command holds too many values")?;
    match value {
        Value::Number(n) => match n.as_f64() {
            Some(v) if v.abs() <= f64::from(MAX_COORDINATE) => Ok(()),
            _ => Err(format!("the number {n} is out of range")),
        },
        Value::String(s) if s.chars().count() > MAX_TEXT_CHARS => Err("a text is too long".into()),
        Value::Array(items) => items.iter().try_for_each(|v| app_values_ok(v, budget)),
        Value::Object(map) => map.values().try_for_each(|v| app_values_ok(v, budget)),
        _ => Ok(()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("command {index}: {reason}")]
pub struct Rejected {
    /// Position of the offending command in the batch, from 0.
    pub index: usize,
    pub reason: String,
}

/// Checks a batch against the document before anything is changed.
pub fn validate(snapshot: &Snapshot, commands: &[EditCommand]) -> Result<(), Rejected> {
    if commands.is_empty() {
        return Err(Rejected {
            index: 0,
            reason: "no commands given".into(),
        });
    }
    if commands.len() > MAX_COMMANDS {
        let reason = format!("more than {MAX_COMMANDS} commands in one edit");
        return Err(Rejected {
            index: MAX_COMMANDS,
            reason,
        });
    }

    let mut deleted_layers = HashSet::new();
    let mut deleted_formats = HashSet::new();
    let mut format_count = snapshot.formats.len();

    for (index, command) in commands.iter().enumerate() {
        let fail = |reason: String| Err(Rejected { index, reason });

        let format_ok = |id: FormatId| -> Result<(), Rejected> {
            if snapshot.format(id).is_some() && !deleted_formats.contains(&id) {
                Ok(())
            } else {
                Err(Rejected {
                    index,
                    reason: format!("there is no format {id}"),
                })
            }
        };
        let layer_ok = |id: LayerId| -> Result<&crate::model::LayerInfo, Rejected> {
            match snapshot.layer(id) {
                Some(layer) if !deleted_layers.contains(&id) => {
                    if layer.locked {
                        let reason = format!(
                            "layer {id} ({:?}) is locked; the person has to unlock it",
                            layer.name
                        );
                        Err(Rejected { index, reason })
                    } else {
                        Ok(layer)
                    }
                }
                _ => Err(Rejected {
                    index,
                    reason: format!("there is no layer {id}"),
                }),
            }
        };
        let scoped = |scope: Scope, format: Option<FormatId>| -> Result<(), Rejected> {
            match (scope, format) {
                (Scope::One, None) => Err(Rejected {
                    index,
                    reason: "scope \"one\" needs a format".into(),
                }),
                (_, Some(id)) => format_ok(id),
                (Scope::All, None) => Ok(()),
            }
        };
        let number = |name: &str, value: Option<f32>, min: f32, max: f32| match value {
            Some(v) if !v.is_finite() || v < min || v > max => Err(Rejected {
                index,
                reason: format!("{name} must be between {min} and {max}"),
            }),
            _ => Ok(()),
        };
        let geometry = |x, y, w, h| -> Result<(), Rejected> {
            number("x", x, -MAX_COORDINATE, MAX_COORDINATE)?;
            number("y", y, -MAX_COORDINATE, MAX_COORDINATE)?;
            number("width", w, 1.0, MAX_COORDINATE)?;
            number("height", h, 1.0, MAX_COORDINATE)
        };
        let style_ok = |s: &StylePatch| -> Result<(), Rejected> {
            number("opacity", s.opacity, 0.0, 1.0)?;
            number("stroke_width", s.stroke_width, 0.0, 1000.0)?;
            number("corner_radius", s.corner_radius, 0.0, MAX_COORDINATE)?;
            number("font_size", s.font_size, 1.0, 2000.0)?;
            number("line_height", s.line_height, 0.5, 5.0)
        };
        let picture_ok = |id: u64| {
            if snapshot.pictures.iter().any(|p| p.id == id) {
                Ok(())
            } else {
                Err(Rejected {
                    index,
                    reason: format!("there is no picture {id}"),
                })
            }
        };
        let text_ok = |text: &str| {
            if text.chars().count() > MAX_TEXT_CHARS {
                Err(Rejected {
                    index,
                    reason: "text is too long".into(),
                })
            } else {
                Ok(())
            }
        };
        let side_ok = |name: &str, side: Option<u32>| match side {
            Some(v) if !(MIN_FORMAT_SIDE..=MAX_FORMAT_SIDE).contains(&v) => Err(Rejected {
                index,
                reason: format!("{name} must be {MIN_FORMAT_SIDE} to {MAX_FORMAT_SIDE} pixels"),
            }),
            _ => Ok(()),
        };

        match command {
            EditCommand::SetGeometry {
                layer,
                format,
                x,
                y,
                width,
                height,
                ..
            } => {
                let layer = layer_ok(*layer)?;
                format_ok(*format)?;
                if !layer.placements.iter().any(|p| p.format == *format) {
                    return fail(format!("layer {} is not in format {format}", layer.id));
                }
                geometry(*x, *y, *width, *height)?;
                if [x, y, width, height].iter().all(|v| v.is_none()) {
                    return fail("set_geometry changes nothing".into());
                }
            }
            EditCommand::SetStyle {
                layer,
                scope,
                format,
                style,
            } => {
                layer_ok(*layer)?;
                scoped(*scope, *format)?;
                style_ok(style)?;
                if style.is_empty() {
                    return fail("set_style changes nothing".into());
                }
            }
            EditCommand::SetText {
                layer,
                scope,
                format,
                text,
            } => {
                let layer = layer_ok(*layer)?;
                if !matches!(layer.kind, LayerKind::Text { .. }) {
                    return fail(format!("layer {} is not a text layer", layer.id));
                }
                scoped(*scope, *format)?;
                text_ok(text)?;
            }
            EditCommand::AddLayer {
                kind,
                format,
                x,
                y,
                width,
                height,
                text,
                style,
                ..
            } => {
                format_ok(*format)?;
                geometry(Some(*x), Some(*y), Some(*width), Some(*height))?;
                match (kind, text) {
                    (NewLayerKind::Text, None) => return fail("a text layer needs text".into()),
                    (NewLayerKind::Text, Some(text)) => text_ok(text)?,
                    _ => {}
                }
                if let Some(style) = style {
                    style_ok(style)?;
                }
            }
            EditCommand::DeleteLayer {
                layer,
                scope,
                format,
            } => {
                layer_ok(*layer)?;
                scoped(*scope, *format)?;
                if *scope == Scope::All {
                    deleted_layers.insert(*layer);
                }
            }
            EditCommand::SetVisibility {
                layer,
                scope,
                format,
                ..
            } => {
                layer_ok(*layer)?;
                scoped(*scope, *format)?;
            }
            EditCommand::Reorder { layer, .. } | EditCommand::RenameLayer { layer, .. } => {
                layer_ok(*layer)?;
            }
            EditCommand::AddFormat { width, height, .. } => {
                side_ok("width", Some(*width))?;
                side_ok("height", Some(*height))?;
                format_count += 1;
            }
            EditCommand::UpdateFormat {
                format,
                width,
                height,
                ..
            } => {
                format_ok(*format)?;
                side_ok("width", *width)?;
                side_ok("height", *height)?;
            }
            EditCommand::DeleteFormat { format } => {
                format_ok(*format)?;
                if format_count <= 1 {
                    return fail("a design needs at least one format".into());
                }
                format_count -= 1;
                deleted_formats.insert(*format);
            }
            EditCommand::SetBackground { scope, format, .. } => scoped(*scope, *format)?,
            EditCommand::ResetToShared { layer, format }
            | EditCommand::ApplyToAll { layer, format } => {
                layer_ok(*layer)?;
                format_ok(*format)?;
            }
            EditCommand::AddImage {
                picture,
                format,
                x,
                y,
                width,
                height,
                ..
            } => {
                picture_ok(*picture)?;
                format_ok(*format)?;
                geometry(*x, *y, *width, *height)?;
            }
            EditCommand::ReplaceImage {
                layer,
                picture,
                scope,
                format,
            } => {
                let layer = layer_ok(*layer)?;
                if !matches!(layer.kind, LayerKind::Image) {
                    return fail(format!("layer {} is not an image layer", layer.id));
                }
                picture_ok(*picture)?;
                scoped(*scope, *format)?;
            }
            EditCommand::AdjustPhoto {
                layer,
                scope,
                format,
                photo,
            } => {
                let layer = layer_ok(*layer)?;
                if !matches!(layer.kind, LayerKind::Image) {
                    return fail(format!("layer {} is not an image layer", layer.id));
                }
                scoped(*scope, *format)?;
                if *photo == PhotoPatch::default() {
                    return fail("adjust_photo changes nothing".into());
                }
                for (name, value) in [
                    ("brightness", photo.brightness),
                    ("contrast", photo.contrast),
                    ("saturation", photo.saturation),
                    ("vibrance", photo.vibrance),
                    ("temperature", photo.temperature),
                    ("tint", photo.tint),
                    ("vignette", photo.vignette),
                ] {
                    number(name, value, -100.0, 100.0)?;
                }
                number("exposure", photo.exposure, -5.0, 5.0)?;
                number("hue", photo.hue, -180.0, 180.0)?;
                number("sharpen", photo.sharpen, 0.0, 100.0)?;
                number("blur", photo.blur, 0.0, 250.0)?;
                number("straighten", photo.straighten, -45.0, 45.0)?;
                if let Some([x, y, w, h]) = photo.crop {
                    for value in [x, y] {
                        number("crop", Some(value), 0.0, 1.0)?;
                    }
                    // A little slack for fractions that were rounded.
                    number("crop width", Some(w), 0.01, 1.0)?;
                    number("crop height", Some(h), 0.01, 1.0)?;
                    number("crop left plus width", Some(x + w), 0.0, 1.001)?;
                    number("crop top plus height", Some(y + h), 0.0, 1.001)?;
                }
                for value in photo.focus.into_iter().flatten() {
                    number("focus", Some(value), 0.0, 1.0)?;
                }
                let mut budget = MAX_APP_VALUES;
                for value in photo.filters.values().flatten().flat_map(|s| s.values()) {
                    if let Err(reason) = app_values_ok(value, &mut budget) {
                        return fail(reason);
                    }
                }
            }
            EditCommand::App {
                format, command, ..
            } => {
                format_ok(*format)?;
                if command.get("command").is_none_or(|c| !c.is_string()) {
                    return fail("an app command needs a \"command\" name".into());
                }
                let mut budget = MAX_APP_VALUES;
                if let Err(reason) = app_values_ok(command, &mut budget) {
                    return fail(reason);
                }
            }
        }
    }
    Ok(())
}
