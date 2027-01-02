//! Path layers: their geometry is stored in a unit box and stretched over the
//! placement rectangle of each format, so it adapts and can be overridden like
//! any other property.

use serde::{Deserialize, Serialize};
use tandem_i18n::{fill, noop, tr, trf};
use vector_tools::boolean::{self, BooleanOp};
use vector_tools::edit::{AnchorRef, join, round_corners};
pub use vector_tools::effects::Warp;
use vector_tools::effects::{
    Envelope, corners_hold, free_distort, perspective, pucker_bloat, roughen, skew, twirl, warp,
    zig_zag,
};
use vector_tools::offset::offset;
use vector_tools::shapes::Shape;
use vector_tools::simplify::{SimplifyOptions, add_midpoints, simplify, smooth};
use vector_tools::stroke::{Join, outline};
use vector_tools::{Affine, FillRule, Path, Point, Rect as KRect};

use crate::geom::Rect;
use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
use crate::props::{Brush, FillStyle, LineStyle, Prop, Props, Value};
use crate::text::TextEngine;

/// What a shape has become in each format; none where nothing is left of it.
type Shaped = Vec<(FormatId, Option<(Path, Rect)>)>;

/// Smallest box side, in pixels, so that straight lines can still be resized.
const MIN_SIDE: f64 = 1.0;

/// Splits a path in format pixels into its unit-box form and its box.
pub fn split(path: &Path) -> Option<(Path, Rect)> {
    if !path.is_finite() {
        return None;
    }
    let mut b = path.bounds()?;
    if b.width() < MIN_SIDE {
        b = b.inflate((MIN_SIDE - b.width()) / 2.0, 0.0);
    }
    if b.height() < MIN_SIDE {
        b = b.inflate(0.0, (MIN_SIDE - b.height()) / 2.0);
    }
    let unit = path.transformed(
        Affine::scale_non_uniform(1.0 / b.width(), 1.0 / b.height())
            * Affine::translate((-b.x0, -b.y0)),
    );
    let rect = Rect::new(
        b.x0 as f32,
        b.y0 as f32,
        b.width() as f32,
        b.height() as f32,
    );
    Some((unit, rect))
}

/// The stored unit-box path stretched over `rect`.
pub fn place(unit: &Path, rect: Rect) -> Path {
    unit.transformed(
        Affine::translate((f64::from(rect.x), f64::from(rect.y)))
            * Affine::scale_non_uniform(f64::from(rect.w), f64::from(rect.h)),
    )
}

/// The outline of a rectangle or ellipse layer as drawn in one box.
fn shape_of(kind: LayerKind, rect: Rect, radius: f32) -> Path {
    let r = KRect::new(0.0, 0.0, f64::from(rect.w), f64::from(rect.h));
    let shape = match kind {
        LayerKind::Ellipse => Shape::ellipse(r),
        _ => Shape::rounded_rectangle(r, f64::from(radius)),
    };
    let path = shape.to_path();
    path.transformed(Affine::scale_non_uniform(
        1.0 / r.width().max(MIN_SIDE),
        1.0 / r.height().max(MIN_SIDE),
    ))
}

/// The outline of a rectangle or ellipse stretched over its box.
pub fn shape_in(kind: LayerKind, rect: Rect, radius: f32) -> Path {
    place(&shape_of(kind, rect, radius), rect)
}

/// How far two unit paths are apart, for deciding whether a format needs its
/// own outline.
pub(crate) fn differs(a: &Path, b: &Path) -> bool {
    let points = |p: &Path| {
        p.subpaths
            .iter()
            .flat_map(|s| &s.anchors)
            .flat_map(|a| {
                [
                    a.pos,
                    a.handle_in.unwrap_or(a.pos),
                    a.handle_out.unwrap_or(a.pos),
                ]
            })
            .collect::<Vec<_>>()
    };
    let (a, b) = (points(a), points(b));
    a.len() != b.len() || a.iter().zip(&b).any(|(p, q)| p.distance(*q) > 0.002)
}

/// Something done to the geometry of a shape or path. Lengths are design
/// units, so each format gets them at its own size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum PathOp {
    /// A new shape `distance` outside the old one (inside if negative).
    Offset {
        distance: f32,
    },
    /// Turns the line into a filled shape.
    OutlineStroke,
    /// Fewer points for the same shape, within `tolerance`.
    Simplify {
        tolerance: f32,
    },
    /// Softer corners.
    Smooth,
    /// A point in the middle of every segment.
    AddPoints,
    ZigZag {
        size: f32,
        ridges: u32,
        smooth: bool,
    },
    /// Random jitter; `detail` is points per 100 units.
    Roughen {
        size: f32,
        detail: f32,
        seed: u64,
    },
    /// From -1 (points out) to 1 (sides out).
    PuckerBloat {
        amount: f32,
    },
    Twirl {
        degrees: f32,
    },
    /// Slants the shape; angles in degrees, up to 75. A positive `horizontal`
    /// moves the top right, a positive `vertical` lifts the right side.
    Skew {
        horizontal: f32,
        vertical: f32,
    },
    /// Narrows one side as if tilted away, from -0.9 to 0.9. A positive
    /// `vertical` narrows the top, a positive `horizontal` the left side.
    Perspective {
        horizontal: f32,
        vertical: f32,
    },
    /// Moves the four corners of the box around the shape each on its own:
    /// top left, top right, bottom right, bottom left, each as `[right, down]`
    /// shares of the box's width and height. The corners must stay convex.
    FreeDistort {
        corners: [[f32; 2]; 4],
    },
    /// Rounds the sharp corners between straight sides.
    RoundCorners {
        radius: f32,
    },
    /// Bends the whole shape into an envelope, such as an arch or a wave.
    /// `bend` runs from -1 to 1.
    Warp {
        shape: Warp,
        bend: f32,
    },
}

impl PathOp {
    fn check(&self) -> Result<(), String> {
        let ok = match *self {
            PathOp::Offset { distance } => distance.is_finite() && distance != 0.0,
            PathOp::Simplify { tolerance } => tolerance.is_finite() && tolerance > 0.0,
            PathOp::ZigZag { size, ridges, .. } => size.is_finite() && (1..=100).contains(&ridges),
            PathOp::Roughen { size, detail, .. } => {
                size.is_finite() && detail > 0.0 && detail <= 100.0
            }
            PathOp::PuckerBloat { amount } => amount.is_finite() && amount.abs() <= 1.0,
            PathOp::Twirl { degrees } => degrees.is_finite(),
            PathOp::Skew {
                horizontal,
                vertical,
            } => horizontal.abs() <= 75.0 && vertical.abs() <= 75.0,
            PathOp::Perspective {
                horizontal,
                vertical,
            } => horizontal.abs() <= 0.9 && vertical.abs() <= 0.9,
            PathOp::FreeDistort { corners } => {
                corners.iter().flatten().all(|v| v.abs() <= 10.0) && corners_hold(wide(corners))
            }
            PathOp::RoundCorners { radius } => radius.is_finite() && radius > 0.0,
            PathOp::Warp { bend, .. } => bend.is_finite() && bend != 0.0 && bend.abs() <= 1.0,
            PathOp::OutlineStroke | PathOp::Smooth | PathOp::AddPoints => true,
        };
        if ok {
            Ok(())
        } else {
            Err(tr("Those values are out of range.").into())
        }
    }

