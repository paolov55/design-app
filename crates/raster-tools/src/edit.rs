//! Non-destructive editing. A photo keeps its original pixels; an [`EditStack`] is the ordered
//! list of everything done to it. Each [`Step`] works like a Photoshop adjustment layer or smart
//! filter: it can be switched off, faded, blended and masked at any time.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::adjust::Adjustment;
use crate::blend::{self, BlendMode};
use crate::color;
use crate::filter::Filter;
use crate::geom::Point;
use crate::image::{Image, Mask, to_u8, unit};
use crate::mask::MaskSpec;
use crate::paint::Stroke;
use crate::retouch::Retouch;
use crate::transform::{self, Framing};

fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.0
}

/// What a step does. Coordinates and distances are full-resolution source pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Adjust(Adjustment),
    Filter(Filter),
    Retouch(Retouch),
    /// Solid colour layer.
    Fill {
        color: [u8; 4],
    },
    /// Gradient layer running from `from` to `to`, with `(position, RGBA)` stops.
    Gradient {
        from: Point,
        to: Point,
        stops: Vec<(f32, [u8; 4])>,
    },
    /// Brush and Pencil.
    Paint {
        stroke: Stroke,
        color: [u8; 3],
    },
    /// Eraser: makes pixels transparent without losing them.
    Erase {
        stroke: Stroke,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    #[serde(default)]
    pub id: u64,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// 0..1.
    #[serde(default = "one")]
    pub opacity: f32,
    #[serde(default)]
    pub blend: BlendMode,
    /// Limits the step to part of the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<MaskSpec>,
    #[serde(flatten)]
    pub op: Op,
}

impl Step {
    pub fn new(op: Op) -> Self {
        Self {
            id: 0,
            enabled: true,
            opacity: 1.0,
            blend: BlendMode::Normal,
            mask: None,
            op,
        }
    }

    /// True for a step made at places in one picture, which another picture in
    /// its stead would not have there.
    pub fn tied_to_picture(&self) -> bool {
        let placed = matches!(
            self.op,
            Op::Retouch(_) | Op::Paint { .. } | Op::Erase { .. } | Op::Gradient { .. }
        );
        placed || self.mask.as_ref().is_some_and(|m| !m.follows_content())
    }

    pub fn masked(mut self, mask: MaskSpec) -> Self {
        self.mask = Some(mask);
        self
    }

    pub fn blended(mut self, blend: BlendMode, opacity: f32) -> Self {
        self.blend = blend;
        self.opacity = opacity;
        self
    }
}

impl From<Adjustment> for Step {
    fn from(a: Adjustment) -> Self {
        Step::new(Op::Adjust(a))
    }
}

impl From<Filter> for Step {
    fn from(f: Filter) -> Self {
        Step::new(Op::Filter(f))
    }
}

impl From<Retouch> for Step {
    fn from(r: Retouch) -> Self {
        Step::new(Op::Retouch(r))
    }
}

/// Edits in the order they apply (the first is at the bottom of the layer list). Steps are
/// shared between clones, so copying a stack is cheap however many strokes it holds.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct EditStack {
    pub steps: Vec<Arc<Step>>,
}

