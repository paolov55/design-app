//! Sorts imported layers into artboards of app layers.

use std::sync::Arc;
use tandem_i18n::{tr, trf};

use design_import as di;
use tandem_core::groups::{GroupBlend, GroupLook};
use tandem_core::props::Blend;
use tandem_core::vector_tools::kurbo::Affine;
use tandem_core::{FillStyle, LayerKind, Props, Rect, TextEngine};
use tiny_skia as sk;

use crate::Notes;
use crate::adjust;
use crate::paint::{Painter, View};
use crate::shapes::{self, Frame, affine, gradient_of, local};
use crate::styles;
use crate::text::{
    Block, along, gradient_over, has_family, holds_all_styles, office_shift, split_styles,
};
use crate::tiles;
use tandem_core::raster_tools::{Adjustment, EditStack, Filter, Step};

/// Largest side of an image the app accepts.
const MAX_SIDE: u32 = 12_000;

/// One app layer to create, in the pixels of its artboard.
#[derive(Clone)]
pub(crate) struct Item {
    pub name: String,
    pub kind: LayerKind,
    pub rect: Rect,
    /// Lengths are artboard pixels; `asset` is filled in later.
    pub props: Props,
    /// PNG data for image layers.
    pub image: Option<Arc<Vec<u8>>>,
    pub locked: bool,
    /// Shows only where the first unclipped item below it has pixels.
    pub clipped: bool,
    /// Degrees clockwise about the centre of `rect`.
    pub rotation: f32,
    /// The named groups around the layer, outermost first.
    pub groups: Vec<SourceLevel>,
}

/// A group of the source file around a layer.
#[derive(Clone)]
pub(crate) struct SourceLevel {
    pub id: u32,
    pub name: String,
    /// What the app's group takes over. Plain where the group's layers carry
    /// it instead.
    pub look: GroupLook,
}

#[derive(Clone)]
pub(crate) struct Board {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub background: Option<[u8; 4]>,
    pub items: Vec<Item>,
    /// Ruler guides: whether vertical, and the position in artboard pixels.
    pub guides: Vec<(bool, f32)>,
}

/// What a layer takes over from the groups around it.
#[derive(Clone)]
struct Inherited {
    visible: bool,
    locked: bool,
    opacity: f32,
    blend: di::BlendMode,
    /// Groups whose clip or mask cuts their children.
    cuts: Vec<Cut>,
    groups: Vec<SourceLevel>,
    /// Where the items an adjustment layer here reaches begin.
    scope: usize,
    /// Whether it also reaches the artboard's background.
    on_background: bool,
    /// Inside a group whose adjustment layers stay within it.
    isolated: bool,
}

#[derive(Clone)]
struct Cut {
    clip: Option<di::Clip>,
    mask: Option<di::Mask>,
}

pub(crate) struct Converter<'a> {
    pub text: &'a mut TextEngine,
    pub notes: &'a mut Notes,
    /// Use the app's clipping masks instead of cutting clipped layers out.
    pub keep_clips: bool,
    /// Give single lines of text room for other words.
    pub roomy: bool,
    /// Every group of the file becomes a group of the design, so it can keep
    /// its own opacity and blend mode.
    pub folders: bool,
    /// Lines of a given height are set as PowerPoint sets them.
    pub office: bool,
    /// Adjustment layers that reach the current artboard's background.
    pub background: Vec<Step>,
}