    fn run(&self, path: &Path, props: &Props, scale: f32) -> vector_tools::Result<Path> {
        let length = |v: f32| f64::from(v * scale);
        Ok(match *self {
            PathOp::Offset { distance } => offset(path, length(distance), Join::Miter, 4.0)?,
            PathOp::OutlineStroke => {
                let width = props.stroke_width * scale;
                if props.line.brush != Brush::None {
                    let covered = crate::brush::area(path, props.line.brush, width);
                    vector_tools::boolean::unite(&[Path::from_bez(&covered)])?
                } else {
                    outline(path, &props.line.stroke_style(width, scale))?
                }
            }
            PathOp::Simplify { tolerance } => simplify(
                path,
                SimplifyOptions {
                    tolerance: length(tolerance),
                    ..SimplifyOptions::default()
                },
            ),
            PathOp::Smooth => smooth(path, 0.5),
            PathOp::AddPoints => {
                let mut out = path.clone();
                add_midpoints(&mut out);
                out
            }
            PathOp::ZigZag {
                size,
                ridges,
                smooth,
            } => zig_zag(path, length(size), ridges, smooth),
            PathOp::Roughen { size, detail, seed } => roughen(
                path,
                length(size),
                f64::from(detail / scale.max(0.001)),
                seed,
                false,
            ),
            PathOp::PuckerBloat { amount } => pucker_bloat(path, f64::from(amount)),
            PathOp::Twirl { degrees } => twirl(path, f64::from(degrees)),
            PathOp::Skew {
                horizontal,
                vertical,
            } => skew(path, f64::from(horizontal), f64::from(vertical)),
            PathOp::Perspective {
                horizontal,
                vertical,
            } => perspective(path, f64::from(horizontal), f64::from(vertical)),
            PathOp::FreeDistort { corners } => free_distort(path, wide(corners)),
            PathOp::RoundCorners { radius } => {
                let mut rounded = path.clone();
                round_corners(&mut rounded, length(radius), None);
                rounded
            }
            PathOp::Warp { shape, bend } => warp(path, shape, f64::from(bend)),
        })
    }
}

fn wide(corners: [[f32; 2]; 4]) -> [[f64; 2]; 4] {
    corners.map(|c| c.map(f64::from))
}

/// A vector operation's reason for failing, in the language in use.
pub(crate) fn why(error: &vector_tools::Error) -> String {
    match error {
        vector_tools::Error::Invalid(text) => tr(text).to_string(),
        vector_tools::Error::Geometry(text) => tr(text).to_string(),
        other => tr(&other.to_string()).to_string(),
    }
}

/// Joins the two closest ends of open subpaths until one open subpath is left,
/// or closes that one when `close` is set.
fn join_ends(path: &mut Path, close: bool) -> vector_tools::Result<()> {
    loop {
        let ends: Vec<(AnchorRef, Point)> = path
            .subpaths
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.closed && !s.anchors.is_empty())
            .flat_map(|(subpath, s)| {
                [0, s.anchors.len() - 1]
                    .map(|anchor| (AnchorRef { subpath, anchor }, s.anchors[anchor].pos))
            })
            .collect();
        if ends.len() <= 2 {
            break;
        }
        let nearest = ends
            .iter()
            .enumerate()
            .flat_map(|(i, a)| ends[i + 1..].iter().map(move |b| (a, b)))
            .filter(|(a, b)| a.0.subpath != b.0.subpath)
            .min_by(|x, y| x.0.1.distance(x.1.1).total_cmp(&y.0.1.distance(y.1.1)));
        let Some((a, b)) = nearest else { break };
        join(path, a.0, b.0)?;
    }
    if close {
        let open = path
            .subpaths
            .iter()
            .position(|s| !s.closed && s.anchors.len() > 2);
        if let Some(subpath) = open {
            let last = path.subpaths[subpath].anchors.len() - 1;
            let (first, last) = (
                AnchorRef { subpath, anchor: 0 },
                AnchorRef {
                    subpath,
                    anchor: last,
                },
            );
            join(path, first, last)?;
        }
    }
    Ok(())
}

/// One format's share of a combined shape.
struct Combined {
    format: FormatId,
    /// Unit path and box; `None` when nothing is left in this format.
    shape: Option<(Path, Rect)>,
    custom: bool,
}

/// A warped rectangle, ellipse or path as it is drawn: the settings of a path
/// layer with the bent outline. The warp is laid over the layer on the way to
/// the screen and the files, so that the shape under it stays as it was and
/// the warp can be changed or taken off.
pub fn bent(kind: LayerKind, props: &Props, rect: Rect, scale: f32) -> Option<Props> {
    if !props.is_warped() || rect.w <= 0.0 || rect.h <= 0.0 {
        return None;
    }
    let flat = match kind {
        LayerKind::Path => place(props.outline.as_ref()?, rect),
        LayerKind::Rect | LayerKind::Ellipse => shape_in(kind, rect, props.corner_radius * scale),
        LayerKind::Text | LayerKind::Image | LayerKind::Adjustment => return None,
    };
    let warped = vector_tools::effects::warp(&flat, props.warp.shape, f64::from(props.warp.bend));
    let unit = warped.transformed(
        Affine::scale_non_uniform(1.0 / f64::from(rect.w), 1.0 / f64::from(rect.h))
            * Affine::translate((-f64::from(rect.x), -f64::from(rect.y))),
    );
    let mut props = props.clone();
    props.outline = Some(unit);
    props.warp.bend = 0.0;
    props.corner_radius = 0.0;
    Some(props)
}

impl Document {
    /// The outline a rectangle, ellipse or path layer has in a format, in its
    /// pixels.
    pub fn outline_in(&self, id: LayerId, format: FormatId) -> Option<Path> {
        let layer = self.layer(id)?;
        let p = layer.placements.get(&format)?;
        let props = layer.props(format);
        match layer.kind {
            LayerKind::Path => props.outline.map(|unit| place(&unit, p.rect)),
            LayerKind::Rect | LayerKind::Ellipse => {
                Some(shape_in(layer.kind, p.rect, props.corner_radius * p.scale))
            }
            LayerKind::Text | LayerKind::Image | LayerKind::Adjustment => None,
        }
    }

    /// `outline_in`, turned the way the layer shows in that format.
    pub fn shown_outline(&self, id: LayerId, format: FormatId) -> Option<Path> {
        let path = self.outline_in(id, format)?;
        let p = self.layer(id)?.placements.get(&format)?;
        if p.rotation == 0.0 {
            return Some(path);
        }
        let (x, y) = p.rect.center();
        let turn = Affine::rotate_about(
            f64::from(p.rotation).to_radians(),
            Point::new(f64::from(x), f64::from(y)),
        );
        Some(path.transformed(turn))
    }

