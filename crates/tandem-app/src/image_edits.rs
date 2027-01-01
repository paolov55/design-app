//! What the image controls, menu and crop tool do to the selected pictures. Everything
//! goes through commands, so it follows the scope, undoes and is open to AI tools.

use std::mem::discriminant;
use std::sync::Arc;
use tandem_i18n::{noop, tr, trf};

use serde_json::json;
use tandem_core::raster_tools::{
    Adjustment, Brush, Combine, EditStack, Filter, Framing, Kind, LiquifyMode, MaskPart, MaskShape,
    MaskSpec, Op, Param, Point, Rect, Retouch, Step, Stroke, StrokePoint, auto_contrast, auto_tone,
    bake_fill, catalog, create_step, render, select, suggest_focus,
};
use tandem_core::{
    Asset, Command, FormatId, LayerId, LayerKind, Prop, Props, Scope, Target, Value, photo,
};

use crate::editor::{Editor, Tool};

/// How far from the background's colour Remove Background still counts as background.
const BACKGROUND_TOLERANCE: u8 = 24;

/// A change that the menu or a button asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImageOp {
    FlipHorizontal,
    FlipVertical,
    RotateLeft,
    RotateRight,
    AutoTone,
    AutoContrast,
    BlackAndWhite,
    Invert,
    RemoveBackground,
    ResetCrop,
    ResetAdjustments,
}

/// What the brush, eraser, clone stamp and healing tools paint with.
#[derive(Clone, Copy, Debug)]
pub struct BrushSettings {
    /// Diameter in pixels of the design.
    pub size: f32,
    /// 0 is soft, 1 has a crisp edge.
    pub hardness: f32,
    /// 0..1; how strongly a smudge drags.
    pub opacity: f32,
    pub color: [u8; 3],
    /// The Blob Brush's own colour, kept apart from the brush's.
    pub blob: [u8; 3],
    pub heal: HealKind,
    /// Whether the sponge adds colour instead of taking it out.
    pub saturate: bool,
    /// What the Liquify brush does.
    pub liquify: LiquifyMode,
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self {
            size: 60.0,
            hardness: 0.8,
            opacity: 1.0,
            color: [0, 0, 0],
            blob: [20, 20, 20],
            heal: HealKind::Spot,
            saturate: false,
            liquify: LiquifyMode::default(),
        }
    }
}

/// Which of the healing tools is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealKind {
    Spot,
    Healing,
    Smudge,
    RedEye,
    Dodge,
    Burn,
    Sponge,
    Blur,
    Sharpen,
    Liquify,
}

/// The place Alt+click chose to copy from.
#[derive(Clone, Copy, Debug)]
pub struct CloneSource {
    pub layer: LayerId,
    pub format: FormatId,
    /// Where it was clicked, in the format.
    pub at: (f32, f32),
    /// The same place in the picture, in its pixels.
    pub pixel: Point,
    /// How far the copy is from where it is painted, once the first stroke
    /// fixes it: in the picture's pixels, and in the format.
    pub offset: Option<(Point, (f32, f32))>,
}

/// What a filter or adjustment starts with when the catalog's own default would change nothing.
pub fn starting_settings(filter: &str) -> serde_json::Value {
    match filter {
        "vignette" => json!({ "amount": -40 }),
        "shadows_highlights" => json!({ "shadows": 30 }),
        "clarity" => json!({ "amount": 30 }),
        "gradient_map" => json!({ "stops": [[0.0, [30, 20, 70]], [1.0, [255, 226, 190]]] }),
        _ => serde_json::Value::Null,
    }
}

/// The catalog tool behind an edit and its settings, for the edits whose settings are
/// all numbers, switches and colours.
pub fn settings(op: &Op) -> Option<(&'static str, Vec<(Param, serde_json::Value)>)> {
    let now = serde_json::to_value(op).ok()?;
    let kind = now.get("type")?.as_str()?;
    let tool = catalog().into_iter().find(|t| t.id == kind)?;
    if tool.params.is_empty() || tool.params.iter().any(|p| p.kind == Kind::Data) {
        return None;
    }
    let settings = tool
        .params
        .into_iter()
        .map(|p| {
            let value = now.get(p.name).cloned().unwrap_or_default();
            (p, value)
        })
        .collect();
    Some((tool.id, settings))
}

/// `step` with one setting changed. `None` if the tool does not take that value.
pub fn with_setting(step: &Step, name: &str, value: serde_json::Value) -> Option<Step> {
    let (tool, current) = settings(&step.op)?;
    let mut params: serde_json::Map<_, _> = current
        .into_iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(p, v)| (p.name.to_string(), v))
        .collect();
    params.insert(name.to_string(), value);
    let changed = create_step(tool, &params.into()).ok()?;
    Some(Step {
        op: changed.op,
        ..step.clone()
    })
}

/// The selected part of one picture, in the picture's own pixels, so it covers the
/// same things in every format.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub layer: LayerId,
    pub mask: Arc<MaskSpec>,
}

/// What a drag with the selection tool draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AreaShape {
    #[default]
    Rectangle,
    Ellipse,
    Lasso,
    /// Click: everything of a similar colour joined to that point.
    Wand,
    /// Paint over what to select, with the brush's size.
    Brush,
    /// Paint inside a subject and the selection grows to where its colours end.
    Quick,
    /// Click a colour: everything near it, softly, as Select > Color Range.
    ColorRange,
}

/// The degrees past the nearest quarter turn, -45..=45.
pub fn straighten_of(angle: f32) -> f32 {
    angle - (angle / 90.0).round() * 90.0
}

/// True for two edits of the same tool.
fn same_tool(a: &Op, b: &Op) -> bool {
    match (a, b) {
        (Op::Adjust(a), Op::Adjust(b)) => discriminant(a) == discriminant(b),
        (Op::Filter(a), Op::Filter(b)) => discriminant(a) == discriminant(b),
        _ => false,
    }
}

/// The edit that the panel's control for `op` changes: the first of that tool that
/// applies to `area`, or to the whole picture when nothing is selected.
pub fn panel_step<'a>(edits: &'a EditStack, op: &Op, area: Option<&MaskSpec>) -> Option<&'a Step> {
    edits
        .steps
        .iter()
        .map(Arc::as_ref)
        .find(|s| s.mask.as_ref() == area && same_tool(&s.op, op))
}

