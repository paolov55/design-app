//! The knife and the blend tool: operations that make new shape layers out of
//! existing ones, format by format.

use crate::model::numbered;
use std::collections::HashMap;
use tandem_i18n::{noop, tr, trf};

use vector_tools::{Affine, Path, Point, boolean, effects};

use crate::geom::{Rect, wrap_degrees};
use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
use crate::outline::{place, split};
use crate::props::{Color, Prop, Props, Value};

/// One new shape's outline and box in each format.
type Shapes = Vec<(FormatId, Option<(Path, Rect)>)>;

/// A cut piece: where it sits in the shape's box, its outline and its box.
type Piece = (Point, (Path, Rect));

/// Most in-between shapes one blend makes.
pub const MAX_BLEND_STEPS: u32 = 50;

impl Document {
    fn shape_layer(&self, id: LayerId) -> Result<(), String> {
        let layer = self.layer(id).ok_or(tr("The layer disappeared"))?;
        if layer.locked {
            return Err(trf!("{name} is locked.", name = layer.name));
        }
        if matches!(layer.kind, LayerKind::Text | LayerKind::Image) {
            return Err(tr("This works on shapes and paths.").into());
        }
        Ok(())
    }

    fn formats_in(&self, format: FormatId, scope: Scope) -> Vec<FormatId> {
        match scope {
            Scope::All => self.formats.iter().map(|f| f.id).collect(),
            Scope::Format => vec![format],
        }
    }

    /// Cuts each of `ids` along `blade` (pixels of `format`). In other formats
    /// the cut falls at the same place relative to each shape's box. Layers the
    /// blade does not cross, and open paths, are left alone.
    pub fn knife(
        &mut self,
        ids: &[LayerId],
        blade: &Path,
        format: FormatId,
        scope: Scope,
    ) -> Result<Vec<LayerId>, String> {
        let mut added = Vec::new();
        let mut crossed = false;
        for &id in ids {
            self.shape_layer(id)?;
            let Some(pieces) = self.cut_pieces(id, blade, format, scope)? else {
                continue;
            };
            crossed = true;
            self.convert_to_path(id)?;
            let name = self
                .layer(id)
                .ok_or(tr("The layer disappeared"))?
                .name
                .clone();
            let mut targets = vec![id];
            for k in 1..pieces.len() {
                let index = self.layer_index(id).ok_or(tr("The layer disappeared"))?;
                let piece = format!("{name} {}", k + 1);
                let copy = self.copy_layer(id, piece, index + k, format, scope)?;
                targets.push(copy);
                added.push(copy);
            }
            for (target, results) in targets.into_iter().zip(pieces) {
                self.apply_shapes(target, format, scope, results)?;
            }
        }
        if !crossed {
            return Err(tr("Drag the knife all the way across a shape.").into());
        }
        Ok(added)
    }

