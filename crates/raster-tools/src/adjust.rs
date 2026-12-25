//! Colour and tone adjustments. Every adjustment is a pure per-pixel colour change (alpha is
//! never touched), so it can be used as an adjustment layer with a mask and a blend mode.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::color::{self, Rgb};
use crate::image::{Image, finite, luma, to_u8};

/// Input/output range and midtone gamma for one channel, on a 0..255 scale.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LevelsChannel {
    pub in_black: f32,
    pub in_white: f32,
    pub gamma: f32,
    pub out_black: f32,
    pub out_white: f32,
}

impl Default for LevelsChannel {
    fn default() -> Self {
        Self {
            in_black: 0.0,
            in_white: 255.0,
            gamma: 1.0,
            out_black: 0.0,
            out_white: 255.0,
        }
    }
}

impl LevelsChannel {
    fn sanitize(&mut self) {
        self.in_black = finite(self.in_black, 0.0, 255.0, 0.0);
        self.in_white = finite(self.in_white, 0.0, 255.0, 255.0);
        self.gamma = finite(self.gamma, 0.01, 10.0, 1.0);
        self.out_black = finite(self.out_black, 0.0, 255.0, 0.0);
        self.out_white = finite(self.out_white, 0.0, 255.0, 255.0);
    }

    fn map(&self, v: f32) -> f32 {
        let span = (self.in_white - self.in_black).max(1.0);
        let t = ((v * 255.0 - self.in_black) / span).clamp(0.0, 1.0);
        let t = t.powf(1.0 / self.gamma.clamp(0.01, 10.0));
        (self.out_black + t * (self.out_white - self.out_black)) / 255.0
    }
}

/// Every adjustment. In JSON: `{"type": "exposure", "exposure": 0.5}`; omitted fields are neutral.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Adjustment {
    /// Both -100..100.
    BrightnessContrast {
        #[serde(default)]
        brightness: f32,
        #[serde(default)]
        contrast: f32,
    },
    /// `exposure` in stops (-5..5), `offset` -0.5..0.5, `gamma` 0.1..3 (1 is neutral).
    Exposure {
        #[serde(default)]
        exposure: f32,
        #[serde(default)]
        offset: f32,
        #[serde(default = "one")]
        gamma: f32,
    },
    /// `hue` -180..180, `saturation` and `lightness` -100..100. With `colorize`, `hue` is
    /// absolute (0..360) and `saturation` 0..100 tints the whole picture.
    HueSaturation {
        #[serde(default)]
        hue: f32,
        #[serde(default)]
        saturation: f32,
        #[serde(default)]
        lightness: f32,
        #[serde(default)]
        colorize: bool,
        /// `[hue, saturation, lightness]` added for one family of colours each: reds,
        /// yellows, greens, cyans, blues and magentas. Not used with `colorize`.
        #[serde(default, skip_serializing_if = "no_ranges")]
        ranges: ColorRanges,
    },
    /// `vibrance` boosts dull colours more than vivid ones. Both -100..100.
    Vibrance {
        #[serde(default)]
        vibrance: f32,
        #[serde(default)]
        saturation: f32,
    },
    /// Warm/cool (`temperature`) and magenta/green (`tint`), both -100..100.
    Temperature {
        #[serde(default)]
        temperature: f32,
        #[serde(default)]
        tint: f32,
    },
    /// How bright each colour family becomes in grey (percent, -200..300), with an optional tint.
    BlackAndWhite {
        #[serde(default = "bw_reds")]
        reds: f32,
        #[serde(default = "bw_yellows")]
        yellows: f32,
        #[serde(default = "bw_greens")]
        greens: f32,
        #[serde(default = "bw_yellows")]
        cyans: f32,
        #[serde(default = "bw_blues")]
        blues: f32,
        #[serde(default = "bw_magentas")]
        magentas: f32,
        #[serde(default)]
        tint: Option<[u8; 3]>,
    },
    Invert,
    /// A coloured lens filter. `density` 0..100.
    PhotoFilter {
        color: [u8; 3],
        #[serde(default = "quarter")]
        density: f32,
        #[serde(default = "yes")]
        preserve_luminosity: bool,
    },
    Levels {
        #[serde(default)]
        rgb: LevelsChannel,
        #[serde(default)]
        red: LevelsChannel,
        #[serde(default)]
        green: LevelsChannel,
        #[serde(default)]
        blue: LevelsChannel,
    },
    /// Tone curves through `(input, output)` points on a 0..255 scale; empty means straight.
    Curves {
        #[serde(default)]
        rgb: Vec<(f32, f32)>,
        #[serde(default)]
        red: Vec<(f32, f32)>,
        #[serde(default)]
        green: Vec<(f32, f32)>,
        #[serde(default)]
        blue: Vec<(f32, f32)>,
    },
    /// Cyan-red, magenta-green and yellow-blue shifts (-100..100) per tonal range.
    ColorBalance {
        #[serde(default)]
        shadows: [f32; 3],
        #[serde(default)]
        midtones: [f32; 3],
        #[serde(default)]
        highlights: [f32; 3],
        #[serde(default = "yes")]
        preserve_luminosity: bool,
    },
    /// 2..255 steps per channel.
    Posterize {
        #[serde(default = "four")]
        levels: u32,
    },
    /// Black below `level` (0..255), white from it upwards.
    Threshold {
        #[serde(default = "mid")]
        level: f32,
    },
    /// Replaces brightness with colours from a gradient of `(position 0..1, colour)` stops.
    GradientMap {
        stops: Vec<(f32, [u8; 3])>,
        #[serde(default)]
        reverse: bool,
    },
    /// Each output channel is `[red %, green %, blue %, constant %]` of the input.
    ChannelMixer {
        #[serde(default = "mix_red")]
        red: [f32; 4],
        #[serde(default = "mix_green")]
        green: [f32; 4],
        #[serde(default = "mix_blue")]
        blue: [f32; 4],
        /// Use the `red` row for all three channels.
        #[serde(default)]
        monochrome: bool,
    },
    /// Colour lookup table ("LUT"), `size`³ RGB entries with red changing fastest.
    /// Load a `.cube` file with [`parse_cube`].
    ColorLookup {
        size: u32,
        table: Vec<[f32; 3]>,
        #[serde(default = "hundred")]
        intensity: f32,
    },
}

