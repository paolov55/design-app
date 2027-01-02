//! Layer effects (Photoshop's "layer styles"): shadows, glows, stroke, overlays and bevel.
//!
//! Effects are computed from the layer's alpha and never change the layer itself. Sizes are
//! layer pixels at `scale` 1. Whatever order they are listed in, they stack as in Photoshop,
//! from the bottom: drop shadow, outer glow, (layer), gradient overlay, color overlay, inner
//! glow, inner shadow, stroke, bevel. Effects of the same kind stack in list order.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::blend::{BlendMode, blend_pixel, hash_noise};
use crate::blur;
use crate::color;
use crate::image::{Image, Mask, to_u8};

const MAX_SIZE: f32 = 250.0;
const MAX_DISTANCE: f32 = 1000.0;
/// Working canvases are not padded beyond this many pixels, whatever the parameters ask for.
const MAX_PIXELS: u64 = 1 << 26;
const MAX_EFFECTS: usize = 32;

/// Drop Shadow and Inner Shadow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shadow {
    pub enabled: bool,
    /// 0..1.
    pub opacity: f32,
    pub blend: BlendMode,
    pub color: [u8; 3],
    /// Where the light comes from, degrees anticlockwise from the right (120 = upper left).
    pub angle: f32,
    pub distance: f32,
    /// "Spread" (drop) or "Choke" (inner): percent of `size` that stays solid, 0..100.
    pub spread: f32,
    /// Blur size, 0..250.
    pub size: f32,
    /// Drop shadow only: the layer hides the shadow behind it even at low fill opacity.
    pub knockout: bool,
}

impl Default for Shadow {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: 0.75,
            blend: BlendMode::Multiply,
            color: [0, 0, 0],
            angle: 120.0,
            distance: 5.0,
            spread: 0.0,
            size: 5.0,
            knockout: true,
        }
    }
}

/// Where an inner glow comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlowSource {
    #[default]
    Edge,
    Center,
}

/// Outer Glow and Inner Glow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glow {
    pub enabled: bool,
    pub opacity: f32,
    pub blend: BlendMode,
    pub color: [u8; 3],
    /// "Spread" (outer) or "Choke" (inner), 0..100.
    pub spread: f32,
    /// 0..250.
    pub size: f32,
    /// 1..100 percent; lower values make the glow stronger.
    pub range: f32,
    /// Inner glow only.
    pub source: GlowSource,
}

impl Default for Glow {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: 0.75,
            blend: BlendMode::Screen,
            color: [255, 255, 190],
            spread: 0.0,
            size: 10.0,
            range: 50.0,
            source: GlowSource::Edge,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokePosition {
    #[default]
    Outside,
    Inside,
    Center,
}

/// The Stroke effect (not to be confused with a brush [`crate::paint::Stroke`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StrokeStyle {
    pub enabled: bool,
    pub opacity: f32,
    pub blend: BlendMode,
    pub color: [u8; 3],
    /// 0..250.
    pub width: f32,
    pub position: StrokePosition,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: 1.0,
            blend: BlendMode::Normal,
            color: [0, 0, 0],
            width: 3.0,
            position: StrokePosition::Outside,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorOverlay {
    pub enabled: bool,
    pub opacity: f32,
    pub blend: BlendMode,
    pub color: [u8; 3],
}

impl Default for ColorOverlay {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: 1.0,
            blend: BlendMode::Normal,
            color: [255, 0, 0],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradientStyle {
    #[default]
    Linear,
    Radial,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GradientOverlay {
    pub enabled: bool,
    pub opacity: f32,
    pub blend: BlendMode,
    /// `(position 0..1, colour)`; empty means black to white.
    pub stops: Vec<(f32, [u8; 3])>,
    /// Direction of the gradient, degrees anticlockwise from the right (90 = bottom to top).
    pub angle: f32,
    /// Percent of the layer's extent, 10..1000.
    pub scale: f32,
    pub style: GradientStyle,
    pub reverse: bool,
}

impl Default for GradientOverlay {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: 1.0,
            blend: BlendMode::Normal,
            stops: Vec::new(),
            angle: 90.0,
            scale: 100.0,
            style: GradientStyle::Linear,
            reverse: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BevelStyle {
    #[default]
    InnerBevel,
    OuterBevel,
    Emboss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BevelDirection {
    #[default]
    Up,
    Down,
}

/// Bevel & Emboss. `opacity` fades the whole effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bevel {
    pub enabled: bool,
    pub opacity: f32,
    /// Blend mode of the highlight.
    pub blend: BlendMode,
    pub highlight_color: [u8; 3],
    pub highlight_opacity: f32,
    pub shadow_blend: BlendMode,
    pub shadow_color: [u8; 3],
    pub shadow_opacity: f32,
    pub style: BevelStyle,
    pub direction: BevelDirection,
    /// Percent, 1..1000.
    pub depth: f32,
    /// 0..250.
    pub size: f32,
    /// Extra smoothing in pixels, 0..16.
    pub soften: f32,
    pub angle: f32,
    /// Height of the light above the page, 0..90 degrees.
    pub altitude: f32,
}

impl Default for Bevel {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: 1.0,
            blend: BlendMode::Screen,
            highlight_color: [255, 255, 255],
            highlight_opacity: 0.75,
            shadow_blend: BlendMode::Multiply,
            shadow_color: [0, 0, 0],
            shadow_opacity: 0.75,
            style: BevelStyle::InnerBevel,
            direction: BevelDirection::Up,
            depth: 100.0,
            size: 5.0,
            soften: 0.0,
            angle: 120.0,
            altitude: 30.0,
        }
    }
}

/// One layer effect. In JSON: `{"type": "drop_shadow", "distance": 12}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Effect {
    DropShadow(Shadow),
    InnerShadow(Shadow),
    OuterGlow(Glow),
    InnerGlow(Glow),
    Stroke(StrokeStyle),
    ColorOverlay(ColorOverlay),
    GradientOverlay(GradientOverlay),
    BevelEmboss(Bevel),
}

/// Effects plus Photoshop's "Fill" slider, which fades the layer's own pixels but not its effects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayerStyle {
    pub effects: Vec<Effect>,
    /// 0..1.
    pub fill_opacity: f32,
}

