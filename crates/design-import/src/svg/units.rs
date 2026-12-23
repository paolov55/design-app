//! CSS lengths.

use svgtypes::{Length, LengthUnit};

#[derive(Clone, Copy)]
pub(super) struct Viewport {
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy)]
pub(super) enum Axis {
    X,
    Y,
    Other,
}

/// A length in user units.
pub(super) fn length(value: &str, axis: Axis, viewport: Viewport, font_size: f64) -> Option<f64> {
    let l: Length = value.trim().parse().ok()?;
    let v = match l.unit {
        LengthUnit::None | LengthUnit::Px => l.number,
        LengthUnit::Em => l.number * font_size,
        LengthUnit::Ex => l.number * font_size / 2.0,
        LengthUnit::In => l.number * 96.0,
        LengthUnit::Cm => l.number * 96.0 / 2.54,
        LengthUnit::Mm => l.number * 96.0 / 25.4,
        LengthUnit::Pt => l.number * 96.0 / 72.0,
        LengthUnit::Pc => l.number * 16.0,
        LengthUnit::Percent => {
            let base = match axis {
                Axis::X => viewport.width,
                Axis::Y => viewport.height,
                Axis::Other => viewport.width.hypot(viewport.height) / std::f64::consts::SQRT_2,
            };
            l.number * base / 100.0
        }
    };
    v.is_finite().then_some(v)
}
