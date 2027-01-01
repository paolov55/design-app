//! A stand-in document that follows the interface spec's rules for "all formats" and
//! "this format" closely enough to test the tools. The real app implements
//! [`DesignHost`] over tandem-core instead.

use tiny_skia::{FillRule, Paint as SkPaint, PathBuilder, Pixmap, Rect, Stroke, Transform};

use crate::commands::{EditCommand, NewLayerKind, Reorder, Scope};
use crate::host::{ApplyReport, DesignHost, HostError, Rendered};
use crate::model::*;

pub struct StubDocument {
    state: Snapshot,
    undo: Vec<(String, Snapshot)>,
    redo: Vec<(String, Snapshot)>,
    next_id: u64,
}

fn unit(format: &FormatInfo) -> f32 {
    format.width.min(format.height) as f32 / 1080.0
}

/// Carries a placement from one format to another by its relative centre.
fn adapt(from: &PlacementInfo, a: &FormatInfo, b: &FormatInfo) -> PlacementInfo {
    let k = unit(b) / unit(a);
    let (width, height) = (from.width * k, from.height * k);
    let cx = (from.x + from.width / 2.0) / a.width as f32 * b.width as f32;
    let cy = (from.y + from.height / 2.0) / a.height as f32 * b.height as f32;
    PlacementInfo {
        rotation: from.rotation,
        format: b.id,
        x: cx - width / 2.0,
        y: cy - height / 2.0,
        width,
        height,
        scale: from.scale * k,
        visible: from.visible,
        custom_geometry: false,
        style_overrides: StylePatch::default(),
        text_override: None,
        problems: Vec::new(),
    }
}

impl Default for StubDocument {
    fn default() -> Self {
        Self::new()
    }
}

impl StubDocument {
    /// A feed post and a story with a background band, a headline and a button.
    pub fn new() -> Self {
        let format = |id, name: &str, height| FormatInfo {
            id,
            name: name.into(),
            width: 1080,
            height,
            background: Color([0x10, 0x22, 0x3A, 255]),
            slides: None,
        };
        let mut document = Self {
            state: Snapshot {
                formats: vec![format(1, "Feed", 1350), format(2, "Story", 1920)],
                active_format: Some(1),
                ..Snapshot::default()
            },
            undo: Vec::new(),
            redo: Vec::new(),
            next_id: 3,
        };
        let add = |kind, name: &str, text: Option<&str>, x, y, width, height, style| {
            EditCommand::AddLayer {
                kind,
                format: 1,
                scope: Scope::All,
                x,
                y,
                width,
                height,
                name: Some(name.into()),
                text: text.map(Into::into),
                style: Some(style),
            }
        };
        let fill = |hex| Some(Paint::Solid(Color::parse(hex).unwrap()));
        let commands = [
            add(
                NewLayerKind::Ellipse,
                "Sun",
                None,
                640.0,
                110.0,
                340.0,
                340.0,
                StylePatch {
                    fill: fill("#FF9F43"),
                    ..Default::default()
                },
            ),
            add(
                NewLayerKind::Text,
                "Headline",
                Some("Summer sale"),
                90.0,
                560.0,
                900.0,
                240.0,
                StylePatch {
                    fill: fill("#FFFFFF"),
                    font_size: Some(120.0),
                    bold: Some(true),
                    ..Default::default()
                },
            ),
            add(
                NewLayerKind::Rect,
                "Button",
                None,
                90.0,
                1080.0,
                420.0,
                120.0,
                StylePatch {
                    fill: fill("#4C8DFF"),
                    corner_radius: Some(24.0),
                    ..Default::default()
                },
            ),
        ];
        document.apply(&commands, "setup").expect("valid setup");
        document.undo.clear();
        document
    }