fn turned(mut framing: Framing, mut focus: [f32; 2], clockwise: bool) -> (Framing, [f32; 2]) {
    // Under a single flip the picture turns the other way round.
    let mirrored = framing.flip_h != framing.flip_v;
    framing.angle = (framing.angle + if clockwise == mirrored { -90.0 } else { 90.0 }) % 360.0;
    if let Some(c) = framing.crop {
        framing.crop = Some(Rect::new(
            c.x + (c.w - c.h) / 2.0,
            c.y + (c.h - c.w) / 2.0,
            c.h,
            c.w,
        ));
    }
    focus = if clockwise {
        [1.0 - focus[1], focus[0]]
    } else {
        [focus[1], 1.0 - focus[0]]
    };
    (framing, focus)
}

impl Editor {
    /// The selected image layers that have a picture.
    pub fn selected_images(&self) -> Vec<(LayerId, Props, Arc<Asset>)> {
        self.selection
            .iter()
            .filter_map(|id| {
                let layer = self.doc.layer(*id)?;
                if layer.kind != LayerKind::Image || layer.locked {
                    return None;
                }
                let props = layer.props(self.active);
                let asset = self.doc.asset(props.asset?)?.clone();
                Some((*id, props, asset))
            })
            .collect()
    }

    /// Image > Distort corners: the selected picture's corners can be dragged.
    pub fn distort_picture(&mut self) -> bool {
        let Some(&(id, ..)) = self.selected_images().first() else {
            return false;
        };
        self.deselect_area();
        self.selection = vec![id];
        self.tool = Tool::Move;
        self.distorting = Some(id);
        self.say(tr(
            "Drag the corners of the picture. Press Enter when done.",
        ));
        true
    }

    /// Where the corners of picture `id` are pinned, as fractions of it.
    pub fn corners(&self, id: LayerId) -> [[f32; 2]; 4] {
        let steps = self.doc.layer(id).map(|l| l.props(self.active).edits.steps);
        steps
            .iter()
            .flatten()
            .find_map(|s| match s.op {
                Op::Filter(Filter::Perspective { corners }) => Some(corners),
                _ => None,
            })
            .unwrap_or(WHOLE)
    }

    /// Pins corner `index` of picture `id` somewhere else, as part of the edit
    /// in progress.
    pub fn move_corner(&mut self, id: LayerId, index: usize, to: [f32; 2]) {
        let mut corners = self.corners(id);
        corners[index] = to.map(|v| v.clamp(0.0, 1.0));
        let op = Op::Filter(Filter::Perspective { corners });
        let Some(layer) = self.doc.layer(id) else {
            return;
        };
        let steps = layer.props(self.active).edits.steps;
        let old = steps
            .iter()
            .find(|s| matches!(s.op, Op::Filter(Filter::Perspective { .. })));
        let command = match old {
            Some(old) => Command::UpdateEdit {
                id,
                step: Box::new(Step {
                    op,
                    enabled: true,
                    ..(**old).clone()
                }),
            },
            None => Command::AddEdit {
                id,
                step: Box::new(Step::new(op)),
            },
        };
        self.run(command);
    }

    /// Sets the panel's edit of one tool on every selected image. `None` removes it,
    /// which is what a control does when it is back at its neutral value.
    pub fn set_adjustment(&mut self, tool: &Op, value: Option<Op>) {
        for (id, props, _) in self.selected_images() {
            let area = self.area_of(id).cloned();
            let existing = panel_step(&props.edits, tool, area.as_ref());
            match (existing, &value) {
                (Some(old), Some(op)) => {
                    let step = Step {
                        op: op.clone(),
                        enabled: true,
                        ..old.clone()
                    };
                    self.run(Command::UpdateEdit {
                        id,
                        step: Box::new(step),
                    });
                }
                (Some(old), None) => {
                    let step = old.id;
                    self.run(Command::RemoveEdit { id, step });
                }
                (None, Some(op)) => {
                    self.run(Command::AddEdit {
                        id,
                        step: Box::new(Step {
                            mask: area,
                            ..Step::new(op.clone())
                        }),
                    });
                }
                (None, None) => {}
            }
        }
    }

    /// Puts a filter or adjustment from the catalog on top of every selected picture's
    /// edits. An adjustment that is already there is left to be edited instead.
    pub fn add_filter(&mut self, filter: &str) {
        let Ok(step) = create_step(filter, &starting_settings(filter)) else {
            return;
        };
        let images = self.selected_images();
        if images.is_empty() {
            self.say(tr("Select a picture first."));
            return;
        }
        // Filters stack; an adjustment already applied to the same part is shown instead.
        let mut missing = Vec::new();
        for (id, props, _) in images {
            let existing = matches!(step.op, Op::Adjust(_))
                .then(|| panel_step(&props.edits, &step.op, self.area_of(id)))
                .flatten();
            match existing {
                Some(found) => self.reveal = Some(found.id),
                None => missing.push(id),
            }
        }
        if missing.is_empty() {
            return;
        }
        let commands: Vec<_> = missing
            .into_iter()
            .map(|id| Command::AddEdit {
                id,
                step: Box::new(Step {
                    mask: self.area_of(id).cloned(),
                    ..step.clone()
                }),
            })
            .collect();
        // The panel scrolls to the new settings, which sit at the bottom of the list.
        if let Some(&new) = self.run_step(commands).first() {
            self.reveal = Some(new);
        }
    }

    /// Adds a layer that applies `filter` to everything below it in the format.
    pub fn add_adjustment_layer(&mut self, filter: &str) {
        let Ok(step) = create_step(filter, &starting_settings(filter)) else {
            return;
        };
        let Some(format) = self.doc.format(self.active) else {
            return;
        };
        let (width, height) = format.size();
        let kind = catalog().into_iter().find(|t| t.id == filter);
        let label = tr(kind.map_or(noop("Adjustment"), |t| t.label));
        let number = 1
            + (self.doc.layers.iter())
                .filter_map(|l| l.name.strip_prefix(label)?.trim().parse::<u32>().ok())
                .max()
                .unwrap_or(0);
        let add = Command::AddLayer {
            kind: LayerKind::Adjustment,
            rect: tandem_core::Rect::new(0.0, 0.0, width, height),
            props: Box::default(),
            name: Some(trf!("{label} {number}", label, number)),
        };
        self.commit();
        let target = self.target();
        let created = self.change(|doc, _| {
            let id = *add
                .apply(doc, target)?
                .first()
                .ok_or(tr("No layer was added"))?;
            let step = Box::new(step);
            let steps = Command::AddEdit { id, step }.apply(doc, target)?;
            Ok::<_, String>((id, steps))
        });
        self.commit();
        match created {
            Ok((id, steps)) => {
                self.selection = vec![id];
                self.reveal = steps.first().copied();
            }
            Err(error) => self.say(error),
        }
    }

