//! Receives a page's drawing operations and builds layers from them.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use tandem_i18n::{noop, tr, trf};

use hayro_interpret::font::GlyphRun;
use hayro_interpret::hayro_syntax::object::Dict;
use hayro_interpret::kurbo::{
    Affine, BezPath, Cap, Join, Point as KPoint, Rect as KRect, Shape as _,
};
use hayro_interpret::{
    CacheKey as _, ClipPath, Device, DrawMode, DrawProps, FillRule as PdfFillRule, Image,
    ImageData, ImageDrawProps, MaskType, Paint as PdfPaint, SoftMask, StrokeProps,
};

use super::layers;
use super::paint::{self, blend, transform};
use super::text::{self, Face, GlyphExt};
use crate::ImportOptions;
use crate::report::Report;
use crate::types::{
    BlendMode, Clip, ClipShape, Color, FillRule, Geometry, Group, Layer, LayerKind, LineCap,
    LineJoin, Paint, Raster, Rect, Shape, SoftMask as DrawnMask, Stroke, StrokeAlign, Transform,
};
use hayro_interpret::pattern::{Pattern, TilingPattern};

/// State that runs across pages.
pub(super) struct Shared<'o> {
    options: &'o ImportOptions,
    hidden: HashSet<String>,
    last_id: u32,
    count: usize,
    pixels: u64,
    /// The page only holds Illustrator's "saved without PDF content" notice.
    pub placeholder: bool,
    pub(super) faces: text::Faces,
}

impl<'o> Shared<'o> {
    pub fn new(options: &'o ImportOptions, hidden: &[String]) -> Self {
        Shared {
            options,
            hidden: hidden.iter().cloned().collect(),
            last_id: 0,
            count: 0,
            pixels: 0,
            placeholder: false,
            faces: text::Faces::default(),
        }
    }

    pub fn next_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }
}

/// One cell of a tiling pattern.
struct Tile {
    /// In the cell's own units, from (0, 0).
    layers: Vec<Layer>,
    /// The distance from one cell to the next.
    width: f64,
    height: f64,
    /// Maps the cell to the document.
    place: Affine,
}

/// The picture that is all a tile draws, looking through the groups around it.
fn only_picture(layers: &[Layer]) -> Option<(&Layer, &Raster)> {
    let [layer] = layers else {
        return None;
    };
    let plain = layer.blend_mode == BlendMode::Normal
        && layer.mask.is_none()
        && layer.soft_mask.is_none()
        && layer.clip.is_none();
    match &layer.kind {
        LayerKind::Image(raster) if plain => Some((layer, raster)),
        LayerKind::Group(group) if plain && layer.opacity >= 1.0 => only_picture(&group.children),
        _ => None,
    }
}

/// Something that wraps the layers drawn while it is open.
enum Container {
    Named { name: String, hidden: bool },
    Clip(ClipShape),
    Group { opacity: f32, blend: BlendMode },
    Mask(Box<DrawnMask>),
}

impl Container {
    /// Whether two containers drawn one after the other are really one.
    fn continues(&self, next: &Container) -> bool {
        match (self, next) {
            (Container::Named { name: a, .. }, Container::Named { name: b, .. }) => a == b,
            (Container::Clip(a), Container::Clip(b)) => a == b,
            _ => false,
        }
    }
}

pub(super) struct Builder<'b, 'o> {
    pub(super) shared: &'b mut Shared<'o>,
    pub(super) report: &'b mut Report,
    page: KRect,
    containers: Vec<Container>,
    /// Open containers, outermost first.
    active: Vec<usize>,
    /// One entry per open marked content, clip and group, so that each end
    /// closes what its start opened.
    marks: Vec<Option<usize>>,
    clips: Vec<Option<usize>>,
    /// What can still be seen inside each open clip.
    seen: Vec<KRect>,
    /// Per group, its own container and the one of its mask.
    groups: Vec<(Option<usize>, Option<usize>)>,
    /// The container made for each soft mask, `None` if it cannot be kept.
    masks: HashMap<u128, Option<usize>>,
    leaves: Vec<(Vec<usize>, Layer)>,
    /// Glyphs waiting to be joined into lines.
    glyphs: Vec<text::Placed>,
}