    /// The pieces of one layer, each with its outline in every format being
    /// cut; `None` if the blade does not cross it.
    fn cut_pieces(
        &self,
        id: LayerId,
        blade: &Path,
        format: FormatId,
        scope: Scope,
    ) -> Result<Option<Vec<Shapes>>, String> {
        let layer = self.layer(id).ok_or(tr("The layer disappeared"))?;
        let Some((here, angle)) = layer.placements.get(&format).map(|p| (p.rect, p.rotation))
        else {
            return Ok(None);
        };
        // Outlines are stored upright, so turn the blade back onto them.
        let (cx, cy) = here.center();
        let upright = blade.transformed(Affine::rotate_about(
            -f64::from(angle).to_radians(),
            Point::new(f64::from(cx), f64::from(cy)),
        ));
        // The blade relative to the layer's box, to carry it to other formats.
        let unit_blade = upright.transformed(
            Affine::scale_non_uniform(
                1.0 / f64::from(here.w.max(1.0)),
                1.0 / f64::from(here.h.max(1.0)),
            ) * Affine::translate((-f64::from(here.x), -f64::from(here.y))),
        );
        let cut = |f: FormatId| -> Result<Vec<Piece>, String> {
            let (Some(path), Some(p)) = (self.outline_in(id, f), layer.placements.get(&f)) else {
                return Ok(Vec::new());
            };
            if path.subpaths.iter().any(|s| !s.closed) {
                return Ok(Vec::new());
            }
            let pieces = boolean::knife(&path, &place(&unit_blade, p.rect))
                .map_err(|e| trf!("That shape could not be cut: {error}", error = e))?;
            Ok(pieces
                .iter()
                .filter_map(|piece| {
                    let (unit, rect) = split(piece)?;
                    // Where the piece sits inside the box, for matching.
                    let middle = Point::new(
                        f64::from((rect.x + rect.w / 2.0 - p.rect.x) / p.rect.w.max(1.0)),
                        f64::from((rect.y + rect.h / 2.0 - p.rect.y) / p.rect.h.max(1.0)),
                    );
                    Some((middle, (unit, rect)))
                })
                .collect())
        };

        let first = cut(format)?;
        if first.len() < 2 {
            return Ok(None);
        }
        let mut pieces: Vec<Shapes> = vec![Vec::new(); first.len()];
        for f in self.formats_in(format, scope) {
            let mut found: Vec<Option<Piece>> = if f == format {
                first.iter().cloned().map(Some).collect()
            } else {
                cut(f)?.into_iter().map(Some).collect()
            };
            // Pair each piece with the closest one in the format being edited.
            let mut taken: HashMap<usize, (Path, Rect)> = HashMap::new();
            let mut pairs: Vec<(f64, usize, usize)> = first
                .iter()
                .enumerate()
                .flat_map(|(i, (at, _))| {
                    found.iter().enumerate().filter_map(move |(j, piece)| {
                        piece.as_ref().map(|(other, _)| (at.distance(*other), i, j))
                    })
                })
                .collect();
            pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, i, j) in pairs {
                if !taken.contains_key(&i)
                    && let Some((_, shape)) = found[j].take()
                {
                    taken.insert(i, shape);
                }
            }
            for (i, piece) in pieces.iter_mut().enumerate() {
                piece.push((f, taken.remove(&i)));
            }
        }
        Ok(Some(pieces))
    }

    /// The blend tool: new shapes stepping from `from` to `to` in outline,
    /// colour, line width and opacity, placed between them in the stack.
    pub fn blend(
        &mut self,
        from: LayerId,
        to: LayerId,
        steps: u32,
        format: FormatId,
        scope: Scope,
    ) -> Result<Vec<LayerId>, String> {
        if from == to {
            return Err(tr("Blend needs two different shapes.").into());
        }
        if !(1..=MAX_BLEND_STEPS).contains(&steps) {
            return Err(trf!("Use 1 to {max} steps.", max = MAX_BLEND_STEPS));
        }
        self.shape_layer(from)?;
        self.shape_layer(to)?;

        // Work out every format before adding anything.
        let formats = self.formats_in(format, scope);
        let mut shapes: Vec<Shapes> = vec![Vec::new(); steps as usize];
        let mut looks: Vec<HashMap<FormatId, Props>> = vec![HashMap::new(); steps as usize];
        let mut angles: Vec<HashMap<FormatId, f32>> = vec![HashMap::new(); steps as usize];
        for &f in &formats {
            let (Some(a), Some(b)) = (self.outline_in(from, f), self.outline_in(to, f)) else {
                continue;
            };
            let props = |id| self.layer(id).map(|l| l.props(f)).unwrap_or_default();
            let (start, end): (Props, Props) = (props(from), props(to));
            let angle = |id| {
                let placement = self.layer(id).and_then(|l| l.placements.get(&f));
                placement.map_or(0.0, |p| p.rotation)
            };
            let (turned, turn) = (angle(from), wrap_degrees(angle(to) - angle(from)));
            let between = effects::blend(&a, &b, steps);
            if between.len() != steps as usize {
                return Err(tr("Those two shapes cannot be blended.").into());
            }
            for (k, path) in between.iter().enumerate() {
                let t = (k + 1) as f64 / f64::from(steps + 1);
                let mix = |a: [u8; 4], b: [u8; 4]| Color(a).lerp(Color(b), t).0;
                let number = |a: f32, b: f32| a + (b - a) * t as f32;
                let mut look = start.clone();
                look.fill = mix(start.fill, end.fill);
                // A missing line takes the other end's colour and grows.
                let tint = |p: &Props, other: &Props| {
                    if p.stroke_width > 0.0 {
                        p.stroke
                    } else {
                        other.stroke
                    }
                };
                look.stroke = mix(tint(&start, &end), tint(&end, &start));
                look.stroke_width = number(start.stroke_width, end.stroke_width);
                look.opacity = number(start.opacity, end.opacity);
                looks[k].insert(f, look);
                angles[k].insert(f, wrap_degrees(turned + turn * t as f32));
                shapes[k].push((f, split(path)));
            }
        }
        if looks.iter().any(HashMap::is_empty) {
            return Err(tr("Those two shapes are not in this format.").into());
        }

        self.convert_to_path(from)?;
        let below = [from, to]
            .into_iter()
            .filter_map(|id| self.layer_index(id))
            .min()
            .ok_or(tr("The layer disappeared"))?;
        let mut added = Vec::new();
        for (k, ((results, looks), angles)) in shapes.into_iter().zip(looks).zip(angles).enumerate()
        {
            let name = numbered(noop("Blend {number}"), k + 1);
            let id = self.copy_layer(from, name, below + 1 + k, format, scope)?;
            // The boxes are already where they belong, so stand the copy up
            // while storing them and turn it afterwards.
            let layer = self.layer_mut(id).ok_or(tr("The layer disappeared"))?;
            for p in layer.placements.values_mut() {
                p.rotation = 0.0;
            }
            self.apply_shapes(id, format, scope, results)?;
            let layer = self.layer_mut(id).ok_or(tr("The layer disappeared"))?;
            for (f, p) in layer.placements.iter_mut() {
                p.rotation = angles.get(f).copied().unwrap_or(0.0);
            }
            let shared = looks
                .get(&layer.home)
                .or_else(|| looks.values().next())
                .cloned()
                .unwrap_or_default();
            if scope == Scope::All {
                for value in colours(&shared) {
                    layer.shared.set(value);
                }
            }
            for (f, p) in layer.placements.iter_mut() {
                let Some(look) = looks.get(f) else {
                    continue;
                };
                for value in colours(look) {
                    let prop = value.prop();
                    p.overrides.clear(prop);
                    if layer.shared.get(prop) != value {
                        p.overrides.set(value);
                    }
                }
            }
            added.push(id);
        }
        Ok(added)
    }
}