fn one() -> f32 {
    1.0
}
fn yes() -> bool {
    true
}
fn four() -> u32 {
    4
}
fn mid() -> f32 {
    128.0
}
fn quarter() -> f32 {
    25.0
}
fn hundred() -> f32 {
    100.0
}
fn bw_reds() -> f32 {
    40.0
}
fn bw_yellows() -> f32 {
    60.0
}
fn bw_greens() -> f32 {
    40.0
}
fn bw_blues() -> f32 {
    20.0
}
fn bw_magentas() -> f32 {
    80.0
}
fn mix_red() -> [f32; 4] {
    [100.0, 0.0, 0.0, 0.0]
}
fn mix_green() -> [f32; 4] {
    [0.0, 100.0, 0.0, 0.0]
}
fn mix_blue() -> [f32; 4] {
    [0.0, 0.0, 100.0, 0.0]
}

/// Monotone cubic curve through control points, as a 256-entry table of 0..1 values.
pub fn curve_table(points: &[(f32, f32)]) -> [f32; 256] {
    let mut pts: Vec<(f32, f32)> = points
        .iter()
        .filter(|p| p.0.is_finite() && p.1.is_finite())
        .map(|p| (p.0.clamp(0.0, 255.0), p.1.clamp(0.0, 255.0)))
        .collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    pts.dedup_by(|b, a| (b.0 - a.0).abs() < 1e-3);
    let mut table = [0.0; 256];
    match pts.len() {
        0 => {
            for (i, t) in table.iter_mut().enumerate() {
                *t = i as f32 / 255.0;
            }
        }
        1 => table = [(pts[0].1 / 255.0).clamp(0.0, 1.0); 256],
        n => {
            // Fritsch-Carlson tangents: no overshoot between points.
            let slope: Vec<f32> = pts
                .windows(2)
                .map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0))
                .collect();
            let mut m = vec![0.0f32; n];
            m[0] = slope[0];
            m[n - 1] = slope[n - 2];
            for i in 1..n - 1 {
                m[i] = if slope[i - 1] * slope[i] <= 0.0 {
                    0.0
                } else {
                    (slope[i - 1] + slope[i]) / 2.0
                };
            }
            for i in 0..n - 1 {
                if slope[i] == 0.0 {
                    m[i] = 0.0;
                    m[i + 1] = 0.0;
                    continue;
                }
                let (a, b) = (m[i] / slope[i], m[i + 1] / slope[i]);
                let s = a * a + b * b;
                if s > 9.0 {
                    let k = 3.0 / s.sqrt();
                    m[i] = k * a * slope[i];
                    m[i + 1] = k * b * slope[i];
                }
            }
            let mut seg = 0;
            for (i, t) in table.iter_mut().enumerate() {
                let x = i as f32;
                let y = if x <= pts[0].0 {
                    pts[0].1
                } else if x >= pts[n - 1].0 {
                    pts[n - 1].1
                } else {
                    while x > pts[seg + 1].0 {
                        seg += 1;
                    }
                    let h = pts[seg + 1].0 - pts[seg].0;
                    let u = (x - pts[seg].0) / h;
                    let (u2, u3) = (u * u, u * u * u);
                    (2.0 * u3 - 3.0 * u2 + 1.0) * pts[seg].1
                        + (u3 - 2.0 * u2 + u) * h * m[seg]
                        + (-2.0 * u3 + 3.0 * u2) * pts[seg + 1].1
                        + (u3 - u2) * h * m[seg + 1]
                };
                *t = (y / 255.0).clamp(0.0, 1.0);
            }
        }
    }
    table
}