    /// Applies `op` to a shape or path, separately in each format so that
    /// every one keeps its own layout. Returns the layer holding the result:
    /// a new one for an offset, or for outlining the line of a filled shape.
    pub fn reshape(
        &mut self,
        id: LayerId,
        format: FormatId,
        scope: Scope,
        op: &PathOp,
    ) -> Result<LayerId, String> {
        op.check()?;
        let layer = self.layer(id).ok_or(tr("The layer disappeared"))?;
        if layer.locked {
            return Err(trf!("{name} is locked.", name = layer.name));
        }
        if matches!(layer.kind, LayerKind::Text | LayerKind::Image) {
            return Err(tr("This works on shapes and paths.").into());
        }
        let looks = layer.props(format);
        let outlining = *op == PathOp::OutlineStroke;
        if outlining && (looks.stroke_width <= 0.0 || looks.stroke[3] == 0) {
            return Err(tr("There is no line to outline.").into());
        }

        // Work out every format before changing anything.
        let mut results = Vec::new();
        for f in &self.formats {
            let f = f.id;
            if scope == Scope::Format && f != format {
                continue;
            }
            let (Some(path), Some(p)) = (self.outline_in(id, f), layer.placements.get(&f)) else {
                continue;
            };
            let shape = op
                .run(&path, &layer.props(f), p.scale)
                .map_err(|e| trf!("That did not work on this shape: {error}", error = why(&e)))?;
            results.push((f, split(&shape)));
        }
        if results.iter().all(|r| r.1.is_none()) {
            return Err(tr("Nothing would be left of the shape.").into());
        }

        let new_layer = match *op {
            PathOp::Offset { distance } => Some(distance < 0.0),
            PathOp::OutlineStroke if looks.has_fill() => Some(true),
            _ => None,
        };
        self.convert_to_path(id)?;
        let target = match new_layer {
            Some(above) => {
                let pattern = match op {
                    PathOp::OutlineStroke => noop("{name} line"),
                    _ => noop("{name} offset"),
                };
                let index = self.layer_index(id).ok_or(tr("The layer disappeared"))?;
                let name = fill(tr(pattern), &[("name", self.layers[index].name.clone())]);
                self.copy_layer(id, name, index + usize::from(above), format, scope)?
            }
            None => id,
        };
        self.apply_shapes(target, format, scope, results)?;

        if outlining {
            // The result is filled with the line's colour and has no line.
            let solid = [
                Value::Fill(looks.stroke),
                Value::FillStyle(FillStyle::Solid),
                Value::StrokeWidth(0.0),
                Value::Line(LineStyle::default()),
            ];
            if scope == Scope::All {
                let layer = self.layer_mut(target).ok_or(tr("The layer disappeared"))?;
                for p in layer.placements.values_mut() {
                    let colour = p.overrides.stroke;
                    for prop in [Prop::Fill, Prop::FillStyle, Prop::StrokeWidth, Prop::Line] {
                        p.overrides.clear(prop);
                    }
                    if let Some(colour) = colour {
                        p.overrides.set(Value::Fill(colour));
                    }
                }
                for value in solid {
                    layer.shared.set(value);
                }
            } else {
                for value in solid {
                    self.set_prop(target, format, scope, value);
                }
            }
            if target != id {
                self.set_prop(id, format, scope, Value::StrokeWidth(0.0));
            }
        }
        Ok(target)
    }

    /// Bends the layers in `ids` so that together they fill the outline of
    /// `shape`, in each format by that format's own places and sizes. The shape
    /// is used up.
    pub fn fit_into_shape(
        &mut self,
        ids: &[LayerId],
        shape: LayerId,
        format: FormatId,
        scope: Scope,
        text: &mut TextEngine,
    ) -> Result<Vec<LayerId>, String> {
        let mut sources: Vec<LayerId> = self
            .layers
            .iter()
            .map(|l| l.id)
            .filter(|id| ids.contains(id) && *id != shape)
            .collect();
        if sources.is_empty() {
            return Err(tr("Select what to fit, and a shape above it.").into());
        }
        for &id in sources.iter().chain([&shape]) {
            let layer = self.layer(id).ok_or(tr("The layer disappeared"))?;
            if layer.locked {
                return Err(trf!("{name} is locked.", name = layer.name));
            }
            if matches!(layer.kind, LayerKind::Image | LayerKind::Adjustment) {
                return Err(tr("Only shapes, paths and texts can be fitted.").into());
            }
        }
        if self.layer(shape).is_some_and(|l| l.kind == LayerKind::Text) {
            return Err(tr("The top object must be a shape or path.").into());
        }

        // Everything is made on a copy, so that a failure changes nothing.
        let mut doc = self.clone();
        let mut i = 0;
        while i < sources.len() {
            let id = sources[i];
            if doc.layer(id).is_some_and(|l| l.kind == LayerKind::Text) {
                let had: Vec<LayerId> = doc.layers.iter().map(|l| l.id).collect();
                doc.create_outlines(id, text)?;
                // Words in several colours become several shapes.
                let made = doc.layers.iter().map(|l| l.id).filter(|n| !had.contains(n));
                let made: Vec<LayerId> = made.collect();
                if doc.layer(id).is_none() {
                    sources.remove(i);
                } else {
                    i += 1;
                }
                sources.splice(i..i, made.iter().copied());
                i += made.len();
            } else {
                doc.convert_to_path(id)?;
                i += 1;
            }
        }

        let mut results: Vec<Shaped> = sources.iter().map(|_| Vec::new()).collect();
        let formats: Vec<FormatId> = doc.formats.iter().map(|f| f.id).collect();
        for f in formats {
            if scope == Scope::Format && f != format {
                continue;
            }
            let Some(envelope) = doc.shown_outline(shape, f).and_then(|p| Envelope::new(&p)) else {
                continue;
            };
            let paths: Vec<Option<Path>> =
                sources.iter().map(|&id| doc.shown_outline(id, f)).collect();
            let Some(from) = paths
                .iter()
                .flatten()
                .filter_map(Path::bounds)
                .reduce(|a, b| a.union(b))
            else {
                continue;
            };
            for (k, path) in paths.into_iter().enumerate() {
                if let Some(path) = path {
                    results[k].push((f, split(&envelope.fit(&path, from))));
                }
            }
        }
        if results.iter().flatten().all(|r| r.1.is_none()) {
            return Err(tr("That shape has no room to fit into.").into());
        }
        for (&id, results) in sources.iter().zip(results) {
            // The turn is now part of the outline.
            if let Some(layer) = doc.layer_mut(id) {
                for (f, _) in &results {
                    if let Some(p) = layer.placements.get_mut(f) {
                        p.rotation = 0.0;
                    }
                }
            }
            doc.apply_shapes(id, format, scope, results)?;
        }
        match scope {
            Scope::All => doc.remove_layers(&[shape]),
            Scope::Format => doc.set_prop(shape, format, scope, Value::Visible(false)),
        }
        *self = doc;
        Ok(sources)
    }