    fn take_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn run(&mut self, command: &EditCommand, report: &mut ApplyReport) -> Result<(), HostError> {
        let gone = || HostError::Rejected("a layer or format no longer exists".into());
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
                let formats = self.state.formats.clone();
                let reference = formats.iter().find(|f| f.id == *format).ok_or_else(gone)?;
                let layer = self.layer_mut(*layer).ok_or_else(gone)?;
                let old = layer
                    .placements
                    .iter()
                    .find(|p| p.format == *format)
                    .ok_or_else(gone)?
                    .clone();
                let (dx, dy) = (x.map_or(0.0, |v| v - old.x), y.map_or(0.0, |v| v - old.y));
                let rw = width.map_or(1.0, |v| v / old.width);
                let rh = height.map_or(1.0, |v| v / old.height);
                for placement in &mut layer.placements {
                    let touched = placement.format == *format;
                    if !touched && *scope == Scope::One {
                        continue;
                    }
                    let other = formats
                        .iter()
                        .find(|f| f.id == placement.format)
                        .ok_or_else(gone)?;
                    if !touched && placement.custom_geometry {
                        report
                            .notes
                            .push(format!("{} kept its own position.", other.name));
                        continue;
                    }
                    let k = unit(other) / unit(reference);
                    placement.x += dx * k;
                    placement.y += dy * k;
                    placement.width *= rw;
                    placement.height *= rh;
                    if *scope == Scope::One {
                        placement.custom_geometry = true;
                    }
                }
            }
            EditCommand::SetStyle {
                layer,
                scope,
                format,
                style,
            } => {
                let layer = self.layer_mut(*layer).ok_or_else(gone)?;
                match scope {
                    Scope::All => style.apply_to(&mut layer.style),
                    Scope::One => {
                        let placement = placement_mut(layer, *format).ok_or_else(gone)?;
                        placement.style_overrides.merge(style);
                    }
                }
            }
            EditCommand::SetText {
                layer,
                scope,
                format,
                text,
            } => {
                let layer = self.layer_mut(*layer).ok_or_else(gone)?;
                match scope {
                    Scope::All => layer.kind = LayerKind::Text { text: text.clone() },
                    Scope::One => {
                        let placement = placement_mut(layer, *format).ok_or_else(gone)?;
                        placement.text_override = Some(text.clone());
                    }
                }
            }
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
                let reference = self.state.format(*format).ok_or_else(gone)?.clone();
                let base = PlacementInfo {
                    rotation: 0.0,
                    format: *format,
                    x: *x,
                    y: *y,
                    width: *width,
                    height: *height,
                    scale: 1.0,
                    visible: true,
                    custom_geometry: false,
                    style_overrides: StylePatch::default(),
                    text_override: None,
                    problems: Vec::new(),
                };
                let placements = self
                    .state
                    .formats
                    .iter()
                    .map(|f| {
                        if f.id == *format {
                            return base.clone();
                        }
                        let mut placement = adapt(&base, &reference, f);
                        placement.visible = *scope == Scope::All;
                        placement
                    })
                    .collect();
                let mut shared = Style::default();
                if let Some(style) = style {
                    style.apply_to(&mut shared);
                }
                let id = self.take_id();
                let kind = match kind {
                    NewLayerKind::Rect => LayerKind::Rect,
                    NewLayerKind::Ellipse => LayerKind::Ellipse,
                    NewLayerKind::Text => LayerKind::Text {
                        text: text.clone().unwrap_or_default(),
                    },
                };
                let name = name.clone().unwrap_or_else(|| format!("Layer {id}"));
                self.state.layers.push(LayerInfo {
                    id,
                    name,
                    kind,
                    locked: false,
                    label: None,
                    style: shared,
                    placements,
                    groups: Vec::new(),
                    picture: None,
                    qr: None,
                });
                report.created_layers.push(id);
            }
            EditCommand::DeleteLayer {
                layer,
                scope,
                format,
            } => match scope {
                Scope::All => self.state.layers.retain(|l| l.id != *layer),
                Scope::One => {
                    let layer = self.layer_mut(*layer).ok_or_else(gone)?;
                    placement_mut(layer, *format).ok_or_else(gone)?.visible = false;
                }
            },
            EditCommand::SetVisibility {
                layer,
                visible,
                scope,
                format,
            } => {
                let layer = self.layer_mut(*layer).ok_or_else(gone)?;
                for placement in &mut layer.placements {
                    if *scope == Scope::All || Some(placement.format) == *format {
                        placement.visible = *visible;
                    }
                }
            }
            EditCommand::Reorder { layer, to } => {
                let layers = &mut self.state.layers;
                let at = layers
                    .iter()
                    .position(|l| l.id == *layer)
                    .ok_or_else(gone)?;
                let top = layers.len() - 1;
                let target = match to {
                    Reorder::Front => top,
                    Reorder::Back => 0,
                    Reorder::Forward => (at + 1).min(top),
                    Reorder::Backward => at.saturating_sub(1),
                };
                let moved = layers.remove(at);
                layers.insert(target, moved);
            }
            EditCommand::RenameLayer { layer, name } => {
                self.layer_mut(*layer).ok_or_else(gone)?.name = name.clone();
            }
            EditCommand::AddFormat {
                name,
                width,
                height,
                background,
            } => {
                let source = self.state.formats.first().ok_or_else(gone)?.clone();
                let format = FormatInfo {
                    id: self.take_id(),
                    name: name.clone(),
                    width: *width,
                    height: *height,
                    background: background.unwrap_or(source.background),
                    slides: None,
                };
                for layer in &mut self.state.layers {
                    if let Some(from) = layer.placements.iter().find(|p| p.format == source.id) {
                        let placement = adapt(from, &source, &format);
                        layer.placements.push(placement);
                    }
                }
                report.created_formats.push(format.id);
                self.state.formats.push(format);
            }
            EditCommand::UpdateFormat {
                format,
                name,
                width,
                height,
            } => {
                let format = self
                    .state
                    .formats
                    .iter_mut()
                    .find(|f| f.id == *format)
                    .ok_or_else(gone)?;
                if let Some(name) = name {
                    format.name = name.clone();
                }
                format.width = width.unwrap_or(format.width);
                format.height = height.unwrap_or(format.height);
            }
            EditCommand::DeleteFormat { format } => {
                self.state.formats.retain(|f| f.id != *format);
                for layer in &mut self.state.layers {
                    layer.placements.retain(|p| p.format != *format);
                }
            }
            EditCommand::SetBackground {
                color,
                scope,
                format,
            } => {
                for f in &mut self.state.formats {
                    if *scope == Scope::All || Some(f.id) == *format {
                        f.background = *color;
                    }
                }
            }
            EditCommand::ResetToShared { layer, format } => {
                let formats = self.state.formats.clone();
                let target = formats.iter().find(|f| f.id == *format).ok_or_else(gone)?;
                let layer = self.layer_mut(*layer).ok_or_else(gone)?;
                let source = layer
                    .placements
                    .iter()
                    .find(|p| p.format == formats[0].id)
                    .cloned()
                    .ok_or_else(gone)?;
                let placement = placement_mut(layer, Some(*format)).ok_or_else(gone)?;
                if *format == formats[0].id {
                    placement.custom_geometry = false;
                    placement.style_overrides = StylePatch::default();
                    placement.text_override = None;
                } else {
                    *placement = adapt(&source, &formats[0], target);
                }
            }
            EditCommand::ApplyToAll { layer, format } => {
                let formats = self.state.formats.clone();
                let from = formats.iter().find(|f| f.id == *format).ok_or_else(gone)?;
                let layer = self.layer_mut(*layer).ok_or_else(gone)?;
                let source = placement_mut(layer, Some(*format))
                    .ok_or_else(gone)?
                    .clone();
                source.style_overrides.apply_to(&mut layer.style);
                if let Some(text) = &source.text_override {
                    layer.kind = LayerKind::Text { text: text.clone() };
                }
                for placement in &mut layer.placements {
                    let to = formats
                        .iter()
                        .find(|f| f.id == placement.format)
                        .ok_or_else(gone)?;
                    *placement = adapt(&source, from, to);
                }
            }
            // The stand-in holds no pictures and none of the app's own commands.
            EditCommand::AddImage { .. }
            | EditCommand::ReplaceImage { .. }
            | EditCommand::AdjustPhoto { .. }
            | EditCommand::App { .. } => {
                return Err(HostError::Rejected("the demo app cannot do that".into()));
            }
        }
        Ok(())
    }

    fn layer_mut(&mut self, id: LayerId) -> Option<&mut LayerInfo> {
        self.state.layers.iter_mut().find(|l| l.id == id)
    }

    fn restore(&mut self, mut snapshot: Snapshot) -> Snapshot {
        snapshot.revision = self.state.revision + 1;
        std::mem::replace(&mut self.state, snapshot)
    }
}

