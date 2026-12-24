//! Shape Builder: merges or erases the areas of overlapping shapes that a drag
//! passes over, like Illustrator's tool.
//!
//! An area is told apart by the shapes that cover it, so the same drag also
//! finds its areas in formats where the shapes are laid out differently.

use vector_tools::boolean::{self, BooleanOp};
use vector_tools::{Path, Point};

use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
use crate::outline::split;
use crate::props::Prop;

/// The most points one drag is read at.
const MAX_POINTS: usize = 5000;

type Result<T> = std::result::Result<T, String>;

fn failed(error: impl std::fmt::Display) -> String {
    format!("Those shapes could not be worked out: {error}")
}

/// What two areas have to do with each other, with nothing for an empty one.
fn op(a: &Path, b: &Path, how: BooleanOp) -> Result<Path> {
    boolean::boolean(a, b, how).map_err(failed)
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
    let mut area = Path::default();
    for &(x, y) in points.iter().take(MAX_POINTS) {
        let p = Point::new(f64::from(x), f64::from(y));
        let cover = shown.cover(p);
        if cover.is_empty() || area.contains(p) {
            continue;
        }
        if !areas.iter().any(|(c, _)| *c == cover) {
            let pieces = boolean::split_areas(&shown.area(&cover)?).map_err(failed)?;
            areas.push((cover.clone(), pieces));
        }
        let pieces = areas.iter().find(|(c, _)| *c == cover);
        // Only the piece under the pointer, when the same shapes meet twice.
        if let Some(piece) = pieces.and_then(|(_, all)| all.iter().find(|a| a.contains(p))) {
            area = op(&area, piece, BooleanOp::Unite)?;
            if !covers.contains(&cover) {
                covers.push(cover);
            }
        }
    }
    Ok(Touched { covers, area })
}

impl Document {
    /// The layers of `ids` that Shape Builder works on, bottom to top.
    fn buildable(&self, ids: &[LayerId]) -> Result<Vec<LayerId>> {
        let inputs: Vec<LayerId> = self
            .layers
            .iter()
            .filter(|l| ids.contains(&l.id))
            .map(|l| l.id)
            .collect();
        if inputs.len() < 2 {
            return Err("Select two or more overlapping shapes first.".into());
        }
        for id in &inputs {
            let layer = self.layer(*id).ok_or("The layer disappeared")?;
            if layer.locked {
                return Err(format!("{} is locked.", layer.name));
            }
            if matches!(layer.kind, LayerKind::Text | LayerKind::Image) {
                return Err("Shape Builder works on shapes and paths.".into());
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
            return Err("Drag across the selected shapes.".into());
        };
        let Some(&top) = first.last() else {
            return Err("Drag across the selected shapes.".into());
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
                let mut area = Path::default();
                for cover in &dragged.covers {
                    area = op(&area, &shown.area(cover)?, BooleanOp::Unite)?;
                }
                area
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
                .ok_or("The layer disappeared")?
                .name
                .clone();
            let new = self.copy_layer(style, format!("{name} shape"), index, format, Scope::All)?;
            self.convert_to_path(new)?;
            let layer = self.layer_mut(new).ok_or("The layer disappeared")?;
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
            let layer = self.layer_mut(id).ok_or("The layer disappeared")?;
            // The shapes worked from already include the turn.
            for p in layer.placements.values_mut() {
                p.rotation = 0.0;
            }
            self.apply_shapes(id, format, Scope::All, results)?;
        }
        Ok(made)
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