impl Default for LayerStyle {
    fn default() -> Self {
        Self {
            effects: Vec::new(),
            fill_opacity: 1.0,
        }
    }
}

/// A styled layer. Draw `image` with its top-left corner at the layer's top-left plus the offset.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    pub image: Image,
    /// Zero or negative: how far shadows, glows and strokes reach beyond the layer.
    pub offset_x: i64,
    pub offset_y: i64,
}

/// Renders `layer` with its effects. See [`LayerStyle`] for fill opacity.
///
/// The result is meant to be drawn with Normal blending, so the blend modes of shadows and glows
/// only mix with other effects. Use [`LayerStyle::draw`] to blend them with what is underneath.
pub fn apply_effects(layer: &Image, effects: &[Effect], scale: f32) -> Rendered {
    render_style(layer, effects, 1.0, scale)
}

impl LayerStyle {
    /// Like [`apply_effects`], honouring `fill_opacity`.
    pub fn render(&self, layer: &Image, scale: f32) -> Rendered {
        render_style(layer, &self.effects, self.fill_opacity, scale)
    }

    /// Draws the styled layer straight onto `base` with its top-left corner at `(x, y)`, so that
    /// every effect's blend mode applies to the artwork underneath. `mode` and `opacity` are the
    /// layer's own.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        base: &mut Image,
        layer: &Image,
        x: i64,
        y: i64,
        scale: f32,
        mode: BlendMode,
        opacity: f32,
    ) {
        let opacity = finite(opacity, 0.0, 1.0, 1.0);
        if layer.is_empty() || base.is_empty() || opacity <= 0.0 {
            return;
        }
        let blends = mode != BlendMode::Normal;
        let same = |k: &Arc<Remembered>| {
            k.scale == scale
                && k.blends == blends
                && k.fill == self.fill_opacity
                && k.effects == self.effects
                && k.layer == *layer
        };
        let found = {
            let mut known = remembered();
            known.iter().position(same).map(|at| {
                let found = known.remove(at);
                known.insert(0, found.clone());
                found
            })
        };
        if let Some(found) = found {
            apply(base, &found.coats, found.pad, (x, y), mode, opacity);
            return;
        }
        let mut plan = Plan::new(layer, &self.effects, self.fill_opacity, scale);
        plan.blends = blends;
        let (pad, coats) = (plan.pad, plan.coats());
        apply(base, &coats, pad, (x, y), mode, opacity);
        let bytes = layer.data.len() + coats.iter().map(Coat::bytes).sum::<usize>();
        // One huge layer must not push out all the others.
        if bytes > REMEMBERED_BYTES / 2 {
            return;
        }
        let made = Arc::new(Remembered {
            layer: layer.clone(),
            effects: self.effects.clone(),
            fill: self.fill_opacity,
            blends,
            scale,
            pad,
            coats,
            bytes,
        });
        let mut known = remembered();
        known.insert(0, made);
        let mut held = 0;
        known.retain(|k| {
            held += k.bytes;
            held <= REMEMBERED_BYTES
        });
    }

    /// Draws only the shadows and glows, for a layer that is then drawn over
    /// them on its own. `covers` is how much that layer takes away of what is
    /// under its opaque pixels: its opacity, or 0 when it mixes with what is
    /// there in a way of its own. Together the two then look as `draw` does.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_behind(
        &self,
        base: &mut Image,
        layer: &Image,
        x: i64,
        y: i64,
        scale: f32,
        covers: f32,
        opacity: f32,
    ) {
        let opacity = finite(opacity, 0.0, 1.0, 1.0);
        if layer.is_empty() || base.is_empty() || opacity <= 0.0 {
            return;
        }
        let plan = Plan::new(layer, &self.effects, covers, scale);
        let pad = plan.pad;
        let mut coats = plan.coats();
        // The layer itself comes last, with no mode of its own.
        coats.retain(|c| c.mode.is_some());
        apply(base, &coats, pad, (x, y), BlendMode::Normal, opacity);
    }
}

fn render_style(layer: &Image, effects: &[Effect], fill: f32, scale: f32) -> Rendered {
    if layer.is_empty() {
        return Rendered {
            image: layer.clone(),
            offset_x: 0,
            offset_y: 0,
        };
    }
    let plan = Plan::new(layer, effects, fill, scale);
    let pad = plan.outer_pad;
    let mut image = Image::new(layer.width + 2 * pad, layer.height + 2 * pad);
    plan.draw(&mut image, pad as i64, pad as i64, BlendMode::Normal, 1.0);
    Rendered {
        image,
        offset_x: -(pad as i64),
        offset_y: -(pad as i64),
    }
}

