//! Shape Builder, which merges or erases the areas of overlapping shapes that
//! a drag passes over, the eraser for shapes and the Blob Brush, all like
//! Illustrator's.
//!
//! An area is told apart by the shapes that cover it, so the same drag also
//! finds its areas in formats where the shapes are laid out differently.

use tandem_i18n::{tr, trf};
use vector_tools::boolean::{self, BooleanOp};
use vector_tools::kurbo::Shape as _;
use vector_tools::stroke::{Cap, Join, StrokeStyle, outline};
use vector_tools::{Affine, Path, Point, Subpath};

use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
use crate::outline::split;
use crate::props::{Blend, FillStyle, Prop, Props, Rgba, Value};

/// The most points one drag is read at.
const MAX_POINTS: usize = 5000;

type Result<T> = std::result::Result<T, String>;

fn failed(error: vector_tools::Error) -> String {
    trf!(
        "Those shapes could not be worked out: {error}",
        error = crate::outline::why(&error)
    )
}

/// Contours thinner than this, in pixels, are leftovers of edges that should
/// have met exactly.
const SLIVER: f64 = 0.5;

/// Drops the hairline slivers that cutting one curve along another can leave.
fn solid(mut path: Path) -> Path {
    path.subpaths.retain(|s| {
        let bez = Path::new(vec![s.clone()]).to_bez();
        // Twice the area over the length round it is the average width.
        2.0 * bez.area().abs() > SLIVER * bez.perimeter(0.01)
    });
    path
}

/// What two areas have to do with each other, with nothing for an empty one.
fn op(a: &Path, b: &Path, how: BooleanOp) -> Result<Path> {
    boolean::boolean(a, b, how).map(solid).map_err(failed)
}

/// The shapes a drag works on, as one format shows them.
struct Shown {
    /// Bottom to top; `None` when the layer is hidden in the format.
    shapes: Vec<Option<Path>>,
}

impl Shown {
    /// Which shapes cover `p`.
    fn cover(&self, p: Point) -> Vec<usize> {
        let covers = |s: &Option<Path>| s.as_ref().is_some_and(|s| s.contains(p));
        (0..self.shapes.len())
            .filter(|&i| covers(&self.shapes[i]))
            .collect()
    }

    /// Everything covered by exactly the shapes in `cover`.
    fn area(&self, cover: &[usize]) -> Result<Path> {
        let mut area: Option<Path> = None;
        for &i in cover {
            let Some(shape) = &self.shapes[i] else {
                return Ok(Path::default());
            };
            area = Some(match area {
                Some(area) => op(&area, shape, BooleanOp::Intersect)?,
                None => shape.clone(),
            });
        }
        let mut area = area.unwrap_or_default();
        for (i, shape) in self.shapes.iter().enumerate() {
            if let Some(shape) = shape
                && !cover.contains(&i)
                && !area.is_empty()
            {
                area = op(&area, shape, BooleanOp::Subtract)?;
            }
        }
        Ok(area)
    }
}

/// Areas that lie side by side, as one. Joining them all in one go leaves no
/// seams or slivers, where adding them one at a time can.
fn joined(areas: &[Path]) -> Result<Path> {
    if areas.is_empty() {
        return Ok(Path::default());
    }
    boolean::unite(areas).map(solid).map_err(failed)
}

/// The areas a drag touched in one format.
struct Touched {
    /// The shapes covering each area, in the order they were reached.
    covers: Vec<Vec<usize>>,
    /// The areas as one path.
    area: Path,
}

fn touched(shown: &Shown, points: &[(f32, f32)]) -> Result<Touched> {
    let mut covers: Vec<Vec<usize>> = Vec::new();
    let mut areas: Vec<(Vec<usize>, Vec<Path>)> = Vec::new();
    let mut picked: Vec<Path> = Vec::new();
    for &(x, y) in points.iter().take(MAX_POINTS) {
        let p = Point::new(f64::from(x), f64::from(y));
        let cover = shown.cover(p);
        if cover.is_empty() || picked.iter().any(|a| a.contains(p)) {
            continue;
        }
        if !areas.iter().any(|(c, _)| *c == cover) {
            let pieces = boolean::split_areas(&shown.area(&cover)?).map_err(failed)?;
            areas.push((cover.clone(), pieces));
        }
        let pieces = areas.iter().find(|(c, _)| *c == cover);
        // Only the piece under the pointer, when the same shapes meet twice.
        if let Some(piece) = pieces.and_then(|(_, all)| all.iter().find(|a| a.contains(p))) {
            picked.push(piece.clone());
            if !covers.contains(&cover) {
                covers.push(cover);
            }
        }
    }
    let area = joined(&picked)?;
    Ok(Touched { covers, area })
}