fn rect_of(r: KRect) -> Rect {
    Rect::new(r.x0, r.y0, r.width(), r.height())
}

fn rule(rule: PdfFillRule) -> FillRule {
    match rule {
        PdfFillRule::NonZero => FillRule::NonZero,
        PdfFillRule::EvenOdd => FillRule::EvenOdd,
    }
}

impl<'b, 'o> Builder<'b, 'o> {
    pub fn new(shared: &'b mut Shared<'o>, report: &'b mut Report, page: KRect) -> Self {
        Builder {
            shared,
            report,
            page,
            containers: Vec::new(),
            active: Vec::new(),
            marks: Vec::new(),
            clips: Vec::new(),
            seen: Vec::new(),
            groups: Vec::new(),
            masks: HashMap::new(),
            leaves: Vec::new(),
            glyphs: Vec::new(),
        }
    }

    fn open(&mut self, container: Container) -> Option<usize> {
        let id = self.containers.len();
        self.containers.push(container);
        self.active.push(id);
        Some(id)
    }

    fn close(&mut self, id: Option<usize>) {
        if let Some(id) = id
            && let Some(at) = self.active.iter().rposition(|&a| a == id)
        {
            self.active.remove(at);
        }
    }

    /// A new layer, unless the file has too many already.
    pub(super) fn layer(
        &mut self,
        name: impl Into<String>,
        kind: LayerKind,
        place: Transform,
        bounds: Rect,
    ) -> Option<Layer> {
        if self.shared.count >= self.shared.options.max_layers {
            self.report.dropped(
                "pdf.too-many-layers",
                None,
                trf!(
                    "Only the first {count} objects were imported.",
                    count = self.shared.options.max_layers
                ),
            );
            return None;
        }
        self.shared.count += 1;
        Some(Layer {
            id: self.shared.next_id(),
            name: name.into(),
            visible: true,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            locked: false,
            clipped: false,
            transform: place,
            bounds: Some(bounds),
            mask: None,
            soft_mask: None,
            blur: 0.0,
            clip: None,
            preview: None,
            style: None,
            kind,
        })
    }

    pub(super) fn push(&mut self, path: Vec<usize>, layer: Layer) {
        self.leaves.push((path, layer));
    }

    /// Opens the container of a soft mask around what is drawn next, to be
    /// closed with `close`. The same mask in a row makes one masked group.
    fn open_mask(&mut self, mask: &Option<SoftMask<'_>>) -> Option<usize> {
        let mask = mask.as_ref()?;
        let key = mask.cache_key();
        let id = match self.masks.get(&key) {
            Some(&id) => id,
            None => {
                let id = self.read_mask(mask).map(|drawn| {
                    self.containers.push(Container::Mask(Box::new(drawn)));
                    self.containers.len() - 1
                });
                self.masks.insert(key, id);
                id
            }
        };
        if id.is_none() {
            self.report.dropped(
                "pdf.soft-mask",
                None,
                tr("An opacity mask or soft fade was not applied."),
            );
        }
        // A group's mask is not applied again to what is inside it.
        let id = id.filter(|id| !self.active.contains(id))?;
        self.active.push(id);
        Some(id)
    }

    /// The layers that draw a mask, if they say all of it.
    fn read_mask(&mut self, mask: &SoftMask<'_>) -> Option<DrawnMask> {
        let alpha = mask.mask_type() == MaskType::Alpha;
        // Behind a brightness mask lies black, unless the file says otherwise.
        let backdrop = mask.background_color().to_rgba().to_rgba8();
        if mask.transfer_function().is_some() || (!alpha && backdrop[..3] != [0; 3]) {
            return None;
        }
        let mut report = Report::default();
        let mut inside = Builder::new(&mut *self.shared, &mut report, self.page);
        mask.interpret(&mut inside);
        let layers = inside.finish();
        if report.losses() > 0 {
            return None;
        }
        // Outside what the mask draws, it hides.
        let region = layers
            .iter()
            .filter_map(|l| l.bounds)
            .reduce(Rect::union)
            .unwrap_or_default();
        Some(DrawnMask {
            layers,
            alpha,
            region,
        })
    }

    fn flush_text(&mut self) {
        if !self.glyphs.is_empty() {
            let glyphs = std::mem::take(&mut self.glyphs);
            text::layout(self, glyphs);
        }
    }