/// `v` clamped to the range, or `fallback` if it is not a number.
fn finite(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_nan() {
        fallback
    } else {
        v.clamp(lo, hi)
    }
}

/// A distance parameter: clamped to `max` at full size, then scaled.
fn length(v: f32, max: f32, scale: f32) -> f32 {
    (finite(v, 0.0, max, 0.0) * scale).min(4.0 * max)
}

fn radians(degrees: f32) -> f32 {
    if degrees.is_finite() {
        degrees.rem_euclid(360.0).to_radians()
    } else {
        0.0
    }
}

/// Parameters of a blurred silhouette (shadow or glow), in canvas pixels.
#[derive(Clone, Copy)]
struct Soft {
    spread: f32,
    sigma: f32,
    reach: f32,
}

fn soft(size: f32, spread: f32, scale: f32) -> Soft {
    let size = length(size, MAX_SIZE, scale);
    let spread = size * finite(spread, 0.0, 100.0, 0.0) / 100.0;
    let blur = size - spread;
    Soft {
        spread,
        sigma: blur / 2.0,
        reach: spread + blur * 1.5,
    }
}

fn offset(angle: f32, distance: f32, scale: f32) -> (f32, f32) {
    let d = length(distance, MAX_DISTANCE, scale);
    let (sin, cos) = radians(angle).sin_cos();
    (-cos * d, sin * d)
}

/// Stroke width inside and outside the edge.
fn stroke_widths(s: &StrokeStyle, scale: f32) -> (f32, f32) {
    let w = length(s.width, MAX_SIZE, scale);
    match s.position {
        StrokePosition::Outside => (0.0, w),
        StrokePosition::Inside => (w, 0.0),
        StrokePosition::Center => (w / 2.0, w / 2.0),
    }
}

fn bevel_size(b: &Bevel, scale: f32) -> (f32, f32) {
    (
        length(b.size, MAX_SIZE, scale),
        length(b.soften, 16.0, scale),
    )
}

fn kind_order(e: &Effect) -> u8 {
    match e {
        Effect::DropShadow(_) => 0,
        Effect::OuterGlow(_) => 1,
        Effect::GradientOverlay(_) => 2,
        Effect::ColorOverlay(_) => 3,
        Effect::InnerGlow(_) => 4,
        Effect::InnerShadow(_) => 5,
        Effect::Stroke(_) => 6,
        Effect::BevelEmboss(_) => 7,
    }
}

fn is_enabled(e: &Effect) -> bool {
    let (on, opacity) = match e {
        Effect::DropShadow(s) | Effect::InnerShadow(s) => (s.enabled, s.opacity),
        Effect::OuterGlow(g) | Effect::InnerGlow(g) => (g.enabled, g.opacity),
        Effect::Stroke(s) => (s.enabled, s.opacity),
        Effect::ColorOverlay(o) => (o.enabled, o.opacity),
        Effect::GradientOverlay(o) => (o.enabled, o.opacity),
        Effect::BevelEmboss(b) => (b.enabled, b.opacity),
    };
    on && opacity > 0.0
}

/// Everything shared by the effects of one layer.
/// One colour painted through a mask the size of the working canvas.
struct Coat {
    cover: Mask,
    color: Colour,
    /// `None` mixes as the layer itself does.
    mode: Option<BlendMode>,
    strength: f32,
}

enum Colour {
    Flat([u8; 3]),
    /// Each pixel in the colour of the same pixel of this picture.
    Of(Image),
}

impl Coat {
    fn bytes(&self) -> usize {
        let color = match &self.color {
            Colour::Flat(_) => 0,
            Colour::Of(image) => image.data.len(),
        };
        self.cover.data.len() + color
    }
}

/// Paints `coats` with the layer's top-left corner at `(x, y)` of `base`.
fn apply(
    base: &mut Image,
    coats: &[Coat],
    pad: u32,
    (x, y): (i64, i64),
    mode: BlendMode,
    opacity: f32,
) {
    let at = (x - pad as i64, y - pad as i64);
    // The layer's opacity fades the layer and its effects as one thing, so
    // that a faded layer does not show the shadow it hides at full strength.
    // Dissolve thins out each colour on its own instead.
    if opacity < 1.0 && coats.len() > 1 && mode != BlendMode::Dissolve {
        let mut full = base.clone();
        paint_coats(&mut full, coats, at, mode, 1.0);
        towards(base, &full, opacity);
    } else {
        paint_coats(base, coats, at, mode, opacity);
    }
}

fn paint_coats(base: &mut Image, coats: &[Coat], at: (i64, i64), mode: BlendMode, opacity: f32) {
    for coat in coats {
        let mode = coat.mode.unwrap_or(mode);
        let strength = coat.strength * opacity;
        match &coat.color {
            Colour::Flat(color) => paint(base, at, &coat.cover, solid(*color), mode, strength),
            Colour::Of(image) => {
                let color = |x, y| {
                    let p = image.pixel(x, y);
                    [p[0], p[1], p[2]]
                };
                paint(base, at, &coat.cover, color, mode, strength);
            }
        }
    }
}