/// The area a round eraser `width` wide covers on its way through `points`.
fn swath(points: &[(f32, f32)], width: f32) -> Result<Path> {
    let mut line: Vec<Point> = points
        .iter()
        .take(MAX_POINTS)
        .map(|&(x, y)| Point::new(f64::from(x), f64::from(y)))
        .collect();
    let Some(&first) = line.first() else {
        return Ok(Path::default());
    };
    // A click has no length to draw along.
    if line.iter().all(|p| p.distance(first) < 0.1) {
        line = vec![first, Point::new(first.x + 0.1, first.y)];
    }
    let style = StrokeStyle {
        cap: Cap::Round,
        join: Join::Round,
        ..StrokeStyle::new(f64::from(width))
    };
    let line = Path::new(vec![Subpath::polyline(line, false)]);
    outline(&line, &style).map_err(failed)
}

/// Moves and stretches what lies on a shape in one format onto the same shape
/// in another.
fn carried(from: &Path, to: &Path) -> Affine {
    let (Some(a), Some(b)) = (from.bounds(), to.bounds()) else {
        return Affine::IDENTITY;
    };
    let ratio = |new: f64, old: f64| if old > 1e-6 { new / old } else { 1.0 };
    Affine::translate(b.center().to_vec2())
        * Affine::scale_non_uniform(ratio(b.width(), a.width()), ratio(b.height(), a.height()))
        * Affine::translate(-a.center().to_vec2())
}

impl Document {
    /// The eraser on shapes: rubs a round stroke `width` pixels wide, through
    /// `points` in the pixels of `format`, out of the filled shapes among
    /// `ids`. With `scope` All, other formats lose the same part of each shape.
    pub fn erase(
        &mut self,
        ids: &[LayerId],
        format: FormatId,
        scope: Scope,
        points: &[(f32, f32)],
        width: f32,
    ) -> Result<()> {
        if !(width > 0.0 && width <= 5000.0) {
            return Err(tr("The eraser's size is out of range.").into());
        }
        let swath = swath(points, width)?;
        let formats: Vec<FormatId> = self
            .formats
            .iter()
            .map(|f| f.id)
            .filter(|&f| scope == Scope::All || f == format)
            .collect();
        // Work out every layer before changing anything.
        let mut work = Vec::new();
        for layer in &self.layers {
            let id = layer.id;
            let shape = !matches!(layer.kind, LayerKind::Text | LayerKind::Image);
            if !ids.contains(&id) || !shape || layer.locked || !layer.props(format).visible {
                continue;
            }
            // Lines have no area to rub out.
            let Some(here) = self
                .shown_outline(id, format)
                .filter(|p| p.subpaths.iter().all(|s| s.closed))
            else {
                continue;
            };
            if op(&here, &swath, BooleanOp::Intersect)?.is_empty() {
                continue;
            }
            let mut results = Vec::new();
            for &f in &formats {
                let Some(whole) = self.shown_outline(id, f) else {
                    continue;
                };
                let rubbed = swath.transformed(carried(&here, &whole));
                let left = op(&whole, &rubbed, BooleanOp::Subtract)?;
                results.push((f, split(&left)));
            }
            work.push((id, results));
        }
        if work.is_empty() {
            return Err(tr("Drag across a filled shape to erase part of it.").into());
        }
        for (id, results) in work {
            if scope == Scope::All && results.iter().all(|r| r.1.is_none()) {
                self.layers.retain(|l| l.id != id);
                continue;
            }
            self.convert_to_path(id)?;
            let layer = self.layer_mut(id).ok_or(tr("The layer disappeared"))?;
            // The shapes worked from already include the turn.
            for (f, _) in &results {
                if let Some(p) = layer.placements.get_mut(f) {
                    p.rotation = 0.0;
                }
            }
            self.apply_shapes(id, format, scope, results)?;
        }
        Ok(())
    }