fn placement_mut(layer: &mut LayerInfo, format: Option<FormatId>) -> Option<&mut PlacementInfo> {
    layer
        .placements
        .iter_mut()
        .find(|p| Some(p.format) == format)
}

impl DesignHost for StubDocument {
    fn snapshot(&mut self) -> Snapshot {
        let mut snapshot = self.state.clone();
        snapshot.undo_label = self.undo.last().map(|(label, _)| label.clone());
        snapshot.redo_label = self.redo.last().map(|(label, _)| label.clone());
        snapshot
    }

    fn render(&mut self, format: FormatId, max_side: u32) -> Result<Rendered, HostError> {
        let format = self
            .state
            .format(format)
            .ok_or_else(|| HostError::Rejected("no such format".into()))?;
        let zoom = (max_side as f32 / format.width.max(format.height) as f32).min(1.0);
        let width = ((format.width as f32 * zoom).round() as u32).max(1);
        let height = ((format.height as f32 * zoom).round() as u32).max(1);
        let mut pixmap = Pixmap::new(width, height)
            .ok_or_else(|| HostError::Rejected("format is too large to draw".into()))?;
        let [r, g, b, a] = format.background.0;
        pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, a));
        for layer in &self.state.layers {
            let Some(p) = layer
                .placements
                .iter()
                .find(|p| p.format == format.id && p.visible)
            else {
                continue;
            };
            draw(&mut pixmap, layer, p, zoom);
        }
        let png = pixmap
            .encode_png()
            .map_err(|e| HostError::Rejected(e.to_string()))?;
        Ok(Rendered { png, width, height })
    }

    fn apply(&mut self, commands: &[EditCommand], label: &str) -> Result<ApplyReport, HostError> {
        let before = self.state.clone();
        let mut report = ApplyReport::default();
        for command in commands {
            if let Err(e) = self.run(command, &mut report) {
                self.state = before;
                return Err(e);
            }
        }
        self.state.revision += 1;
        report.revision = self.state.revision;
        self.undo.push((label.to_owned(), before));
        self.redo.clear();
        Ok(report)
    }

    fn undo(&mut self) -> Result<(), HostError> {
        let (label, snapshot) = self
            .undo
            .pop()
            .ok_or_else(|| HostError::Rejected("nothing to undo".into()))?;
        let current = self.restore(snapshot);
        self.redo.push((label, current));
        Ok(())
    }

    fn redo(&mut self) -> Result<(), HostError> {
        let (label, snapshot) = self
            .redo
            .pop()
            .ok_or_else(|| HostError::Rejected("nothing to redo".into()))?;
        let current = self.restore(snapshot);
        self.undo.push((label, current));
        Ok(())
    }
}