/// Moves `base` the share `amount` of the way to `full`, a picture of the same
/// size.
fn towards(base: &mut Image, full: &Image, amount: f32) {
    let pixels = base.data.chunks_exact_mut(4).zip(full.data.chunks_exact(4));
    for (from, to) in pixels {
        if from == to {
            continue;
        }
        let (a, b) = (f32::from(from[3]), f32::from(to[3]));
        let alpha = a + (b - a) * amount;
        if alpha <= 0.0 {
            from.fill(0);
            continue;
        }
        // Colours count for as much as there is of them.
        for (f, t) in from[..3].iter_mut().zip(&to[..3]) {
            let was = f32::from(*f) * a;
            let will = f32::from(*t) * b;
            *f = ((was + (will - was) * amount) / alpha).round() as u8;
        }
        from[3] = alpha.round() as u8;
    }
}

/// The coats of a styled layer drawn before, and what they were made from.
struct Remembered {
    layer: Image,
    effects: Vec<Effect>,
    fill: f32,
    /// Whether the layer mixes with what is under it in a way of its own.
    blends: bool,
    scale: f32,
    pad: u32,
    coats: Vec<Coat>,
    bytes: usize,
}

/// The most memory kept for layers that may be drawn again unchanged.
const REMEMBERED_BYTES: usize = 96 * 1024 * 1024;

// Shadows and outlines are slow to work out, and most layers have not changed
// since they were last drawn. The most recently used come first. One list for
// all threads, so that the limit holds however many are exporting.
static REMEMBERED: Mutex<Vec<Arc<Remembered>>> = Mutex::new(Vec::new());

fn remembered() -> MutexGuard<'static, Vec<Arc<Remembered>>> {
    // The list is whole after every change, so a panic elsewhere cannot spoil it.
    REMEMBERED.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Plan<'a> {
    layer: &'a Image,
    effects: Vec<&'a Effect>,
    fill: f32,
    /// Whether the layer mixes with what is under it in a way of its own.
    blends: bool,
    scale: f32,
    /// Padding of the working canvas around the layer.
    pad: u32,
    /// Padding the finished picture needs; never more than `pad`.
    outer_pad: u32,
    width: u32,
    height: u32,
    /// The layer's alpha on the working canvas.
    alpha: Mask,
    /// Signed distance to the shape's edge in pixels, negative inside; empty if unused.
    distance: Vec<f32>,
    /// Width of the widest outside stroke, which shadows and outer glows are cast from too.
    outside_stroke: f32,
}

impl<'a> Plan<'a> {
    fn new(layer: &'a Image, effects: &'a [Effect], fill: f32, scale: f32) -> Self {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale.clamp(1.0 / 256.0, 16.0)
        } else {
            1.0
        };
        let fill = finite(fill, 0.0, 1.0, 1.0);
        let mut effects: Vec<&Effect> = effects
            .iter()
            .filter(|e| is_enabled(e))
            .take(MAX_EFFECTS)
            .collect();
        effects.sort_by_key(|e| kind_order(e));

        let outside_stroke = effects
            .iter()
            .filter_map(|e| match e {
                Effect::Stroke(s) => Some(stroke_widths(s, scale).1),
                _ => None,
            })
            .fold(0.0, f32::max);