    /// The Blob Brush: paints a round stroke `width` pixels wide, through
    /// `points` in the pixels of `format`, as a filled shape of `color`. It
    /// becomes one with the shapes among `ids` that it touches and that are
    /// plainly filled with that colour. With `scope` All every format gets the
    /// paint. Returns the painted layer.
    pub fn blob(
        &mut self,
        ids: &[LayerId],
        format: FormatId,
        scope: Scope,
        points: &[(f32, f32)],
        width: f32,
        color: Rgba,
    ) -> Result<LayerId> {
        if !(width > 0.0 && width <= 5000.0) {
            return Err(tr("The brush's size is out of range.").into());
        }
        let swath = swath(points, width)?;
        // A stroke that crosses itself is still one area.
        let swath = joined(std::slice::from_ref(&swath))?;
        let Some((unit, rect)) = split(&swath) else {
            return Err(tr("Drag to paint.").into());
        };
        let touched = self.same_paint(ids, format, color, &swath)?;
        // The topmost shape takes the paint in; the others become part of it.
        let Some((&target, others)) = touched.split_last() else {
            let props = Props {
                fill: color,
                outline: Some(unit),
                ..Props::default()
            };
            return Ok(match scope {
                Scope::All => self.add_layer(LayerKind::Path, format, rect, props),
                Scope::Format => {
                    let id = self.add_layer_here(LayerKind::Path, format, rect, props);
                    self.set_prop(id, format, Scope::All, Value::Visible(false));
                    self.set_prop(id, format, Scope::Format, Value::Visible(true));
                    id
                }
            });
        };
        let here = self
            .shown_outline(target, format)
            .ok_or(tr("The layer disappeared"))?;
        // Work out every format before changing anything.
        let mut results = Vec::new();
        for f in self.formats.iter().map(|f| f.id) {
            if scope == Scope::Format && f != format {
                continue;
            }
            let Some(whole) = self.shown_outline(target, f) else {
                continue;
            };
            let mut areas = vec![swath.transformed(carried(&here, &whole))];
            let seen = others
                .iter()
                .filter(|&&id| self.layer(id).is_some_and(|l| l.props(f).visible));
            areas.extend(seen.filter_map(|&id| self.shown_outline(id, f)));
            areas.push(whole);
            results.push((f, split(&joined(&areas)?)));
        }
        self.convert_to_path(target)?;
        let layer = self.layer_mut(target).ok_or(tr("The layer disappeared"))?;
        // The shapes worked from already include the turn.
        for (f, _) in &results {
            if let Some(p) = layer.placements.get_mut(f) {
                p.rotation = 0.0;
            }
        }
        self.apply_shapes(target, format, scope, results)?;
        for &id in others {
            if scope == Scope::All {
                self.layers.retain(|l| l.id != id);
            } else {
                self.set_prop(id, format, Scope::Format, Value::Visible(false));
            }
        }
        Ok(target)
    }

    /// The layers of `ids`, bottom to top, that paint of `color` over `swath`
    /// runs into: filled shapes of that very colour with nothing else to their
    /// look.
    fn same_paint(
        &self,
        ids: &[LayerId],
        format: FormatId,
        color: Rgba,
        swath: &Path,
    ) -> Result<Vec<LayerId>> {
        let mut found = Vec::new();
        for (index, layer) in self.layers.iter().enumerate() {
            let shape = !matches!(layer.kind, LayerKind::Text | LayerKind::Image);
            let free = !layer.locked && !layer.clipped && self.clipped_above(index) == 0;
            let look = layer.props(format);
            let plain = look.visible
                && look.fill == color
                && look.fill_style == FillStyle::Solid
                && (look.stroke_width <= 0.0 || look.stroke[3] == 0)
                && look.opacity >= 1.0
                && look.blend == Blend::Normal
                && look.effects.is_empty();
            if !(ids.contains(&layer.id) && shape && free && plain) {
                continue;
            }
            let Some(here) = self
                .shown_outline(layer.id, format)
                .filter(|p| p.subpaths.iter().all(|s| s.closed))
            else {
                continue;
            };
            if !op(&here, swath, BooleanOp::Intersect)?.is_empty() {
                found.push(layer.id);
            }
        }
        Ok(found)
    }