    // ----- painting and retouching --------------------------------------

    /// Whether the current tool copies from a place chosen with Alt+click.
    pub fn copies(&self) -> bool {
        self.tool == Tool::Clone
            || (self.tool == Tool::Heal && self.brush.heal == HealKind::Healing)
    }

    /// The edit one stroke of the current tool makes, `points` being in the
    /// picture's pixels and `size` the brush's diameter there.
    pub fn stroke_edit(&self, points: Vec<Point>, size: f32) -> Option<Op> {
        let settings = self.brush;
        let first = *points.first()?;
        let smudging = self.tool == Tool::Heal && settings.heal == HealKind::Smudge;
        let stroke = Stroke {
            brush: Brush {
                size,
                hardness: settings.hardness,
                opacity: if smudging { 1.0 } else { settings.opacity },
                ..Brush::default()
            },
            points: points
                .into_iter()
                .map(|p| StrokePoint {
                    x: p.x,
                    y: p.y,
                    pressure: 1.0,
                })
                .collect(),
        };
        let offset = || self.clone_from.and_then(|c| c.offset).map(|o| o.0);
        Some(match self.tool {
            Tool::Brush => Op::Paint {
                stroke,
                color: settings.color,
            },
            Tool::Eraser => Op::Erase { stroke },
            Tool::Clone => Op::Retouch(Retouch::CloneStamp {
                stroke,
                offset: offset()?,
            }),
            Tool::Heal => Op::Retouch(match settings.heal {
                HealKind::Spot => Retouch::SpotHealing { stroke },
                HealKind::Healing => Retouch::Healing {
                    stroke,
                    offset: offset()?,
                },
                HealKind::Smudge => Retouch::Smudge {
                    stroke,
                    strength: settings.opacity,
                },
                HealKind::Dodge => Retouch::Dodge { stroke },
                HealKind::Blur => Retouch::BlurBrush { stroke },
                HealKind::Sharpen => Retouch::SharpenBrush { stroke },
                HealKind::Liquify => Retouch::Liquify {
                    stroke,
                    mode: settings.liquify,
                },
                HealKind::Burn => Retouch::Burn { stroke },
                HealKind::Sponge => Retouch::Sponge {
                    stroke,
                    saturate: settings.saturate,
                },
                HealKind::RedEye => Retouch::RedEye {
                    center: first,
                    radius: size / 2.0,
                },
            }),
            _ => return None,
        })
    }

    /// Adds `op` to the picture as step `step`, or rewrites that step while a
    /// stroke is still being drawn. Returns the step's id.
    pub fn put_stroke(&mut self, id: LayerId, step: Option<u64>, op: Op) -> Option<u64> {
        let new = Step {
            mask: self.area_of(id).cloned(),
            ..Step::new(op)
        };
        if let Some(step) = step {
            self.run(Command::UpdateEdit {
                id,
                step: Box::new(Step { id: step, ..new }),
            });
            return Some(step);
        }
        self.run(Command::AddEdit {
            id,
            step: Box::new(new),
        });
        let edits = self.doc.layer(id)?.props(self.active).edits;
        edits.steps.iter().map(|s| s.id).max()
    }

    /// Rebuilds what is selected from what surrounds it.
    pub fn content_aware_fill(&mut self) {
        for (id, props, asset) in self.selected_images() {
            let Some(region) = self.area_of(id).cloned() else {
                continue;
            };
            // Filled once at full size, so the exported file is what is seen.
            let source = photo::source(&asset);
            let shown = render(&source, &props.edits, 1.0);
            let Some(patch) = bake_fill(&shown, &source, &region) else {
                continue;
            };
            self.run_step([Command::AddEdit {
                id,
                step: Box::new(Step::new(Op::Retouch(patch))),
            }]);
        }
    }

    // ----- selections and masks ------------------------------------------

    /// What is selected of picture `id`, while that layer is selected.
    pub fn area_of(&self, id: LayerId) -> Option<&MaskSpec> {
        self.area
            .as_ref()
            .filter(|a| a.layer == id && self.selection.contains(&id))
            .map(|a| &*a.mask)
    }

    /// Adds a shape to what is selected of `id`, takes it away, or starts afresh.
    pub fn select_area(&mut self, id: LayerId, shape: MaskShape, combine: Combine) {
        let mut mask = match combine {
            Combine::Replace => MaskSpec::default(),
            _ => self.area_of(id).cloned().unwrap_or_default(),
        };
        mask.parts.push(MaskPart { combine, shape });
        self.area = Some(Area {
            layer: id,
            mask: Arc::new(mask),
        });
    }

    /// Keeps what the magic wand or Quick Selection found on the full picture,
    /// so the canvas and the exported file agree on it.
    pub fn settle_area(&mut self) {
        let Some(area) = &self.area else {
            return;
        };
        let props = self.doc.layer(area.layer).map(|l| l.props(self.active));
        let asset = props.and_then(|p| self.doc.asset(p.asset?).cloned());
        let Some(asset) = asset else {
            return;
        };
        let spreading = |p: &MaskPart| {
            matches!(
                p.shape,
                MaskShape::MagicWand { .. } | MaskShape::Quick { .. }
            )
        };
        if !area.mask.parts.iter().any(spreading) {
            return;
        }
        let source = photo::source(&asset);
        if let Some(area) = &mut self.area {
            for part in &mut Arc::make_mut(&mut area.mask).parts {
                if let Some(shape) = part.shape.settled(&source) {
                    part.shape = shape;
                }
            }
        }
    }

    /// Select > Subject: what stands out from the backdrop of the selected picture.
    pub fn select_subject(&mut self) -> bool {
        let Some(&(id, ..)) = self.selected_images().first() else {
            return false;
        };
        self.selection = vec![id];
        self.select_area(id, MaskShape::Subject, Combine::Replace);
        self.tool = Tool::Area;
        true
    }