        let (mut outer, mut inner) = (0.0f32, 0.0f32);
        let mut needs_distance = false;
        for e in &effects {
            match e {
                Effect::DropShadow(s) => {
                    let p = soft(s.size, s.spread, scale);
                    let (dx, dy) = offset(s.angle, s.distance, scale);
                    outer = outer.max(dx.abs().max(dy.abs()) + p.reach + outside_stroke);
                    needs_distance |= p.spread + outside_stroke > 0.0;
                }
                Effect::OuterGlow(g) => {
                    let p = soft(g.size, g.spread, scale);
                    outer = outer.max(p.reach + outside_stroke);
                    needs_distance |= p.spread + outside_stroke > 0.0;
                }
                Effect::InnerShadow(s) => {
                    let p = soft(s.size, s.spread, scale);
                    inner = inner.max(p.reach);
                    needs_distance |= p.spread > 0.0;
                }
                Effect::InnerGlow(g) => {
                    let p = soft(g.size, g.spread, scale);
                    inner = inner.max(p.reach);
                    needs_distance |= p.spread > 0.0;
                }
                Effect::Stroke(s) => {
                    let (i, o) = stroke_widths(s, scale);
                    outer = outer.max(o);
                    needs_distance |= i + o > 0.0;
                }
                Effect::BevelEmboss(b) => {
                    let (size, soften) = bevel_size(b, scale);
                    let reach = size + soften * 1.5;
                    match b.style {
                        BevelStyle::InnerBevel => inner = inner.max(reach),
                        BevelStyle::OuterBevel | BevelStyle::Emboss => outer = outer.max(reach),
                    }
                    needs_distance |= size > 0.0;
                }
                Effect::ColorOverlay(_) | Effect::GradientOverlay(_) => {}
            }
        }
        let outer_pad = if outer > 0.0 {
            outer.ceil() as u32 + 2
        } else {
            0
        };
        let mut pad = outer_pad.max(inner.ceil() as u32 + 2);
        let area =
            |p: u32| (layer.width as u64 + 2 * p as u64) * (layer.height as u64 + 2 * p as u64);
        while pad > 0 && area(pad) > MAX_PIXELS {
            pad /= 2;
        }
        let outer_pad = outer_pad.min(pad);
        let (width, height) = (layer.width + 2 * pad, layer.height + 2 * pad);
        let mut alpha = Mask::new(width, height);
        alpha.for_each(|x, y, v| {
            let (lx, ly) = (x.wrapping_sub(pad), y.wrapping_sub(pad));
            if lx < layer.width && ly < layer.height {
                *v = layer.pixel(lx, ly)[3];
            }
        });
        let distance = if needs_distance {
            signed_distance(&alpha)
        } else {
            Vec::new()
        };
        Self {
            layer,
            effects,
            fill,
            blends: false,
            scale,
            pad,
            outer_pad,
            width,
            height,
            alpha,
            distance,
            outside_stroke,
        }
    }

    /// Coverage made by evaluating `f(signed distance, alpha)` everywhere.
    fn by_distance(&self, f: impl Fn(f32, f32) -> f32 + Sync) -> Mask {
        let mut m = Mask::new(self.width, self.height);
        m.for_each(|x, y, v| {
            let i = y as usize * self.width as usize + x as usize;
            *v = to_u8(f(self.distance[i], self.alpha.data[i] as f32 / 255.0) * 255.0);
        });
        m
    }

    /// The shape (with its outside stroke) grown by `spread`: what casts shadows and glows.
    fn silhouette(&self, spread: f32) -> Mask {
        let grow = spread + self.outside_stroke;
        if grow > 0.0 {
            self.by_distance(|d, a| a.max((grow - d + 0.5).clamp(0.0, 1.0)))
        } else {
            self.alpha.clone()
        }
    }

    /// Everything outside the shape, eating `choke` pixels into it: what casts inner effects.
    fn surroundings(&self, choke: f32) -> Mask {
        if choke > 0.0 {
            self.by_distance(|d, a| (1.0 - a).max((choke + d + 0.5).clamp(0.0, 1.0)))
        } else {
            let mut m = self.alpha.clone();
            m.data.iter_mut().for_each(|v| *v = 255 - *v);
            m
        }
    }

    /// Fades coverage that lies behind the layer, so the layer hides it even when its fill is
    /// faded, without leaving a seam along anti-aliased edges.
    /// Takes what lies behind the layer out from under it.
    fn knock_out(&self, cover: &mut Mask) {
        // A layer that covers what is behind it may leave it there. One that
        // blends would mix with it, so it has to go altogether.
        let fill = if self.blends { 0.0 } else { self.fill };
        for (v, &a) in cover.data.iter_mut().zip(&self.alpha.data) {
            let a = a as f32 / 255.0;
            if a > 0.0 && a * fill < 0.999 {
                *v = to_u8(*v as f32 * (1.0 - a) / (1.0 - a * fill));
            }
        }
    }

    fn draw(&self, base: &mut Image, x: i64, y: i64, mode: BlendMode, opacity: f32) {
        if opacity > 0.0 {
            apply(base, &self.coats(), self.pad, (x, y), mode, opacity);
        }
    }

    /// Everything that is painted, back to front. It follows from the layer and
    /// its effects alone, whatever lies underneath.
    fn coats(&self) -> Vec<Coat> {
        let mut coats = Vec::new();
        let mut coat = |cover, color, mode, strength| {
            coats.push(Coat {
                cover,
                color: Colour::Flat(color),
                mode: Some(mode),
                strength,
            });
        };
        let scale = self.scale;

        // Effects behind the layer.
        for e in &self.effects {
            match e {
                Effect::DropShadow(s) => {
                    let p = soft(s.size, s.spread, scale);
                    let (dx, dy) = offset(s.angle, s.distance, scale);
                    let mut cover =
                        blur::gaussian_mask(&shift(&self.silhouette(p.spread), dx, dy, 0), p.sigma);
                    if s.knockout {
                        self.knock_out(&mut cover);
                    }
                    coat(cover, s.color, s.blend, s.opacity.min(1.0));
                }
                Effect::OuterGlow(g) => {
                    let p = soft(g.size, g.spread, scale);
                    let mut cover = blur::gaussian_mask(&self.silhouette(p.spread), p.sigma);
                    boost(&mut cover, g.range);
                    self.knock_out(&mut cover);
                    coat(cover, g.color, g.blend, g.opacity.min(1.0));
                }
                _ => {}
            }
        }
        // The parts of stroke and bevel that lie outside the shape.
        for e in &self.effects {
            match e {
                Effect::Stroke(s) => {
                    let width = stroke_widths(s, scale).1;
                    if width > 0.0 {
                        let mut cover = self.by_distance(|d, _| (width - d + 0.5).clamp(0.0, 1.0));
                        self.knock_out(&mut cover);
                        coat(cover, s.color, s.blend, s.opacity.min(1.0));
                    }
                }
                Effect::BevelEmboss(b) if b.style != BevelStyle::InnerBevel => {
                    if let Some((mut light, mut dark)) = self.bevel(b) {
                        self.knock_out(&mut light);
                        self.knock_out(&mut dark);
                        let k = b.opacity.min(1.0);
                        coat(
                            dark,
                            b.shadow_color,
                            b.shadow_blend,
                            b.shadow_opacity.min(1.0) * k,
                        );
                        coat(
                            light,
                            b.highlight_color,
                            b.blend,
                            b.highlight_opacity.min(1.0) * k,
                        );
                    }
                }
                _ => {}
            }
        }

        // The layer itself with the effects that live inside it, clipped to its shape here.
        let inside = self.interior();
        let mut shape = self.alpha.clone();
        shape.for_each(|x, y, v| {
            let a = inside.pixel(x, y)[3] as u32;
            *v = ((*v as u32 * a + 127) / 255) as u8;
        });
        coats.push(Coat {
            cover: shape,
            color: Colour::Of(inside),
            mode: None,
            strength: 1.0,
        });
        coats
    }

    /// The layer's colours at `fill` strength with inner effects on top, before clipping.
    fn interior(&self) -> Image {
        let scale = self.scale;
        let pad = self.pad;
        let fill = to_u8(self.fill * 255.0);
        let layer = self.layer;
        let mut out = Image::new(self.width, self.height);
        out.for_each_pixel(|x, y, p| {
            let (lx, ly) = (x.wrapping_sub(pad), y.wrapping_sub(pad));
            if lx < layer.width && ly < layer.height {
                let s = layer.pixel(lx, ly);
                p.copy_from_slice(&[s[0], s[1], s[2], fill]);
            }
        });
        let origin = (0, 0);
        for e in &self.effects {
            match e {
                Effect::GradientOverlay(g) => self.gradient(&mut out, g),
                Effect::ColorOverlay(o) => {
                    let full = Mask::filled(self.width, self.height, 255);
                    paint(&mut out, origin, &full, solid(o.color), o.blend, o.opacity);
                }
                Effect::InnerGlow(g) => {
                    let p = soft(g.size, g.spread, scale);
                    let mut cover = blur::gaussian_mask(&self.surroundings(p.spread), p.sigma);
                    boost(&mut cover, g.range);
                    if g.source == GlowSource::Center {
                        cover.data.iter_mut().for_each(|v| *v = 255 - *v);
                    }
                    paint(&mut out, origin, &cover, solid(g.color), g.blend, g.opacity);
                }
                Effect::InnerShadow(s) => {
                    let p = soft(s.size, s.spread, scale);
                    let (dx, dy) = offset(s.angle, s.distance, scale);
                    let cover = blur::gaussian_mask(
                        &shift(&self.surroundings(p.spread), dx, dy, 255),
                        p.sigma,
                    );
                    paint(&mut out, origin, &cover, solid(s.color), s.blend, s.opacity);
                }
                Effect::Stroke(s) => {
                    let width = stroke_widths(s, scale).0;
                    if width > 0.0 {
                        let cover = self.by_distance(|d, _| (width + d + 0.5).clamp(0.0, 1.0));
                        paint(&mut out, origin, &cover, solid(s.color), s.blend, s.opacity);
                    }
                }
                Effect::BevelEmboss(b) if b.style != BevelStyle::OuterBevel => {
                    if let Some((light, dark)) = self.bevel(b) {
                        let k = b.opacity.min(1.0);
                        paint(
                            &mut out,
                            origin,
                            &dark,
                            solid(b.shadow_color),
                            b.shadow_blend,
                            b.shadow_opacity.min(1.0) * k,
                        );
                        paint(
                            &mut out,
                            origin,
                            &light,
                            solid(b.highlight_color),
                            b.blend,
                            b.highlight_opacity.min(1.0) * k,
                        );
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Gradient spanning the visible part of the layer.
    fn gradient(&self, out: &mut Image, g: &GradientOverlay) {
        let Some((bx, by, bw, bh)) = self.alpha.bounds() else {
            return;
        };
        let mut stops: Vec<(f32, [u8; 3])> = g
            .stops
            .iter()
            .copied()
            .filter(|s| s.0.is_finite())
            .collect();
        if stops.is_empty() {
            stops = vec![(0.0, [0, 0, 0]), (1.0, [255, 255, 255])];
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (sin, cos) = radians(g.angle).sin_cos();
        let zoom = finite(g.scale, 10.0, 1000.0, 100.0) / 100.0;
        let (cx, cy) = (bx as f32 + bw as f32 / 2.0, by as f32 + bh as f32 / 2.0);
        let span = match g.style {
            GradientStyle::Linear => (bw as f32 * cos.abs() + bh as f32 * sin.abs()) * zoom,
            GradientStyle::Radial => bw.max(bh) as f32 / 2.0 * zoom,
        }
        .max(1.0);
        let full = Mask::filled(self.width, self.height, 255);
        let colors = |x: u32, y: u32| {
            let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let t = match g.style {
                GradientStyle::Linear => 0.5 + (px * cos - py * sin) / span,
                GradientStyle::Radial => px.hypot(py) / span,
            }
            .clamp(0.0, 1.0);
            let t = if g.reverse { 1.0 - t } else { t };
            color::gradient_at(&stops, t).map(|v| to_u8(v * 255.0))
        };
        paint(out, (0, 0), &full, colors, g.blend, g.opacity);
    }

    /// Highlight and shadow coverage from lighting a height map built on the shape's edge.
    fn bevel(&self, b: &Bevel) -> Option<(Mask, Mask)> {
        let (size, soften) = bevel_size(b, self.scale);
        if size <= 0.0 {
            return None;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        // Heights run past the ramp on the hidden side so smoothing keeps the edge steep.
        let mut height: Vec<f32> = self
            .distance
            .par_iter()
            .map(|&d| match b.style {
                BevelStyle::InnerBevel => (-d / size).clamp(-0.25, 1.0),
                BevelStyle::OuterBevel => (1.0 - d / size).clamp(0.0, 1.25),
                BevelStyle::Emboss => (0.5 - d / size).clamp(0.0, 1.0),
            })
            .collect();
        smooth(&mut height, w, h, (size * 0.18 + soften / 2.0).max(0.7));

        let depth = finite(b.depth, 1.0, 1000.0, 100.0) / 100.0;
        let rise = size
            * depth
            * if b.direction == BevelDirection::Down {
                -1.0
            } else {
                1.0
            };
        let (sin, cos) = radians(b.angle).sin_cos();
        let (alt_sin, alt_cos) = finite(b.altitude, 0.0, 90.0, 30.0).to_radians().sin_cos();
        let light = [cos * alt_cos, -sin * alt_cos, alt_sin];

        let shade: Vec<f32> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let gx = (height[y * w + (x + 1).min(w - 1)] - height[y * w + x.saturating_sub(1)])
                    / 2.0
                    * rise;
                let gy = (height[(y + 1).min(h - 1) * w + x] - height[y.saturating_sub(1) * w + x])
                    / 2.0
                    * rise;
                let len = (gx * gx + gy * gy + 1.0).sqrt();
                // Zero on flat areas.
                (-gx * light[0] - gy * light[1] + light[2]) / len - light[2]
            })
            .collect();
        let cover = |gain: f32| {
            let mut m = Mask::new(self.width, self.height);
            m.for_each(|x, y, v| {
                *v = to_u8((shade[y as usize * w + x as usize] * gain).clamp(0.0, 1.0) * 255.0)
            });
            m
        };
        let highlight = cover(1.0 / (1.0 - light[2]).max(0.05));
        let shadow = cover(-1.0 / light[2].max(0.05));
        Some((highlight, shadow))
    }
}

fn solid(color: [u8; 3]) -> impl Fn(u32, u32) -> [u8; 3] + Sync {
    move |_, _| color
}

/// Composites a colour through `cover`, whose top-left lands at `at` on `dst`.
fn paint(
    dst: &mut Image,
    at: (i64, i64),
    cover: &Mask,
    color: impl Fn(u32, u32) -> [u8; 3] + Sync,
    mode: BlendMode,
    opacity: f32,
) {
    let opacity = finite(opacity, 0.0, 1.0, 0.0);
    if opacity <= 0.0 || dst.is_empty() {
        return;
    }
    let stride = dst.width as usize * 4;
    dst.data
        .par_chunks_mut(stride)
        .enumerate()
        .for_each(|(y, row)| {
            let cy = y as i64 - at.1;
            if cy < 0 || cy >= cover.height as i64 {
                return;
            }
            let first = at.0.max(0);
            let last =
                at.0.saturating_add(cover.width as i64)
                    .min((stride / 4) as i64);
            for x in first..last {
                let cx = (x - at.0) as u32;
                let a = cover.get(cx, cy as u32);
                if a == 0 {
                    continue;
                }
                let c = color(cx, cy as u32);
                let p = &mut row[x as usize * 4..x as usize * 4 + 4];
                if mode == BlendMode::Dissolve {
                    if hash_noise(x as u32, y as u32, 0) < a as f32 / 255.0 * opacity {
                        p.copy_from_slice(&[c[0], c[1], c[2], 255]);
                    }
                } else {
                    blend_pixel(p, [c[0], c[1], c[2], a], mode, opacity);
                }
            }
        });
}

/// Moves a mask by a fractional offset; what comes in from outside has the value `outside`.
fn shift(mask: &Mask, dx: f32, dy: f32, outside: u8) -> Mask {
    if dx.abs() < 1e-3 && dy.abs() < 1e-3 {
        return mask.clone();
    }
    let at = |x: i64, y: i64| {
        if x >= 0 && y >= 0 && x < mask.width as i64 && y < mask.height as i64 {
            mask.get(x as u32, y as u32) as f32
        } else {
            outside as f32
        }
    };
    let mut out = Mask::new(mask.width, mask.height);
    out.for_each(|x, y, v| {
        let (sx, sy) = (x as f32 - dx, y as f32 - dy);
        let (x0, y0) = (sx.floor(), sy.floor());
        let (tx, ty) = (sx - x0, sy - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let top = at(x0, y0) * (1.0 - tx) + at(x0 + 1, y0) * tx;
        let bottom = at(x0, y0 + 1) * (1.0 - tx) + at(x0 + 1, y0 + 1) * tx;
        *v = to_u8(top * (1.0 - ty) + bottom * ty);
    });
    out
}

/// Glow "Range": scales coverage up so that the given percentage becomes solid.
fn boost(mask: &mut Mask, range: f32) {
    let k = 100.0 / finite(range, 1.0, 100.0, 50.0);
    mask.data.iter_mut().for_each(|v| *v = to_u8(*v as f32 * k));
}

/// Three box passes per axis (close to a Gaussian) on floating-point heights, which 8-bit
/// masks are too coarse for.
fn smooth(data: &mut Vec<f32>, width: usize, height: usize, sigma: f32) {
    let radius = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0)
        .round()
        .max(1.0) as isize;
    let pass_rows = |src: &[f32], dst: &mut [f32], w: usize| {
        dst.par_chunks_mut(w)
            .zip(src.par_chunks(w))
            .for_each(|(out, row)| {
                let at = |x: isize| row[x.clamp(0, w as isize - 1) as usize] as f64;
                let norm = 1.0 / (2 * radius + 1) as f64;
                let mut sum: f64 = (-radius..=radius).map(at).sum();
                for x in 0..w as isize {
                    out[x as usize] = (sum * norm) as f32;
                    sum += at(x + radius + 1) - at(x - radius);
                }
            });
    };
    let transpose = |src: &[f32], dst: &mut [f32], w: usize, h: usize| {
        dst.par_chunks_mut(h).enumerate().for_each(|(x, col)| {
            for (y, v) in col.iter_mut().enumerate() {
                *v = src[y * w + x];
            }
        });
    };
    let mut tmp = vec![0.0; data.len()];
    for (w, h) in [(width, height), (height, width)] {
        for _ in 0..3 {
            pass_rows(data, &mut tmp, w);
            std::mem::swap(data, &mut tmp);
        }
        transpose(data, &mut tmp, w, h);
        std::mem::swap(data, &mut tmp);
    }
}

/// For every pixel, the nearest pixel (by centre distance) for which `seed` is true.
fn nearest_seeds(
    width: usize,
    height: usize,
    seed: impl Fn(usize) -> bool,
) -> Vec<Option<(u32, u32)>> {
    const NONE: u32 = u32::MAX;
    // Nearest seed row within each column.
    let mut row_of = vec![NONE; width * height];
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            if seed(i) {
                row_of[i] = y as u32;
            } else if y > 0 {
                row_of[i] = row_of[i - width];
            }
        }
    }
    for y in (0..height.saturating_sub(1)).rev() {
        for x in 0..width {
            let i = y * width + x;
            let below = row_of[i + width];
            if below != NONE
                && (row_of[i] == NONE
                    || (below as usize).abs_diff(y) < y.abs_diff(row_of[i] as usize))
            {
                row_of[i] = below;
            }
        }
    }
    // Then the lower envelope of parabolas along each row (Felzenszwalb-Huttenlocher).
    let mut out = vec![None; width * height];
    out.par_chunks_mut(width).enumerate().for_each(|(y, row)| {
        let rows = &row_of[y * width..(y + 1) * width];
        let height_at = |x: usize| {
            let d = y.abs_diff(rows[x] as usize) as f64;
            d * d + (x * x) as f64
        };
        let mut apex: Vec<usize> = Vec::new();
        let mut start: Vec<f64> = Vec::new();
        for q in (0..width).filter(|&x| rows[x] != NONE) {
            let mut s = f64::NEG_INFINITY;
            while let (Some(&v), Some(&from)) = (apex.last(), start.last()) {
                s = (height_at(q) - height_at(v)) / (2 * (q - v)) as f64;
                if s > from {
                    break;
                }
                apex.pop();
                start.pop();
                s = f64::NEG_INFINITY;
            }
            apex.push(q);
            start.push(s);
        }
        let mut k = 0;
        for (x, out) in row.iter_mut().enumerate() {
            while k + 1 < apex.len() && start[k + 1] < x as f64 {
                k += 1;
            }
            *out = apex.get(k).map(|&v| (v as u32, rows[v]));
        }
    });
    out
}

/// Distance from each pixel centre to the edge of the shape in pixels, negative inside, using
/// partial alpha to place the edge between pixels.
fn signed_distance(alpha: &Mask) -> Vec<f32> {
    let (w, h) = (alpha.width as usize, alpha.height as usize);
    let solid = |i: usize| alpha.data[i] >= 128;
    let to_shape = nearest_seeds(w, h, solid);
    let to_outside = nearest_seeds(w, h, |i| !solid(i));
    let far = (w + h) as f32;
    (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let a = alpha.data[i];
            let coverage =
                |(x, y): (u32, u32)| alpha.data[y as usize * w + x as usize] as f32 / 255.0;
            let dist = |(sx, sy): (u32, u32)| (x as f32 - sx as f32).hypot(y as f32 - sy as f32);
            if a > 0 && a < 255 {
                let inside = solid(i);
                let on_edge = (x > 0 && solid(i - 1) != inside)
                    || (x + 1 < w && solid(i + 1) != inside)
                    || (y > 0 && solid(i - w) != inside)
                    || (y + 1 < h && solid(i + w) != inside);
                if on_edge {
                    return 0.5 - a as f32 / 255.0;
                }
            }
            if solid(i) {
                // The canvas border counts as outside.
                let border = (x + 1).min(y + 1).min(w - x).min(h - y) as f32 - 0.5;
                let d = to_outside[i].map_or(far, |s| dist(s) - (0.5 - coverage(s)));
                -d.min(border).max(0.0)
            } else {
                to_shape[i].map_or(far, |s| (dist(s) - (coverage(s) - 0.5)).max(0.0))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layer_drawn_before_looks_the_same_over_anything_else() {
        let shadow = Effect::DropShadow(Shadow::default());
        let stroke = Effect::Stroke(StrokeStyle::default());
        let base = |shade: u8| Image::filled(64, 64, [shade, shade, 90, 255]);
        let layer = Image::filled(20, 20, [200, 0, 0, 255]);
        let mut other = layer.clone();
        other.data[3] = 0;
        let both = vec![shadow, stroke.clone()];
        let fewer = vec![stroke];
        let cases = [
            (&both, &layer, 200, 1.0),
            (&both, &layer, 30, 0.5),
            (&fewer, &layer, 200, 1.0),
            (&both, &other, 200, 1.0),
            (&both, &layer, 200, 1.0),
        ];
        for (effects, layer, shade, opacity) in cases {
            let style = LayerStyle {
                effects: effects.clone(),
                ..LayerStyle::default()
            };
            let mut drawn = base(shade);
            style.draw(&mut drawn, layer, 20, 20, 1.0, BlendMode::Normal, opacity);
            let mut afresh = base(shade);
            Plan::new(layer, effects, style.fill_opacity, 1.0).draw(
                &mut afresh,
                20,
                20,
                BlendMode::Normal,
                opacity,
            );
            assert_eq!(drawn, afresh);
            assert_ne!(drawn, base(shade));
        }
    }
}