impl EditStack {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Adds a step on top and returns its id, unique within this stack.
    pub fn push(&mut self, step: impl Into<Step>) -> u64 {
        let mut step = step.into();
        let id = self
            .steps
            .iter()
            .map(|s| s.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        step.id = id;
        self.steps.push(Arc::new(step));
        id
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Step> {
        self.steps
            .iter_mut()
            .find(|s| s.id == id)
            .map(Arc::make_mut)
    }

    pub fn remove(&mut self, id: u64) -> Option<Step> {
        let i = self.steps.iter().position(|s| s.id == id)?;
        Some(Arc::unwrap_or_clone(self.steps.remove(i)))
    }

    /// Moves a step to position `index` in the list.
    pub fn reorder(&mut self, id: u64, index: usize) {
        if let Some(i) = self.steps.iter().position(|s| s.id == id) {
            let step = self.steps.remove(i);
            self.steps.insert(index.min(self.steps.len()), step);
        }
    }
}

/// A flat or gradient layer, limited by the mask and composited like any other layer.
fn fill_layer(
    input: &Image,
    step: &Step,
    mask: Option<&Mask>,
    color: impl Fn(u32, u32) -> [u8; 4] + Sync,
) -> Image {
    let opacity = unit(step.opacity);
    let mut out = input.clone();
    out.for_each_pixel(|x, y, p| {
        let mut k = opacity;
        if let Some(m) = mask {
            k *= m.get(x, y) as f32 / 255.0;
        }
        let src = color(x, y);
        if step.blend == BlendMode::Dissolve {
            if blend::hash_noise(x, y, 0) < k * src[3] as f32 / 255.0 {
                p.copy_from_slice(&[src[0], src[1], src[2], 255]);
            }
        } else {
            blend::blend_pixel(p, src, step.blend, k);
        }
    });
    out
}

/// Applies one step to `input`. `source` is the untouched picture at the same size, which masks
/// and healing read so they do not shift when earlier edits change; `scale` is its size relative
/// to full resolution.
pub fn apply_step(input: &Image, source: &Image, step: &Step, scale: f32) -> Image {
    if !step.enabled || unit(step.opacity) <= 0.0 || input.is_empty() {
        return input.clone();
    }
    let scale = valid_scale(scale);
    let mask = step.mask.as_ref().map(|m| m.render(source, scale));
    let mask = mask.as_ref();
    let mixed = |edited: Image| {
        if step.blend == BlendMode::Normal && step.opacity >= 1.0 && mask.is_none() {
            edited
        } else {
            blend::mix(input, &edited, step.blend, step.opacity, mask)
        }
    };
    match &step.op {
        Op::Adjust(a) => mixed(a.apply(input)),
        Op::Filter(f) => mixed(f.apply(input, scale)),
        Op::Retouch(r) => mixed(r.apply(input, source, scale)),
        Op::Fill { color } => fill_layer(input, step, mask, |_, _| *color),
        Op::Gradient { from, to, stops } => {
            let mut stops: Vec<_> = stops.iter().copied().filter(|s| s.0.is_finite()).collect();
            stops.sort_by(|a, b| a.0.total_cmp(&b.0));
            let rgb: Vec<(f32, [u8; 3])> = stops
                .iter()
                .map(|s| (s.0, [s.1[0], s.1[1], s.1[2]]))
                .collect();
            let alpha: Vec<(f32, [u8; 3])> = stops.iter().map(|s| (s.0, [s.1[3]; 3])).collect();
            // Looked up from a table, so any number of stops costs the same per pixel.
            const LAST: usize = 1023;
            let table: Vec<[u8; 4]> = (0..=LAST)
                .map(|i| {
                    let t = i as f32 / LAST as f32;
                    let c = color::gradient_at(&rgb, t).map(|v| to_u8(v * 255.0));
                    [
                        c[0],
                        c[1],
                        c[2],
                        to_u8(color::gradient_at(&alpha, t)[0] * 255.0),
                    ]
                })
                .collect();
            let (dx, dy) = ((to.x - from.x) * scale, (to.y - from.y) * scale);
            let len2 = (dx * dx + dy * dy).max(1e-6);
            fill_layer(input, step, mask, |x, y| {
                let px = x as f32 + 0.5 - from.x * scale;
                let py = y as f32 + 0.5 - from.y * scale;
                let t = unit((px * dx + py * dy) / len2);
                table[(t * LAST as f32 + 0.5) as usize]
            })
        }
        Op::Paint { stroke, color } => {
            let cover = stroke.coverage(input.width, input.height, scale);
            fill_layer(input, step, mask, |x, y| {
                [color[0], color[1], color[2], cover.get(x, y)]
            })
        }
        Op::Erase { stroke } => {
            let cover = stroke.coverage(input.width, input.height, scale);
            let mut out = input.clone();
            out.for_each_pixel(|x, y, p| {
                let mut k = cover.get(x, y) as f32 / 255.0 * unit(step.opacity);
                if let Some(m) = mask {
                    k *= m.get(x, y) as f32 / 255.0;
                }
                p[3] = to_u8(p[3] as f32 * (1.0 - k));
            });
            out
        }
    }
}

fn valid_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(1.0 / 64.0, 64.0)
    } else {
        1.0
    }
}

/// Runs the whole stack on `source`, which is the original scaled by `scale`.
pub fn render(source: &Image, stack: &EditStack, scale: f32) -> Image {
    let mut current = source.clone();
    for step in &stack.steps {
        current = apply_step(&current, source, step, scale);
    }
    current
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Key {
    source: u64,
    size: (u32, u32),
    scale_bits: u32,
    /// Hash of every step up to and including this one; 0 for the scaled source itself.
    stack: u64,
}

/// Feeds formatted text straight into a hasher.
struct HashText(std::hash::DefaultHasher);

impl std::fmt::Write for HashText {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        std::hash::Hasher::write(&mut self.0, s.as_bytes());
        Ok(())
    }
}

fn hash_step(seed: u64, step: &Step) -> u64 {
    use std::fmt::Write;
    use std::hash::{Hash, Hasher};
    let mut h = HashText(std::hash::DefaultHasher::new());
    seed.hash(&mut h.0);
    // `id` does not change pixels. The debug text keeps NaN and both infinities apart,
    // which JSON would all write as `null`.
    let Step {
        id: _,
        enabled,
        opacity,
        blend,
        mask,
        op,
    } = step;
    let _ = write!(h, "{enabled}{opacity:?}{blend:?}{mask:?}{op:?}");
    h.0.finish()
}