    /// Widens or narrows the colours already picked by Colour range.
    pub fn set_fuzziness(&mut self, value: f32) {
        self.fuzziness = value;
        if let Some(area) = &mut self.area {
            let mask = Arc::make_mut(&mut area.mask);
            for part in &mut mask.parts {
                if let MaskShape::ColorRange { fuzziness, .. } = &mut part.shape {
                    *fuzziness = value;
                }
            }
        }
    }

    /// Lets go of the selected part of a picture, keeping it for `reselect_area`.
    pub fn deselect_area(&mut self) {
        if let Some(area) = self.area.take() {
            self.last_area = Some(area);
        }
    }

    /// Photoshop's Reselect: brings back the part last let go of, and its layer.
    pub fn reselect_area(&mut self) {
        let Some(area) = self.last_area.clone() else {
            return;
        };
        if self.area.is_none() && self.doc.layer(area.layer).is_some() {
            self.selection = vec![area.layer];
            self.area = Some(area);
        }
    }

    pub fn invert_area(&mut self) {
        if let Some(area) = &mut self.area {
            let mask = Arc::make_mut(&mut area.mask);
            mask.invert = !mask.invert;
        }
    }

    /// Photoshop's "Layer via Copy": what is selected of a picture goes on a
    /// new layer in the same place, in every format. False without a selection.
    pub fn copy_selection_to_layer(&mut self) -> bool {
        self.selection_to_layer(false)
    }

    /// "Layer via Cut": the same, and what was selected leaves the old layer.
    pub fn cut_selection_to_layer(&mut self) -> bool {
        self.selection_to_layer(true)
    }

    fn selection_to_layer(&mut self, cut: bool) -> bool {
        let made = self.lift_selection(cut);
        self.commit();
        made
    }

    /// The selection becomes a layer of its own, left as the start of an edit in
    /// progress, so that dragging it away is one undo step with the lifting.
    pub fn lift_selection(&mut self, cut: bool) -> bool {
        let Some(area) = self.area.clone() else {
            return false;
        };
        if !self.selection.contains(&area.layer) {
            return false;
        }
        let rest = cut
            .then(|| self.cleared_mask(area.layer, (*area.mask).clone()))
            .flatten();
        self.commit();
        let made = self.run(Command::Duplicate {
            ids: vec![area.layer],
            offset: 0.0,
        });
        let [copy] = made[..] else {
            return false;
        };
        // A mask that one format changed would hide the selection's own.
        let formats: Vec<_> = self.doc.formats.iter().map(|f| f.id).collect();
        let mask = Value::Mask(Some(area.mask));
        for format in formats {
            let at = Target {
                format,
                scope: Scope::All,
            };
            let commands = [
                Command::ResetProp {
                    id: copy,
                    prop: Prop::Mask,
                },
                Command::Set {
                    id: copy,
                    value: mask.clone(),
                },
            ];
            for command in commands {
                if let Err(error) = self.change(|doc, _| command.apply(doc, at)) {
                    self.say(error);
                }
            }
        }
        if let Some(rest) = rest {
            let everywhere = Target {
                format: self.active,
                scope: Scope::All,
            };
            let command = Command::Set {
                id: area.layer,
                value: Value::Mask(Some(Arc::new(rest))),
            };
            if let Err(error) = self.change(|doc, _| command.apply(doc, everywhere)) {
                self.say(error);
            }
        }
        self.area = None;
        self.selection = made;
        self.say("The selection is now a layer of its own.");
        true
    }

    /// The mask that leaves layer `id` without what `hole` selects.
    fn cleared_mask(&self, id: LayerId, hole: MaskSpec) -> Option<MaskSpec> {
        let layer = self.doc.layer(id)?;
        let nested = |combine, mask| MaskPart {
            combine,
            shape: MaskShape::Nested {
                mask: Box::new(mask),
            },
        };
        let mut mask = match layer.props(self.active).mask.as_deref() {
            None => MaskSpec::default(),
            // A soft or inverted mask would do the same to the hole. A removed
            // background's rim is too thin to matter, and its slider stays.
            Some(old)
                if old.invert
                    || old.density < 1.0
                    || old.refine > 0.0
                    || (old.grow != 0.0 || old.feather > 0.0)
                        && !old
                            .parts
                            .iter()
                            .any(|p| matches!(p.shape, MaskShape::NotBackground { .. })) =>
            {
                MaskSpec {
                    parts: vec![nested(Combine::Replace, old.clone())],
                    ..MaskSpec::default()
                }
            }
            Some(old) => old.clone(),
        };
        mask.parts.push(nested(Combine::Subtract, hole));
        Some(mask)
    }

    /// Delete with a selection, as in Photoshop: what is selected goes and the
    /// layer stays. It is masked, not destroyed. False without a selection.
    pub fn clear_selection(&mut self) -> bool {
        let Some(area) = &self.area else {
            return false;
        };
        let Some(hole) = self.area_of(area.layer).cloned() else {
            return false;
        };
        let id = area.layer;
        let Some(mask) = self.cleared_mask(id, hole) else {
            return false;
        };
        self.run_step([Command::Set {
            id,
            value: Value::Mask(Some(Arc::new(mask))),
        }]);
        true
    }

    /// Photoshop's Alt+Delete: paints what is selected in the brush's colour, as
    /// an edit that can be removed later. False without a selection.
    pub fn fill_selection(&mut self) -> bool {
        let Some(area) = &self.area else {
            return false;
        };
        let Some(region) = self.area_of(area.layer).cloned() else {
            return false;
        };
        let id = area.layer;
        let [r, g, b] = self.brush.color;
        let step = Step::new(Op::Fill {
            color: [r, g, b, 255],
        });
        self.run_step([Command::AddEdit {
            id,
            step: Box::new(step.masked(region)),
        }]);
        true
    }

    /// Hides everything outside the selection, without deleting it.
    pub fn mask_to_area(&mut self) {
        let Some(area) = self.area.take() else {
            return;
        };
        self.run_step([Command::Set {
            id: area.layer,
            value: Value::Mask(Some(area.mask)),
        }]);
    }