    /// The layers of `ids` that Shape Builder works on, bottom to top.
    fn buildable(&self, ids: &[LayerId]) -> Result<Vec<LayerId>> {
        let inputs: Vec<LayerId> = self
            .layers
            .iter()
            .filter(|l| ids.contains(&l.id))
            .map(|l| l.id)
            .collect();
        if inputs.len() < 2 {
            return Err(tr("Select two or more overlapping shapes first.").into());
        }
        for id in &inputs {
            let layer = self.layer(*id).ok_or(tr("The layer disappeared"))?;
            if layer.locked {
                return Err(trf!("{name} is locked.", name = layer.name));
            }
            if matches!(layer.kind, LayerKind::Text | LayerKind::Image) {
                return Err(tr("Shape Builder works on shapes and paths.").into());
            }
        }
        Ok(inputs)
    }

    fn shown_shapes(&self, ids: &[LayerId], format: FormatId) -> Shown {
        let visible = |id: LayerId| self.layer(id).is_some_and(|l| l.props(format).visible);
        Shown {
            shapes: ids
                .iter()
                .map(|&id| self.shown_outline(id, format).filter(|_| visible(id)))
                .collect(),
        }
    }

    /// The areas of the shapes that a drag through `points` passes over, in the
    /// pixels of `format`. For showing what the drag will take.
    pub fn shape_area(
        &self,
        ids: &[LayerId],
        format: FormatId,
        points: &[(f32, f32)],
    ) -> Result<Path> {
        let inputs = self.buildable(ids)?;
        Ok(touched(&self.shown_shapes(&inputs, format), points)?.area)
    }

    /// Shape Builder. The areas under `points`, given in the pixels of
    /// `format`, are cut out of the shapes and, unless `erase` is set, become
    /// one new shape styled like the top layer where the drag started. Other
    /// formats take the areas covered by the same layers. Returns the new layer.
    pub fn shape_build(
        &mut self,
        ids: &[LayerId],
        format: FormatId,
        points: &[(f32, f32)],
        erase: bool,
    ) -> Result<Option<LayerId>> {
        let inputs = self.buildable(ids)?;
        let dragged = touched(&self.shown_shapes(&inputs, format), points)?;
        let Some(first) = dragged.covers.first() else {
            return Err(tr("Drag across the selected shapes.").into());
        };
        let Some(&top) = first.last() else {
            return Err(tr("Drag across the selected shapes.").into());
        };
        let style = inputs[top];

        // Work out every format before changing anything.
        let formats: Vec<FormatId> = self.formats.iter().map(|f| f.id).collect();
        let mut taken = Vec::new();
        let mut left: Vec<Vec<(FormatId, Option<Path>)>> = vec![Vec::new(); inputs.len()];
        let mut changed = vec![false; inputs.len()];
        for &f in &formats {
            let shown = self.shown_shapes(&inputs, f);
            let area = if f == format {
                dragged.area.clone()
            } else {
                let areas: Result<Vec<Path>> =
                    dragged.covers.iter().map(|c| shown.area(c)).collect();
                joined(&areas?)?
            };
            for (i, &id) in inputs.iter().enumerate() {
                let mut shape = self.shown_outline(id, f);
                if let Some(whole) = &shape
                    && !area.is_empty()
                    && !op(whole, &area, BooleanOp::Intersect)?.is_empty()
                {
                    changed[i] = true;
                    shape = Some(op(whole, &area, BooleanOp::Subtract)?);
                }
                left[i].push((f, shape));
            }
            taken.push((f, area));
        }

        let made = if erase {
            None
        } else {
            let above = inputs.iter().filter_map(|id| self.layer_index(*id)).max();
            let index = above.map_or(self.layers.len(), |i| i + 1);
            let name = self
                .layer(style)
                .ok_or(tr("The layer disappeared"))?
                .name
                .clone();
            let new =
                self.copy_layer(style, trf!("{name} shape", name), index, format, Scope::All)?;
            self.convert_to_path(new)?;
            let layer = self.layer_mut(new).ok_or(tr("The layer disappeared"))?;
            layer.shared.visible = true;
            for p in layer.placements.values_mut() {
                p.overrides.clear(Prop::Visible);
                p.rotation = 0.0;
            }
            let results = taken.iter().map(|(f, area)| (*f, split(area))).collect();
            self.apply_shapes(new, format, Scope::All, results)?;
            Some(new)
        };

        for (i, &id) in inputs.iter().enumerate() {
            if !changed[i] {
                continue;
            }
            let results: Vec<_> = left[i]
                .iter()
                .map(|(f, shape)| (*f, shape.as_ref().and_then(split)))
                .collect();
            if results.iter().all(|r| r.1.is_none()) {
                self.layers.retain(|l| l.id != id);
                continue;
            }
            self.convert_to_path(id)?;
            let layer = self.layer_mut(id).ok_or(tr("The layer disappeared"))?;
            // The shapes worked from already include the turn.
            for p in layer.placements.values_mut() {
                p.rotation = 0.0;
            }
            self.apply_shapes(id, format, Scope::All, results)?;
        }
        Ok(made)
    }