/// The source reduced to `scale`: by halving when that lands exactly, which is much faster.
fn reduce(source: &Image, scale: f32) -> Image {
    let factor = (1.0 / scale) as u32;
    if factor.is_power_of_two()
        && factor as f32 * scale == 1.0
        && source.width.is_multiple_of(factor)
        && source.height.is_multiple_of(factor)
    {
        let mut out = transform::halve(source);
        for _ in 1..factor.trailing_zeros() {
            out = transform::halve(&out);
        }
        return out;
    }
    let size = |v: u32| ((v as f32 * scale).round() as u32).max(1);
    transform::resize(source, size(source.width), size(source.height))
}

/// Everything needed to draw one photo in one format.
#[derive(Debug, Clone, Copy)]
pub struct FormatView<'a> {
    /// Edits shared by every format.
    pub shared: &'a EditStack,
    /// This format's crop, rotation and flip.
    pub framing: &'a Framing,
    /// Edits only this format has, in format pixels, applied after framing (a vignette, say).
    pub local: &'a EditStack,
    /// Size to render.
    pub width: u32,
    pub height: u32,
    /// Render size relative to the format's real size, so `local` distances scale in previews.
    pub local_scale: f32,
}

/// Renders stacks and remembers intermediate results, so dragging a slider only recomputes the
/// steps from the one being changed, and formats that share a photo share the work.
pub struct Renderer {
    /// Least recently used first.
    cache: Vec<(Key, Arc<Image>)>,
    budget: usize,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new(512 * 1024 * 1024)
    }
}

impl Renderer {
    /// A renderer that keeps at most `budget` bytes of intermediate pixels.
    pub fn new(budget: usize) -> Self {
        Self {
            cache: Vec::new(),
            budget,
        }
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }

    pub fn cached_bytes(&self) -> usize {
        self.cache.iter().map(|(_, i)| i.byte_size()).sum()
    }

    fn get(&mut self, key: Key) -> Option<Arc<Image>> {
        let i = self.cache.iter().position(|(k, _)| *k == key)?;
        let entry = self.cache.remove(i);
        let image = entry.1.clone();
        self.cache.push(entry);
        Some(image)
    }

    fn put(&mut self, key: Key, image: Arc<Image>) {
        if image.byte_size() > self.budget {
            return;
        }
        self.cache.push((key, image));
        let mut total = self.cached_bytes();
        while total > self.budget {
            total -= self.cache.remove(0).1.byte_size();
        }
    }

    /// The edited photo at `scale` (1.0 is full resolution). `source_id` must change whenever
    /// the source pixels do.
    pub fn render(
        &mut self,
        source_id: u64,
        source: &Arc<Image>,
        stack: &EditStack,
        scale: f32,
    ) -> Arc<Image> {
        let scale = valid_scale(scale).min(1.0);
        let size = (source.width, source.height);
        let key = |stack| Key {
            source: source_id,
            size,
            scale_bits: scale.to_bits(),
            stack,
        };
        let base = if scale >= 1.0 {
            source.clone()
        } else if let Some(image) = self.get(key(0)) {
            image
        } else {
            let image = Arc::new(reduce(source, scale));
            self.put(key(0), image.clone());
            image
        };

        let mut hashes = Vec::with_capacity(stack.steps.len());
        let mut hash = 0;
        for step in &stack.steps {
            hash = hash_step(hash, step);
            hashes.push(hash);
        }
        let mut current = base.clone();
        let mut start = 0;
        for i in (0..hashes.len()).rev() {
            if let Some(image) = self.get(key(hashes[i])) {
                current = image;
                start = i + 1;
                break;
            }
        }
        for (step, &hash) in stack.steps.iter().zip(&hashes).skip(start) {
            if step.enabled && unit(step.opacity) > 0.0 {
                current = Arc::new(apply_step(&current, &base, step, scale));
                self.put(key(hash), current.clone());
            }
        }
        current
    }

    /// The edited photo as one format shows it.
    pub fn render_format(
        &mut self,
        source_id: u64,
        source: &Arc<Image>,
        view: FormatView,
    ) -> Image {
        let crop = view.framing.crop_or_full(source.width, source.height);
        let needed =
            (view.width as f32 / crop.w.max(1.0)).max(view.height as f32 / crop.h.max(1.0));
        // Halving steps let formats of similar size reuse one processed copy.
        let mut scale = 1.0f32;
        while scale * 0.5 >= needed && scale > 1.0 / 32.0 {
            scale *= 0.5;
        }
        let processed = self.render(source_id, source, view.shared, scale);
        let framed =
            transform::render_framing(&processed, view.framing, scale, view.width, view.height);
        if view.local.is_empty() {
            framed
        } else {
            render(&framed, view.local, valid_scale(view.local_scale))
        }
    }
}