/// The properties a blend steps through.
fn colours(look: &Props) -> [Value; 4] {
    [Prop::Fill, Prop::Stroke, Prop::StrokeWidth, Prop::Opacity].map(|prop| look.get(prop))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use vector_tools::Subpath;

    fn square(doc: &mut Document, x: f32, fill: [u8; 4]) -> LayerId {
        let feed = doc.formats[0].id;
        doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(x, 100.0, 200.0, 200.0),
            Props {
                fill,
                ..Props::default()
            },
        )
    }

    fn down(x: f64) -> Path {
        Path::new(vec![Subpath::polyline([(x, 0.0), (x, 600.0)], false)])
    }

    fn apply(doc: &mut Document, scope: Scope, command: Command) -> Result<Vec<u64>, String> {
        let format = doc.formats[0].id;
        command.apply(doc, Target { format, scope })
    }

    #[test]
    fn the_knife_splits_a_shape_in_every_format() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let id = square(&mut doc, 100.0, [255, 0, 0, 255]);
        let knife = |x| Command::Knife {
            ids: vec![id],
            blade: Box::new(down(x)),
        };
        assert!(apply(&mut doc, Scope::All, knife(900.0)).is_err());
        let added = apply(&mut doc, Scope::All, knife(150.0)).unwrap();
        assert_eq!(added.len(), 1);
        for f in [feed, story] {
            let mut widths: Vec<i32> = [id, added[0]]
                .iter()
                .map(|id| doc.layer(*id).unwrap().placements[&f].rect.w.round() as i32)
                .collect();
            widths.sort_unstable();
            if f == feed {
                assert_eq!(widths.iter().sum::<i32>(), 200);
            }
            assert!(widths[0] * 2 < widths[1]);
        }
    }

    #[test]
    fn a_cut_in_one_format_leaves_the_others_whole() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let id = square(&mut doc, 100.0, [255, 0, 0, 255]);
        let whole = doc.outline_in(id, story);
        let command = Command::Knife {
            ids: vec![id],
            blade: Box::new(down(200.0)),
        };
        let added = apply(&mut doc, Scope::Format, command).unwrap();
        let piece = doc.layer(added[0]).unwrap();
        assert!(piece.props(feed).visible);
        assert!(!piece.props(story).visible);
        assert_eq!(
            doc.outline_in(id, story).map(|p| p.anchor_count()),
            whole.map(|p| p.anchor_count())
        );
        assert_eq!(
            doc.layer(id).unwrap().placements[&feed].rect.w.round(),
            100.0
        );
    }

    #[test]
    fn the_knife_and_blend_respect_turned_shapes() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let a = square(&mut doc, 100.0, [0, 0, 0, 255]);
        let b = square(&mut doc, 700.0, [0, 0, 0, 255]);
        doc.set_rotation(b, feed, Scope::All, 90.0);
        let blend = Command::Blend {
            from: a,
            to: b,
            steps: 1,
        };
        let middle = apply(&mut doc, Scope::All, blend).unwrap()[0];
        let placement = &doc.layer(middle).unwrap().placements[&feed];
        assert_eq!(placement.rotation, 45.0);
        assert_eq!(placement.rect.x.round(), 400.0);

        // A square standing on its corner: a cut just inside its tip.
        doc.set_rotation(a, feed, Scope::All, 45.0);
        let knife = Command::Knife {
            ids: vec![a],
            blade: Box::new(down(80.0)),
        };
        let tip = apply(&mut doc, Scope::All, knife).unwrap()[0];
        let rects = [a, tip].map(|id| doc.layer(id).unwrap().placements[&feed].rect);
        let shown: Vec<Rect> = rects.iter().map(|r| r.turned_bounds(45.0)).collect();
        let left = shown.iter().map(|r| r.x).fold(f32::MAX, f32::min);
        // The pieces still cover the same ground on screen.
        assert!((left - 58.6).abs() < 2.0, "{shown:?}");
    }

    #[test]
    fn a_blend_steps_from_one_shape_and_colour_to_the_other() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let a = square(&mut doc, 0.0, [0, 0, 0, 255]);
        let b = square(&mut doc, 800.0, [200, 100, 0, 255]);
        let added = apply(
            &mut doc,
            Scope::All,
            Command::Blend {
                from: a,
                to: b,
                steps: 3,
            },
        )
        .unwrap();
        assert_eq!(added.len(), 3);
        let order: Vec<_> = doc.layers.iter().map(|l| l.id).collect();
        assert_eq!(order, vec![a, added[0], added[1], added[2], b]);
        let middle = doc.layer(added[1]).unwrap();
        assert_eq!(middle.props(feed).fill, [100, 50, 0, 255]);
        assert_eq!(middle.placements[&feed].rect.x.round(), 400.0);
    }
}