pub(crate) fn boards(
    doc: &di::ImportedDocument,
    name: &str,
    converter: &mut Converter<'_>,
) -> Vec<Board> {
    fn artboard(l: &di::Layer) -> Option<&di::Artboard> {
        match &l.kind {
            di::LayerKind::Group(g) => g.artboard.as_ref(),
            _ => None,
        }
    }
    let start = Inherited {
        visible: true,
        locked: false,
        opacity: 1.0,
        blend: di::BlendMode::Normal,
        cuts: Vec::new(),
        groups: Vec::new(),
        scope: 0,
        on_background: true,
        isolated: false,
    };
    if !doc.layers.iter().any(|l| artboard(l).is_some()) {
        let area = di::Rect::new(0.0, 0.0, doc.width, doc.height);
        let mut items = Vec::new();
        converter.siblings(&doc.layers, area, &start, &mut items);
        unwrap_frame(doc, &mut items);
        outline_once(&mut items);
        return vec![Board {
            name: canvas_name(doc.width, doc.height, name),
            width: side(doc.width),
            height: side(doc.height),
            background: see_through(&items),
            items,
            guides: guides_in(doc, area),
        }];
    }
    let mut boards = Vec::new();
    // Formats sit in the order the artboards do on the canvas, left to right.
    let mut placed: Vec<_> = doc
        .layers
        .iter()
        .filter_map(|l| artboard(l).map(|a| (a.rect, l)))
        .collect();
    placed.sort_by(|(a, _), (b, _)| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    for (_, layer) in placed {
        let (Some(board), di::LayerKind::Group(group)) = (artboard(layer), &layer.kind) else {
            continue;
        };
        let area = board.rect;
        let mut items = Vec::new();
        // Layers outside every artboard show on each one they overlap.
        for loose in doc.layers.iter().filter(|l| artboard(l).is_none()) {
            if loose.bounds.is_some_and(|b| overlap(b, area).is_some()) {
                converter.layer(loose, area, &start, &mut items);
            }
        }
        let mut inner = start.clone();
        inner.visible = layer.visible;
        // An artboard's adjustment layers leave loose layers alone.
        inner.scope = items.len();
        inner.isolated = !items.is_empty();
        converter.background.clear();
        converter.siblings(&group.children, area, &inner, &mut items);
        let background = board.background.map(|c| {
            converter
                .background
                .iter()
                .fold([c.r, c.g, c.b, c.a], |color, step| {
                    let mut stack = EditStack::default();
                    stack.push(step.clone());
                    adjust::color(&stack, color)
                })
        });
        unwrap_frame(doc, &mut items);
        outline_once(&mut items);
        boards.push(Board {
            name: layer.name.clone(),
            width: side(area.width),
            height: side(area.height),
            background: background.or_else(|| see_through(&items)),
            items,
            guides: guides_in(doc, area),
        });
    }
    boards
}

/// Many files paint a shape and then its outline as a second shape. One layer
/// holds both, and they are edited as one.
fn outline_once(items: &mut Vec<Item>) {
    let shape = |item: &Item| {
        matches!(
            item.kind,
            LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path
        )
    };
    // Apart from their paint, nothing may set the two off from each other, and
    // nothing of the lower one may show through or around the upper.
    let plain = |item: &Item| {
        let p = &item.props;
        p.opacity >= 1.0 && p.blend == Blend::Normal && p.effects.is_empty() && !item.clipped
    };
    // Each may sit in a wrapper of its own, as long as the wrappers change
    // nothing.
    let together = |a: &Item, b: &Item| {
        let shared = a
            .groups
            .iter()
            .zip(&b.groups)
            .take_while(|(a, b)| a.id == b.id)
            .count();
        a.groups[shared..]
            .iter()
            .chain(&b.groups[shared..])
            .all(|g| g.look == GroupLook::default())
    };
    let fits = |fill: &Item, line: &Item| {
        shape(fill)
            && fill.kind == line.kind
            && fill.rect == line.rect
            && fill.rotation == line.rotation
            && fill.props.corner_radius == line.props.corner_radius
            && fill.props.outline == line.props.outline
            && plain(fill)
            && plain(line)
            && fill.locked == line.locked
            && fill.props.visible == line.props.visible
            && together(fill, line)
            && fill.props.stroke_width <= 0.0
            && line.props.stroke_width > 0.0
            && line.props.fill_style == FillStyle::Solid
            && line.props.fill[3] == 0
    };
    let mut kept: Vec<Item> = Vec::with_capacity(items.len());
    let mut rest = items.drain(..).peekable();
    while let Some(item) = rest.next() {
        // A layer clipped to the outline alone must not spread over the fill.
        let clipping = rest.peek().is_some_and(|next| next.clipped);
        match kept.last_mut() {
            Some(below) if !clipping && fits(below, &item) => {
                below.props.stroke = item.props.stroke;
                below.props.stroke_width = item.props.stroke_width;
                below.props.line = item.props.line;
            }
            _ => kept.push(item),
        }
    }
    drop(rest);
    *items = kept;
}

/// A group around everything on a canvas is the frame the design was drawn in,
/// as Figma writes it. Kept, a click on any layer would take the whole design.
fn unwrap_frame(doc: &di::ImportedDocument, items: &mut [Item]) {
    // Photoshop has no such frames: a folder there is one the designer made.
    while doc.format != di::SourceFormat::Psd
        && items.len() > 1
        && let Some(outer) = items[0].groups.first().map(|g| g.id)
        && items
            .iter()
            .all(|item| item.groups.first().is_some_and(|g| g.id == outer))
    {
        for item in items.iter_mut() {
            item.groups.remove(0);
        }
    }
}

/// The guides that cross `area`, measured from its top left corner.
fn guides_in(doc: &di::ImportedDocument, area: di::Rect) -> Vec<(bool, f32)> {
    doc.guides
        .iter()
        .filter_map(|g| {
            let (from, length) = if g.vertical {
                (area.x, area.width)
            } else {
                (area.y, area.height)
            };
            let at = g.position - from;
            (0.0..=length)
                .contains(&at)
                .then_some((g.vertical, at as f32))
        })
        .collect()
}

/// A canvas with no color of its own has to stay see-through under adjustment
/// layers and blend modes. Both leave empty pixels alone, but would change the
/// app's white: a screen layer over it disappears.
fn see_through(items: &[Item]) -> Option<[u8; 4]> {
    items
        .iter()
        .any(|item| {
            item.props.blend != Blend::Normal || item.kind == LayerKind::Adjustment && !item.clipped
        })
        .then_some([255, 255, 255, 0])
}

fn side(length: f64) -> u32 {
    length.round().clamp(16.0, 16_000.0) as u32
}

/// A familiar format name for a familiar size, else the file's name.
fn canvas_name(width: f64, height: f64, file: &str) -> String {
    tandem_core::presets::PRESETS
        .iter()
        .find(|(_, w, h)| (side(width), side(height)) == (*w, *h))
        .map_or_else(|| file.to_string(), |(name, ..)| (*name).to_string())
}

fn overlap(a: di::Rect, b: di::Rect) -> Option<di::Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    (right > x && bottom > y).then(|| di::Rect::new(x, y, right - x, bottom - y))
}

fn contains(outer: di::Rect, inner: di::Rect) -> bool {
    const SLACK: f64 = 0.75;
    inner.x >= outer.x - SLACK
        && inner.y >= outer.y - SLACK
        && inner.x + inner.width <= outer.x + outer.width + SLACK
        && inner.y + inner.height <= outer.y + outer.height + SLACK
}

/// True when the transform keeps rectangles upright.
fn upright(t: &di::Transform) -> bool {
    let tiny = 1e-6 * (t.a.abs() + t.b.abs() + t.c.abs() + t.d.abs());
    (t.b.abs() <= tiny && t.c.abs() <= tiny) || (t.a.abs() <= tiny && t.d.abs() <= tiny)
}

/// The rectangle a path traces, if it is one with sides along the axes.
pub(crate) fn path_rect(segments: &[di::PathSegment]) -> Option<di::Rect> {
    let mut points = Vec::new();
    for (i, segment) in segments.iter().enumerate() {
        match *segment {
            di::PathSegment::MoveTo(p) if i == 0 => points.push(p),
            di::PathSegment::LineTo(p) => points.push(p),
            di::PathSegment::Close if i + 1 == segments.len() => {}
            _ => return None,
        }
    }
    let same = |a: f64, b: f64| (a - b).abs() < 1e-3;
    if points.len() == 5 && same(points[4].x, points[0].x) && same(points[4].y, points[0].y) {
        points.pop();
    }
    if points.len() != 4 {
        return None;
    }
    // Sides must alternate between horizontal and vertical.
    let flat = same(points[0].y, points[1].y);
    for i in 0..4 {
        let (a, b) = (points[i], points[(i + 1) % 4]);
        let horizontal = (i % 2 == 0) == flat;
        if horizontal && !same(a.y, b.y) || !horizontal && !same(a.x, b.x) {
            return None;
        }
    }
    let (p, q) = (points[0], points[2]);
    Some(di::Rect::new(
        p.x.min(q.x),
        p.y.min(q.y),
        (p.x - q.x).abs(),
        (p.y - q.y).abs(),
    ))
}