    /// The Live Paint bucket: fills the area under `point` (pixels of
    /// `format`) that the outlines of these shapes bound. An area that is a
    /// whole shape recolours it; any other becomes a new shape, in every
    /// format. Returns the new layer, if one was made.
    pub fn paint_region(
        &mut self,
        ids: &[LayerId],
        format: FormatId,
        point: (f32, f32),
        color: Rgba,
    ) -> Result<Option<LayerId>> {
        // One shape is enough to paint, unlike Shape Builder.
        let mut inputs = Vec::new();
        for layer in self.layers.iter().filter(|l| ids.contains(&l.id)) {
            if layer.locked {
                return Err(trf!("{name} is locked.", name = layer.name));
            }
            if matches!(layer.kind, LayerKind::Text | LayerKind::Image) {
                return Err(tr("The paint bucket works on shapes and paths.").into());
            }
            inputs.push(layer.id);
        }
        let at = Point::new(f64::from(point.0), f64::from(point.1));
        let shown = self.shown_shapes(&inputs, format);
        let cover = shown.cover(at);
        let Some(&top) = cover.last() else {
            return Err(tr("Click inside a shape.").into());
        };
        let region = boolean::split_areas(&shown.area(&cover)?)
            .map_err(failed)?
            .into_iter()
            .find(|piece| piece.contains(at))
            .ok_or(tr("Click inside a shape."))?;

        let whole = cover.iter().rev().copied().find(|&i| {
            shown.shapes[i].as_ref().is_some_and(|shape| {
                let all = shape.area().abs();
                (all - region.area().abs()).abs() <= all * 0.005
            })
        });
        if let Some(i) = whole {
            let layer = self
                .layer_mut(inputs[i])
                .ok_or(tr("The layer disappeared"))?;
            layer.shared.fill = color;
            layer.shared.fill_style = FillStyle::Solid;
            for p in layer.placements.values_mut() {
                p.overrides.clear(Prop::Fill);
                p.overrides.clear(Prop::FillStyle);
            }
            return Ok(None);
        }

        // Over the fills it lies on, or under bare outlines so they still show.
        let filled = cover.iter().rev().copied().find(|&i| {
            self.layer(inputs[i]).is_some_and(|l| {
                let props = l.props(format);
                props.fill[3] > 0 || props.fill_style != FillStyle::Solid
            })
        });
        let index = match filled {
            Some(i) => self.layer_index(inputs[i]).map(|at| at + 1),
            None => cover.first().and_then(|&i| self.layer_index(inputs[i])),
        }
        .unwrap_or(self.layers.len());

        let formats: Vec<FormatId> = self.formats.iter().map(|f| f.id).collect();
        let mut areas = Vec::new();
        for &f in &formats {
            let area = if f == format {
                region.clone()
            } else {
                self.shown_shapes(&inputs, f).area(&cover)?
            };
            areas.push((f, split(&area)));
        }
        let style = inputs[top];
        let name = self
            .layer(style)
            .ok_or(tr("The layer disappeared"))?
            .name
            .clone();
        let new = self.copy_layer(style, trf!("{name} paint", name), index, format, Scope::All)?;
        self.convert_to_path(new)?;
        let layer = self.layer_mut(new).ok_or(tr("The layer disappeared"))?;
        layer.shared = Props {
            fill: color,
            ..Props::default()
        };
        for p in layer.placements.values_mut() {
            p.overrides = Default::default();
            p.rotation = 0.0;
        }
        self.apply_shapes(new, format, Scope::All, areas)?;
        Ok(Some(new))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::model::Document;
    use crate::props::Props;

    /// Two overlapping squares, red below and blue above.
    fn squares() -> (Document, FormatId, FormatId, LayerId, LayerId) {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let mut square = |x: f32, fill| {
            let props = Props {
                fill,
                ..Props::default()
            };
            let rect = Rect::new(x, 300.0, 300.0, 300.0);
            doc.add_layer(LayerKind::Rect, feed, rect, props)
        };
        let red = square(200.0, [255, 0, 0, 255]);
        let blue = square(350.0, [0, 0, 255, 255]);
        (doc, feed, story, red, blue)
    }

    fn holds(doc: &Document, id: LayerId, format: FormatId, x: f64, y: f64) -> bool {
        let path = doc.shown_outline(id, format).unwrap();
        path.contains(Point::new(x, y))
    }

    /// How wide a layer is in a format, against another.
    fn widths(doc: &Document, format: FormatId, a: LayerId, b: LayerId) -> f64 {
        let width = |id| {
            let path = doc.shown_outline(id, format).unwrap();
            path.bounds().unwrap().width()
        };
        width(a) / width(b)
    }

    #[test]
    fn the_bucket_fills_the_overlap_alone_in_every_format() {
        let (mut doc, feed, story, red, blue) = squares();
        let green = [0, 255, 0, 255];
        let made = doc.paint_region(&[red, blue], feed, (420.0, 450.0), green);
        let made = made.unwrap().unwrap();
        assert_eq!(doc.layers.len(), 3);
        assert_eq!(doc.layers[2].id, made);
        assert_eq!(doc.layer(made).unwrap().props(story).fill, green);
        assert!(holds(&doc, made, feed, 420.0, 450.0));
        assert!(!holds(&doc, made, feed, 250.0, 450.0));
        assert!(widths(&doc, story, made, red) < 0.6);
    }

    #[test]
    fn the_bucket_recolours_a_whole_shape() {
        let (mut doc, feed, _, red, _) = squares();
        let green = [0, 255, 0, 255];
        let made = doc.paint_region(&[red], feed, (250.0, 450.0), green);
        assert!(made.unwrap().is_none());
        assert_eq!(doc.layers.len(), 2);
        assert_eq!(doc.layer(red).unwrap().props(feed).fill, green);
        assert!(doc.paint_region(&[red], feed, (10.0, 10.0), green).is_err());
    }

    #[test]
    fn dragging_across_two_shapes_merges_them() {
        let (mut doc, feed, story, red, blue) = squares();
        let drag = [(250.0, 450.0), (420.0, 450.0), (600.0, 450.0)];
        let made = doc.shape_build(&[red, blue], feed, &drag, false);
        let made = made.unwrap().unwrap();
        // Everything was taken, so only the new shape is left, red like the start.
        assert_eq!(doc.layers.len(), 1);
        let layer = doc.layer(made).unwrap();
        assert_eq!(layer.props(feed).fill, [255, 0, 0, 255]);
        assert!(holds(&doc, made, feed, 250.0, 450.0));
        assert!(holds(&doc, made, feed, 600.0, 450.0));
        assert!(layer.props(story).visible);
    }

    #[test]
    fn areas_side_by_side_become_one_outline_with_nothing_left_over() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let ids: Vec<_> = [(170.0, 420.0), (410.0, 420.0), (290.0, 620.0)]
            .into_iter()
            .map(|(x, y)| {
                let rect = Rect::new(x, y, 500.0, 500.0);
                doc.add_layer(LayerKind::Ellipse, feed, rect, Props::default())
            })
            .collect();
        // Across the two top circles, above the third.
        let drag: Vec<(f32, f32)> = (0..40).map(|i| (230.0 + 16.0 * i as f32, 560.0)).collect();
        let made = doc.shape_build(&ids, feed, &drag, false);
        let made = made.unwrap().unwrap();
        let path = doc.shown_outline(made, feed).unwrap();
        assert_eq!(path.subpaths.len(), 1);
        for layer in &doc.layers {
            let path = doc.shown_outline(layer.id, feed).unwrap();
            for part in path.subpaths {
                let bounds = Path::new(vec![part]).bounds().unwrap();
                // What is left of a circle sits under the third one.
                assert!(layer.id == made || bounds.y0 > 600.0, "{bounds:?}");
            }
        }
    }