    pub fn finish(mut self) -> Vec<Layer> {
        self.flush_text();
        let leaves = std::mem::take(&mut self.leaves);
        self.tree(leaves, 0)
    }

    fn tree(&mut self, leaves: Vec<(Vec<usize>, Layer)>, depth: usize) -> Vec<Layer> {
        let mut out = Vec::new();
        let mut leaves = leaves.into_iter().peekable();
        while let Some((path, layer)) = leaves.next() {
            let Some(&id) = path.get(depth) else {
                out.push(layer);
                continue;
            };
            let mut inside = vec![(path, layer)];
            while let Some(next) = leaves.peek() {
                let same = next.0.get(depth).is_some_and(|&other| {
                    other == id || self.containers[id].continues(&self.containers[other])
                });
                if !same {
                    break;
                }
                inside.extend(leaves.next());
            }
            let children = self.tree(inside, depth + 1);
            self.wrap(id, children, &mut out);
        }
        out
    }

    /// Turns a container and its layers into as little structure as shows the
    /// same picture.
    fn wrap(&mut self, id: usize, mut children: Vec<Layer>, out: &mut Vec<Layer>) {
        let bounds = children
            .iter()
            .filter_map(|c| c.bounds)
            .reduce(Rect::union)
            .unwrap_or_default();
        let group = |children: Vec<Layer>, pass_through| {
            LayerKind::Group(Group {
                children,
                artboard: None,
                pass_through,
                solid: false,
            })
        };
        match &self.containers[id] {
            Container::Named { name, hidden } => {
                let (name, hidden) = (name.clone(), *hidden);
                if let Some(mut layer) =
                    self.layer(name, group(children, true), Transform::IDENTITY, bounds)
                {
                    layer.visible = !hidden;
                    out.push(layer);
                }
            }
            Container::Group { opacity, blend } => {
                let (opacity, blend) = (*opacity, *blend);
                if children.len() == 1
                    && (blend == BlendMode::Normal || children[0].blend_mode == BlendMode::Normal)
                {
                    children[0].opacity *= opacity;
                    if blend != BlendMode::Normal {
                        children[0].blend_mode = blend;
                    }
                    out.extend(children);
                } else if let Some(mut layer) = self.layer(
                    tr("Group##layer"),
                    group(children, false),
                    Transform::IDENTITY,
                    bounds,
                ) {
                    layer.opacity = opacity;
                    layer.blend_mode = blend;
                    out.push(layer);
                }
            }
            Container::Mask(mask) => {
                let mask = mask.clone();
                if let [only] = &mut children[..]
                    && only.mask.is_none()
                    && only.soft_mask.is_none()
                {
                    only.soft_mask = Some(mask);
                    out.extend(children);
                } else if let Some(mut layer) = self.layer(
                    tr("Group##layer"),
                    group(children, false),
                    Transform::IDENTITY,
                    bounds,
                ) {
                    layer.soft_mask = Some(mask);
                    out.push(layer);
                }
            }
            Container::Clip(shape) => {
                let shape = shape.clone();
                clip(self, shape, children, out);
            }
        }
    }

