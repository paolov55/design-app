//! Object > Path > Offset Path: grow or shrink a shape by a fixed distance.

use kurbo::{BezPath, Rect, Shape as _};
use tandem_i18n::noop;

use crate::boolean::{self, BooleanOp};
use crate::stroke::{self, Join, StrokeStyle};
use crate::{Error, Path, Result};

/// Offsets closed shapes outwards (`distance > 0`) or inwards (`< 0`). Open
/// paths become the closed outline at that distance on both sides.
pub fn offset(path: &Path, distance: f64, join: Join, miter_limit: f64) -> Result<Path> {
    if !distance.is_finite() || !path.is_finite() {
        return Err(Error::NotFinite);
    }
    let style = |width: f64| StrokeStyle {
        width,
        join,
        miter_limit,
        ..StrokeStyle::default()
    };
    let (closed, open): (Vec<_>, Vec<_>) = path.subpaths.iter().cloned().partition(|s| s.closed);

    let mut parts = Vec::new();
    if !open.is_empty() && distance != 0.0 {
        let open = Path {
            subpaths: open,
            fill_rule: path.fill_rule,
        };
        parts.push(stroke::outline(&open, &style(distance.abs() * 2.0))?);
    }
    if !closed.is_empty() {
        let closed = Path {
            subpaths: closed,
            fill_rule: path.fill_rule,
        };
        // Each connected area on its own, so a small part does not limit the
        // step size of a large one.
        for area in boolean::split_areas(&closed)? {
            let grown = offset_area(area, distance, &style)?;
            if !grown.is_empty() {
                parts.push(grown);
            }
        }
    }
    if parts.len() == 1 {
        Ok(parts.remove(0))
    } else {
        boolean::unite(&parts)
    }
}

fn thickness(r: Rect) -> f64 {
    r.width().min(r.height())
}

/// Offsets one connected area in steps. A single step much wider than the shape
/// makes the stroker's inner loop turn inside out, so steps stay small compared
/// with the shape and grow with it.
fn offset_area(mut area: Path, distance: f64, style: &dyn Fn(f64) -> StrokeStyle) -> Result<Path> {
    let grow = distance > 0.0;
    let mut remaining = distance.abs();
    let mut rounds = 0;
    while remaining > 1e-9 && !area.is_empty() {
        rounds += 1;
        if rounds > 200 {
            return Err(Error::Geometry(noop("offset did not converge").into()));
        }
        // By area, the first subpath of a connected area is its outline.
        let mut outline = 0;
        let mut largest = -1.0;
        for (i, s) in area.subpaths.iter().enumerate() {
            let a = Path::new(vec![s.clone()]).area();
            if a > largest {
                (outline, largest) = (i, a);
            }
        }
        let sizes: Vec<f64> = area
            .subpaths
            .iter()
            .map(|s| Path::new(vec![s.clone()]).bounds().map_or(0.0, thickness))
            .collect();
        let step = if grow {
            // Holes too small to survive are simply filled.
            let mut i = 0;
            area.subpaths.retain(|_| {
                let keep = i == outline || sizes[i] > 2.0 * remaining;
                i += 1;
                keep
            });
            remaining.min((sizes[outline] / 4.0).max(0.25))
        } else {
            if sizes[outline] <= 2.0 * remaining {
                return Ok(Path::default());
            }
            let smallest = sizes.iter().copied().fold(f64::INFINITY, f64::min);
            remaining.min((smallest / 4.0).max(0.25))
        };
        let band: BezPath = kurbo::stroke(
            area.to_bez().path_elements(0.01),
            &style(step * 2.0).to_kurbo(),
            &Default::default(),
            0.01,
        );
        let how = if grow {
            BooleanOp::Unite
        } else {
            BooleanOp::Subtract
        };
        area = if grow {
            boolean::unite(&[area, Path::from_bez(&band)])?
        } else {
            boolean::boolean(&area, &Path::from_bez(&band), how)?
        };
        remaining -= step;
    }
    Ok(area)
}