const MAX_LUT_SIZE: u32 = 129;

/// Reads a 3D `.cube` LUT into an [`Adjustment::ColorLookup`].
pub fn parse_cube(text: &str) -> Result<Adjustment, String> {
    let mut size = 0u32;
    let mut table = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("LUT_3D_SIZE") {
            size = rest
                .trim()
                .parse()
                .map_err(|_| format!("line {}: bad LUT size", n + 1))?;
            if !(2..=MAX_LUT_SIZE).contains(&size) {
                return Err(format!("unsupported LUT size {size}"));
            }
        } else if line.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '+' || c == '.')
        {
            let v: Vec<f32> = line
                .split_whitespace()
                .filter_map(|t| t.parse().ok())
                .collect();
            let rgb: [f32; 3] = v
                .try_into()
                .map_err(|_| format!("line {}: expected three numbers", n + 1))?;
            table.push(rgb);
        } else if line.starts_with("LUT_1D_SIZE") {
            return Err("1D LUTs are not supported".into());
        }
    }
    let expected = (size as usize).pow(3);
    if size == 0 || table.len() != expected {
        return Err(format!(
            "expected {expected} entries, found {}",
            table.len()
        ));
    }
    Ok(Adjustment::ColorLookup {
        size,
        table,
        intensity: 100.0,
    })
}

fn lut_sample(size: u32, table: &[[f32; 3]], c: Rgb) -> Rgb {
    let n = size as usize;
    let pos = c.map(|v| v.clamp(0.0, 1.0) * (n - 1) as f32);
    let lo = pos.map(|v| (v as usize).min(n - 2));
    let t = [0, 1, 2].map(|i| pos[i] - lo[i] as f32);
    let mut out = [0.0; 3];
    for corner in 0..8 {
        let off = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
        let w: f32 = (0..3)
            .map(|i| if off[i] == 1 { t[i] } else { 1.0 - t[i] })
            .product();
        let e = table[(lo[0] + off[0]) + (lo[1] + off[1]) * n + (lo[2] + off[2]) * n * n];
        for i in 0..3 {
            out[i] += e[i] * w;
        }
    }
    out
}

/// An adjustment prepared for fast repeated use.
pub enum Compiled {
    /// Independent channels: one lookup table each.
    Table(Box<[[u8; 256]; 3]>),
    /// Channels depend on each other.
    Color(Box<dyn Fn(Rgb) -> Rgb + Send + Sync>),
}

impl Compiled {
    fn table(f: impl Fn(usize, f32) -> f32) -> Compiled {
        let mut t = Box::new([[0u8; 256]; 3]);
        for (c, channel) in t.iter_mut().enumerate() {
            for (i, v) in channel.iter_mut().enumerate() {
                *v = to_u8(f(c, i as f32 / 255.0) * 255.0);
            }
        }
        Compiled::Table(t)
    }

    fn color(f: impl Fn(Rgb) -> Rgb + Send + Sync + 'static) -> Compiled {
        Compiled::Color(Box::new(f))
    }