/// Shapes are exact; text is drawn as one bar per line, as the stub has no fonts.
fn draw(pixmap: &mut Pixmap, layer: &LayerInfo, p: &PlacementInfo, zoom: f32) {
    let mut style = layer.style.clone();
    p.style_overrides.apply_to(&mut style);
    let paint = |color: Color| {
        let mut paint = SkPaint::default();
        let [r, g, b, a] = color.0;
        paint.set_color_rgba8(r, g, b, (f32::from(a) * style.opacity) as u8);
        paint.anti_alias = true;
        paint
    };
    let transform = Transform::from_scale(zoom, zoom);
    let Some(bounds) = Rect::from_xywh(p.x, p.y, p.width, p.height) else {
        return;
    };
    if let LayerKind::Text { text } = &layer.kind {
        let Paint::Solid(color) = style.fill else {
            return;
        };
        let text = p.text_override.as_deref().unwrap_or(text);
        let size = style.font_size * p.scale;
        let per_line = ((p.width / (size * 0.55)) as usize).max(1);
        let length = text.chars().count();
        for line in 0..length.div_ceil(per_line) {
            let chars = (length - line * per_line).min(per_line);
            let y = p.y + line as f32 * size * style.line_height;
            if let Some(bar) =
                Rect::from_xywh(p.x, y + size * 0.2, chars as f32 * size * 0.55, size * 0.7)
            {
                pixmap.fill_rect(bar, &paint(color), transform, None);
            }
        }
        return;
    }
    let path = match layer.kind {
        LayerKind::Ellipse => PathBuilder::from_oval(bounds),
        _ => Some(PathBuilder::from_rect(bounds)),
    };
    let Some(path) = path else { return };
    if let Paint::Solid(color) = style.fill {
        pixmap.fill_path(&path, &paint(color), FillRule::Winding, transform, None);
    }
    if let Paint::Solid(color) = style.stroke
        && style.stroke_width > 0.0
    {
        let stroke = Stroke {
            width: style.stroke_width * p.scale,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint(color), &stroke, transform, None);
    }
}