    pub fn set_mask(&mut self, id: LayerId, mask: Option<MaskSpec>) {
        self.run(Command::Set {
            id,
            value: Value::Mask(mask.map(Arc::new)),
        });
    }

    /// A mask that fades the selected pictures out towards the bottom or the top.
    pub fn fade(&mut self, downwards: bool) {
        let images = self.selected_images();
        let format = self.active;
        let commands: Vec<_> = images
            .into_iter()
            .filter_map(|(id, props, asset)| {
                let rect = self.rect(id, format)?;
                let at = |v| photo::source_point(&asset, &props, rect.w / rect.h, 0.5, v);
                let (from, to) = if downwards {
                    (at(0.5), at(1.0))
                } else {
                    (at(0.5), at(0.0))
                };
                let mask = MaskSpec {
                    parts: vec![MaskPart {
                        combine: Combine::Replace,
                        shape: MaskShape::LinearGradient { from, to },
                    }],
                    ..MaskSpec::default()
                };
                Some(Command::Set {
                    id,
                    value: Value::Mask(Some(Arc::new(mask))),
                })
            })
            .collect();
        self.run_step(commands);
    }

    pub fn set_framing(&mut self, id: LayerId, framing: Framing) {
        self.run(Command::Set {
            id,
            value: Value::Framing(framing),
        });
    }

    pub fn set_focus(&mut self, id: LayerId, focus: [f32; 2]) {
        self.run(Command::Set {
            id,
            value: Value::Focus(focus),
        });
    }

    /// Moves the part that shows towards what looks like the subject.
    pub fn focus_on_subject(&mut self) {
        for (id, _, asset) in self.selected_images() {
            let at = suggest_focus(&photo::source(&asset));
            self.set_focus(id, [at.x, at.y]);
        }
    }

    pub fn image_op(&mut self, op: ImageOp) {
        let images = self.selected_images();
        if images.is_empty() {
            self.say("Select an image first.");
            return;
        }
        self.commit();
        match op {
            ImageOp::BlackAndWhite => {
                let tool = Op::Adjust(black_and_white());
                let on = panel_step(&images[0].1.edits, &tool, self.area_of(images[0].0)).is_some();
                self.set_adjustment(&tool, (!on).then(|| tool.clone()));
            }
            ImageOp::Invert => {
                let tool = Op::Adjust(Adjustment::Invert);
                let on = panel_step(&images[0].1.edits, &tool, self.area_of(images[0].0)).is_some();
                self.set_adjustment(&tool, (!on).then(|| tool.clone()));
            }
            _ => {
                for (id, props, asset) in images {
                    self.image_op_on(op, id, &props, &asset);
                }
            }
        }
        self.commit();
    }

    fn image_op_on(&mut self, op: ImageOp, id: LayerId, props: &Props, asset: &Arc<Asset>) {
        let (framing, focus) = (props.framing, props.focus);
        match op {
            ImageOp::RemoveBackground => {
                // A plain backdrop is taken away by its colour; anything busier
                // is left to what Select subject finds.
                let plain = select::plain_rim(&photo::source(asset), BACKGROUND_TOLERANCE);
                // A mask that is there already, such as a fade, stays.
                let mut mask = match &props.mask {
                    Some(old) if !old.invert => (**old).clone(),
                    _ => {
                        // Trim the rim of background colour around the subject.
                        let rim = asset.width().max(asset.height()) as f32 / 2000.0;
                        if plain {
                            MaskSpec {
                                grow: -rim,
                                feather: rim,
                                ..MaskSpec::default()
                            }
                        } else {
                            MaskSpec::default()
                        }
                    }
                };
                let cut = |p: &MaskPart| {
                    matches!(
                        p.shape,
                        MaskShape::NotBackground { .. } | MaskShape::Subject
                    )
                };
                if !mask.parts.iter().any(cut) {
                    let combine = if mask.parts.is_empty() {
                        Combine::Replace
                    } else {
                        Combine::Intersect
                    };
                    let shape = if plain {
                        MaskShape::NotBackground {
                            tolerance: BACKGROUND_TOLERANCE,
                        }
                    } else {
                        MaskShape::Subject
                    };
                    mask.parts.push(MaskPart { combine, shape });
                    self.set_mask(id, Some(mask));
                }
            }
            ImageOp::FlipHorizontal => {
                self.set_framing(
                    id,
                    Framing {
                        flip_h: !framing.flip_h,
                        ..framing
                    },
                );
                self.set_focus(id, [1.0 - focus[0], focus[1]]);
            }
            ImageOp::FlipVertical => {
                self.set_framing(
                    id,
                    Framing {
                        flip_v: !framing.flip_v,
                        ..framing
                    },
                );
                self.set_focus(id, [focus[0], 1.0 - focus[1]]);
            }
            ImageOp::RotateLeft | ImageOp::RotateRight => {
                let (framing, focus) = turned(framing, focus, op == ImageOp::RotateRight);
                self.set_framing(id, framing);
                self.set_focus(id, focus);
                // The box turns with the picture, about its middle.
                let placed = self
                    .doc
                    .layer(id)
                    .and_then(|l| l.placements.get(&self.active))
                    .map(|p| p.rect);
                if let Some(r) = placed {
                    let (cx, cy) = r.center();
                    let rect = tandem_core::Rect::new(cx - r.h / 2.0, cy - r.w / 2.0, r.h, r.w);
                    self.run(Command::SetRect { id, rect });
                }
            }
            ImageOp::AutoTone | ImageOp::AutoContrast => {
                let source = photo::source(asset);
                let levels = if op == ImageOp::AutoTone {
                    auto_tone(&source)
                } else {
                    auto_contrast(&source)
                };
                let levels = Op::Adjust(levels);
                let selection = std::mem::replace(&mut self.selection, vec![id]);
                self.set_adjustment(&levels, Some(levels.clone()));
                self.selection = selection;
            }
            ImageOp::ResetCrop => {
                self.set_framing(id, Framing::default());
                self.set_focus(id, [0.5, 0.5]);
            }
            ImageOp::ResetAdjustments => {
                for step in &props.edits.steps {
                    self.run(Command::RemoveEdit { id, step: step.id });
                }
            }
            ImageOp::BlackAndWhite | ImageOp::Invert => {}
        }
    }
}