    fn shape(
        &mut self,
        path: &BezPath,
        props: &DrawProps<'_>,
        fill: Option<PdfFillRule>,
        stroke: Option<&StrokeProps>,
    ) {
        // Put coordinates straight into document space when that loses nothing.
        let [a, b, c, d, ..] = props.transform.as_coeffs();
        let even = b == 0.0 && c == 0.0 && (a.abs() - d.abs()).abs() <= 1e-6 * a.abs();
        let (local, place, scale) = if even {
            (props.transform * path.clone(), Affine::IDENTITY, a.abs())
        } else {
            (path.clone(), props.transform, 1.0)
        };
        if local.elements().len() < 2 {
            return;
        }
        let inverse = if even {
            Affine::IDENTITY
        } else {
            place.inverse()
        };
        let mut tile = None;
        if fill.is_some()
            && stroke.is_none()
            && let PdfPaint::Pattern(pattern) = &props.paint
            && let Pattern::Tiling(tiling) = pattern.as_ref()
        {
            tile = self.read_tile(tiling);
        }
        if let Some(tile) = &tile {
            let outline = ClipShape {
                geometry: paint::geometry(&local),
                transform: transform(place),
                fill_rule: fill.map_or(FillRule::NonZero, rule),
            };
            let area = place.transform_rect_bbox(local.bounding_box());
            if self.pictured(tile, outline, area, blend(props.blend_mode)) {
                return;
            }
        }
        let converted = match tile {
            Some(tile) => paint::Converted {
                paint: Paint::Pattern {
                    layers: tile.layers,
                    width: tile.width,
                    height: tile.height,
                    transform: transform(inverse * tile.place),
                },
                lost: None,
            },
            None => paint::convert(&props.paint, inverse),
        };
        if let Some(lost) = converted.lost {
            self.report.approximated("pdf.paint", None, lost);
        }
        let mut value = converted.paint;
        let mut opacity = 1.0;
        if let Paint::Solid(color) = &mut value {
            if color.a == 0 {
                return;
            }
            // Designers think of this as the object's opacity.
            opacity = f32::from(color.a) / 255.0;
            color.a = 255;
        }
        let stroke = stroke.map(|s| {
            let width = f64::from(s.line_width).abs();
            Stroke {
                paint: value.clone(),
                // Zero means the thinnest line the device can draw.
                width: if width > 0.0 { width * scale } else { 1.0 },
                cap: match s.line_cap {
                    Cap::Butt => LineCap::Butt,
                    Cap::Round => LineCap::Round,
                    Cap::Square => LineCap::Square,
                },
                join: match s.line_join {
                    Join::Miter => LineJoin::Miter,
                    Join::Round => LineJoin::Round,
                    Join::Bevel => LineJoin::Bevel,
                },
                miter_limit: f64::from(s.miter_limit),
                dash: s.dash_array.iter().map(|d| f64::from(*d) * scale).collect(),
                dash_offset: f64::from(s.dash_offset) * scale,
                align: StrokeAlign::Center,
            }
        });
        let geometry = paint::geometry(&local);
        let mut area = place.transform_rect_bbox(local.bounding_box());
        if let Some(s) = &stroke {
            area = area.inflate(s.width / 2.0, s.width / 2.0);
        }
        let place = transform(place);
        let mode = blend(props.blend_mode);

        // A fill followed by a stroke of the same outline is one object.
        if let Some(stroke) = &stroke
            && let Some((path_to, last)) = self.leaves.last_mut()
            && *path_to == self.active
            && last.transform == place
            && last.blend_mode == mode
            && (last.opacity - opacity).abs() < 1e-3
            && let LayerKind::Shape(shape) = &mut last.kind
            && shape.stroke.is_none()
            && shape.geometry == geometry
        {
            shape.stroke = Some(stroke.clone());
            last.bounds = Some(rect_of(area));
            return;
        }

        let name = tr(match geometry {
            Geometry::Rect { .. } => noop("Rectangle"),
            Geometry::Ellipse { .. } => noop("Ellipse"),
            Geometry::Path(_) => noop("Path"),
        });
        let kind = LayerKind::Shape(Shape {
            geometry,
            fill: fill.map(|_| value),
            fill_rule: fill.map_or(FillRule::NonZero, rule),
            stroke,
        });
        let path = self.active.clone();
        if let Some(mut layer) = self.layer(name, kind, place, rect_of(area)) {
            layer.opacity = opacity;
            layer.blend_mode = mode;
            self.push(path, layer);
        }
    }