    /// Puts a copy of a layer at `index` in the stack. In "This format" the
    /// copy shows only there, like anything added in one format.
    pub(crate) fn copy_layer(
        &mut self,
        id: LayerId,
        name: String,
        index: usize,
        format: FormatId,
        scope: Scope,
    ) -> Result<LayerId, String> {
        let mut layer = self.layer(id).ok_or(tr("The layer disappeared"))?.clone();
        layer.id = self.take_id();
        layer.name = name;
        if scope == Scope::Format {
            layer.shared.visible = false;
            for (f, p) in layer.placements.iter_mut() {
                p.overrides.clear(Prop::Visible);
                if *f == format {
                    p.overrides.set(Value::Visible(true));
                }
            }
        }
        let copy = layer.id;
        self.layers.insert(index.min(self.layers.len()), layer);
        Ok(copy)
    }

    /// Stores new outlines, given in the pixels of each format.
    pub(crate) fn apply_shapes(
        &mut self,
        id: LayerId,
        format: FormatId,
        scope: Scope,
        results: Shaped,
    ) -> Result<(), String> {
        let layer = self.layer_mut(id).ok_or(tr("The layer disappeared"))?;
        let home = layer.home;
        if scope == Scope::All {
            let shared = results
                .iter()
                .find(|r| r.0 == home && r.1.is_some())
                .or_else(|| results.iter().find(|r| r.1.is_some()))
                .and_then(|r| r.1.as_ref())
                .map(|(unit, _)| unit.clone());
            layer.shared.outline = shared;
        }
        for (f, shape) in results {
            let Some(p) = layer.placements.get_mut(&f) else {
                continue;
            };
            p.overrides.clear(Prop::Outline);
            match shape {
                Some((unit, rect)) => {
                    p.rect = rect.pinned(&p.rect, p.rotation);
                    let same = layer
                        .shared
                        .outline
                        .as_ref()
                        .is_some_and(|shared| !differs(&unit, shared));
                    if !same {
                        p.overrides.set(Value::Outline(Some(unit)));
                    }
                }
                None => p.overrides.set(Value::Visible(false)),
            }
        }
        // A format-only edit of a brand new layer still needs a shared shape.
        if scope == Scope::Format
            && let Some(p) = layer.placements.get(&format)
            && let Some(own) = p.overrides.outline.clone()
            && layer.shared.outline.is_none()
        {
            layer.shared.outline = own;
        }
        Ok(())
    }

    /// The pathfinder: replaces several shapes with one path, worked out
    /// separately in every format. Like Illustrator, "subtract" keeps the look
    /// of the bottom shape and the others keep that of the top one.
    pub fn combine(&mut self, ids: &[LayerId], op: BooleanOp) -> Result<LayerId, String> {
        // Bottom to top, whatever order they were picked in.
        let inputs: Vec<LayerId> = self
            .layers
            .iter()
            .filter(|l| ids.contains(&l.id))
            .map(|l| l.id)
            .collect();
        if inputs.len() < 2 {
            return Err(tr("Select two or more shapes to combine.").into());
        }
        for id in &inputs {
            let layer = self.layer(*id).ok_or(tr("The layer disappeared"))?;
            if layer.locked {
                return Err(trf!("{name} is locked.", name = layer.name));
            }
            if matches!(layer.kind, LayerKind::Text | LayerKind::Image) {
                return Err(tr("Only shapes and paths can be combined.").into());
            }
        }
        let keep = match op {
            BooleanOp::Subtract => inputs[0],
            _ => inputs[inputs.len() - 1],
        };

        // Work out every format before changing anything.
        let mut results = Vec::new();
        for format in &self.formats {
            let format = format.id;
            let visible = |id: &LayerId| self.layer(*id).is_some_and(|l| l.props(format).visible);
            let base_hidden = op == BooleanOp::Subtract && !visible(&keep);
            let shown: Vec<LayerId> = inputs.iter().copied().filter(visible).collect();
            let used = if shown.is_empty() || base_hidden {
                &inputs
            } else {
                &shown
            };
            let paths: Vec<Path> = used
                .iter()
                .filter_map(|id| self.shown_outline(*id, format))
                .collect();
            let result = match op {
                BooleanOp::Unite => boolean::unite(&paths),
                BooleanOp::Subtract => boolean::minus_front(&paths),
                BooleanOp::Intersect => boolean::intersect(&paths),
                BooleanOp::Exclude => boolean::exclude(&paths),
            }
            .map_err(|e| {
                trf!(
                    "Those shapes could not be combined: {error}",
                    error = why(&e)
                )
            })?;
            let custom = inputs.iter().any(|id| {
                self.layer(*id)
                    .and_then(|l| l.placements.get(&format))
                    .is_some_and(|p| p.custom)
            });
            results.push(Combined {
                format,
                shape: split(&result).filter(|_| !shown.is_empty() && !base_hidden),
                custom,
            });
        }

        self.store_combined(keep, &inputs, results)
    }

    /// Replaces the `inputs` with `keep`, shaped as worked out for each format.
    fn store_combined(
        &mut self,
        keep: LayerId,
        inputs: &[LayerId],
        results: Vec<Combined>,
    ) -> Result<LayerId, String> {
        let home = self.layer(keep).ok_or(tr("The layer disappeared"))?.home;
        let shared = results
            .iter()
            .find(|r| r.format == home && r.shape.is_some())
            .or_else(|| results.iter().find(|r| r.shape.is_some()))
            .and_then(|r| r.shape.as_ref())
            .map(|(unit, _)| unit.clone())
            .ok_or(tr("Those shapes leave nothing behind."))?;

        let layer = self.layer_mut(keep).ok_or(tr("The layer disappeared"))?;
        layer.kind = LayerKind::Path;
        layer.shared.outline = Some(shared.clone());
        layer.shared.corner_radius = 0.0;
        for result in results {
            let Some(p) = layer.placements.get_mut(&result.format) else {
                continue;
            };
            p.custom = result.custom;
            p.rotation = 0.0;
            p.overrides.clear(Prop::CornerRadius);
            p.overrides.clear(Prop::Outline);
            p.overrides.clear(Prop::Visible);
            let visible = result.shape.is_some();
            if visible != layer.shared.visible {
                p.overrides.set(Value::Visible(visible));
            }
            if let Some((unit, rect)) = result.shape {
                p.rect = rect;
                if differs(&unit, &shared) {
                    p.overrides.set(Value::Outline(Some(unit)));
                }
            }
        }
        self.layers
            .retain(|l| l.id == keep || !inputs.contains(&l.id));
        Ok(keep)
    }

