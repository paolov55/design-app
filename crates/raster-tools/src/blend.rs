//! Photoshop's blend modes and layer compositing.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::color::{self, Rgb};
use crate::image::{Image, Mask, to_u8, unit};

macro_rules! modes {
    ($($variant:ident => $label:literal,)*) => {
        /// All blend modes, in the order of Photoshop's menu.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum BlendMode {
            #[default]
            $($variant,)*
        }

        impl BlendMode {
            pub const ALL: &'static [BlendMode] = &[$(BlendMode::$variant,)*];

            /// Menu label.
            pub fn label(self) -> &'static str {
                match self {
                    $(BlendMode::$variant => $label,)*
                }
            }
        }
    };
}

modes! {
    Normal => "Normal",
    Dissolve => "Dissolve",
    Darken => "Darken",
    Multiply => "Multiply",
    ColorBurn => "Color Burn",
    LinearBurn => "Linear Burn",
    DarkerColor => "Darker Color",
    Lighten => "Lighten",
    Screen => "Screen",
    ColorDodge => "Color Dodge",
    LinearDodge => "Linear Dodge (Add)",
    LighterColor => "Lighter Color",
    Overlay => "Overlay",
    SoftLight => "Soft Light",
    HardLight => "Hard Light",
    VividLight => "Vivid Light",
    LinearLight => "Linear Light",
    PinLight => "Pin Light",
    HardMix => "Hard Mix",
    Difference => "Difference",
    Exclusion => "Exclusion",
    Subtract => "Subtract",
    Divide => "Divide",
    Hue => "Hue",
    Saturation => "Saturation",
    Color => "Color",
    Luminosity => "Luminosity",
}

fn color_burn(b: f32, s: f32) -> f32 {
    if b >= 1.0 {
        1.0
    } else if s <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - b) / s).min(1.0)
    }
}

fn color_dodge(b: f32, s: f32) -> f32 {
    if b <= 0.0 {
        0.0
    } else if s >= 1.0 {
        1.0
    } else {
        (b / (1.0 - s)).min(1.0)
    }
}

fn hard_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        2.0 * s * b
    } else {
        1.0 - 2.0 * (1.0 - s) * (1.0 - b)
    }
}

fn soft_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        b - (1.0 - 2.0 * s) * b * (1.0 - b)
    } else {
        let d = if b <= 0.25 {
            ((16.0 * b - 12.0) * b + 4.0) * b
        } else {
            b.sqrt()
        };
        b + (2.0 * s - 1.0) * (d - b)
    }
}

fn vivid_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        color_burn(b, 2.0 * s)
    } else {
        color_dodge(b, 2.0 * s - 1.0)
    }
}

impl BlendMode {
    /// The blended colour of source `s` over backdrop `b`, ignoring alpha.
    #[inline]
    pub fn blend(self, b: Rgb, s: Rgb) -> Rgb {
        use BlendMode as M;
        let each = |f: fn(f32, f32) -> f32| [f(b[0], s[0]), f(b[1], s[1]), f(b[2], s[2])];
        match self {
            M::Normal | M::Dissolve => s,
            M::Darken => each(f32::min),
            M::Multiply => each(|b, s| b * s),
            M::ColorBurn => each(color_burn),
            M::LinearBurn => each(|b, s| (b + s - 1.0).max(0.0)),
            M::DarkerColor => {
                if color::luminance(s) < color::luminance(b) {
                    s
                } else {
                    b
                }
            }
            M::Lighten => each(f32::max),
            M::Screen => each(|b, s| b + s - b * s),
            M::ColorDodge => each(color_dodge),
            M::LinearDodge => each(|b, s| (b + s).min(1.0)),
            M::LighterColor => {
                if color::luminance(s) > color::luminance(b) {
                    s
                } else {
                    b
                }
            }
            M::Overlay => each(|b, s| hard_light(s, b)),
            M::SoftLight => each(soft_light),
            M::HardLight => each(hard_light),
            M::VividLight => each(vivid_light),
            M::LinearLight => each(|b, s| (b + 2.0 * s - 1.0).clamp(0.0, 1.0)),
            M::PinLight => each(|b, s| {
                if s <= 0.5 {
                    b.min(2.0 * s)
                } else {
                    b.max(2.0 * s - 1.0)
                }
            }),
            M::HardMix => each(|b, s| if b + s >= 1.0 { 1.0 } else { 0.0 }),
            M::Difference => each(|b, s| (b - s).abs()),
            M::Exclusion => each(|b, s| b + s - 2.0 * b * s),
            M::Subtract => each(|b, s| (b - s).max(0.0)),
            M::Divide => each(|b, s| if s <= 0.0 { 1.0 } else { (b / s).min(1.0) }),
            M::Hue => color::set_luminance(
                color::set_saturation(s, color::saturation(b)),
                color::luminance(b),
            ),
            M::Saturation => color::set_luminance(
                color::set_saturation(b, color::saturation(s)),
                color::luminance(b),
            ),
            M::Color => color::set_luminance(s, color::luminance(b)),
            M::Luminosity => color::set_luminance(b, color::luminance(s)),
        }
    }
}