/// A clip that is one upright, possibly rounded, rectangle, in document
/// coordinates with its corner radius.
fn clip_rect(clip: &di::Clip) -> Option<(di::Rect, f64)> {
    let [shape] = clip.shapes.as_slice() else {
        return None;
    };
    if !upright(&shape.transform) {
        return None;
    }
    let (rect, radius) = match &shape.geometry {
        di::Geometry::Rect { rect, rx, ry } if (rx - ry).abs() < 0.01 => (*rect, *rx),
        di::Geometry::Path(segments) => (path_rect(segments)?, 0.0),
        _ => return None,
    };
    let t = &shape.transform;
    let scale = (t.a * t.d - t.b * t.c).abs().sqrt();
    Some((rect.transformed(t), radius * scale))
}

/// A drawing with more shapes than this stays one picture.
const MAX_SHAPES: usize = 200;

/// The number of shapes in a group that holds nothing else.
fn shapes_in(layer: &di::Layer) -> Option<usize> {
    match &layer.kind {
        di::LayerKind::Group(g) if g.artboard.is_none() => g.children.iter().map(shapes_in).sum(),
        di::LayerKind::Shape(_) => Some(1),
        _ => None,
    }
}

/// The group with its effects on the one layer that gives it its outline: its
/// only layer, or a backdrop that the others sit within, as in a card.
fn effects_moved_inside(layer: &di::Layer) -> Option<di::Layer> {
    let style = layer.style.as_ref()?;
    let di::LayerKind::Group(group) = &layer.kind else {
        return None;
    };
    let (first, rest) = group.children.split_first()?;
    let outline = first.bounds?;
    let holds = |b: di::Rect| {
        b.x >= outline.x - 0.5
            && b.y >= outline.y - 0.5
            && b.x + b.width <= outline.x + outline.width + 0.5
            && b.y + b.height <= outline.y + outline.height + 0.5
    };
    if first.style.is_some()
        || matches!(first.kind, di::LayerKind::Adjustment(_))
        || !rest.iter().all(|l| l.bounds.is_some_and(holds))
    {
        return None;
    }
    let mut moved = layer.clone();
    moved.style = None;
    if let di::LayerKind::Group(group) = &mut moved.kind {
        group.children[0].style = Some(style.clone());
    }
    Some(moved)
}

/// Whether a drawing only looks right, or only stays manageable, as one
/// picture: too many shapes, or a clip, mask, opacity or blend mode that acts
/// on them together.
fn one_picture(layer: &di::Layer) -> bool {
    shapes_in(layer).is_some_and(|shapes| {
        // A faded group keeps its children's blend modes to itself.
        (layer.opacity < 1.0 && blends_inside(layer))
            || shapes > MAX_SHAPES
            || (shapes > 1
                && (layer.clip.is_some()
                    || layer.mask.is_some()
                    || layer.opacity < 1.0
                    || layer.blend_mode != di::BlendMode::Normal))
    })
}

/// Whether anything within a group blends with what is under it.
fn blends_inside(layer: &di::Layer) -> bool {
    matches!(&layer.kind, di::LayerKind::Group(g) if g
        .children
        .iter()
        .any(|c| c.blend_mode != di::BlendMode::Normal || blends_inside(c)))
}

pub(crate) fn blend(mode: di::BlendMode) -> Blend {
    use di::BlendMode as B;
    match mode {
        B::Normal => Blend::Normal,
        B::Dissolve => Blend::Dissolve,
        B::Darken => Blend::Darken,
        B::Multiply => Blend::Multiply,
        B::ColorBurn => Blend::ColorBurn,
        B::LinearBurn => Blend::LinearBurn,
        B::DarkerColor => Blend::DarkerColor,
        B::Lighten => Blend::Lighten,
        B::Screen => Blend::Screen,
        B::ColorDodge => Blend::ColorDodge,
        B::LinearDodge => Blend::LinearDodge,
        B::LighterColor => Blend::LighterColor,
        B::Overlay => Blend::Overlay,
        B::SoftLight => Blend::SoftLight,
        B::HardLight => Blend::HardLight,
        B::VividLight => Blend::VividLight,
        B::LinearLight => Blend::LinearLight,
        B::PinLight => Blend::PinLight,
        B::HardMix => Blend::HardMix,
        B::Difference => Blend::Difference,
        B::Exclusion => Blend::Exclusion,
        B::Subtract => Blend::Subtract,
        B::Divide => Blend::Divide,
        B::Hue => Blend::Hue,
        B::Saturation => Blend::Saturation,
        B::Color => Blend::Color,
        B::Luminosity => Blend::Luminosity,
    }
}

