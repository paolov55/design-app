//! Colour-space helpers. Channels are `0.0..=1.0` in sRGB unless said otherwise.

pub type Rgb = [f32; 3];

#[inline]
pub fn luminance(c: Rgb) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

#[inline]
pub fn clamp(c: Rgb) -> Rgb {
    c.map(|v| v.clamp(0.0, 1.0))
}

/// Hue in degrees `0..360`, saturation and lightness `0..=1`.
pub fn rgb_to_hsl(c: Rgb) -> (f32, f32, f32) {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d <= 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6);
    (hue_of(c, max, d), s.min(1.0), l)
}

fn hue_of(c: Rgb, max: f32, d: f32) -> f32 {
    let h = if max == c[0] {
        (c[1] - c[2]) / d
    } else if max == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    (h * 60.0).rem_euclid(360.0)
}

pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Rgb {
    let a = s * l.min(1.0 - l);
    let f = |n: f32| {
        let k = (n + h / 30.0).rem_euclid(12.0);
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [f(0.0), f(8.0), f(4.0)]
}

/// Adds or removes light while keeping the colour's luminance equal to `lum`.
pub fn set_luminance(c: Rgb, lum: f32) -> Rgb {
    let d = lum - luminance(c);
    let c = c.map(|v| v + d);
    let l = luminance(c);
    let min = c[0].min(c[1]).min(c[2]);
    let max = c[0].max(c[1]).max(c[2]);
    let mut out = c;
    if min < 0.0 {
        out = out.map(|v| l + (v - l) * l / (l - min).max(1e-6));
    }
    if max > 1.0 {
        out = out.map(|v| l + (v - l) * (1.0 - l) / (max - l).max(1e-6));
    }
    out
}

/// Spread between the largest and smallest channel.
pub fn saturation(c: Rgb) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

/// Rescales a colour's channel spread to `sat`, keeping its hue.
pub fn set_saturation(c: Rgb, sat: f32) -> Rgb {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    if max <= min {
        return [0.0; 3];
    }
    c.map(|v| (v - min) * sat / (max - min))
}

#[inline]
pub fn from_u8(c: [u8; 3]) -> Rgb {
    [
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
    ]
}

/// Colour at `t` (0..=1) on a gradient of `(position, colour)` stops sorted by position.
pub fn gradient_at(stops: &[(f32, [u8; 3])], t: f32) -> Rgb {
    let Some(first) = stops.first() else {
        return [t; 3];
    };
    if t <= first.0 {
        return from_u8(first.1);
    }
    for pair in stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t <= b.0 {
            let k = if b.0 > a.0 {
                (t - a.0) / (b.0 - a.0)
            } else {
                1.0
            };
            let (ca, cb) = (from_u8(a.1), from_u8(b.1));
            return [0, 1, 2].map(|i| ca[i] + (cb[i] - ca[i]) * k);
        }
    }
    from_u8(stops[stops.len() - 1].1)
}