    /// The tile of a tiling pattern, and how it lies in the document. `None`
    /// if its content cannot all be said with layers.
    fn read_tile<'a>(&mut self, pattern: &TilingPattern<'a>) -> Option<Tile> {
        let cell = pattern.bbox;
        let width = f64::from(pattern.x_step).abs();
        let height = f64::from(pattern.y_step).abs();
        if !(width.is_finite() && height.is_finite() && cell.x0.is_finite() && cell.y0.is_finite())
        {
            return None;
        }
        let mut report = Report::default();
        // The cell plays the page, so that its own outline cuts nothing.
        let page = KRect::new(0.0, 0.0, cell.width(), cell.height());
        let mut inside = Builder::new(&mut *self.shared, &mut report, page);
        pattern.interpret(&mut inside, Affine::translate((-cell.x0, -cell.y0)))?;
        let mut layers = inside.finish();
        if report.losses() > 0 || layers.is_empty() {
            return None;
        }
        for layer in &mut layers {
            layer.opacity *= pattern.opacity;
        }
        Some(Tile {
            layers,
            width,
            height,
            place: pattern.matrix * Affine::translate((cell.x0, cell.y0)),
        })
    }

    /// Some programs paint a photo as a pattern that shows it once. It comes
    /// in as a picture clipped to the shape, not as a fill.
    fn pictured(&mut self, tile: &Tile, shape: ClipShape, area: KRect, mode: BlendMode) -> bool {
        let Some((picture, raster)) = only_picture(&tile.layers) else {
            return false;
        };
        let place = transform(tile.place).then_inner(&picture.transform);
        let size = Rect::new(0.0, 0.0, f64::from(raster.width), f64::from(raster.height));
        let shown = size.transformed(&place);
        // Rounding in exported matrices leaves sub-pixel gaps.
        if shown.x > area.x0 + 0.5
            || shown.y > area.y0 + 0.5
            || shown.x + shown.width < area.x1 - 0.5
            || shown.y + shown.height < area.y1 - 0.5
        {
            return false;
        }
        let path = self.active.clone();
        let kind = LayerKind::Image(raster.clone());
        if let Some(mut layer) = self.layer(tr("Image"), kind, place, rect_of(area)) {
            layer.opacity = picture.opacity;
            layer.blend_mode = mode;
            layer.clip = Some(Clip {
                shapes: vec![shape],
            });
            self.push(path, layer);
        }
        true
    }

    fn masked_shape(
        &mut self,
        path: &BezPath,
        props: &DrawProps<'_>,
        fill: Option<PdfFillRule>,
        stroke: Option<&StrokeProps>,
    ) {
        let mask = self.open_mask(&props.soft_mask);
        self.shape(path, props, fill, stroke);
        self.close(mask);
    }

    fn image(&mut self, raster: Raster, place: Affine, mode: BlendMode) {
        let (w, h) = (f64::from(raster.width), f64::from(raster.height));
        let mut raster = raster;
        let mut place = place;
        // Store upright pixels, so that the transform only moves and scales.
        let [a, b, c, d, ..] = place.as_coeffs();
        if b.abs() < 1e-9 && c.abs() < 1e-9 {
            let width = raster.width as usize * 4;
            if a < 0.0 {
                for row in raster.rgba.chunks_exact_mut(width) {
                    let pixels: Vec<u8> = row.chunks_exact(4).rev().flatten().copied().collect();
                    row.copy_from_slice(&pixels);
                }
                place = place * Affine::translate((w, 0.0)) * Affine::scale_non_uniform(-1.0, 1.0);
            }
            if d < 0.0 {
                raster.rgba = raster
                    .rgba
                    .chunks_exact(width)
                    .rev()
                    .flatten()
                    .copied()
                    .collect();
                place = place * Affine::translate((0.0, h)) * Affine::scale_non_uniform(1.0, -1.0);
            }
        }
        let area = place.transform_rect_bbox(KRect::new(0.0, 0.0, w, h));
        let path = self.active.clone();
        let kind = LayerKind::Image(raster);
        if let Some(mut layer) = self.layer(tr("Image"), kind, transform(place), rect_of(area)) {
            layer.blend_mode = mode;
            self.push(path, layer);
        }
    }

    /// Whether an image of this size may still be decoded.
    fn room_for(&mut self, width: u32, height: u32) -> bool {
        let count = u64::from(width) * u64::from(height);
        let fits = count > 0
            && count <= self.shared.options.max_pixels
            && self.shared.pixels + count <= self.shared.options.max_total_pixels;
        if fits {
            self.shared.pixels += count;
        } else {
            self.report.dropped(
                "pdf.image-too-large",
                None,
                trf!(
                    "An image of {width} × {height} pixels was too large to import.",
                    width,
                    height
                ),
            );
        }
        fits
    }
}