impl Converter<'_> {
    /// The edit an adjustment layer stands for, unless it cannot be applied.
    fn step(
        &mut self,
        layer: &di::Layer,
        adjustment: &Adjustment,
        inherited: &Inherited,
    ) -> Option<Step> {
        if !(layer.visible && inherited.visible) {
            return None;
        }
        if adjust::masked(layer) {
            self.notes
                .add(tr("Masked adjustment layers were not applied"), &layer.name);
            return None;
        }
        Some(adjust::step(adjustment, layer, inherited.opacity))
    }

    /// The adjustment as a layer of its own, over the whole of `area`.
    fn adjustment_item(
        &mut self,
        layer: &di::Layer,
        adjustment: &Adjustment,
        area: di::Rect,
        inherited: &Inherited,
    ) -> Item {
        let mut item = self.item(layer, inherited, LayerKind::Adjustment);
        item.rect = local(area, area);
        item.props.edits.push(Step::from(adjustment.clone()));
        item.props.mask = adjust::mask(layer, area).map(Arc::new);
        item
    }

    /// An adjustment layer that is not clipped. It stays a layer when nothing
    /// narrows what it reaches, and is applied to each layer below otherwise.
    fn adjust_below(
        &mut self,
        layer: &di::Layer,
        adjustment: &Adjustment,
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) {
        if !inherited.isolated && inherited.cuts.is_empty() {
            out.push(self.adjustment_item(layer, adjustment, area, inherited));
            return;
        }
        let Some(step) = self.step(layer, adjustment, inherited) else {
            return;
        };
        for item in out.iter_mut().skip(inherited.scope) {
            adjust::item(&step, item);
        }
        if inherited.on_background {
            self.background.push(step);
        }
    }

    fn siblings(
        &mut self,
        layers: &[di::Layer],
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) {
        // A base layer and the layers clipped to it.
        let mut i = 0;
        while i < layers.len() {
            let mut j = i + 1;
            while j < layers.len() && layers[j].clipped {
                j += 1;
            }
            let base = &layers[i];
            if let di::LayerKind::Adjustment(adjustment) = &base.kind {
                self.adjust_below(base, adjustment, area, inherited, out);
                // Anything clipped to an adjustment layer draws as usual.
                i += 1;
                continue;
            }
            let j = adjust::run_end(layers, i);
            // Adjustments clipped to the base change only the run; the others
            // among them wait until it is complete.
            let (adjustments, run): (Vec<_>, Vec<_>) = layers[i + 1..j]
                .iter()
                .partition(|l| adjust::is_adjustment(l));
            let (within, after): (Vec<_>, Vec<_>) =
                adjustments.into_iter().partition(|l| l.clipped);
            let upper: Vec<_> = layers[i + 1..j]
                .iter()
                .filter(|l| l.clipped || !adjust::is_adjustment(l))
                .collect();
            let start = out.len();
            // Whether the clipped adjustments are already part of the result.
            let mut done = false;
            if upper.is_empty() {
                self.layer(base, area, inherited, out);
            } else if run.is_empty()
                || (self.solid(base, area) && (self.keep_clips || adjust::separable(&run, &within)))
            {
                done = self.clipping_run(base, &upper, area, inherited, out);
                // Without the app's masks, some runs only look right painted.
                if !done && !run.is_empty() && !adjust::separable(&run, &within) {
                    out.truncate(start);
                    self.painted_run(&layers[i..j], area, inherited, out);
                    done = true;
                }
            } else {
                self.painted_run(&layers[i..j], area, inherited, out);
                done = true;
            }
            if !done {
                for layer in within {
                    let di::LayerKind::Adjustment(adjustment) = &layer.kind else {
                        continue;
                    };
                    if let Some(step) = self.step(layer, adjustment, inherited) {
                        for item in &mut out[start..] {
                            adjust::item(&step, item);
                        }
                    }
                }
            }
            for layer in after {
                if let di::LayerKind::Adjustment(adjustment) = &layer.kind {
                    self.adjust_below(layer, adjustment, area, inherited, out);
                }
            }
            i = j;
        }
    }

    /// A base and what is clipped to it, painted as one picture.
    fn painted_run(
        &mut self,
        layers: &[di::Layer],
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) {
        let whole: Vec<_> = layers
            .iter()
            .enumerate()
            .filter(|(i, l)| *i == 0 || l.clipped || !adjust::is_adjustment(l))
            .map(|(_, l)| l.clone())
            .collect();
        self.group_of_clips(&whole, area, inherited, out);
    }

    /// Layers and adjustments clipped to a base. They stay editable when the
    /// app's own clipping masks can show them, and the layers are cut to the
    /// base's shape if not. Returns whether the adjustments were kept.
    fn clipping_run(
        &mut self,
        base: &di::Layer,
        upper: &[&di::Layer],
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) -> bool {
        let start = out.len();
        self.layer(base, area, inherited, out);
        // The mask has to be exactly one layer, with no clipping of its own.
        if self.keep_clips && out.len() == start + 1 && !out[start].clipped {
            let mut run = Vec::new();
            for layer in upper {
                if let di::LayerKind::Adjustment(adjustment) = &layer.kind {
                    run.push(self.adjustment_item(layer, adjustment, area, inherited));
                } else {
                    let mut own = (*layer).clone();
                    own.clipped = false;
                    self.layer(&own, area, inherited, &mut run);
                }
            }
            // A clipping mask inside a clipped group cannot be kept.
            if run.iter().all(|item| !item.clipped) {
                run.iter_mut().for_each(|item| item.clipped = true);
                out.append(&mut run);
                return true;
            }
        }
        for layer in upper.iter().filter(|l| !adjust::is_adjustment(l)) {
            self.clipped(layer, base, area, inherited, out);
        }
        false
    }

    /// Whether clipped layers can sit on top of `base` as separate pictures:
    /// only if the base hides what is under it wherever it has pixels.
    fn solid(&mut self, base: &di::Layer, area: di::Rect) -> bool {
        if base.opacity < 1.0 || base.blend_mode != di::BlendMode::Normal {
            return false;
        }
        let mut alone = base.clone();
        alone.visible = true;
        alone.style = None;
        let Some(region) = region(&alone, area).map_or(Some(area), |r| overlap(r, area)) else {
            return true;
        };
        let Some((pixmap, _)) = self.draw(&[alone], region) else {
            return true;
        };
        let painted = pixmap.pixels().iter().filter(|p| p.alpha() > 0).count();
        let partial = pixmap
            .pixels()
            .iter()
            .filter(|p| p.alpha() > 0 && p.alpha() < 250)
            .count();
        // Smooth edges are fine.
        partial * 10 <= painted
    }

    /// A clipping mask over a see-through base only looks right as one picture.
    fn group_of_clips(
        &mut self,
        layers: &[di::Layer],
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) {
        let base = &layers[0];
        let mut group = layers.to_vec();
        // The base's effects go on the finished picture, as app effects, except
        // overlays, which the clipped layers cover.
        let (inner, outer) = base.style.as_ref().map_or((None, None), styles::split);
        group[0].style = inner;
        group[0].visible = true;
        group[0].opacity = 1.0;
        group[0].blend_mode = di::BlendMode::Normal;
        let Some((pixmap, origin)) = self.draw(&group, area) else {
            return;
        };
        let Some((png, rect)) = trim(&pixmap, origin) else {
            return;
        };
        self.notes.add(
            tr("Clipping masks over see-through layers became one picture"),
            &base.name,
        );
        let mut item = self.item(base, inherited, LayerKind::Image);
        item.rect = local(rect, area);
        item.image = Some(Arc::new(png));
        item.props.effects = outer.as_ref().map(styles::effects).unwrap_or_default();
        out.push(item);
    }

    fn props(&mut self, layer: &di::Layer, inherited: &Inherited) -> Props {
        let own = if layer.blend_mode == di::BlendMode::Normal {
            inherited.blend
        } else {
            layer.blend_mode
        };
        let blend = blend(own);
        let effects = layer
            .style
            .as_ref()
            .map(styles::effects)
            .unwrap_or_default();
        Props {
            visible: inherited.visible && layer.visible,
            opacity: (inherited.opacity * layer.opacity).clamp(0.0, 1.0),
            blend,
            effects,
            fill: [0, 0, 0, 0],
            ..Props::default()
        }
    }

    fn item(&mut self, layer: &di::Layer, inherited: &Inherited, kind: LayerKind) -> Item {
        Item {
            name: layer.name.clone(),
            kind,
            rect: Rect::default(),
            props: self.props(layer, inherited),
            image: None,
            locked: inherited.locked || layer.locked,
            clipped: false,
            rotation: 0.0,
            groups: inherited.groups.clone(),
        }
    }

    fn layer(
        &mut self,
        layer: &di::Layer,
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) {
        if layer.blur > 0.0 && !matches!(layer.kind, di::LayerKind::Adjustment(_)) {
            return self.blurred_picture(layer, area, inherited, out);
        }
        if layer.style.as_ref().is_some_and(|s| !styles::stays_live(s))
            && !matches!(layer.kind, di::LayerKind::Group(_))
        {
            return self.styled_picture(layer, area, inherited, out);
        }
        match &layer.kind {
            di::LayerKind::Group(group) => {
                if one_picture(layer) {
                    return self.rasterize(layer, area, inherited, out);
                }
                // The app's groups cannot carry effects.
                if let Some(moved) = effects_moved_inside(layer) {
                    return self.layer(&moved, area, inherited, out);
                }
                if layer.style.is_some() {
                    self.notes.add(
                        tr("Effects on layer groups were not carried over"),
                        &layer.name,
                    );
                }
                let mut inner = inherited.clone();
                // A faded group keeps its adjustment layers to itself.
                if !group.pass_through || layer.opacity < 1.0 {
                    inner.scope = out.len();
                    inner.on_background = false;
                    inner.isolated = true;
                }
                let mut look = GroupLook::default();
                if self.folders {
                    look.opacity = layer.opacity;
                    if !group.pass_through {
                        look.blend = GroupBlend::Mode(blend(layer.blend_mode));
                    }
                } else {
                    inner.opacity *= layer.opacity;
                    if layer.blend_mode != di::BlendMode::Normal {
                        inner.blend = layer.blend_mode;
                    }
                }
                inner.groups.push(SourceLevel {
                    id: layer.id,
                    name: layer.name.clone(),
                    look,
                });
                inner.visible &= layer.visible;
                inner.locked |= layer.locked;
                if layer.clip.is_some() || layer.mask.is_some() {
                    inner.cuts.push(Cut {
                        clip: layer.clip.clone(),
                        mask: layer.mask.clone(),
                    });
                }
                self.siblings(&group.children, area, &inner, out);
            }
            di::LayerKind::Shape(shape) => match shapes::editable(layer, shape) {
                Some(found) if !self.is_cut(layer, inherited, found.bounds) => {
                    let mut item = self.item(layer, inherited, found.kind);
                    item.rect = local(found.rect, area);
                    item.rotation = found.rotation;
                    item.props = Props {
                        visible: item.props.visible,
                        opacity: item.props.opacity,
                        blend: item.props.blend,
                        effects: item.props.effects,
                        ..found.props
                    };
                    if let (Some(to_box), Some(paint)) = (found.tiles, &shape.fill) {
                        let mut painter = Painter { text: self.text };
                        let Some((fill, png)) = tiles::fill(&mut painter, paint, to_box) else {
                            return self.rasterize(layer, area, inherited, out);
                        };
                        item.props.fill_style = FillStyle::Pattern(fill);
                        item.image = Some(Arc::new(png));
                    }
                    out.push(item);
                }
                _ => self.rasterize(layer, area, inherited, out),
            },
            // Handled where the layers under it are known.
            di::LayerKind::Adjustment(_) => {}
            di::LayerKind::Image(raster) => {
                if !self.image(layer, raster, area, inherited, out) {
                    self.rasterize(layer, area, inherited, out);
                }
            }
            di::LayerKind::Text(text) => {
                if !self.editable_text(layer, text, area, inherited, out) {
                    self.rasterize(layer, area, inherited, out);
                }
            }
        }
    }

    /// Whether a clip or mask hides part of what lies inside `bounds`.
    fn is_cut(&self, layer: &di::Layer, inherited: &Inherited, bounds: di::Rect) -> bool {
        let own = Cut {
            clip: layer.clip.clone(),
            mask: layer.mask.clone(),
        };
        inherited.cuts.iter().chain([&own]).any(|cut| {
            let masked = cut.mask.as_ref().is_some_and(|m| m.enabled);
            let clipped = cut.clip.as_ref().is_some_and(|clip| {
                clip_rect(clip).is_none_or(|(r, radius)| radius > 0.0 || !contains(r, bounds))
            });
            masked || clipped
        })
    }

    fn editable_text(
        &mut self,
        layer: &di::Layer,
        text: &di::Text,
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) -> bool {
        if let Some(pieces) = split_styles(self.text, text) {
            let start = out.len();
            // The layer without its whole text, which each piece would
            // otherwise copy.
            let Some((first, ..)) = pieces.first() else {
                return false;
            };
            let bare = di::Layer {
                kind: di::LayerKind::Text(first.clone()),
                ..layer.clone()
            };
            for (piece, x, y) in &pieces {
                let mut own = bare.clone();
                own.kind = di::LayerKind::Text(piece.clone());
                own.transform = own.transform.then_inner(&di::Transform::translate(*x, *y));
                own.name = piece.content.lines().next().unwrap_or_default().into();
                if !self.editable_text(&own, piece, area, inherited, out) {
                    out.truncate(start);
                    return false;
                }
            }
            if out.len() == start {
                return false;
            }
            self.notes.add(
                tr("Text with mixed sizes or fonts became a layer for each"),
                &layer.name,
            );
            return true;
        }
        let t = &layer.transform;
        let Some(frame) = Frame::of(affine(t)) else {
            return false;
        };
        // Stretched or mirrored letters only exist as a picture.
        if !frame.even || frame.mirrored {
            return false;
        }
        let scale = frame.sx;
        let Some(mut block) = Block::new(self.text, text) else {
            return false;
        };
        if self.office && text.line_height.is_some() {
            block.y += office_shift(self.text, &block);
        }
        let height = self.text.height(&block.props, block.size, block.width);
        let (x, y) = (f64::from(block.x), f64::from(block.y));
        let (w, h) = (f64::from(block.width), f64::from(height));
        // The box the layer gets, which may have room to spare.
        let (box_x, box_w) = if self.roomy
            && matches!(text.frame, di::TextFrame::Point)
            && text.path.is_none()
            && !block.props.text.contains('\n')
        {
            let ink = di::Rect::new(x, y, w, h).transformed(t);
            let left = (ink.x - area.x).max(0.0) / scale;
            let right = (area.x + area.width - ink.x - ink.width).max(0.0) / scale;
            widened(x, w, block.props.align, (left, right))
        } else {
            (x, w)
        };
        // Text on a line takes the line's box, and needs no turn of its own.
        let followed = text
            .path
            .as_ref()
            .and_then(|p| along(p, affine(t), scale, block.props.align));
        let ((rect, rotation), bounds) = match &followed {
            Some((line, _)) => {
                let line = di::Rect::new(
                    f64::from(line.x),
                    f64::from(line.y),
                    f64::from(line.w),
                    f64::from(line.h),
                );
                // Letters reach past the line by about their size.
                let reach = f64::from(block.size) * scale;
                let bounds = di::Rect::new(
                    line.x - reach,
                    line.y - reach,
                    line.width + 2.0 * reach,
                    line.height + 2.0 * reach,
                );
                ((line, 0.0), bounds)
            }
            None => (
                turned_box(di::Rect::new(box_x, y, box_w, h), t, &frame),
                di::Rect::new(x, y, w, h).transformed(t),
            ),
        };
        // Masks and clips cannot apply to live text.
        let cut = inherited.cuts.iter().any(|c| {
            c.mask.is_some()
                || c.clip
                    .as_ref()
                    .is_some_and(|clip| clip_rect(clip).is_none_or(|(r, _)| !contains(r, bounds)))
        }) || layer.mask.as_ref().is_some_and(|m| m.enabled);
        if cut {
            return false;
        }
        if !has_family(self.text, &block.props.font_family) {
            let message = trf!(
                "The font \"{font}\" is not installed, so another one is used",
                font = block.props.font_family
            );
            self.notes.add(&message, &layer.name).missing_font = true;
        }
        // Only point text can be split to lift some of its characters.
        let wrapped = !matches!(text.frame, di::TextFrame::Point) || text.warp.is_some();
        if (wrapped || text.path.is_some()) && text.runs.iter().any(|r| r.style.rise != 0.0) {
            self.notes.add(
                tr("Raised or lowered characters were moved to the baseline"),
                &layer.name,
            );
        }
        if !holds_all_styles(text) {
            self.notes.add(
                tr("Text with mixed sizes or fonts uses the most common one"),
                &layer.name,
            );
        }
        let gradient = text.gradient.as_ref().and_then(|g| {
            let paint = gradient_over(g, &block, height, (1.0, 1.0));
            let found = gradient_of(&paint, Affine::IDENTITY);
            if found.is_none() {
                self.notes
                    .add(tr("A gradient on text became a single colour"), &layer.name);
            }
            found
        });
        let mut item = self.item(layer, inherited, LayerKind::Text);
        let k = scale as f32;
        item.rect = local(rect, area);
        item.rotation = rotation;
        item.props = Props {
            visible: item.props.visible,
            opacity: item.props.opacity,
            blend: item.props.blend,
            effects: item.props.effects,
            font_size: block.props.font_size * k,
            stroke_width: block.props.stroke_width * k,
            ..block.props
        };
        if let Some((_, on_path)) = followed {
            item.props.on_path = on_path;
        }
        if let Some(gradient) = gradient {
            item.props.fill_style = FillStyle::Gradient(gradient);
        }
        out.push(item);
        true
    }

    /// Keeps a picture as it is, cropping it where a rectangle cuts it.
    fn image(
        &mut self,
        layer: &di::Layer,
        raster: &di::Raster,
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) -> bool {
        let t = &layer.transform;
        let Some(frame) = Frame::of(affine(t)) else {
            return false;
        };
        // The app scales images evenly.
        if !frame.even || frame.mirrored {
            return false;
        }
        if !(t.b.abs() < 1e-6 && t.c.abs() < 1e-6) {
            return self.turned_image(layer, raster, area, inherited, out, &frame);
        }
        if raster.width > MAX_SIDE || raster.height > MAX_SIDE {
            return false;
        }
        if layer.mask.as_ref().is_some_and(|m| m.enabled) {
            return false;
        }
        let full = di::Rect::new(0.0, 0.0, f64::from(raster.width), f64::from(raster.height))
            .transformed(t);
        let own = Cut {
            clip: layer.clip.clone(),
            mask: None,
        };
        let mut shown = full;
        let mut radius = 0.0;
        for cut in inherited.cuts.iter().chain([&own]) {
            if cut.mask.is_some() {
                return false;
            }
            let Some(clip) = &cut.clip else {
                continue;
            };
            let Some((rect, round)) = clip_rect(clip) else {
                return false;
            };
            if round == 0.0 && contains(rect, shown) {
                continue;
            }
            let Some(part) = overlap(rect, shown) else {
                return true;
            };
            // Rounded corners survive only when the picture fills the frame.
            if round > 0.0 {
                if !contains(shown, rect) {
                    return false;
                }
                radius = round;
            }
            shown = part;
        }
        // Source pixels behind the visible part.
        let x = (((shown.x - t.e) / t.a).round().max(0.0)) as u32;
        let y = (((shown.y - t.f) / t.d).round().max(0.0)) as u32;
        let w = ((shown.width / t.a).round() as u32).min(raster.width.saturating_sub(x));
        let h = ((shown.height / t.d).round() as u32).min(raster.height.saturating_sub(y));
        if w == 0 || h == 0 {
            return false;
        }
        let Some(pixmap) = crate::paint::pixmap_of(raster) else {
            return false;
        };
        let pixmap = if (x, y, w, h) == (0, 0, raster.width, raster.height) {
            Some(pixmap)
        } else {
            sk::IntRect::from_xywh(x as i32, y as i32, w, h)
                .and_then(|r| pixmap.as_ref().clone_rect(r))
        };
        let Some(png) = pixmap.and_then(|p| p.encode_png().ok()) else {
            return false;
        };
        let mut item = self.item(layer, inherited, LayerKind::Image);
        item.rect = local(shown, area);
        item.props.corner_radius = radius as f32;
        item.image = Some(Arc::new(png));
        out.push(item);
        true
    }

    /// A picture at an angle stays a picture at that angle, unless a clip or
    /// mask cuts into it.
    fn turned_image(
        &mut self,
        layer: &di::Layer,
        raster: &di::Raster,
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
        frame: &Frame,
    ) -> bool {
        let local_box = di::Rect::new(0.0, 0.0, f64::from(raster.width), f64::from(raster.height));
        let bounds = local_box.transformed(&layer.transform);
        if raster.width > MAX_SIDE
            || raster.height > MAX_SIDE
            || self.is_cut(layer, inherited, bounds)
        {
            return false;
        }
        let pixmap = crate::paint::pixmap_of(raster);
        let Some(png) = pixmap.and_then(|p| p.encode_png().ok()) else {
            return false;
        };
        let (rect, rotation) = turned_box(local_box, &layer.transform, frame);
        let mut item = self.item(layer, inherited, LayerKind::Image);
        item.rect = local(rect, area);
        item.rotation = rotation;
        item.image = Some(Arc::new(png));
        out.push(item);
        true
    }

    /// Draws a layer the app cannot keep editable into a picture.
    fn rasterize(
        &mut self,
        layer: &di::Layer,
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) {
        let mut cut = layer.clone();
        cut.visible = true;
        // Added to the picture as app effects.
        cut.style = None;
        // Groups around the layer that clip or mask it, innermost first.
        for c in inherited.cuts.iter().rev() {
            cut = wrap(cut, c);
        }
        let region = region(layer, area).map_or(Some(area), |r| overlap(r, area));
        let picture = region
            .and_then(|region| self.draw_one(&cut, region))
            .and_then(|(pixmap, origin)| trim(&pixmap, origin));
        let Some((png, rect)) = picture else {
            return;
        };
        if !matches!(layer.kind, di::LayerKind::Image(_)) {
            self.notes.add(
                tr("Patterns, masks and other details the app cannot edit yet became pictures"),
                &layer.name,
            );
        }
        let mut item = self.item(layer, inherited, LayerKind::Image);
        item.rect = local(rect, area);
        item.image = Some(Arc::new(png));
        out.push(item);
    }

    /// A picture of a layer with its effects drawn in, for a style the app
    /// cannot keep.
    fn styled_picture(
        &mut self,
        layer: &di::Layer,
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) {
        let mut alone = layer.clone();
        alone.visible = true;
        alone.opacity = 1.0;
        alone.blend_mode = di::BlendMode::Normal;
        alone.clipped = false;
        // The whole artboard, so that shadows and glows are not cut off.
        let picture = self
            .draw(&[alone], area)
            .and_then(|(pixmap, origin)| trim(&pixmap, origin));
        let Some((png, rect)) = picture else {
            return;
        };
        self.notes.add(
            tr("Effects on layers with reduced Fill became part of the picture"),
            &layer.name,
        );
        let mut item = self.item(layer, inherited, LayerKind::Image);
        item.props.effects = Vec::new();
        item.rect = local(rect, area);
        item.image = Some(Arc::new(png));
        out.push(item);
    }

    /// A blurred layer: a picture of it, with room around for the blur, which
    /// is a filter on the picture and stays adjustable.
    fn blurred_picture(
        &mut self,
        layer: &di::Layer,
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) {
        let mut alone = layer.clone();
        alone.visible = true;
        alone.opacity = 1.0;
        alone.blend_mode = di::BlendMode::Normal;
        alone.clipped = false;
        alone.style = None;
        alone.blur = 0.0;
        for cut in inherited.cuts.iter().rev() {
            alone = wrap(alone, cut);
        }
        // A clip or mask cuts the blurred drawing, so then the blur has to be
        // part of the picture.
        let cut = layer.clip.is_some() || layer.mask.is_some() || !inherited.cuts.is_empty();
        let grown = |r: di::Rect, by: f64| {
            di::Rect::new(r.x - by, r.y - by, r.width + 2.0 * by, r.height + 2.0 * by)
        };
        let pad = (3.0 * layer.blur).ceil() + 2.0;
        // Not only the artboard: what is past its edge blurs into it.
        let whole = grown(layer.bounds.unwrap_or(area), pad);
        let Some((_, tight)) = self
            .draw(std::slice::from_ref(&alone), whole)
            .and_then(|(pixmap, origin)| trim(&pixmap, origin))
        else {
            return;
        };
        if cut {
            alone.blur = layer.blur;
        }
        let room = grown(tight, pad);
        let picture = self
            .draw(&[alone], room)
            .and_then(|(pixmap, origin)| Some((pixmap.encode_png().ok()?, pixmap, origin)));
        let Some((png, pixmap, (x, y))) = picture else {
            return;
        };
        let rect = di::Rect::new(x, y, pixmap.width().into(), pixmap.height().into());
        self.notes.add(
            tr("Blurred layers became pictures, with a blur you can still change"),
            &layer.name,
        );
        let mut item = self.item(layer, inherited, LayerKind::Image);
        item.rect = local(rect, area);
        item.image = Some(Arc::new(png));
        if !cut {
            item.props.edits.push(Step::from(Filter::GaussianBlur {
                radius: layer.blur as f32,
            }));
        }
        out.push(item);
    }

    fn clipped(
        &mut self,
        layer: &di::Layer,
        base: &di::Layer,
        area: di::Rect,
        inherited: &Inherited,
        out: &mut Vec<Item>,
    ) {
        let mut below = base.clone();
        below.visible = true;
        // Only the base's own pixels cut the layer, not its shadows.
        below.style = None;
        let mut top = layer.clone();
        top.visible = true;
        top.clipped = false;
        let Some(region) = region(&top, area).map_or(Some(area), |r| overlap(r, area)) else {
            return;
        };
        let (Some((alpha, _)), Some((mut pixmap, origin))) =
            (self.draw(&[below], region), self.draw_one(&top, region))
        else {
            return;
        };
        for (p, a) in pixmap.pixels_mut().iter_mut().zip(alpha.pixels()) {
            let k = a.alpha() as u32;
            let m = |v: u8| ((v as u32 * k + 127) / 255) as u8;
            *p = sk::PremultipliedColorU8::from_rgba(
                m(p.red()),
                m(p.green()),
                m(p.blue()),
                m(p.alpha()),
            )
            .unwrap_or(sk::PremultipliedColorU8::TRANSPARENT);
        }
        let Some((png, rect)) = trim(&pixmap, origin) else {
            return;
        };
        self.notes.add(
            tr("Clipping masks became pictures cut to the shape below"),
            &layer.name,
        );
        let mut item = self.item(layer, inherited, LayerKind::Image);
        item.props.visible &= base.visible;
        item.rect = local(rect, area);
        item.image = Some(Arc::new(png));
        out.push(item);
    }

    fn empty(region: di::Rect) -> Option<(sk::Pixmap, View)> {
        let (x, y) = (region.x.floor(), region.y.floor());
        let width = ((region.x + region.width).ceil() - x).min(f64::from(MAX_SIDE)) as u32;
        let height = ((region.y + region.height).ceil() - y).min(f64::from(MAX_SIDE)) as u32;
        Some((sk::Pixmap::new(width, height)?, View { x, y, scale: 1.0 }))
    }

    /// Draws sibling layers over `region`, and says where the picture starts.
    fn draw(&mut self, layers: &[di::Layer], region: di::Rect) -> Option<(sk::Pixmap, (f64, f64))> {
        let (mut pixmap, view) = Self::empty(region)?;
        Painter { text: self.text }.layers(layers, &mut pixmap, view);
        Some((pixmap, (view.x, view.y)))
    }

    /// Draws one layer without its opacity and blend mode, which become layer
    /// properties.
    fn draw_one(
        &mut self,
        layer: &di::Layer,
        region: di::Rect,
    ) -> Option<(sk::Pixmap, (f64, f64))> {
        let (mut pixmap, view) = Self::empty(region)?;
        Painter { text: self.text }.content(layer, &mut pixmap, view);
        Some((pixmap, (view.x, view.y)))
    }
}

