//! Limits on what AI commands may leave behind. They look at the document rather
//! than at the commands, so they also hold for commands added later.

use tandem_core::vector_tools::Path;
use tandem_core::{Document, FillStyle, Layer, PatternFill, Props};

const MAX_LAYERS: usize = 2000;
/// Points in one path, and in the whole design.
const MAX_PATH_POINTS: usize = 20_000;
const MAX_POINTS: usize = 200_000;

pub fn points(path: &Path) -> usize {
    path.subpaths.iter().map(|s| s.anchors.len()).sum()
}

fn layer_points(layer: &Layer) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(&layer.shared.outline)
        .chain(
            layer
                .placements
                .values()
                .filter_map(|p| p.overrides.outline.as_ref()),
        )
        .flatten()
        .map(points)
}

/// How big a design was before the AI touched it.
pub struct Size {
    layers: usize,
    longest_path: usize,
    points: usize,
}

impl Size {
    pub fn of(doc: &Document) -> Size {
        Size {
            layers: doc.layers.len(),
            longest_path: doc.layers.iter().flat_map(layer_points).max().unwrap_or(0),
            points: doc.layers.iter().flat_map(layer_points).sum(),
        }
    }

    /// Stops a run of commands, each doubling the last, before it freezes the app.
    /// A design that is already bigger than the limits may stay as big.
    pub fn check_growth(&self, doc: &Document) -> Result<(), String> {
        let now = Size::of(doc);
        if now.layers > self.layers.max(MAX_LAYERS) {
            return Err("That would make too many layers.".into());
        }
        if now.longest_path > self.longest_path.max(MAX_PATH_POINTS)
            || now.points > self.points.max(MAX_POINTS)
        {
            return Err("That would make shapes with too many points.".into());
        }
        Ok(())
    }
}

/// Locked layers keep their content, and new values are ones the app can draw.
/// (Automatic layout may still make room around them, as it does for the person,
/// except in formats arranged by hand.)
pub fn check_result(before: &Document, after: &Document) -> Result<(), String> {
    let resized: Vec<u64> = before
        .formats
        .iter()
        .filter(|f| after.format(f.id).is_none_or(|g| g.size() != f.size()))
        .map(|f| f.id)
        .collect();
    for old in before.layers.iter().filter(|l| l.locked) {
        let same = after.layer(old.id).is_some_and(|new| {
            new.locked
                && new.name == old.name
                && new.shared == old.shared
                && old
                    .placements
                    .iter()
                    .filter(|(format, _)| after.format(**format).is_some())
                    .all(|(format, was)| {
                        new.placements.get(format).is_some_and(|now| {
                            now.overrides == was.overrides
                                && (!was.custom || resized.contains(format) || now.rect == was.rect)
                        })
                    })
        });
        if !same {
            return Err(format!(
                "Layer {:?} is locked; the person has to unlock it.",
                old.name
            ));
        }
    }
    for layer in &after.layers {
        let old = before.layer(layer.id);
        if old == Some(layer) {
            continue;
        }
        for &format in layer.placements.keys() {
            let was = old.map(|l| l.props(format));
            check_props(after, was.as_ref(), &layer.props(format))?;
        }
    }
    Ok(())
}

/// Checks the values that changed.
fn check_props(doc: &Document, old: Option<&Props>, new: &Props) -> Result<(), String> {
    macro_rules! changed {
        ($field:ident) => {
            old.is_none_or(|o| o.$field != new.$field)
        };
    }
    let range = |changed: bool, name: &str, value: f32, min: f32, max: f32| {
        if changed && !(min..=max).contains(&value) {
            Err(format!("{name} must be between {min} and {max}."))
        } else {
            Ok(())
        }
    };
    range(changed!(opacity), "opacity", new.opacity, 0.0, 1.0)?;
    range(
        changed!(line_height),
        "line_height",
        new.line_height,
        0.5,
        5.0,
    )?;
    range(changed!(font_size), "font_size", new.font_size, 1.0, 4000.0)?;
    range(changed!(tracking), "tracking", new.tracking, -500.0, 2000.0)?;
    range(
        changed!(stroke_width),
        "stroke_width",
        new.stroke_width,
        0.0,
        1000.0,
    )?;
    range(
        changed!(corner_radius),
        "corner_radius",
        new.corner_radius,
        0.0,
        100_000.0,
    )?;
    range(changed!(line), "dash", new.line.dash, 0.0, 10_000.0)?;
    range(changed!(line), "gap", new.line.gap, 0.0, 10_000.0)?;
    if changed!(fill_style)
        && let FillStyle::Gradient(gradient) = &new.fill_style
        && !(2..=32).contains(&gradient.stops.len())
    {
        return Err("A gradient needs 2 to 32 colour stops.".into());
    }
    if changed!(fill_style)
        && let FillStyle::Freeform(fill) = &new.fill_style
        && fill.points.is_empty()
    {
        return Err("A freeform gradient needs 1 to 16 points.".into());
    }
    if changed!(fill_style)
        && let FillStyle::Pattern(tile) = &new.fill_style
    {
        if doc.asset(tile.asset).is_none() {
            return Err("There is no such picture in the design.".into());
        }
        if !PatternFill::SCALES.contains(&tile.scale) || !tile.angle.is_finite() {
            return Err("A pattern's scale is 0.01 to 100.".into());
        }
    }
    if changed!(asset) && new.asset.is_some_and(|id| doc.asset(id).is_none()) {
        return Err("There is no such picture in the design.".into());
    }
    Ok(())
}