/// Applies a clip to the layers drawn inside it.
fn clip(
    builder: &mut Builder<'_, '_>,
    shape: ClipShape,
    mut children: Vec<Layer>,
    out: &mut Vec<Layer>,
) {
    let area = match &shape.geometry {
        Geometry::Rect { rect, .. } => *rect,
        Geometry::Ellipse { center, rx, ry } => {
            Rect::new(center.x - rx, center.y - ry, 2.0 * rx, 2.0 * ry)
        }
        Geometry::Path(segments) => crate::svg::geometry::path_bounds(segments).unwrap_or_default(),
    };
    let inside = |r: Rect| {
        const SLACK: f64 = 0.5;
        r.x >= area.x - SLACK
            && r.y >= area.y - SLACK
            && r.x + r.width <= area.x + area.width + SLACK
            && r.y + r.height <= area.y + area.height + SLACK
    };
    let square = matches!(shape.geometry, Geometry::Rect { .. });
    // A rectangle around everything inside it cuts nothing.
    if square && children.iter().all(|c| c.bounds.is_some_and(inside)) {
        out.extend(children);
        return;
    }
    // A gradient clipped to an outline is a gradient filled shape.
    if let [only] = children.as_mut_slice()
        && only.transform == Transform::IDENTITY
        && only.clip.is_none()
        && let LayerKind::Shape(Shape {
            geometry: Geometry::Rect { rect, .. },
            fill: Some(Paint::LinearGradient { .. } | Paint::RadialGradient { .. }),
            fill_rule,
            stroke: None,
        }) = &mut only.kind
        && rect.x <= area.x + 0.5
        && rect.y <= area.y + 0.5
        && rect.x + rect.width >= area.x + area.width - 0.5
        && rect.y + rect.height >= area.y + area.height - 0.5
    {
        *fill_rule = shape.fill_rule;
        only.name = tr(match shape.geometry {
            Geometry::Rect { .. } => noop("Rectangle"),
            Geometry::Ellipse { .. } => noop("Ellipse"),
            Geometry::Path(_) => noop("Path"),
        })
        .into();
        only.bounds = Some(area);
        if let LayerKind::Shape(s) = &mut only.kind {
            s.geometry = shape.geometry;
        }
        out.extend(children);
        return;
    }
    let shown = |r: Rect| {
        let x = r.x.max(area.x);
        let y = r.y.max(area.y);
        Rect::new(
            x,
            y,
            ((r.x + r.width).min(area.x + area.width) - x).max(0.0),
            ((r.y + r.height).min(area.y + area.height) - y).max(0.0),
        )
    };
    let cut = Clip {
        shapes: vec![shape],
    };
    if let [only] = children.as_mut_slice()
        && only.clip.is_none()
        && !matches!(only.kind, LayerKind::Group(_))
    {
        only.bounds = only.bounds.map(shown);
        only.clip = Some(cut);
        out.extend(children);
        return;
    }
    let bounds = children
        .iter()
        .filter_map(|c| c.bounds)
        .reduce(Rect::union)
        .map_or(area, shown);
    let kind = LayerKind::Group(Group {
        children,
        artboard: None,
        pass_through: true,
        solid: false,
    });
    if let Some(mut layer) = builder.layer(tr("Clipping group"), kind, Transform::IDENTITY, bounds)
    {
        layer.clip = Some(cut);
        out.push(layer);
    }
}