/// Where a layer can have pixels, with room for its stroke.
fn region(layer: &di::Layer, area: di::Rect) -> Option<di::Rect> {
    if let Some(preview) = &layer.preview {
        return Some(di::Rect::new(
            f64::from(preview.x),
            f64::from(preview.y),
            f64::from(preview.image.width),
            f64::from(preview.image.height),
        ));
    }
    let bounds = layer.bounds?;
    let margin = match &layer.kind {
        di::LayerKind::Shape(shape) => shape.stroke.as_ref().map_or(2.0, |s| {
            let t = &layer.transform;
            let scale = t.a.hypot(t.b).max(t.c.hypot(t.d));
            2.0 + s.width * scale * s.miter_limit.clamp(1.0, 4.0)
        }),
        di::LayerKind::Text(_) => return None,
        // A group may hold strokes that reach past its bounds.
        di::LayerKind::Group(_) => area.width.max(area.height) * 0.05,
        di::LayerKind::Image(_) | di::LayerKind::Adjustment(_) => 2.0,
    };
    Some(di::Rect::new(
        bounds.x - margin,
        bounds.y - margin,
        bounds.width + 2.0 * margin,
        bounds.height + 2.0 * margin,
    ))
}

/// Puts a layer inside a group that carries a clip and mask.
fn wrap(layer: di::Layer, cut: &Cut) -> di::Layer {
    di::Layer {
        clip: cut.clip.clone(),
        mask: cut.mask.clone(),
        opacity: 1.0,
        blend_mode: di::BlendMode::Normal,
        visible: true,
        clipped: false,
        preview: None,
        style: None,
        kind: di::LayerKind::Group(di::Group {
            children: vec![di::Layer {
                opacity: 1.0,
                blend_mode: di::BlendMode::Normal,
                ..layer.clone()
            }],
            artboard: None,
            pass_through: false,
        }),
        ..layer
    }
}