    /// Object > Compound Path > Make: the shapes become one path, with holes
    /// where an even number of them overlap. It keeps the style of the bottom
    /// one, as in Illustrator. Works in every format.
    pub fn make_compound(&mut self, ids: &[LayerId]) -> Result<LayerId, String> {
        let inputs: Vec<LayerId> = self
            .layers
            .iter()
            .filter(|l| ids.contains(&l.id))
            .map(|l| l.id)
            .collect();
        if inputs.len() < 2 {
            return Err(tr("Select two or more shapes to make one path of.").into());
        }
        for id in &inputs {
            let layer = self.layer(*id).ok_or(tr("The layer disappeared"))?;
            if layer.locked {
                return Err(trf!("{name} is locked.", name = layer.name));
            }
            if matches!(layer.kind, LayerKind::Text | LayerKind::Image) {
                return Err(tr("Only shapes and paths can make a compound path.").into());
            }
        }
        let keep = inputs[0];
        let mut results = Vec::new();
        for format in &self.formats {
            let format = format.id;
            let visible = |id: &LayerId| self.layer(*id).is_some_and(|l| l.props(format).visible);
            let shown: Vec<LayerId> = inputs.iter().copied().filter(visible).collect();
            let used = if shown.is_empty() { &inputs } else { &shown };
            let mut all = Vec::new();
            for id in used {
                if let Some(path) = self.shown_outline(*id, format) {
                    all.extend(path.subpaths);
                }
            }
            let mut compound = Path::new(all);
            compound.fill_rule = FillRule::EvenOdd;
            let custom = inputs.iter().any(|id| {
                self.layer(*id)
                    .and_then(|l| l.placements.get(&format))
                    .is_some_and(|p| p.custom)
            });
            results.push(Combined {
                format,
                shape: split(&compound).filter(|_| !shown.is_empty()),
                custom,
            });
        }
        self.store_combined(keep, &inputs, results)
    }

    /// Object > Compound Path > Release: each piece of the path becomes a layer
    /// of its own, with the path's style. Works in every format. Returns the
    /// pieces, bottom to top.
    pub fn release_compound(&mut self, id: LayerId) -> Result<Vec<LayerId>, String> {
        let layer = self.layer(id).ok_or(tr("The layer disappeared"))?;
        if layer.locked {
            return Err(trf!("{name} is locked.", name = layer.name));
        }
        if layer.kind != LayerKind::Path {
            return Err(tr("Only a path can be released into pieces.").into());
        }
        let original = layer.clone();
        let formats: Vec<FormatId> = self.formats.iter().map(|f| f.id).collect();
        let outlines: Vec<(FormatId, Vec<vector_tools::Subpath>)> = formats
            .iter()
            .filter_map(|&f| Some((f, self.shown_outline(id, f)?.subpaths)))
            .collect();
        let count = outlines.iter().map(|o| o.1.len()).max().unwrap_or(0);
        if count < 2 {
            return Err(tr("This path is all one piece.").into());
        }
        let index = self.layer_index(id).ok_or(tr("The layer disappeared"))?;
        let mut made = vec![id];
        for i in 1..count {
            let mut piece = original.clone();
            piece.id = self.take_id();
            made.push(piece.id);
            self.layers.insert(index + i, piece);
        }
        for (i, &piece) in made.iter().enumerate() {
            let results = outlines
                .iter()
                .map(|(format, subpaths)| Combined {
                    format: *format,
                    shape: subpaths
                        .get(i)
                        .and_then(|s| split(&Path::new(vec![s.clone()]))),
                    custom: original.placements.get(format).is_some_and(|p| p.custom),
                })
                .collect();
            self.store_combined(piece, &[piece], results)?;
            // Where the path was hidden, so are its pieces.
            for &format in &formats {
                if !original.props(format).visible {
                    self.set_prop(piece, format, Scope::Format, Value::Visible(false));
                }
            }
        }
        Ok(made)
    }

    /// Object > Join: connects the nearest ends of the open paths in the given
    /// layers into one path, keeping the style of the top layer. A single open
    /// path is closed. Works in every format.
    pub fn join_paths(&mut self, ids: &[LayerId]) -> Result<LayerId, String> {
        let inputs: Vec<LayerId> = self
            .layers
            .iter()
            .filter(|l| ids.contains(&l.id))
            .map(|l| l.id)
            .collect();
        let Some(&keep) = inputs.last() else {
            return Err(tr("Select a path to join.").into());
        };
        for id in &inputs {
            let layer = self.layer(*id).ok_or(tr("The layer disappeared"))?;
            if layer.locked {
                return Err(trf!("{name} is locked.", name = layer.name));
            }
            if layer.kind != LayerKind::Path {
                return Err(tr("Only paths can be joined.").into());
            }
        }
        let home = self.layer(keep).ok_or(tr("The layer disappeared"))?.home;
        let open = |path: &Path| path.subpaths.iter().filter(|s| !s.closed).count();
        let total: usize = inputs
            .iter()
            .filter_map(|id| self.shown_outline(*id, home))
            .map(|p| open(&p))
            .sum();
        if total == 0 {
            return Err(tr("Only open paths can be joined.").into());
        }

        let mut results = Vec::new();
        for format in &self.formats {
            let format = format.id;
            let shown: Vec<LayerId> = inputs
                .iter()
                .copied()
                .filter(|id| self.layer(*id).is_some_and(|l| l.props(format).visible))
                .collect();
            let used = if shown.is_empty() { &inputs } else { &shown };
            let mut all = Vec::new();
            for id in used {
                if let Some(path) = self.shown_outline(*id, format) {
                    all.extend(path.subpaths);
                }
            }
            let mut joined = Path::new(all);
            // One piece is only closed when it was all there was to join.
            join_ends(&mut joined, total == 1)
                .map_err(|e| trf!("Those paths could not be joined: {error}", error = why(&e)))?;
            let custom = inputs.iter().any(|id| {
                self.layer(*id)
                    .and_then(|l| l.placements.get(&format))
                    .is_some_and(|p| p.custom)
            });
            results.push(Combined {
                format,
                shape: split(&joined).filter(|_| !shown.is_empty()),
                custom,
            });
        }
        self.store_combined(keep, &inputs, results)
    }

    /// Makes a rectangle or ellipse an editable path. Each format keeps the
    /// look it had; formats whose corners come out differently get their own
    /// outline.
    pub fn convert_to_path(&mut self, id: LayerId) -> Result<(), String> {
        let home = {
            let Some(layer) = self.layer(id) else {
                return Err(trf!("There is no layer {id}.", id));
            };
            match layer.kind {
                LayerKind::Rect | LayerKind::Ellipse => {}
                LayerKind::Path => return Ok(()),
                _ => return Err(tr("Only rectangles and ellipses can become paths.").into()),
            }
            layer.home
        };
        let layer = self.layer(id).ok_or(tr("The layer disappeared"))?;
        let kind = layer.kind;
        let outlines: Vec<_> = layer
            .placements
            .iter()
            .map(|(format, p)| {
                let props = layer.props(*format);
                let radius = props.corner_radius * p.scale;
                (*format, shape_of(kind, p.rect, radius))
            })
            .collect();
        let shared = outlines
            .iter()
            .find(|(f, _)| *f == home)
            .or_else(|| outlines.first())
            .map(|(_, p)| p.clone())
            .ok_or(tr("The layer is not in any format"))?;
        let layer = self.layer_mut(id).ok_or(tr("The layer disappeared"))?;
        layer.kind = LayerKind::Path;
        layer.shared.outline = Some(shared.clone());
        layer.shared.corner_radius = 0.0;
        for (format, outline) in outlines {
            if let Some(p) = layer.placements.get_mut(&format) {
                p.overrides.clear(Prop::CornerRadius);
                if differs(&outline, &shared) {
                    p.overrides.set(Value::Outline(Some(outline)));
                }
            }
        }
        Ok(())
    }
}