impl<'a> Device<'a> for Builder<'_, '_> {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        self.flush_text();
        match mode {
            DrawMode::Fill(fill) => self.masked_shape(path, &props, Some(*fill), None),
            DrawMode::Stroke(stroke) => self.masked_shape(path, &props, None, Some(stroke)),
            DrawMode::FillAndStroke(fill, stroke) => {
                self.masked_shape(path, &props, Some(*fill), Some(stroke))
            }
            DrawMode::Invisible => {}
        }
    }

    fn push_clip_path(&mut self, clip: &ClipPath) {
        self.flush_text();
        // A clip as large as the page cuts nothing.
        let whole = paint::as_rect(&clip.path).is_some_and(|r| {
            r.x <= self.page.x0 + 0.5
                && r.y <= self.page.y0 + 0.5
                && r.x + r.width >= self.page.x1 - 0.5
                && r.y + r.height >= self.page.y1 - 0.5
        });
        let id = if whole {
            None
        } else {
            self.open(Container::Clip(ClipShape {
                geometry: paint::geometry(&clip.path),
                transform: Transform::IDENTITY,
                fill_rule: rule(clip.fill),
            }))
        };
        self.clips.push(id);
        let around = self.seen.last().copied().unwrap_or(self.page);
        self.seen.push(around.intersect(clip.path.bounding_box()));
    }

    fn pop_clip(&mut self) {
        self.flush_text();
        let id = self.clips.pop().flatten();
        self.close(id);
        self.seen.pop();
    }

    fn push_transparency_group(
        &mut self,
        opacity: f32,
        mask: Option<SoftMask<'a>>,
        mode: hayro_interpret::BlendMode,
        _isolated: bool,
        _knockout: bool,
    ) {
        self.flush_text();
        let mask = self.open_mask(&mask);
        let mode = blend(mode);
        let id = if opacity >= 1.0 && mode == BlendMode::Normal {
            None
        } else {
            self.open(Container::Group {
                opacity: opacity.clamp(0.0, 1.0),
                blend: mode,
            })
        };
        self.groups.push((id, mask));
    }

    fn pop_transparency_group(&mut self) {
        self.flush_text();
        let (id, mask) = self.groups.pop().unwrap_or_default();
        self.close(id);
        self.close(mask);
    }

    fn begin_marked_content(&mut self, tag: &[u8], properties: Option<&Dict<'_>>) {
        let name = properties.filter(|_| tag == b"OC").and_then(layers::name);
        let id = match name {
            Some(name) => {
                self.flush_text();
                let hidden = self.shared.hidden.contains(&name);
                self.open(Container::Named { name, hidden })
            }
            None => None,
        };
        self.marks.push(id);
    }

    fn end_marked_content(&mut self) {
        let id = self.marks.pop().flatten();
        if id.is_some() {
            self.flush_text();
            self.close(id);
        }
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let (fill, stroke) = match mode {
            DrawMode::Invisible => {
                self.report.dropped(
                    "pdf.invisible-text",
                    None,
                    tr("Invisible text (such as a scan's text layer) was not imported."),
                );
                return;
            }
            DrawMode::Fill(_) => (true, None),
            DrawMode::Stroke(s) => (false, Some(s)),
            DrawMode::FillAndStroke(_, s) => (true, Some(s)),
        };
        let mask = self.open_mask(&props.soft_mask);
        let converted = paint::convert(&props.paint, Affine::IDENTITY);
        let (color, gradient) = match converted.paint {
            Paint::Solid(color) => (color, None),
            paint => {
                let first = match &paint {
                    Paint::LinearGradient { stops, .. } | Paint::RadialGradient { stops, .. } => {
                        stops.first().map(|s| s.color)
                    }
                    Paint::Solid(c) => Some(*c),
                    Paint::Pattern { .. } => None,
                };
                (first.unwrap_or(Color::BLACK), Some(Rc::new(paint)))
            }
        };
        // Glyphs without a known character can only be kept as outlines.
        let mut outlines = BezPath::new();
        let writing = run.writing_mode();
        for positioned in run.glyphs() {
            let glyph = positioned.transform();
            let place = props.transform * glyph;
            let letters = match positioned.as_unicode_text() {
                Some(letters)
                    if writing == hayro_interpret::hayro_cmap::WritingMode::Horizontal =>
                {
                    letters
                }
                _ => {
                    match positioned.outline_glyph() {
                        Some(outline) => outlines.extend(place * outline.outline()),
                        None => self.report.dropped(
                            "pdf.glyph",
                            None,
                            tr("Some characters could not be read and are missing."),
                        ),
                    }
                    continue;
                }
            };
            let origin = place * KPoint::ORIGIN;
            let along = place * KPoint::new(1000.0, 0.0) - origin;
            let up = place * KPoint::new(0.0, 1000.0) - origin;
            let size = up.hypot();
            let length = along.hypot();
            if !(size.is_finite() && size > 0.01 && length > 0.0 && origin.is_finite()) {
                continue;
            }
            let (face, width) = match positioned.outline_glyph() {
                Some(outline) => (
                    self.shared.faces.of(outline),
                    outline.advance_width().map(f64::from),
                ),
                None => (Face::unknown(), None),
            };
            // A see-through pass draws nothing. Writers use one to lay an
            // outline down by itself, and kept, it would split the lines apart.
            if color.a == 0 && gradient.is_none() {
                continue;
            }
            // A letter that a clip (a form field's box, say) cuts away whole
            // is not there to see, and kept, it would spill out of the clip.
            let advance = length * width.unwrap_or(500.0) / 1000.0;
            if let Some(seen) = self.seen.last() {
                let middle = origin + along / length * (advance / 2.0) + up * 0.3;
                if !seen.inflate(size * 0.4, size * 0.4).contains(middle) {
                    continue;
                }
            }
            let line = stroke.map(|s| {
                // The line width is in user space, not in glyph space.
                let [a, b, c, d, ..] = props.transform.as_coeffs();
                f64::from(s.line_width).abs() * (a * d - b * c).abs().sqrt()
            });
            self.glyphs.push(text::Placed {
                origin,
                along: along / length,
                size,
                stretch: length / size,
                advance,
                letters,
                face,
                fill: fill.then_some(color),
                gradient: gradient.clone().filter(|_| fill),
                stroke: line.map(|w| (color, w)),
                blend: blend(props.blend_mode),
                path: self.active.clone(),
            });
        }
        if !outlines.elements().is_empty() {
            self.report.rasterized(
                "pdf.text-outlined",
                None,
                tr("Some text could not be read as letters and became shapes."),
            );
            let props = DrawProps {
                transform: Affine::IDENTITY,
                ..props
            };
            self.flush_text();
            self.shape(&outlines, &props, Some(PdfFillRule::NonZero), None);
        }
        self.close(mask);
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        self.flush_text();
        let mode = blend(props.blend_mode);
        let mut decoded = None;
        match &image {
            Image::Raster(source) => {
                if !self.room_for(source.width(), source.height()) {
                    return;
                }
                source.with_rgba(
                    |data, alpha| {
                        let (width, height, factors, channels, pixels) = match &data {
                            ImageData::Rgb(d) => (d.width, d.height, d.scale_factors, 3, &d.data),
                            ImageData::Luma(d) => (d.width, d.height, d.scale_factors, 1, &d.data),
                        };
                        let count = width as usize * height as usize;
                        if count == 0 || pixels.len() < count * channels {
                            return;
                        }
                        let mut rgba = Vec::with_capacity(count * 4);
                        for (i, p) in pixels.chunks_exact(channels).take(count).enumerate() {
                            let a = alpha.as_ref().map_or(255, |m| {
                                // The mask may have its own resolution.
                                let x = (i % width as usize) * m.width as usize / width as usize;
                                let y = (i / width as usize) * m.height as usize / height as usize;
                                m.data.get(y * m.width as usize + x).copied().unwrap_or(255)
                            });
                            rgba.extend([p[0], p[channels / 2], p[channels - 1], a]);
                        }
                        decoded = Some((
                            Raster {
                                width,
                                height,
                                rgba,
                            },
                            factors,
                        ));
                    },
                    None,
                );
            }
            Image::Stencil(source) => {
                if !self.room_for(source.width(), source.height()) {
                    return;
                }
                let mut unsupported = false;
                source.with_stencil(
                    |mask, paint| {
                        let PdfPaint::Color(color) = paint else {
                            unsupported = true;
                            return;
                        };
                        let [r, g, b, a] = color.to_rgba().to_rgba8();
                        let count = mask.width as usize * mask.height as usize;
                        if count == 0 || mask.data.len() < count {
                            return;
                        }
                        let rgba = mask.data[..count]
                            .iter()
                            .flat_map(|&v| [r, g, b, ((u16::from(v) * u16::from(a)) / 255) as u8])
                            .collect();
                        let raster = Raster {
                            width: mask.width,
                            height: mask.height,
                            rgba,
                        };
                        decoded = Some((raster, mask.scale_factors));
                    },
                    None,
                );
                if unsupported {
                    self.report.dropped(
                        "pdf.patterned-mask",
                        None,
                        tr("A patterned one color image was not imported."),
                    );
                }
            }
        }
        match decoded {
            Some((raster, (sx, sy))) => {
                let place =
                    props.transform * Affine::scale_non_uniform(f64::from(sx), f64::from(sy));
                let mask = self.open_mask(&props.soft_mask);
                self.image(raster, place, mode);
                self.close(mask);
            }
            None => {
                self.report
                    .dropped("pdf.image-data", None, tr("Some images could not be read."))
            }
        }
    }
}