    const RED: Rgba = [200, 30, 30, 255];

    fn paint(doc: &mut Document, ids: &[LayerId], scope: Scope, points: &[(f32, f32)]) -> LayerId {
        let feed = doc.formats[0].id;
        doc.blob(ids, feed, scope, points, 40.0, RED).unwrap()
    }

    fn parts(doc: &Document, id: LayerId, format: FormatId) -> usize {
        doc.shown_outline(id, format).unwrap().subpaths.len()
    }

    fn every_layer(doc: &Document) -> Vec<LayerId> {
        doc.layers.iter().map(|l| l.id).collect()
    }

    #[test]
    fn blob_strokes_that_meet_become_one_shape_in_every_format() {
        let mut doc = Document::new_social();
        let [feed, story] = [doc.formats[0].id, doc.formats[1].id];
        let left = paint(&mut doc, &[], Scope::All, &[(200.0, 300.0), (400.0, 300.0)]);
        let ids = every_layer(&doc);
        let right = paint(
            &mut doc,
            &ids,
            Scope::All,
            &[(600.0, 300.0), (800.0, 300.0)],
        );
        assert_ne!(left, right);
        let ids = every_layer(&doc);
        let both = paint(
            &mut doc,
            &ids,
            Scope::All,
            &[(380.0, 300.0), (620.0, 300.0)],
        );
        // The top one of the two takes everything in.
        assert_eq!(both, right);
        assert_eq!(every_layer(&doc), vec![right]);
        for f in [feed, story] {
            assert_eq!(parts(&doc, both, f), 1);
        }
        let bounds = doc.shown_outline(both, feed).unwrap().bounds().unwrap();
        assert!((bounds.x0 - 180.0).abs() < 1.0 && (bounds.x1 - 820.0).abs() < 1.0);
    }

