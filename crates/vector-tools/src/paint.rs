//! Colours and gradients. Gradient geometry is stored relative to the shape's
//! bounding box (0,0 top-left to 1,1 bottom-right), so a fill follows its
//! object when it is resized or adapted to another format.

use kurbo::{Point, Rect, Vec2};

/// sRGB colour with straight (not premultiplied) alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Color(pub [u8; 4]);

impl Color {
    pub const BLACK: Color = Color([0, 0, 0, 255]);
    pub const WHITE: Color = Color([255, 255, 255, 255]);

    /// Parses `#rgb`, `#rrggbb` or `#rrggbbaa`.
    pub fn from_hex(s: &str) -> Option<Color> {
        let s = s.trim().trim_start_matches('#');
        if !s.is_ascii() {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
        match s.len() {
            3 => {
                let n = |i: usize| u8::from_str_radix(&s[i..i + 1], 16).ok().map(|v| v * 17);
                Some(Color([n(0)?, n(1)?, n(2)?, 255]))
            }
            6 => Some(Color([byte(0)?, byte(2)?, byte(4)?, 255])),
            8 => Some(Color([byte(0)?, byte(2)?, byte(4)?, byte(6)?])),
            _ => None,
        }
    }

    pub fn to_hex(self) -> String {
        let [r, g, b, a] = self.0;
        if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }

    /// Blend towards `other`, with alpha weighting so fading to transparent
    /// does not pass through grey.
    pub fn lerp(self, other: Color, t: f64) -> Color {
        let t = t.clamp(0.0, 1.0);
        let (a, b) = (self.0.map(f64::from), other.0.map(f64::from));
        let alpha = a[3] + (b[3] - a[3]) * t;
        let mix = |i: usize| {
            let v = if alpha > 0.0 {
                (a[i] * a[3] * (1.0 - t) + b[i] * b[3] * t) / alpha
            } else {
                a[i] + (b[i] - a[i]) * t
            };
            v.round().clamp(0.0, 255.0) as u8
        };
        Color([mix(0), mix(1), mix(2), alpha.round() as u8])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Stop {
    /// 0 to 1 along the gradient.
    pub offset: f64,
    pub color: Color,
}

/// What happens before the first and after the last stop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Spread {
    #[default]
    Pad,
    Repeat,
    Reflect,
}

/// Geometry in bounding-box units.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum GradientKind {
    Linear {
        #[cfg_attr(feature = "schema", schemars(with = "crate::schema::Xy"))]
        from: Point,
        #[cfg_attr(feature = "schema", schemars(with = "crate::schema::Xy"))]
        to: Point,
    },
    /// An ellipse that stretches with the box.
    Radial {
        #[cfg_attr(feature = "schema", schemars(with = "crate::schema::Xy"))]
        center: Point,
        radius: f64,
    },
    /// Sweeps clockwise around `center`.
    Conic {
        #[cfg_attr(feature = "schema", schemars(with = "crate::schema::Xy"))]
        center: Point,
        start_deg: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Gradient {
    pub kind: GradientKind,
    /// Kept sorted by offset.
    pub stops: Vec<Stop>,
    pub spread: Spread,
}

impl Gradient {
    /// A two-colour linear gradient. 0° runs left to right, 90° top to bottom.
    pub fn linear(angle_deg: f64, a: Color, b: Color) -> Gradient {
        let v = Vec2::from_angle(angle_deg.to_radians());
        // Long enough that the box corners get the end colours.
        let half = v * ((v.x.abs() + v.y.abs()) / 2.0);
        let c = Point::new(0.5, 0.5);
        Gradient::new(
            GradientKind::Linear {
                from: c - half,
                to: c + half,
            },
            a,
            b,
        )
    }

    pub fn radial(a: Color, b: Color) -> Gradient {
        Gradient::new(
            GradientKind::Radial {
                center: Point::new(0.5, 0.5),
                radius: 0.5,
            },
            a,
            b,
        )
    }

    pub fn conic(start_deg: f64, a: Color, b: Color) -> Gradient {
        Gradient::new(
            GradientKind::Conic {
                center: Point::new(0.5, 0.5),
                start_deg,
            },
            a,
            b,
        )
    }

    fn new(kind: GradientKind, a: Color, b: Color) -> Gradient {
        let stops = vec![
            Stop {
                offset: 0.0,
                color: a,
            },
            Stop {
                offset: 1.0,
                color: b,
            },
        ];
        Gradient {
            kind,
            stops,
            spread: Spread::Pad,
        }
    }

    /// Adds a stop and returns its index.
    pub fn add_stop(&mut self, offset: f64, color: Color) -> usize {
        let offset = offset.clamp(0.0, 1.0);
        let i = self
            .stops
            .iter()
            .position(|s| s.offset > offset)
            .unwrap_or(self.stops.len());
        self.stops.insert(i, Stop { offset, color });
        i
    }

    /// Adds a stop with the colour the gradient already has there.
    pub fn split_at(&mut self, offset: f64) -> usize {
        let c = self.sample(offset.clamp(0.0, 1.0));
        self.add_stop(offset, c)
    }

    /// Moves a stop and returns its new index.
    pub fn move_stop(&mut self, index: usize, offset: f64) -> Option<usize> {
        if index >= self.stops.len() {
            return None;
        }
        let s = self.stops.remove(index);
        Some(self.add_stop(offset, s.color))
    }

    /// Removes a stop; a gradient always keeps at least two.
    pub fn remove_stop(&mut self, index: usize) -> bool {
        let ok = self.stops.len() > 2 && index < self.stops.len();
        if ok {
            self.stops.remove(index);
        }
        ok
    }

    pub fn reverse(&mut self) {
        self.stops.reverse();
        self.stops
            .iter_mut()
            .for_each(|s| s.offset = 1.0 - s.offset);
    }

    /// Colour at position `t` of the stop list (spread not applied).
    pub fn sample(&self, t: f64) -> Color {
        let Some(first) = self.stops.first() else {
            return Color::default();
        };
        if t <= first.offset {
            return first.color;
        }
        for w in self.stops.windows(2) {
            if t <= w[1].offset {
                let span = w[1].offset - w[0].offset;
                let f = if span > 1e-12 {
                    (t - w[0].offset) / span
                } else {
                    1.0
                };
                return w[0].color.lerp(w[1].color, f);
            }
        }
        self.stops[self.stops.len() - 1].color
    }

    /// Position along the gradient of a document point, for a shape with these
    /// bounds.
    pub fn position(&self, p: Point, bounds: Rect) -> f64 {
        let w = bounds.width().max(1e-9);
        let h = bounds.height().max(1e-9);
        let q = Point::new((p.x - bounds.x0) / w, (p.y - bounds.y0) / h);
        let t = match self.kind {
            GradientKind::Linear { from, to } => {
                // Work in pixels so the colour bands stay perpendicular to the
                // on-screen axis even in a non-square box.
                let px = |u: Point| Vec2::new(u.x * w, u.y * h);
                let axis = px(to) - px(from);
                let len2 = axis.hypot2();
                if len2 < 1e-12 {
                    0.0
                } else {
                    (px(q) - px(from)).dot(axis) / len2
                }
            }
            GradientKind::Radial { center, radius } => q.distance(center) / radius.max(1e-9),
            GradientKind::Conic { center, start_deg } => {
                let a = (q - center).atan2().to_degrees() - start_deg;
                return a.rem_euclid(360.0) / 360.0;
            }
        };
        match self.spread {
            Spread::Pad => t.clamp(0.0, 1.0),
            Spread::Repeat => t.rem_euclid(1.0),
            Spread::Reflect => 1.0 - (t.rem_euclid(2.0) - 1.0).abs(),
        }
    }

    pub fn color_at(&self, p: Point, bounds: Rect) -> Color {
        self.sample(self.position(p, bounds))
    }

    /// Renders the box as straight-alpha RGBA, `width * height * 4` bytes, for
    /// use as a pattern clipped to the shape. Handles every gradient kind.
    pub fn rasterize(&self, width: u32, height: u32) -> Vec<u8> {
        let bounds = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        let lut: Vec<Color> = (0..=1023)
            .map(|i| self.sample(f64::from(i) / 1023.0))
            .collect();
        let mut out = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            for x in 0..width {
                let p = Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let t = self.position(p, bounds);
                out.extend_from_slice(&lut[(t * 1023.0).round() as usize].0);
            }
        }
        out
    }
}

/// How a fill or stroke is painted.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Paint {
    Solid(Color),
    Gradient(Gradient),
}