pub fn black_and_white() -> Adjustment {
    Adjustment::BlackAndWhite {
        reds: 40.0,
        yellows: 60.0,
        greens: 40.0,
        cyans: 60.0,
        blues: 20.0,
        magentas: 80.0,
        tint: None,
    }
}

/// The corners of a picture that has not been distorted.
const WHOLE: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

/// What an edit is called in the list of edits.
pub fn edit_name(op: &Op) -> String {
    if matches!(op, Op::Filter(Filter::Perspective { .. })) {
        return tr("Distort").to_string();
    }
    if let Op::Retouch(Retouch::Patch { from_fill, .. }) = op {
        return if *from_fill {
            tr("Content-aware fill").to_string()
        } else {
            tr("Removed object").to_string()
        };
    }
    let (kind, fallback) = match op {
        Op::Adjust(a) => (serde_kind(a), tr("Adjustment")),
        Op::Filter(f) => (serde_kind(f), tr("Filter")),
        Op::Retouch(r) => (serde_kind(r), tr("Retouch")),
        Op::Fill { .. } => (None, tr("Colour fill")),
        Op::Gradient { .. } => (None, tr("Gradient")),
        Op::Paint { .. } => (None, tr("Brush")),
        Op::Erase { .. } => (None, tr("Eraser")),
    };
    kind.and_then(|k| {
        tandem_core::raster_tools::catalog()
            .into_iter()
            .find(|t| t.id == k)
            .map(|t| tr(t.label).to_string())
    })
    .unwrap_or_else(|| fallback.to_string())
}

/// The `type` tag an edit is saved with.
fn serde_kind<T: serde::Serialize>(value: &T) -> Option<String> {
    Some(
        serde_json::to_value(value)
            .ok()?
            .get("type")?
            .as_str()?
            .to_string(),
    )
}