/// Crops to the painted pixels and encodes them. `origin` is where the pixmap
/// starts in the document.
pub(crate) fn trim(pixmap: &sk::Pixmap, origin: (f64, f64)) -> Option<(Vec<u8>, di::Rect)> {
    let width = pixmap.width() as usize;
    let (mut left, mut top, mut right, mut bottom) = (width, usize::MAX, 0, 0);
    for (i, p) in pixmap.pixels().iter().enumerate() {
        if p.alpha() > 0 {
            let (x, y) = (i % width, i / width);
            left = left.min(x);
            right = right.max(x + 1);
            top = top.min(y);
            bottom = bottom.max(y + 1);
        }
    }
    if right == 0 {
        return None;
    }
    let (w, h) = ((right - left) as u32, (bottom - top) as u32);
    let area = sk::IntRect::from_xywh(left as i32, top as i32, w, h)?;
    let png = pixmap.as_ref().clone_rect(area)?.encode_png().ok()?;
    let rect = di::Rect::new(
        origin.0 + left as f64,
        origin.1 + top as f64,
        f64::from(w),
        f64::from(h),
    );
    Some((png, rect))
}

/// Where a local box lands: its unturned size about the same centre, and the
/// angle to turn it by.
/// A single line's box, from `x` and `w` wide, grown by up to a third so that
/// other words fit without wrapping. It grows the way the line is aligned and
/// no further than the `(left, right)` room the page has.
fn widened(x: f64, w: f64, align: tandem_core::TextAlign, (left, right): (f64, f64)) -> (f64, f64) {
    let wanted = 0.35 * w;
    let extra = match align {
        tandem_core::TextAlign::Left => wanted.min(right),
        tandem_core::TextAlign::Right => wanted.min(left),
        _ => wanted.min(2.0 * left.min(right)),
    };
    let before = match align {
        tandem_core::TextAlign::Left => 0.0,
        tandem_core::TextAlign::Right => extra,
        _ => extra / 2.0,
    };
    (x - before, w + extra)
}

fn turned_box(r: di::Rect, t: &di::Transform, frame: &Frame) -> (di::Rect, f32) {
    let (cx, cy) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let x = t.a * cx + t.c * cy + t.e;
    let y = t.b * cx + t.d * cy + t.f;
    let (w, h) = (r.width * frame.sx, r.height * frame.sy);
    let rect = di::Rect::new(x - w / 2.0, y - h / 2.0, w, h);
    (rect, frame.angle as f32)
}