/// Whether the rule fills holes, for renderers.
pub fn even_odd(path: &Path) -> bool {
    path.fill_rule == FillRule::EvenOdd
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::props::{Color, Gradient, LineProfile};
    use vector_tools::Subpath;

    fn triangle(x: f64, y: f64, w: f64, h: f64) -> Path {
        Path::new(vec![Subpath::polyline(
            [(x, y + h), (x + w / 2.0, y), (x + w, y + h)],
            true,
        )])
    }

    fn setup() -> (Document, FormatId, FormatId, LayerId) {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let (unit, rect) = split(&triangle(100.0, 100.0, 200.0, 100.0)).unwrap();
        let id = doc.add_layer(
            LayerKind::Path,
            feed,
            rect,
            Props {
                outline: Some(unit),
                ..Props::default()
            },
        );
        (doc, feed, story, id)
    }

    fn rect(doc: &Document, id: LayerId, f: FormatId) -> Rect {
        doc.layer(id).unwrap().placements[&f].rect
    }

    fn edit(doc: &mut Document, format: FormatId, scope: Scope, command: Command) {
        command.apply(doc, Target { format, scope }).unwrap();
    }

    fn add(doc: &mut Document, format: FormatId, kind: LayerKind, rect: Rect) -> LayerId {
        doc.add_layer(kind, format, rect, Props::default())
    }

    #[test]
    fn a_shape_fitted_into_a_circle_fills_it_in_every_format() {
        let (mut doc, feed, story, _) = setup();
        let bar = add(
            &mut doc,
            feed,
            LayerKind::Rect,
            Rect::new(100.0, 300.0, 600.0, 100.0),
        );
        let ball = add(
            &mut doc,
            feed,
            LayerKind::Ellipse,
            Rect::new(200.0, 500.0, 400.0, 400.0),
        );
        let circles = [rect(&doc, ball, feed), rect(&doc, ball, story)];
        let command = Command::FitIntoShape {
            ids: vec![bar],
            shape: ball,
        };
        edit(&mut doc, feed, Scope::All, command);
        assert!(doc.layer(ball).is_none());
        for (f, circle) in [feed, story].into_iter().zip(circles) {
            let now = rect(&doc, bar, f);
            assert!((now.x - circle.x).abs() < 2.0 && (now.w - circle.w).abs() < 4.0);
            assert!((now.h - circle.h).abs() < 4.0, "{now:?} {circle:?}");
            // The corners of the rectangle are now on the circle.
            let path = doc.outline_in(bar, f).unwrap();
            let (cx, cy) = circle.center();
            let r = f64::from(circle.w) / 2.0;
            for anchor in path.subpaths.iter().flat_map(|s| &s.anchors) {
                let far = anchor.pos.distance(Point::new(cx.into(), cy.into()));
                assert!(far < r + 2.0, "{far} {r}");
            }
        }
    }

    #[test]
    fn words_become_outlines_before_they_are_fitted() {
        let (mut doc, feed, story, ball) = setup();
        let words = doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(100.0, 400.0, 600.0, 100.0),
            Props {
                text: "SALE".into(),
                ..Props::default()
            },
        );
        let command = Command::FitIntoShape {
            ids: vec![words],
            shape: ball,
        };
        let into = rect(&doc, ball, story);
        edit(&mut doc, story, Scope::Format, command);
        assert_eq!(doc.layer(words).unwrap().kind, LayerKind::Path);
        // Only the story is bent, and only there is the shape used up.
        let triangle = doc.layer(ball).unwrap();
        assert!(triangle.props(feed).visible);
        assert!(!triangle.props(story).visible);
        let bent = rect(&doc, words, story);
        assert!((bent.w - into.w).abs() < into.w * 0.05, "{bent:?} {into:?}");
        // The letters reach from the point of the triangle to its base.
        assert!(
            bent.h > into.h * 0.8 && bent.h < into.h * 1.02,
            "{bent:?} {into:?}"
        );
    }

    #[test]
    fn a_text_cannot_be_the_shape_to_fill() {
        let (mut doc, feed, _, shape) = setup();
        let words = add(
            &mut doc,
            feed,
            LayerKind::Text,
            Rect::new(0.0, 0.0, 300.0, 80.0),
        );
        let before = doc.clone();
        let command = Command::FitIntoShape {
            ids: vec![shape],
            shape: words,
        };
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        assert!(command.apply(&mut doc, target).is_err());
        assert_eq!(doc.layers, before.layers);
    }

    #[test]
    fn a_compound_path_has_a_hole_and_releases_back_into_pieces() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let big = Rect::new(100.0, 100.0, 600.0, 600.0);
        let small = Rect::new(300.0, 300.0, 200.0, 200.0);
        let red = Props {
            fill: [200, 0, 0, 255],
            ..Props::default()
        };
        let outer = doc.add_layer(LayerKind::Rect, feed, big, red);
        let inner = doc.add_layer(LayerKind::Ellipse, feed, small, Props::default());

        let made = doc.make_compound(&[inner, outer]).unwrap();
        assert_eq!(made, outer);
        assert_eq!(doc.layers.len(), 1);
        for f in [feed, story] {
            let path = doc.outline_in(made, f).unwrap();
            assert_eq!(path.subpaths.len(), 2);
        }
        let path = doc.outline_in(made, feed).unwrap();
        assert!(
            !path.contains(vector_tools::Point::new(400.0, 400.0)),
            "no hole"
        );
        assert!(path.contains(vector_tools::Point::new(150.0, 150.0)));

        let pieces = doc.release_compound(made).unwrap();
        assert_eq!(pieces.len(), 2);
        assert_eq!(doc.layers.len(), 2);
        for &piece in &pieces {
            assert_eq!(doc.layer(piece).unwrap().props(feed).fill, [200, 0, 0, 255]);
            assert_eq!(doc.outline_in(piece, story).unwrap().subpaths.len(), 1);
        }
        let ring = doc.outline_in(pieces[1], feed).unwrap().bounds().unwrap();
        assert!((ring.width() - 200.0).abs() < 1.0, "{ring:?}");
        assert!(doc.release_compound(pieces[0]).is_err());
    }

    #[test]
    fn split_and_place_round_trip_even_for_a_flat_line() {
        let line = Path::new(vec![Subpath::polyline([(10.0, 50.0), (90.0, 50.0)], false)]);
        let (unit, rect) = split(&line).unwrap();
        assert_eq!(rect, Rect::new(10.0, 49.5, 80.0, 1.0));
        let back = place(&unit, rect);
        assert_eq!(back.subpaths[0].anchors[1].pos.y, 50.0);
        assert!(split(&Path::default()).is_none());
    }

    #[test]
    fn a_shape_edit_reaches_followers_and_hand_placed_formats() {
        let (mut doc, feed, story, id) = setup();
        edit(
            &mut doc,
            story,
            Scope::Format,
            Command::SetRect {
                id,
                rect: Rect::new(0.0, 0.0, 400.0, 200.0),
            },
        );
        // Make the feed shape twice as wide.
        let wider = Box::new(triangle(100.0, 100.0, 400.0, 100.0));
        edit(
            &mut doc,
            feed,
            Scope::All,
            Command::SetOutline { id, path: wider },
        );
        assert_eq!(rect(&doc, id, feed).w, 400.0);
        assert_eq!(rect(&doc, id, story), Rect::new(0.0, 0.0, 800.0, 200.0));
    }

    #[test]
    fn a_shape_edit_in_one_format_stays_there_and_can_be_reset() {
        let (mut doc, feed, story, id) = setup();
        let tall = Box::new(triangle(100.0, 100.0, 200.0, 300.0));
        edit(
            &mut doc,
            story,
            Scope::Format,
            Command::SetOutline { id, path: tall },
        );
        assert_eq!(rect(&doc, id, story).h, 300.0);
        assert_eq!(rect(&doc, id, feed).h, 100.0);
        assert!(doc.layer(id).unwrap().is_custom(story));
        edit(
            &mut doc,
            story,
            Scope::Format,
            Command::ResetProp {
                id,
                prop: Prop::Outline,
            },
        );
        assert_eq!(rect(&doc, id, story).h, 100.0);
        assert!(!doc.layer(id).unwrap().is_custom(story));
    }

    #[test]
    fn converting_a_rounded_rectangle_keeps_round_corners_everywhere() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let wide = doc.add_format("Wide", 1920, 1080);
        let id = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(0.0, 0.0, 1080.0, 200.0),
            Props {
                corner_radius: 40.0,
                ..Props::default()
            },
        );
        edit(&mut doc, feed, Scope::All, Command::ConvertToPath { id });
        let layer = doc.layer(id).unwrap();
        assert_eq!(layer.kind, LayerKind::Path);
        // The stretched full-bleed box has other proportions.
        assert!(layer.placements[&wide].overrides.has(Prop::Outline));
        let text = doc.add_layer(LayerKind::Text, feed, Rect::default(), Props::default());
        assert!(doc.convert_to_path(text).is_err());
    }

    fn square(doc: &mut Document, format: FormatId, x: f32, fill: [u8; 4]) -> LayerId {
        doc.add_layer(
            LayerKind::Rect,
            format,
            Rect::new(x, 100.0, 200.0, 200.0),
            Props {
                fill,
                ..Props::default()
            },
        )
    }

    #[test]
    fn combining_replaces_the_shapes_in_every_format() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let red = square(&mut doc, feed, 100.0, [255, 0, 0, 255]);
        let blue = square(&mut doc, feed, 200.0, [0, 0, 255, 255]);
        let ids = vec![blue, red];
        let op = BooleanOp::Unite;
        edit(&mut doc, feed, Scope::All, Command::Combine { ids, op });
        assert_eq!(doc.layers.len(), 1);
        let layer = doc.layer(blue).expect("the top shape's look");
        assert_eq!(layer.kind, LayerKind::Path);
        assert_eq!(layer.props(feed).fill, [0, 0, 255, 255]);
        assert_eq!(
            rect(&doc, blue, feed),
            Rect::new(100.0, 100.0, 300.0, 200.0)
        );
        assert!(layer.props(story).visible);
        assert!(doc.outline_in(blue, story).is_some());
    }

    #[test]
    fn a_format_where_nothing_is_left_hides_the_result() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let below = square(&mut doc, feed, 100.0, [255, 0, 0, 255]);
        let above = square(&mut doc, feed, 200.0, [0, 0, 255, 255]);
        // Move them apart in the story only.
        edit(
            &mut doc,
            story,
            Scope::Format,
            Command::SetRect {
                id: above,
                rect: Rect::new(700.0, 900.0, 200.0, 200.0),
            },
        );
        let ids = vec![below, above];
        let op = BooleanOp::Intersect;
        edit(&mut doc, feed, Scope::All, Command::Combine { ids, op });
        let layer = &doc.layers[0];
        assert!(layer.props(feed).visible);
        assert!(!layer.props(story).visible);
        assert_eq!(rect(&doc, layer.id, feed).w, 100.0);
    }

    #[test]
    fn combining_refuses_text_and_changes_nothing() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let shape = square(&mut doc, feed, 100.0, [255, 0, 0, 255]);
        let text = doc.add_layer(LayerKind::Text, feed, Rect::default(), Props::default());
        assert!(doc.combine(&[shape, text], BooleanOp::Unite).is_err());
        assert_eq!(doc.layers.len(), 2);
    }

    #[test]
    fn dashed_lines_leave_gaps() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let line = Path::new(vec![Subpath::polyline(
            [(100.0, 500.0), (900.0, 500.0)],
            false,
        )]);
        let (unit, rect) = split(&line).unwrap();
        let mut props = Props {
            outline: Some(unit),
            fill: [0, 0, 0, 0],
            stroke: [0, 0, 0, 255],
            stroke_width: 20.0,
            ..Props::default()
        };
        props.line.dash = 100.0;
        props.line.gap = 100.0;
        doc.add_layer(LayerKind::Path, feed, rect, props);
        let mut text = crate::text::TextEngine::bundled_only();
        let picture = crate::render::render_format(&doc, feed, &mut text, 1.0).unwrap();
        let dark = |x| picture.pixel(x, 500).unwrap().red() < 128;
        assert!(dark(150));
        assert!(!dark(250));
        assert!(dark(350));
    }

    #[test]
    fn offset_adds_a_shape_behind_in_every_format() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let id = square(&mut doc, feed, 400.0, [255, 0, 0, 255]);
        let before = rect(&doc, id, story);
        let op = PathOp::Offset { distance: 20.0 };
        let made = doc.reshape(id, feed, Scope::All, &op).unwrap();
        assert_eq!(doc.layers[0].id, made);
        assert_eq!(rect(&doc, made, feed), Rect::new(380.0, 80.0, 240.0, 240.0));
        assert_eq!(rect(&doc, made, story).w, before.w + 40.0);
        assert_eq!(rect(&doc, id, story), before);
        let gone = PathOp::Offset { distance: -500.0 };
        assert!(doc.reshape(id, feed, Scope::All, &gone).is_err());
    }

    #[test]
    fn outlining_a_line_gives_a_filled_shape() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let line = Path::new(vec![Subpath::polyline(
            [(100.0, 500.0), (900.0, 500.0)],
            false,
        )]);
        let (unit, at) = split(&line).unwrap();
        let props = Props {
            outline: Some(unit),
            fill: [0, 0, 0, 0],
            stroke: [200, 0, 0, 255],
            stroke_width: 40.0,
            ..Props::default()
        };
        let id = doc.add_layer(LayerKind::Path, feed, at, props);
        let made = doc
            .reshape(id, feed, Scope::All, &PathOp::OutlineStroke)
            .unwrap();
        assert_eq!(made, id);
        let after = doc.layer(id).unwrap().props(feed);
        assert_eq!(after.fill, [200, 0, 0, 255]);
        assert_eq!(after.stroke_width, 0.0);
        assert_eq!(rect(&doc, id, feed).h, 40.0);
    }

    #[test]
    fn an_effect_in_one_format_leaves_the_others_alone() {
        let (mut doc, feed, story, id) = setup();
        let before = doc.outline_in(id, story);
        let op = PathOp::ZigZag {
            size: 20.0,
            ridges: 4,
            smooth: false,
        };
        doc.reshape(id, feed, Scope::Format, &op).unwrap();
        assert!(
            doc.layer(id).unwrap().placements[&feed]
                .overrides
                .has(Prop::Outline)
        );
        assert_eq!(doc.outline_in(id, story), before);
        assert!(doc.outline_in(id, feed).unwrap().anchor_count() > 3);
    }

    #[test]
    fn a_gradient_fills_the_box_until_a_plain_colour_replaces_it() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let id = square(&mut doc, feed, 400.0, [255, 0, 0, 255]);
        let gradient = Gradient::linear(0.0, Color::BLACK, Color::WHITE);
        let style = Value::FillStyle(FillStyle::Gradient(gradient));
        doc.set_prop(id, feed, Scope::All, style);
        let mut text = crate::text::TextEngine::bundled_only();
        let picture = crate::render::render_format(&doc, feed, &mut text, 1.0).unwrap();
        let red = |x| picture.pixel(x, 200).unwrap().red();
        assert!(red(405) < 30 && red(595) > 225);

        doc.set_prop(id, story, Scope::Format, Value::Fill([0, 255, 0, 255]));
        let layer = doc.layer(id).unwrap();
        assert_eq!(layer.props(story).fill_style, FillStyle::Solid);
        assert_ne!(layer.props(feed).fill_style, FillStyle::Solid);
        let back = crate::io::from_json(&crate::io::to_json(&doc).unwrap()).unwrap();
        assert_eq!(back.layer(id), doc.layer(id));
    }

    #[test]
    fn path_layers_survive_saving() {
        let (doc, _, _, id) = setup();
        let back = crate::io::from_json(&crate::io::to_json(&doc).unwrap()).unwrap();
        assert_eq!(back.layer(id), doc.layer(id));
    }

    fn line(doc: &mut Document, format: FormatId, points: &[(f64, f64)]) -> LayerId {
        let anchors = points
            .iter()
            .map(|&(x, y)| vector_tools::Anchor::corner(Point::new(x, y)))
            .collect();
        let path = Path::new(vec![vector_tools::Subpath::new(anchors, false)]);
        let (unit, rect) = split(&path).unwrap();
        let props = Props {
            outline: Some(unit),
            ..Props::default()
        };
        doc.add_layer(LayerKind::Path, format, rect, props)
    }

    #[test]
    fn skew_and_perspective_reshape_a_square_in_every_format() {
        let (mut doc, feed, story, _) = setup();
        let square = [
            (200.0, 200.0),
            (400.0, 200.0),
            (400.0, 400.0),
            (200.0, 400.0),
        ];
        let id = line(&mut doc, feed, &square);
        let shape = |doc: &Document, f| doc.outline_in(id, f).unwrap().bounds().unwrap();
        let before = (shape(&doc, feed), shape(&doc, story));
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        let op = PathOp::Skew {
            horizontal: 45.0,
            vertical: 0.0,
        };
        Command::Reshape { id, op }.apply(&mut doc, target).unwrap();
        // At 45 degrees the shape gets as much wider as it is tall.
        for (f, was) in [(feed, before.0), (story, before.1)] {
            let now = shape(&doc, f);
            assert!((now.width() - was.width() - was.height()).abs() < 0.5);
            assert!((now.height() - was.height()).abs() < 0.5);
        }

        let id = line(&mut doc, feed, &square);
        let op = PathOp::Perspective {
            horizontal: 0.0,
            vertical: 0.5,
        };
        Command::Reshape { id, op }.apply(&mut doc, target).unwrap();
        let path = doc.outline_in(id, feed).unwrap();
        // The top is half as wide, the bottom as it was. Each side of the
        // square was cut into eight for the bend.
        let corners: Vec<Point> = path.subpaths[0]
            .anchors
            .iter()
            .step_by(8)
            .map(|a| a.pos)
            .collect();
        let want = [
            (250.0, 200.0),
            (350.0, 200.0),
            (400.0, 400.0),
            (200.0, 400.0),
        ];
        for (now, (x, y)) in corners.iter().zip(want) {
            assert!(now.distance(Point::new(x, y)) < 0.5, "{now:?}");
        }
    }

    #[test]
    fn a_tapered_line_thins_to_a_point() {
        let (mut doc, feed, _, _) = setup();
        let id = line(&mut doc, feed, &[(100.0, 500.0), (500.0, 500.0)]);
        let layer = doc.layer_mut(id).unwrap();
        layer.shared.stroke = [0, 0, 0, 255];
        layer.shared.fill = [0, 0, 0, 0];
        layer.shared.stroke_width = 40.0;
        layer.shared.line.profile = LineProfile::TaperEnd;
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        let op = PathOp::OutlineStroke;
        Command::Reshape { id, op }.apply(&mut doc, target).unwrap();
        let shape = doc.outline_in(id, feed).unwrap();
        // Wide where it starts, thin where it ends.
        assert!(shape.contains(Point::new(120.0, 515.0)));
        assert!(!shape.contains(Point::new(470.0, 515.0)));
    }

    #[test]
    fn joining_two_lines_makes_one_path_and_joining_it_again_closes_it() {
        let (mut doc, feed, story, _) = setup();
        let a = line(&mut doc, feed, &[(100.0, 100.0), (300.0, 100.0)]);
        // Drawn the other way round: the nearest ends still meet.
        let b = line(&mut doc, feed, &[(100.0, 300.0), (300.0, 120.0)]);
        let joined = doc.join_paths(&[a, b]).unwrap();
        assert!(doc.layer(a).is_none() || joined == a);
        for f in [feed, story] {
            let path = doc.outline_in(joined, f).unwrap();
            assert_eq!(path.subpaths.len(), 1);
            assert!(!path.subpaths[0].closed);
            assert_eq!(path.subpaths[0].anchors.len(), 4);
        }
        doc.join_paths(&[joined]).unwrap();
        assert!(doc.outline_in(joined, story).unwrap().subpaths[0].closed);
        assert!(doc.join_paths(&[joined]).is_err());
    }

    #[test]
    fn corners_round_and_shapes_warp_in_every_format() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let id = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(100.0, 300.0, 600.0, 200.0),
            Props::default(),
        );
        let round = PathOp::RoundCorners { radius: 40.0 };
        doc.reshape(id, feed, Scope::All, &round).unwrap();
        // A rounded corner is two points where there was one.
        assert_eq!(doc.outline_in(id, feed).unwrap().anchor_count(), 8);

        let top = |doc: &Document, f| doc.layer(id).unwrap().placements[&f].rect.y;
        let before = (top(&doc, feed), top(&doc, story));
        let arch = PathOp::Warp {
            shape: Warp::Arc,
            bend: 0.5,
        };
        doc.reshape(id, feed, Scope::All, &arch).unwrap();
        // The middle of a wide shape rises by the bend times 0.6 of its half
        // width, in each format's size.
        assert!((before.0 - top(&doc, feed) - 90.0).abs() < 1.0);
        assert!(before.1 - top(&doc, story) > 20.0);
        let flat = PathOp::Warp {
            shape: Warp::Arc,
            bend: 0.0,
        };
        assert!(doc.reshape(id, feed, Scope::All, &flat).is_err());
    }
}