/// Stable per-position noise in 0..1, for Dissolve and grain.
#[inline]
pub(crate) fn hash_noise(x: u32, y: u32, seed: u32) -> f32 {
    let mut h =
        x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Composites one source pixel over `dst` (both straight alpha). `opacity` scales source alpha.
#[inline]
pub fn blend_pixel(dst: &mut [u8], src: [u8; 4], mode: BlendMode, opacity: f32) {
    let sa = src[3] as f32 / 255.0 * unit(opacity);
    if sa <= 0.0 {
        return;
    }
    let da = dst[3] as f32 / 255.0;
    let oa = sa + da * (1.0 - sa);
    let s = color::from_u8([src[0], src[1], src[2]]);
    let b = color::from_u8([dst[0], dst[1], dst[2]]);
    let m = if da > 0.0 { mode.blend(b, s) } else { s };
    for i in 0..3 {
        let c = sa * (1.0 - da) * s[i] + sa * da * m[i] + (1.0 - sa) * da * b[i];
        dst[i] = to_u8(c / oa * 255.0);
    }
    dst[3] = to_u8(oa * 255.0);
}

/// [`blend_pixel`] for the pixel at `(x, y)`, which Dissolve needs: it keeps pixels at random
/// instead of making them translucent.
#[inline]
pub fn blend_at(dst: &mut [u8], src: [u8; 4], mode: BlendMode, opacity: f32, x: u32, y: u32) {
    if mode != BlendMode::Dissolve {
        blend_pixel(dst, src, mode, opacity);
    } else if hash_noise(x, y, 0) < unit(opacity) * src[3] as f32 / 255.0 {
        dst.copy_from_slice(&[src[0], src[1], src[2], 255]);
    }
}

/// Draws `layer` over `base` with its top-left corner at `(x, y)`. `mask`, if given, is in
/// layer coordinates.
pub fn composite(
    base: &mut Image,
    layer: &Image,
    x: i64,
    y: i64,
    mode: BlendMode,
    opacity: f32,
    mask: Option<&Mask>,
) {
    let opacity = unit(opacity);
    if base.is_empty() || layer.is_empty() {
        return;
    }
    let stride = base.width as usize * 4;
    base.data
        .par_chunks_mut(stride)
        .enumerate()
        .for_each(|(by, row)| {
            let ly = (by as i64).saturating_sub(y);
            if ly < 0 || ly >= layer.height as i64 {
                return;
            }
            let ly = ly as u32;
            for (bx, dst) in row.chunks_exact_mut(4).enumerate() {
                let lx = (bx as i64).saturating_sub(x);
                if lx < 0 || lx >= layer.width as i64 {
                    continue;
                }
                let lx = lx as u32;
                let mut k = opacity;
                if let Some(m) = mask {
                    if lx >= m.width || ly >= m.height {
                        continue;
                    }
                    k *= m.get(lx, ly) as f32 / 255.0;
                }
                blend_at(dst, layer.pixel(lx, ly), mode, k, bx as u32, by as u32);
            }
        });
}

/// Mixes an edited version of an image back into the original, the way an adjustment layer or a
/// filtered smart object does: blend mode between the two colours, then `opacity` and `mask`.
pub fn mix(
    base: &Image,
    edited: &Image,
    mode: BlendMode,
    opacity: f32,
    mask: Option<&Mask>,
) -> Image {
    assert_eq!(
        (base.width, base.height),
        (edited.width, edited.height),
        "mix needs equal sizes"
    );
    let opacity = unit(opacity);
    // A mask of another size hides what it does not cover.
    let coverage = |x: u32, y: u32| {
        mask.map_or(255, |m| {
            if x < m.width && y < m.height {
                m.get(x, y)
            } else {
                0
            }
        })
    };
    if mode == BlendMode::Normal && opacity >= 1.0 && mask.is_none() {
        return edited.clone();
    }
    let mut out = base.clone();
    out.for_each_pixel(|x, y, p| {
        let t = opacity * coverage(x, y) as f32 / 255.0;
        if t <= 0.0 {
            return;
        }
        let e = edited.pixel(x, y);
        if mode == BlendMode::Dissolve {
            if hash_noise(x, y, 0) < t {
                p.copy_from_slice(&e);
            }
            return;
        }
        if mode == BlendMode::Normal && t >= 1.0 {
            p.copy_from_slice(&e);
            return;
        }
        if p[..] == e[..] && mode == BlendMode::Normal {
            return;
        }
        let ec = color::from_u8([e[0], e[1], e[2]]);
        let bc = color::from_u8([p[0], p[1], p[2]]);
        let mut c = mode.blend(bc, ec);
        let (ba, ea) = (p[3] as f32 / 255.0, e[3] as f32 / 255.0);
        // Where a filter spread colour into transparency there is nothing underneath to blend with.
        if ba < ea {
            c = [0, 1, 2].map(|i| ec[i] + (c[i] - ec[i]) * (ba / ea));
        }
        let a = ba + (ea - ba) * t;
        if a <= 0.0 {
            p.copy_from_slice(&[0; 4]);
            return;
        }
        for i in 0..3 {
            // Interpolate premultiplied so blurred edges do not pick up hidden colours.
            let v = bc[i] * ba * (1.0 - t) + c[i] * ea * t;
            p[i] = to_u8(v / a * 255.0);
        }
        p[3] = to_u8(a * 255.0);
    });
    out
}