    #[test]
    fn blob_paint_leaves_other_colours_alone_and_can_stay_in_one_format() {
        let mut doc = Document::new_social();
        let [feed, story] = [doc.formats[0].id, doc.formats[1].id];
        let grey = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(100.0, 250.0, 200.0, 100.0),
            Props::default(),
        );
        let ids = every_layer(&doc);
        let red = paint(
            &mut doc,
            &ids,
            Scope::All,
            &[(150.0, 300.0), (400.0, 300.0)],
        );
        assert_eq!(every_layer(&doc), vec![grey, red]);
        let before = doc.shown_outline(red, story).unwrap().bounds().unwrap();
        let ids = every_layer(&doc);
        paint(
            &mut doc,
            &ids,
            Scope::Format,
            &[(400.0, 300.0), (600.0, 300.0)],
        );
        let wide = doc.shown_outline(red, feed).unwrap().bounds().unwrap();
        assert!((wide.x1 - 620.0).abs() < 1.0, "{wide:?}");
        let after = doc.shown_outline(red, story).unwrap().bounds().unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn a_blob_stroke_that_loops_keeps_its_hole() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let ring: Vec<(f32, f32)> = (0..=40)
            .map(|i| {
                let a = i as f32 / 36.0 * std::f32::consts::TAU;
                (500.0 + 200.0 * a.cos(), 500.0 + 200.0 * a.sin())
            })
            .collect();
        let id = paint(&mut doc, &[], Scope::All, &ring);
        let path = doc.shown_outline(id, feed).unwrap();
        assert_eq!(path.subpaths.len(), 2);
        assert!(!path.contains(Point::new(500.0, 500.0)));
        for angle in [0.0f64, 0.3, 2.0, 4.5] {
            let on = Point::new(500.0 + 200.0 * angle.cos(), 500.0 + 200.0 * angle.sin());
            assert!(path.contains(on), "gap at {angle}");
        }
    }

    #[test]
    fn a_click_on_the_overlap_makes_it_a_shape_of_its_own() {
        let (mut doc, feed, story, red, blue) = squares();
        let made = doc.shape_build(&[red, blue], feed, &[(420.0, 450.0)], false);
        let made = made.unwrap().unwrap();
        assert_eq!(doc.layers.len(), 3);
        assert!(holds(&doc, made, feed, 420.0, 450.0));
        assert!(!holds(&doc, red, feed, 420.0, 450.0));
        assert!(!holds(&doc, blue, feed, 420.0, 450.0));
        assert!(holds(&doc, red, feed, 250.0, 450.0));
        // The other format takes the same overlap: half as wide as a square.
        assert!((widths(&doc, story, made, red) - 1.0).abs() < 0.01);
    }

    #[test]
    fn erasing_removes_only_the_dragged_area() {
        let (mut doc, feed, _, red, blue) = squares();
        let made = doc.shape_build(&[red, blue], feed, &[(600.0, 450.0)], true);
        assert_eq!(made.unwrap(), None);
        assert_eq!(doc.layers.len(), 2);
        assert!(!holds(&doc, blue, feed, 600.0, 450.0));
        assert!(holds(&doc, blue, feed, 420.0, 450.0));
        assert!(holds(&doc, red, feed, 420.0, 450.0));
    }

    #[test]
    fn the_eraser_rubs_a_stroke_out_of_a_shape_in_every_format() {
        let (mut doc, feed, story, red, _) = squares();
        let down = [(260.0, 250.0), (260.0, 650.0)];
        doc.erase(&[red], feed, Scope::All, &down, 40.0).unwrap();
        assert!(!holds(&doc, red, feed, 260.0, 450.0));
        assert!(holds(&doc, red, feed, 220.0, 450.0));
        assert!(holds(&doc, red, feed, 300.0, 450.0));
        // The same part of the square is gone in the other format.
        let path = doc.shown_outline(red, story).unwrap();
        let box_ = path.bounds().unwrap();
        let at = |share: f64| Point::new(box_.x0 + box_.width() * share, box_.center().y);
        assert!(!path.contains(at(0.2)));
        assert!(path.contains(at(0.5)));
    }

    #[test]
    fn erasing_in_one_format_leaves_the_others() {
        let (mut doc, feed, story, red, blue) = squares();
        let before = doc.shown_outline(red, story).unwrap().bounds();
        // Wide enough to take the whole of the red square.
        doc.erase(&[red], feed, Scope::Format, &[(350.0, 450.0)], 600.0)
            .unwrap();
        assert!(!doc.layer(red).unwrap().props(feed).visible);
        assert!(doc.layer(red).unwrap().props(story).visible);
        assert_eq!(doc.shown_outline(red, story).unwrap().bounds(), before);
        doc.erase(&[blue], feed, Scope::All, &[(500.0, 450.0)], 900.0)
            .unwrap();
        assert!(doc.layer(blue).is_none());
    }

    #[test]
    fn a_drag_over_nothing_changes_nothing() {
        let (mut doc, feed, _, red, blue) = squares();
        let before = doc.shown_outline(blue, feed).unwrap();
        assert!(
            doc.shape_build(&[red, blue], feed, &[(5.0, 5.0)], false)
                .is_err()
        );
        assert!(
            doc.shape_build(&[red], feed, &[(250.0, 450.0)], false)
                .is_err()
        );
        assert_eq!(doc.layers.len(), 2);
        assert_eq!(doc.shown_outline(blue, feed).unwrap(), before);
    }
}