    #[inline]
    pub fn apply(&self, rgb: [u8; 3]) -> [u8; 3] {
        match self {
            Compiled::Table(t) => [
                t[0][rgb[0] as usize],
                t[1][rgb[1] as usize],
                t[2][rgb[2] as usize],
            ],
            Compiled::Color(f) => f(color::from_u8(rgb)).map(|v| to_u8(v * 255.0)),
        }
    }
}

/// Hue, saturation and lightness for reds, yellows, greens, cyans, blues and magentas.
pub type ColorRanges = [[f32; 3]; 6];

fn no_ranges(ranges: &ColorRanges) -> bool {
    *ranges == ColorRanges::default()
}

/// How much a colour of hue `h` belongs to the range around `centre`, both in degrees:
/// wholly within 15 of it, not at all beyond 45, so that neighbours share what is between.
fn in_range(h: f32, centre: f32) -> f32 {
    let round = (h - centre).rem_euclid(360.0);
    ((45.0 - round.min(360.0 - round)) / 30.0).clamp(0.0, 1.0)
}

impl Adjustment {
    /// A copy with every number in its working range; NaN and infinity become the neutral value.
    fn sanitized(&self) -> Adjustment {
        use Adjustment as A;
        let mut a = self.clone();
        let percent = |v: &mut f32| *v = finite(*v, -100.0, 100.0, 0.0);
        match &mut a {
            A::BrightnessContrast {
                brightness,
                contrast,
            } => {
                percent(brightness);
                percent(contrast);
            }
            A::Exposure {
                exposure,
                offset,
                gamma,
            } => {
                *exposure = finite(*exposure, -20.0, 20.0, 0.0);
                *offset = finite(*offset, -1.0, 1.0, 0.0);
                *gamma = finite(*gamma, 0.01, 10.0, 1.0);
            }
            A::HueSaturation {
                hue,
                saturation,
                lightness,
                ranges,
                ..
            } => {
                *hue = finite(*hue % 360.0, -360.0, 360.0, 0.0);
                percent(saturation);
                percent(lightness);
                for [hue, saturation, lightness] in ranges {
                    *hue = finite(*hue, -180.0, 180.0, 0.0);
                    percent(saturation);
                    percent(lightness);
                }
            }
            A::Vibrance {
                vibrance,
                saturation,
            } => {
                percent(vibrance);
                percent(saturation);
            }
            A::Temperature { temperature, tint } => {
                percent(temperature);
                percent(tint);
            }
            A::BlackAndWhite {
                reds,
                yellows,
                greens,
                cyans,
                blues,
                magentas,
                ..
            } => {
                for (v, default) in [
                    (reds, 40.0),
                    (yellows, 60.0),
                    (greens, 40.0),
                    (cyans, 60.0),
                    (blues, 20.0),
                    (magentas, 80.0),
                ] {
                    *v = finite(*v, -200.0, 300.0, default);
                }
            }
            A::PhotoFilter { density, .. } => *density = finite(*density, 0.0, 100.0, 25.0),
            A::Levels {
                rgb,
                red,
                green,
                blue,
            } => {
                [rgb, red, green, blue]
                    .into_iter()
                    .for_each(LevelsChannel::sanitize);
            }
            A::ColorBalance {
                shadows,
                midtones,
                highlights,
                ..
            } => {
                [shadows, midtones, highlights]
                    .into_iter()
                    .flatten()
                    .for_each(percent);
            }
            A::Threshold { level } => *level = finite(*level, 0.0, 255.0, 128.0),
            A::GradientMap { stops, .. } => {
                stops.retain(|s| s.0.is_finite());
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            A::ChannelMixer {
                red, green, blue, ..
            } => {
                [red, green, blue]
                    .into_iter()
                    .flatten()
                    .for_each(|v| *v = finite(*v, -1000.0, 1000.0, 0.0));
            }
            A::ColorLookup {
                table, intensity, ..
            } => {
                table
                    .iter_mut()
                    .flatten()
                    .for_each(|v| *v = finite(*v, -16.0, 16.0, 0.0));
                *intensity = finite(*intensity, 0.0, 100.0, 100.0);
            }
            A::Invert | A::Curves { .. } | A::Posterize { .. } => {}
        }
        a
    }

    pub fn compile(&self) -> Compiled {
        use Adjustment as A;
        match self.sanitized() {
            A::BrightnessContrast {
                brightness,
                contrast,
            } => {
                let b = brightness.clamp(-100.0, 100.0) / 100.0;
                let c = contrast.clamp(-100.0, 100.0) / 100.0;
                // Brightness bends the midtones; contrast is an S-curve. Neither clips hard.
                let gamma = 2f32.powf(-b);
                Compiled::table(move |_, v| {
                    let v = v.powf(gamma);
                    if c >= 0.0 {
                        let k = 1.0 + c * 2.0;
                        let s = |x: f32| {
                            if x < 0.5 {
                                0.5 * (2.0 * x).powf(k)
                            } else {
                                1.0 - 0.5 * (2.0 * (1.0 - x)).powf(k)
                            }
                        };
                        s(v)
                    } else {
                        0.5 + (v - 0.5) * (1.0 + c)
                    }
                })
            }
            A::Exposure {
                exposure,
                offset,
                gamma,
            } => {
                let gain = 2f32.powf(exposure.clamp(-20.0, 20.0));
                let gamma = gamma.clamp(0.01, 10.0);
                Compiled::table(move |_, v| {
                    // Exposure is applied to linear light, as a camera would.
                    let lin = srgb_to_linear(v) * gain + offset;
                    linear_to_srgb(lin.max(0.0).powf(1.0 / gamma).min(1.0))
                })
            }
            A::HueSaturation {
                hue,
                saturation,
                lightness,
                colorize,
                ranges,
            } => {
                let all_sat = saturation.clamp(-100.0, 100.0) / 100.0;
                let all_light = lightness.clamp(-100.0, 100.0) / 100.0;
                let ranged = !colorize && !no_ranges(&ranges);
                Compiled::color(move |c| {
                    let (h, s, l) = color::rgb_to_hsl(c);
                    let (mut turn, mut sat, mut light) = (hue, all_sat, all_light);
                    if ranged {
                        // Greys and near greys have no hue to speak of.
                        let chroma = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
                        let coloured = (chroma / 0.15).min(1.0);
                        for (i, range) in ranges.iter().enumerate() {
                            let share = in_range(h, i as f32 * 60.0) * coloured;
                            turn += range[0] * share;
                            sat += range[1] / 100.0 * share;
                            light += range[2] / 100.0 * share;
                        }
                        sat = sat.clamp(-1.0, 1.0);
                        light = light.clamp(-1.0, 1.0);
                    }
                    let out = if colorize {
                        color::hsl_to_rgb(hue.rem_euclid(360.0), sat.max(0.0), l)
                    } else {
                        let s = if sat >= 0.0 {
                            s + (1.0 - s) * sat * s.min(1.0) * 2.0
                        } else {
                            s * (1.0 + sat)
                        };
                        color::hsl_to_rgb((h + turn).rem_euclid(360.0), s.clamp(0.0, 1.0), l)
                    };
                    if light >= 0.0 {
                        out.map(|v| v + (1.0 - v) * light)
                    } else {
                        out.map(|v| v * (1.0 + light))
                    }
                })
            }
            A::Vibrance {
                vibrance,
                saturation,
            } => {
                let vib = vibrance.clamp(-100.0, 100.0) / 100.0;
                let sat = saturation.clamp(-100.0, 100.0) / 100.0;
                Compiled::color(move |c| {
                    let l = color::luminance(c);
                    let k = (1.0 + sat) * (1.0 + vib * (1.0 - color::saturation(c)));
                    color::clamp(c.map(|v| l + (v - l) * k))
                })
            }
            A::Temperature { temperature, tint } => {
                let t = temperature.clamp(-100.0, 100.0) / 100.0;
                let g = tint.clamp(-100.0, 100.0) / 100.0;
                let gains = [
                    1.0 + 0.3 * t + 0.1 * g,
                    1.0 - 0.2 * g,
                    1.0 - 0.3 * t + 0.1 * g,
                ];
                Compiled::table(move |i, v| {
                    linear_to_srgb((srgb_to_linear(v) * gains[i]).clamp(0.0, 1.0))
                })
            }
            A::BlackAndWhite {
                reds,
                yellows,
                greens,
                cyans,
                blues,
                magentas,
                tint,
            } => {
                let primary = [reds, greens, blues].map(|v| v / 100.0);
                // Secondaries in the order of the primary that is missing: cyan, magenta, yellow.
                let secondary = [cyans, magentas, yellows].map(|v| v / 100.0);
                Compiled::color(move |c| {
                    let mut order = [0, 1, 2];
                    order.sort_by(|&a, &b| c[b].total_cmp(&c[a]));
                    let [hi, md, lo] = order;
                    let grey =
                        c[lo] + (c[md] - c[lo]) * secondary[lo] + (c[hi] - c[md]) * primary[hi];
                    let grey = grey.clamp(0.0, 1.0);
                    match tint {
                        Some(t) => color::set_luminance(color::from_u8(t), grey),
                        None => [grey; 3],
                    }
                })
            }
            A::Invert => Compiled::table(|_, v| 1.0 - v),
            A::PhotoFilter {
                color: tint,
                density,
                preserve_luminosity,
            } => {
                let f = color::from_u8(tint);
                let d = density.clamp(0.0, 100.0) / 100.0;
                Compiled::color(move |c| {
                    let out = [0, 1, 2].map(|i| c[i] * (1.0 - d + d * f[i]));
                    if preserve_luminosity {
                        color::set_luminance(out, color::luminance(c))
                    } else {
                        out
                    }
                })
            }
            A::Levels {
                rgb,
                red,
                green,
                blue,
            } => {
                let channels = [red, green, blue];
                Compiled::table(move |i, v| rgb.map(channels[i].map(v)))
            }
            A::Curves {
                rgb,
                red,
                green,
                blue,
            } => {
                let master = curve_table(&rgb);
                let channels = [curve_table(&red), curve_table(&green), curve_table(&blue)];
                Compiled::table(move |i, v| {
                    let c = channels[i][to_u8(v * 255.0) as usize];
                    master[to_u8(c * 255.0) as usize]
                })
            }
            A::ColorBalance {
                shadows,
                midtones,
                highlights,
                preserve_luminosity,
            } => {
                let n = |a: [f32; 3]| a.map(|v| v.clamp(-100.0, 100.0) / 100.0);
                let (s, m, h) = (n(shadows), n(midtones), n(highlights));
                Compiled::color(move |c| {
                    let l = color::luminance(c);
                    let ws = (1.0 - l * 2.0).max(0.0);
                    let wh = (l * 2.0 - 1.0).max(0.0);
                    let wm = 1.0 - ws - wh;
                    let out =
                        color::clamp([0, 1, 2].map(|i| {
                            c[i] + 0.3 * (s[i] * ws.sqrt() + m[i] * wm + h[i] * wh.sqrt())
                        }));
                    if preserve_luminosity {
                        color::set_luminance(out, l)
                    } else {
                        out
                    }
                })
            }
            A::Posterize { levels } => {
                let n = levels.clamp(2, 255) as f32;
                Compiled::table(move |_, v| (v * n).floor().min(n - 1.0) / (n - 1.0))
            }
            A::Threshold { level } => Compiled::color(move |c| {
                let v = if color::luminance(c) * 255.0 >= level - 0.001 {
                    1.0
                } else {
                    0.0
                };
                [v; 3]
            }),
            A::GradientMap { stops, reverse } => {
                // A table, so a gradient with many stops costs no more per pixel.
                const LAST: usize = 1023;
                let table: Vec<Rgb> = (0..=LAST)
                    .map(|i| color::gradient_at(&stops, i as f32 / LAST as f32))
                    .collect();
                Compiled::color(move |c| {
                    let l = color::luminance(c).clamp(0.0, 1.0);
                    let l = if reverse { 1.0 - l } else { l };
                    table[(l * LAST as f32 + 0.5) as usize]
                })
            }
            A::ChannelMixer {
                red,
                green,
                blue,
                monochrome,
            } => {
                let rows = if monochrome {
                    [red; 3]
                } else {
                    [red, green, blue]
                };
                Compiled::color(move |c| {
                    color::clamp(
                        rows.map(|r| (r[0] * c[0] + r[1] * c[1] + r[2] * c[2] + r[3]) / 100.0),
                    )
                })
            }
            A::ColorLookup {
                size,
                table,
                intensity,
            } => {
                let k = intensity.clamp(0.0, 100.0) / 100.0;
                let valid =
                    (2..=MAX_LUT_SIZE).contains(&size) && table.len() == (size as usize).pow(3);
                Compiled::color(move |c| {
                    if !valid {
                        return c;
                    }
                    let out = lut_sample(size, &table, c);
                    color::clamp([0, 1, 2].map(|i| c[i] + (out[i] - c[i]) * k))
                })
            }
        }
    }

    /// The image with this adjustment applied to every pixel.
    pub fn apply(&self, image: &Image) -> Image {
        let f = self.compile();
        let mut out = image.clone();
        // Blocks of pixels in parallel, whatever the image's shape.
        out.data
            .par_chunks_mut(BLOCK * 4)
            .for_each(|block| match &f {
                Compiled::Table(t) => {
                    for p in block.chunks_exact_mut(4) {
                        p[0] = t[0][p[0] as usize];
                        p[1] = t[1][p[1] as usize];
                        p[2] = t[2][p[2] as usize];
                    }
                }
                Compiled::Color(_) => apply_remembering(&f, block),
            });
        out
    }
}

const BLOCK: usize = 1 << 16;

/// Photos repeat colours constantly, so remember recent results rather than redo the maths.
fn apply_remembering(f: &Compiled, block: &mut [u8]) {
    const BITS: u32 = 13;
    // `(input colour, output colour)`; an input above 24 bits marks an empty slot.
    let mut seen = vec![(u32::MAX, [0u8; 3]); 1 << BITS];
    for p in block.chunks_exact_mut(4) {
        let key = u32::from_le_bytes([p[0], p[1], p[2], 0]);
        let slot = &mut seen[(key.wrapping_mul(0x9e37_79b1) >> (32 - BITS)) as usize];
        if slot.0 != key {
            *slot = (key, f.apply([p[0], p[1], p[2]]));
        }
        p[..3].copy_from_slice(&slot.1);
    }
}

pub(crate) fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Pixel counts per value, for the histogram behind Levels and Curves. Transparent pixels are skipped.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Histogram {
    pub red: Vec<u32>,
    pub green: Vec<u32>,
    pub blue: Vec<u32>,
    pub luma: Vec<u32>,
}

pub fn histogram(image: &Image) -> Histogram {
    let empty = || vec![[0u32; 256]; 4];
    let counts = image
        .data
        .par_chunks(BLOCK * 4)
        .fold(empty, |mut h, block| {
            for p in block.chunks_exact(4).filter(|p| p[3] > 0) {
                h[0][p[0] as usize] += 1;
                h[1][p[1] as usize] += 1;
                h[2][p[2] as usize] += 1;
                h[3][to_u8(luma(p[0], p[1], p[2])) as usize] += 1;
            }
            h
        })
        .reduce(empty, |mut a, b| {
            for (a, b) in a.iter_mut().zip(&b) {
                a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
            }
            a
        });
    Histogram {
        red: counts[0].to_vec(),
        green: counts[1].to_vec(),
        blue: counts[2].to_vec(),
        luma: counts[3].to_vec(),
    }
}

/// First and last values left after ignoring `clip` of the pixels at each end.
fn clipped_range(counts: &[u32], clip: f32) -> (f32, f32) {
    let total: u64 = counts.iter().map(|&c| c as u64).sum();
    let limit = (total as f32 * clip) as u64;
    let edge = |it: &mut dyn Iterator<Item = usize>| {
        let mut seen = 0;
        for i in it {
            seen += counts[i] as u64;
            if seen > limit {
                return i as f32;
            }
        }
        0.0
    };
    let lo = edge(&mut (0..256));
    let hi = edge(&mut (0..256).rev());
    if hi > lo { (lo, hi) } else { (0.0, 255.0) }
}

/// One-click "Auto Tone": stretches each channel to full range (this also removes colour casts).
pub fn auto_tone(image: &Image) -> Adjustment {
    let h = histogram(image);
    let channel = |c: &[u32]| {
        let (lo, hi) = clipped_range(c, 0.001);
        LevelsChannel {
            in_black: lo,
            in_white: hi,
            ..Default::default()
        }
    };
    Adjustment::Levels {
        rgb: LevelsChannel::default(),
        red: channel(&h.red),
        green: channel(&h.green),
        blue: channel(&h.blue),
    }
}

/// One-click "Auto Contrast": stretches brightness without shifting colours.
pub fn auto_contrast(image: &Image) -> Adjustment {
    let (lo, hi) = clipped_range(&histogram(image).luma, 0.001);
    let neutral = LevelsChannel::default();
    Adjustment::Levels {
        rgb: LevelsChannel {
            in_black: lo,
            in_white: hi,
            ..Default::default()
        },
        red: neutral,
        green: neutral,
        blue: neutral,
    }
}