/// The filter the Sharpen slider drives.
pub fn sharpen(amount: f32) -> Op {
    Op::Filter(Filter::Sharpen { amount })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Document, Scope, TextEngine};

    fn editor_with_photo() -> (Editor, LayerId) {
        let mut editor = Editor::new(Document::new_social(), TextEngine::new());
        let mut png = Vec::new();
        {
            let pixels = [128u8; 8 * 4 * 4];
            let mut encoder = png::Encoder::new(&mut png, 8, 4);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&pixels)
                .unwrap();
        }
        let id = editor.add_image("photo.png", png, None).unwrap();
        (editor, id)
    }

    fn props(editor: &Editor, id: LayerId) -> Props {
        editor.doc.layer(id).unwrap().props(editor.active)
    }

    #[test]
    fn flip_turns_a_picture_over_too() {
        let (mut editor, id) = editor_with_photo();
        editor.selection = vec![id];
        editor.flip(true);
        assert!(props(&editor, id).framing.flip_h);
        editor.flip(false);
        assert!(props(&editor, id).framing.flip_v);
    }

    #[test]
    fn a_control_adds_changes_and_removes_one_edit() {
        let (mut editor, id) = editor_with_photo();
        let tool = Op::Adjust(Adjustment::Invert);
        editor.set_adjustment(&tool, Some(tool.clone()));
        editor.set_adjustment(&tool, Some(tool.clone()));
        assert_eq!(props(&editor, id).edits.steps.len(), 1);
        editor.set_adjustment(&tool, None);
        assert!(props(&editor, id).edits.is_empty());
    }

    #[test]
    fn rotating_turns_the_box_and_undoes_in_one_step() {
        let (mut editor, id) = editor_with_photo();
        let rect = |e: &Editor| e.doc.layer(id).unwrap().placements[&e.active].rect;
        let before = rect(&editor);
        editor.image_op(ImageOp::RotateRight);
        assert_eq!((rect(&editor).w, rect(&editor).h), (before.h, before.w));
        assert_eq!(props(&editor, id).framing.angle, 90.0);
        editor.undo();
        assert_eq!(rect(&editor), before);
        assert_eq!(props(&editor, id).framing, Framing::default());
    }

    #[test]
    fn edits_in_one_format_stay_there() {
        let (mut editor, id) = editor_with_photo();
        editor.scope = Scope::Format;
        editor.image_op(ImageOp::Invert);
        let other = editor.doc.formats[1].id;
        assert_eq!(props(&editor, id).edits.steps.len(), 1);
        assert!(editor.doc.layer(id).unwrap().props(other).edits.is_empty());
    }

    #[test]
    fn filters_are_added_and_their_settings_changed() {
        let (mut editor, id) = editor_with_photo();
        for tool in catalog().into_iter().filter(|t| t.op == "filter") {
            editor.add_filter(tool.id);
        }
        let edits = editor.doc.layer(id).unwrap().props(editor.active).edits;
        let filters = catalog().iter().filter(|t| t.op == "filter").count();
        assert_eq!(edits.steps.len(), filters);
        // Every setting of every filter can be written back as it is.
        for step in &edits.steps {
            for (param, value) in settings(&step.op).map(|s| s.1).unwrap_or_default() {
                let same = with_setting(step, param.name, value).expect(param.name);
                assert_eq!(same.id, step.id);
            }
        }
        let blur = &edits.steps[0];
        let stronger = with_setting(blur, "radius", json!(20.0)).unwrap();
        assert_eq!(settings(&stronger.op).unwrap().1[0].1, json!(20.0));
        assert!(with_setting(blur, "radius", json!(-1.0)).is_none());
    }

    #[test]
    fn edits_made_with_a_selection_stay_inside_it() {
        let (mut editor, id) = editor_with_photo();
        let rect = MaskShape::Rect {
            rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        };
        editor.select_area(id, rect, Combine::Replace);
        let area = editor.area_of(id).cloned().unwrap();
        editor.add_filter("gaussian_blur");
        let tool = Op::Adjust(Adjustment::Invert);
        editor.set_adjustment(&tool, Some(tool.clone()));
        let edits = props(&editor, id).edits;
        assert_eq!(edits.steps.len(), 2);
        assert!(edits.steps.iter().all(|s| s.mask.as_ref() == Some(&area)));
        // The panel's controls act on the selection's own edits, not the picture's.
        assert!(panel_step(&edits, &tool, None).is_none());
        assert!(panel_step(&edits, &tool, Some(&area)).is_some());

        editor.mask_to_area();
        assert_eq!(editor.area, None);
        assert_eq!(props(&editor, id).mask.as_deref(), Some(&area));
        editor.undo();
        assert_eq!(props(&editor, id).mask, None);
        editor.fade(true);
        assert!(props(&editor, id).mask.is_some());
    }

    #[test]
    fn a_selection_copies_to_its_own_layer_in_every_format() {
        let (mut editor, id) = editor_with_photo();
        assert!(!editor.copy_selection_to_layer());
        let rect = MaskShape::Rect {
            rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        };
        editor.select_area(id, rect, Combine::Replace);
        let area = editor.area_of(id).cloned().unwrap();
        // Even while editing one format only.
        editor.scope = Scope::Format;
        assert!(editor.copy_selection_to_layer());
        let [copy] = editor.selection[..] else {
            panic!("the copy is selected");
        };
        assert_ne!(copy, id);
        assert_eq!(editor.area, None);
        for format in &editor.doc.formats {
            let shown = editor.doc.layer(copy).unwrap().props(format.id);
            assert_eq!(shown.mask.as_deref(), Some(&area));
            assert_eq!(editor.doc.layer(id).unwrap().props(format.id).mask, None);
        }
        editor.undo();
        assert!(editor.doc.layer(copy).is_none());
    }

    #[test]
    fn removing_the_background_keeps_a_mask_that_was_there() {
        let (mut editor, id) = editor_with_photo();
        editor.fade(true);
        editor.image_op(ImageOp::RemoveBackground);
        editor.image_op(ImageOp::RemoveBackground);
        let mask = props(&editor, id).mask.unwrap();
        assert_eq!(mask.parts.len(), 2);
        assert_eq!(mask.parts[1].combine, Combine::Intersect);
        editor.undo();
        assert_eq!(props(&editor, id).mask.unwrap().parts.len(), 1);
    }

    #[test]
    fn delete_clears_the_selection_and_keeps_the_layer() {
        let (mut editor, id) = editor_with_photo();
        assert!(!editor.clear_selection());
        let rect = MaskShape::Rect {
            rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        };
        editor.select_area(id, rect, Combine::Replace);
        assert!(editor.clear_selection());
        let mask = props(&editor, id).mask.unwrap();
        assert_eq!(mask.parts.len(), 1);
        assert_eq!(mask.parts[0].combine, Combine::Subtract);
        assert!(editor.doc.layer(id).is_some());
        editor.undo();
        assert_eq!(props(&editor, id).mask, None);

        // A removed background stays where its slider can find it.
        editor.image_op(ImageOp::RemoveBackground);
        editor.select_area(
            id,
            MaskShape::Rect {
                rect: Rect::new(0.0, 0.0, 4.0, 4.0),
            },
            Combine::Replace,
        );
        assert!(editor.clear_selection());
        let parts = props(&editor, id).mask.unwrap().parts.clone();
        assert!(matches!(parts[0].shape, MaskShape::NotBackground { .. }));
        assert_eq!(parts[1].combine, Combine::Subtract);
    }

    #[test]
    fn a_selection_fills_with_the_brush_colour() {
        let (mut editor, id) = editor_with_photo();
        assert!(!editor.fill_selection());
        let rect = MaskShape::Rect {
            rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        };
        editor.select_area(id, rect, Combine::Replace);
        let area = editor.area_of(id).cloned().unwrap();
        editor.brush.color = [200, 10, 20];
        assert!(editor.fill_selection());
        let steps = props(&editor, id).edits.steps.clone();
        let red = Op::Fill {
            color: [200, 10, 20, 255],
        };
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].op, red);
        assert_eq!(steps[0].mask.as_ref(), Some(&area));
        editor.undo();
        assert!(props(&editor, id).edits.steps.is_empty());
    }

    #[test]
    fn a_picture_mask_takes_the_brush_only_when_asked() {
        let (mut editor, id) = editor_with_photo();
        editor.tool = Tool::Brush;
        editor.masking = Some(id);
        // Without a mask the brush paints the picture as usual.
        assert_eq!(editor.painted_mask(), None);
        editor.fade(true);
        assert_eq!(editor.painted_mask(), Some(id));
        editor.tool = Tool::Move;
        assert_eq!(editor.painted_mask(), None);
        editor.tool = Tool::Eraser;
        editor.masking = None;
        assert_eq!(editor.painted_mask(), None);
    }

    #[test]
    fn fuzziness_changes_the_colours_already_picked() {
        let (mut editor, id) = editor_with_photo();
        let red = MaskShape::ColorRange {
            color: [255, 0, 0],
            fuzziness: 10.0,
        };
        editor.select_area(id, red, Combine::Replace);
        editor.set_fuzziness(80.0);
        let parts = &editor.area_of(id).unwrap().parts;
        assert!(matches!(
            parts[0].shape,
            MaskShape::ColorRange { fuzziness, .. } if fuzziness == 80.0
        ));
    }

    #[test]
    fn a_selection_cut_to_a_layer_leaves_a_hole_in_one_step() {
        let (mut editor, id) = editor_with_photo();
        assert!(!editor.cut_selection_to_layer());
        let rect = MaskShape::Rect {
            rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        };
        editor.select_area(id, rect, Combine::Replace);
        assert!(editor.cut_selection_to_layer());
        let [copy] = editor.selection[..] else {
            panic!("the new layer is selected");
        };
        let hole = props(&editor, id).mask.unwrap();
        assert_eq!(hole.parts[0].combine, Combine::Subtract);
        editor.undo();
        assert!(editor.doc.layer(copy).is_none());
        assert_eq!(props(&editor, id).mask, None);
    }

    #[test]
    fn a_lifted_selection_moves_in_the_same_undo_step() {
        let (mut editor, id) = editor_with_photo();
        let rect = MaskShape::Rect {
            rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        };
        editor.select_area(id, rect, Combine::Replace);
        assert!(editor.lift_selection(true));
        let [copy] = editor.selection[..] else {
            panic!("the new layer is selected");
        };
        editor.run(Command::ResetProp {
            id: copy,
            prop: Prop::Visible,
        });
        editor.commit();
        editor.undo();
        assert!(editor.doc.layer(copy).is_none());
        assert_eq!(props(&editor, id).mask, None);
    }

    #[test]
    fn an_adjustment_is_added_once_and_filters_stack() {
        let (mut editor, id) = editor_with_photo();
        editor.add_filter("curves");
        editor.add_filter("curves");
        editor.commit();
        assert_eq!(props(&editor, id).edits.steps.len(), 1);
        assert_eq!(editor.reveal, Some(props(&editor, id).edits.steps[0].id));
        editor.add_filter("gaussian_blur");
        editor.add_filter("gaussian_blur");
        assert_eq!(props(&editor, id).edits.steps.len(), 3);
        assert_eq!(editor.reveal, Some(props(&editor, id).edits.steps[2].id));
        // Every adjustment the menus offer can be added.
        for tool in [
            "levels",
            "hue_saturation",
            "color_balance",
            "photo_filter",
            "channel_mixer",
            "gradient_map",
            "black_and_white",
            "posterize",
            "threshold",
        ] {
            let before = props(&editor, id).edits.steps.len();
            editor.add_filter(tool);
            assert_eq!(props(&editor, id).edits.steps.len(), before + 1, "{tool}");
        }
    }

    #[test]
    fn a_stroke_is_one_edit_and_one_undo_step_however_long() {
        let (mut editor, id) = editor_with_photo();
        editor.tool = Tool::Brush;
        let points = vec![Point::new(1.0, 1.0), Point::new(3.0, 1.0)];
        editor.commit();
        let op = editor.stroke_edit(points[..1].to_vec(), 4.0).unwrap();
        let step = editor.put_stroke(id, None, op);
        let op = editor.stroke_edit(points, 4.0).unwrap();
        assert_eq!(editor.put_stroke(id, step, op), step);
        editor.commit();
        let steps = &props(&editor, id).edits.steps;
        assert_eq!(steps.len(), 1);
        assert!(matches!(&steps[0].op, Op::Paint { stroke, .. } if stroke.points.len() == 2));
        editor.undo();
        assert!(props(&editor, id).edits.is_empty());
    }

    #[test]
    fn copying_tools_need_a_place_to_copy_from() {
        let (mut editor, id) = editor_with_photo();
        let points = vec![Point::new(1.0, 1.0)];
        editor.tool = Tool::Clone;
        assert!(editor.stroke_edit(points.clone(), 4.0).is_none());
        editor.clone_from = Some(CloneSource {
            layer: id,
            format: editor.active,
            at: (0.0, 0.0),
            pixel: Point::new(5.0, 1.0),
            offset: Some((Point::new(4.0, 0.0), (4.0, 0.0))),
        });
        assert!(matches!(
            editor.stroke_edit(points.clone(), 4.0),
            Some(Op::Retouch(Retouch::CloneStamp { offset, .. })) if offset.x == 4.0
        ));
        editor.tool = Tool::Heal;
        for heal in [
            HealKind::Spot,
            HealKind::Healing,
            HealKind::Smudge,
            HealKind::RedEye,
            HealKind::Dodge,
            HealKind::Burn,
            HealKind::Sponge,
            HealKind::Blur,
            HealKind::Sharpen,
            HealKind::Liquify,
        ] {
            editor.brush.heal = heal;
            assert!(
                editor.stroke_edit(points.clone(), 4.0).is_some(),
                "{heal:?}"
            );
        }
    }

    #[test]
    fn a_part_let_go_of_can_be_selected_again() {
        let (mut editor, id) = editor_with_photo();
        editor.selection = vec![id];
        editor.select_area(id, MaskShape::All, Combine::Replace);
        editor.deselect_area();
        assert!(editor.area.is_none());
        editor.selection.clear();
        editor.reselect_area();
        assert_eq!(editor.selection, vec![id]);
        assert!(editor.area_of(id).is_some());

        editor.deselect_area();
        editor.delete_selected();
        editor.reselect_area();
        assert!(editor.area.is_none());
    }

    /// A wand that worked out its selection anew at each size picked a fifth of
    /// this photo differently on the canvas and in the exported file.
    #[test]
    fn a_wand_selection_is_the_same_at_canvas_size_and_full_size() {
        use tandem_core::raster_tools::{Image, Mask};
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let photo = include_bytes!("../../tandem-templates/assets/photos/otter.jpg");
        let id = editor.add_image("otter.jpg", photo.to_vec(), None).unwrap();
        editor.selection = vec![id];
        let wand = MaskShape::MagicWand {
            x: 100.0,
            y: 100.0,
            tolerance: 32,
            contiguous: true,
        };
        editor.select_area(id, wand, Combine::Replace);
        editor.settle_area();

        let props = props(&editor, id);
        let asset = editor.doc.asset(props.asset.unwrap()).unwrap().clone();
        let mask = editor.area_of(id).unwrap();
        let full = mask.render(&photo::source(&asset), 1.0);
        let level = asset.level(2);
        let small = Image {
            width: level.width(),
            height: level.height(),
            data: level.data().to_vec().into(),
        };
        let scale = small.width as f32 / asset.width() as f32;
        let canvas = mask.render(&small, scale);
        let share = |m: &Mask| {
            let sum: u64 = m.data.iter().map(|&v| u64::from(v)).sum();
            sum as f64 / 255.0 / m.data.len() as f64
        };
        assert!(share(&full) > 0.1 && share(&full) < 0.9);
        assert!((share(&full) - share(&canvas)).abs() < 0.005);
    }

    /// A faded patch in a cut-out shows as a ghost of the backdrop, so nearly
    /// every pixel is in or out. This photo, with a soft backdrop close to the
    /// animal's colours, is one the network doubts in places.
    #[test]
    fn a_cut_out_has_few_half_seen_pixels() {
        let photo = include_bytes!("../../tandem-templates/assets/photos/sloth.jpg");
        let asset = Arc::new(Asset::decode("sloth.jpg", photo.to_vec()).unwrap());
        let spec = MaskSpec {
            parts: vec![MaskPart {
                combine: Combine::Replace,
                shape: MaskShape::Subject,
            }],
            ..MaskSpec::default()
        };
        let mask = spec.render(&photo::source(&asset), 1.0);
        let seen = mask.data.iter().filter(|&&v| v > 127).count();
        let half = mask.data.iter().filter(|v| (32..224).contains(*v)).count();
        assert!(seen * 10 > mask.data.len(), "the animal is kept");
        assert!(half * 100 < seen * 12, "{half} half seen against {seen}");
    }
}
