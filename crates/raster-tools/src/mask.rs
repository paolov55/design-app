//! [`MaskSpec`]: a mask stored as the operations that made it, in full-resolution source pixels.
//! It stays editable, is small in the document, and renders correctly at any preview size.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};

use crate::filter::Filter;
use crate::geom::{Point, Rect};
use crate::image::{Image, Mask};
use crate::paint::Stroke;
use crate::select::{self, Combine};
use crate::subject;

fn one() -> f32 {
    1.0
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MaskShape {
    All,
    Rect {
        rect: Rect,
    },
    Ellipse {
        rect: Rect,
    },
    Polygon {
        points: Vec<Point>,
    },
    MagicWand {
        x: f32,
        y: f32,
        #[serde(default)]
        tolerance: u8,
        #[serde(default = "yes")]
        contiguous: bool,
    },
    ColorRange {
        color: [u8; 3],
        fuzziness: f32,
    },
    /// What stands out from a softer backdrop; see [`subject::subject`].
    Subject,
    /// All but a plain background; see [`select::not_background`].
    NotBackground {
        tolerance: u8,
        /// Also keeps the inside of what Select subject finds, so a subject as
        /// dark or as pale as the backdrop is not eaten into from its edge.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep_subject: bool,
    },
    Luminosity {
        low: f32,
        high: f32,
        #[serde(default)]
        softness: f32,
    },
    LinearGradient {
        from: Point,
        to: Point,
    },
    RadialGradient {
        center: Point,
        radius: f32,
        #[serde(default)]
        hardness: f32,
    },
    /// A whole mask used as one shape, so it keeps its own soft edge and the like.
    Nested {
        mask: Box<MaskSpec>,
    },
    /// A selection dragged elsewhere: `mask` shifted by `(x, y)` pixels.
    Moved {
        mask: Box<MaskSpec>,
        x: f32,
        y: f32,
    },
    /// Painted with the brush.
    Brush {
        stroke: Stroke,
    },
    /// Quick Selection: the colours under the middle of the stroke, as far as they
    /// stay joined to it; see [`select::quick`].
    Quick {
        stroke: Stroke,
        #[serde(default)]
        tolerance: u8,
    },
    /// Any mask, run-length encoded; see [`MaskShape::bitmap`].
    Bitmap {
        width: u32,
        height: u32,
        data: String,
    },
}

/// The longest side a settled selection is stored at.
const SETTLED_SIDE: u32 = 3000;

/// `mask` at `width` by `height`. Made smaller, each point is the mean of what it
/// stands for, as the picture's own pixels are.
fn resampled(mask: &Mask, width: u32, height: u32) -> Mask {
    let mut out = Mask::new(width, height);
    if mask.data.is_empty() {
        return out;
    }
    let (mw, mh) = (u64::from(mask.width), u64::from(mask.height));
    let (w, h) = (u64::from(width), u64::from(height));
    if w <= mw && h <= mh {
        out.for_each(|x, y, v| {
            let (x, y) = (u64::from(x), u64::from(y));
            let (left, right) = (x * mw / w, ((x + 1) * mw / w).max(x * mw / w + 1));
            let (top, bottom) = (y * mh / h, ((y + 1) * mh / h).max(y * mh / h + 1));
            let mut sum = 0u64;
            for sy in top..bottom {
                for sx in left..right {
                    sum += u64::from(mask.get(sx as u32, sy as u32));
                }
            }
            let n = (right - left) * (bottom - top);
            *v = ((sum + n / 2) / n) as u8;
        });
        return out;
    }
    // Made larger, a hard edge stays hard.
    out.for_each(|x, y, v| {
        let sx = (u64::from(x) * mw / w) as u32;
        let sy = (u64::from(y) * mh / h) as u32;
        *v = mask.get(sx, sy);
    });
    out
}

/// `mask` moved `dx` right and `dy` down; what comes in from outside is empty.
fn shifted(mask: &Mask, dx: i64, dy: i64) -> Mask {
    let mut out = Mask::new(mask.width, mask.height);
    out.for_each(|x, y, v| {
        let (x, y) = (i64::from(x) - dx, i64::from(y) - dy);
        if (0..i64::from(mask.width)).contains(&x) && (0..i64::from(mask.height)).contains(&y) {
            *v = mask.data[(y * i64::from(mask.width) + x) as usize];
        }
    });
    out
}

impl MaskShape {
    /// A selection that spreads from a point or a stroke, kept as what it selects
    /// on `source`, the picture at full size. Worked out again at another size it
    /// can stop somewhere else, since a smaller copy has less grain, and then what
    /// is exported is not what was selected on screen. `None` for other shapes.
    pub fn settled(&self, source: &Image) -> Option<MaskShape> {
        if !matches!(self, MaskShape::MagicWand { .. } | MaskShape::Quick { .. }) {
            return None;
        }
        let part = MaskPart {
            combine: Combine::Replace,
            shape: self.clone(),
        };
        let spec = MaskSpec {
            parts: vec![part],
            ..MaskSpec::default()
        };
        let mask = spec.render(source, 1.0);
        // Kept no finer than an edge can be seen, so a design stays small.
        let long = mask.width.max(mask.height);
        if long <= SETTLED_SIDE {
            return Some(MaskShape::bitmap(&mask));
        }
        let side =
            |v: u32| (u64::from(v) * u64::from(SETTLED_SIDE) / u64::from(long)).max(1) as u32;
        let smaller = resampled(&mask, side(mask.width), side(mask.height));
        Some(MaskShape::bitmap(&smaller))
    }

    /// Stores an arbitrary mask (for example one produced by an AI segmentation model).
    pub fn bitmap(mask: &Mask) -> Self {
        let mut rle = Vec::new();
        let mut i = 0;
        while i < mask.data.len() {
            let value = mask.data[i];
            let run = mask.data[i..]
                .iter()
                .take(65535)
                .take_while(|&&v| v == value)
                .count();
            rle.extend_from_slice(&(run as u16).to_le_bytes());
            rle.push(value);
            i += run;
        }
        MaskShape::Bitmap {
            width: mask.width,
            height: mask.height,
            data: BASE64.encode(rle),
        }
    }

    fn decode_bitmap(width: u32, height: u32, data: &str) -> Option<Mask> {
        let len = (width as usize).checked_mul(height as usize)?;
        if len > 1 << 28 {
            return None;
        }
        let rle = BASE64.decode(data).ok()?;
        let mut out = Vec::with_capacity(len.min(rle.len() / 3 * 65535));
        for chunk in rle.chunks_exact(3) {
            let run = u16::from_le_bytes([chunk[0], chunk[1]]) as usize;
            if out.len() + run > len {
                return None;
            }
            out.resize(out.len() + run, chunk[2]);
        }
        (out.len() == len).then_some(Mask {
            width,
            height,
            data: out,
        })
    }

    /// Renders at the size of `reference`, which is the source image scaled by `scale`.
    pub fn render(&self, reference: &Image, scale: f32) -> Mask {
        let (w, h) = (reference.width, reference.height);
        let p = |q: Point| Point::new(q.x * scale, q.y * scale);
        match self {
            MaskShape::All => Mask::filled(w, h, 255),
            MaskShape::Rect { rect } => select::rect(w, h, rect.scaled(scale)),
            MaskShape::Ellipse { rect } => select::ellipse(w, h, rect.scaled(scale)),
            MaskShape::Polygon { points } => {
                let points: Vec<Point> = points.iter().map(|&q| p(q)).collect();
                select::polygon(w, h, &points)
            }
            MaskShape::MagicWand {
                x,
                y,
                tolerance,
                contiguous,
            } => {
                let px = (x * scale).clamp(0.0, w.saturating_sub(1) as f32) as u32;
                let py = (y * scale).clamp(0.0, h.saturating_sub(1) as f32) as u32;
                select::magic_wand(reference, px, py, *tolerance, *contiguous)
            }
            MaskShape::ColorRange { color, fuzziness } => {
                select::color_range(reference, *color, *fuzziness)
            }
            MaskShape::Moved { mask, x, y } => shifted(
                &mask.render(reference, scale),
                (x * scale).round() as i64,
                (y * scale).round() as i64,
            ),
            MaskShape::Subject => subject::subject(reference),
            MaskShape::NotBackground {
                tolerance,
                keep_subject,
            } => {
                let mut kept = select::not_background(reference, *tolerance);
                // Dark stripes and gaps in fur or feathers let the backdrop reach in.
                select::close(&mut kept, (6.0 * scale).round().max(1.0) as usize, 0);
                if *keep_subject {
                    let margin = reference.width.max(reference.height) as usize / 125;
                    select::add_inside(&mut kept, &subject::subject(reference), margin);
                }
                kept
            }
            MaskShape::Luminosity {
                low,
                high,
                softness,
            } => select::luminosity(reference, *low, *high, *softness),
            MaskShape::LinearGradient { from, to } => {
                select::linear_gradient(w, h, p(*from), p(*to))
            }
            MaskShape::RadialGradient {
                center,
                radius,
                hardness,
            } => select::radial_gradient(w, h, p(*center), radius * scale, *hardness),
            MaskShape::Nested { mask } => mask.render(reference, scale),
            MaskShape::Brush { stroke } => stroke.coverage(w, h, scale),
            MaskShape::Quick { stroke, tolerance } => {
                // Half the brush's width, so a rim that strays over the edge of
                // the subject does not take the background's colour with it.
                let mut middle = stroke.clone();
                middle.brush.size *= 0.5;
                middle.brush.hardness = 1.0;
                let mut picked =
                    select::quick(reference, &middle.coverage(w, h, scale), *tolerance);
                // Close the hairlines that blended pixels leave where two colours of
                // the subject meet, and take in the blended pixel round its edge.
                let gap = (3.0 * scale).round().max(1.0) as usize;
                select::close(&mut picked, gap, 1);
                picked
            }
            MaskShape::Bitmap {
                width,
                height,
                data,
            } => {
                let Some(bitmap) = Self::decode_bitmap(*width, *height, data) else {
                    return Mask::new(w, h);
                };
                if (bitmap.width, bitmap.height) == (w, h) {
                    return bitmap;
                }
                resampled(&bitmap, w, h)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaskPart {
    #[serde(default)]
    pub combine: Combine,
    #[serde(flatten)]
    pub shape: MaskShape,
}

/// Shapes combined in order, then expanded/contracted, feathered and possibly inverted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaskSpec {
    pub parts: Vec<MaskPart>,
    /// Expand (positive) or contract (negative), in source pixels.
    pub grow: f32,
    /// Feather radius in source pixels.
    pub feather: f32,
    pub invert: bool,
    /// Layer-mask density, 0..1: below 1 the hidden areas show through partly.
    #[serde(default = "one")]
    pub density: f32,
    /// Refine Edge: within how many pixels the edge follows the picture's own;
    /// see [`select::refine`].
    #[serde(default)]
    pub refine: f32,
    /// Takes the colour that was behind the cut-out out of its rim; see
    /// [`crate::defringe`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clean_edges: bool,
    /// For the mask of an adjustment layer: its coordinates are the pixels of the
    /// picture under the layer, of this width and height, so what was brushed stays
    /// on the same thing however a format frames the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_photo: Option<[u32; 2]>,
}

impl Default for MaskSpec {
    fn default() -> Self {
        Self {
            parts: Vec::new(),
            grow: 0.0,
            feather: 0.0,
            invert: false,
            density: 1.0,
            refine: 0.0,
            clean_edges: false,
            on_photo: None,
        }
    }
}

impl MaskSpec {
    /// True when every part is found in the picture's own pixels, such as its
    /// subject or a range of colour, and so makes sense on any picture.
    pub fn follows_content(&self) -> bool {
        self.parts.iter().all(|p| match &p.shape {
            MaskShape::All
            | MaskShape::ColorRange { .. }
            | MaskShape::Subject
            | MaskShape::NotBackground { .. }
            | MaskShape::Luminosity { .. } => true,
            MaskShape::Nested { mask } => mask.follows_content(),
            _ => false,
        })
    }

    pub fn new(shape: MaskShape) -> Self {
        Self::default().with(Combine::Add, shape)
    }

    pub fn with(mut self, combine: Combine, shape: MaskShape) -> Self {
        self.parts.push(MaskPart { combine, shape });
        self
    }

    /// Renders at the size of `reference`, which is the source image scaled by `scale`.
    /// The same selection moved by `(x, y)` pixels.
    pub fn moved(&self, x: f32, y: f32) -> MaskSpec {
        let (mask, x, y) = match self.parts.as_slice() {
            // Moved before: the two moves add up.
            [
                MaskPart {
                    combine: Combine::Replace,
                    shape: MaskShape::Moved { mask, x: a, y: b },
                },
            ] if *self
                == MaskSpec {
                    parts: self.parts.clone(),
                    ..MaskSpec::default()
                } =>
            {
                (mask.clone(), a + x, b + y)
            }
            _ => (Box::new(self.clone()), x, y),
        };
        MaskSpec {
            parts: vec![MaskPart {
                combine: Combine::Replace,
                shape: MaskShape::Moved { mask, x, y },
            }],
            ..MaskSpec::default()
        }
    }

    pub fn render(&self, reference: &Image, scale: f32) -> Mask {
        self.combined(reference, scale, &|shape| shape.render(reference, scale))
    }

    /// The mask of a picture that `distortion` has reshaped from `stored` into
    /// `shown`. What is found from the picture as a whole, such as a removed
    /// background, is found on the stored pixels and reshaped like them. What was
    /// pointed out or drawn was done on the picture as shown, and stays there.
    pub fn render_distorted(
        &self,
        stored: &Image,
        shown: &Image,
        scale: f32,
        distortion: &Filter,
    ) -> Mask {
        self.combined(shown, scale, &|shape| match shape {
            MaskShape::Subject
            | MaskShape::NotBackground { .. }
            | MaskShape::ColorRange { .. }
            | MaskShape::Luminosity { .. } => {
                distortion.apply_mask(&shape.render(stored, scale), scale)
            }
            MaskShape::Nested { mask } => mask.render_distorted(stored, shown, scale, distortion),
            _ => shape.render(shown, scale),
        })
    }

    fn combined(
        &self,
        reference: &Image,
        scale: f32,
        part_of: &dyn Fn(&MaskShape) -> Mask,
    ) -> Mask {
        // A mask that starts by removing something starts from "everything".
        let full = self
            .parts
            .first()
            .is_none_or(|p| matches!(p.combine, Combine::Subtract | Combine::Intersect));
        let mut mask = Mask::filled(
            reference.width,
            reference.height,
            if full { 255 } else { 0 },
        );
        for part in &self.parts {
            select::combine(&mut mask, &part_of(&part.shape), part.combine);
        }
        if self.refine > 0.0 {
            mask = select::refine(&mask, reference, self.refine * scale);
        }
        if self.grow.is_finite() && self.grow != 0.0 {
            mask = select::grow(&mask, self.grow * scale);
        }
        if self.feather > 0.0 {
            mask = select::feather(&mask, self.feather * scale);
        }
        if self.invert {
            select::invert(&mut mask);
        }
        let density = self.density.clamp(0.0, 1.0);
        if density < 1.0 {
            mask.data
                .iter_mut()
                .for_each(|v| *v = 255 - ((255 - *v) as f32 * density) as u8);
        }
        mask
    }
}
