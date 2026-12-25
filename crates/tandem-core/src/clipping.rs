//! Clipping masks, as in Photoshop: a run of clipped layers shows only where
//! the first unclipped layer below the run has pixels.

use crate::model::{Document, LayerId, LayerKind};
use tandem_i18n::tr;

impl Document {
    /// Whether the layer at `upper` can be clipped to the one at `base`. The
    /// one place to add conditions such as "in the same group".
    fn can_clip(&self, base: usize, upper: usize) -> bool {
        let (base, upper) = (&self.layers[base], &self.layers[upper]);
        // An adjustment layer has no pixels to mask by.
        upper.clipped && upper.group == base.group && base.kind != LayerKind::Adjustment
    }

    /// How many layers above `index` are clipped to it. Zero for a layer that
    /// is itself clipped to something below.
    pub fn clipped_above(&self, index: usize) -> usize {
        if self.clip_base(index).is_some() {
            return 0;
        }
        (index + 1..self.layers.len())
            .take_while(|upper| self.can_clip(index, *upper))
            .count()
    }

    /// The index of the layer that masks the one at `index`, if any. A clipped
    /// layer with nothing to clip to draws as usual.
    pub fn clip_base(&self, index: usize) -> Option<usize> {
        if !self.layers.get(index)?.clipped {
            return None;
        }
        let base = (0..index).rev().find(|i| !self.layers[*i].clipped)?;
        (base + 1..=index)
            .all(|upper| self.can_clip(base, upper))
            .then_some(base)
    }

    /// Releases whatever is clipped to any of `ids`.
    pub(crate) fn release_masked_by(&mut self, ids: &[LayerId]) {
        let orphans: Vec<usize> = ids
            .iter()
            .filter_map(|id| self.layer_index(*id))
            .flat_map(|base| base + 1..=base + self.clipped_above(base))
            .collect();
        for index in orphans {
            self.layers[index].clipped = false;
        }
    }

    /// Clips or releases layers. Clipping several makes the top one the mask:
    /// it moves under the others, which are stacked right above it. Releasing
    /// a mask releases everything it clips.
    pub fn set_clipped(&mut self, ids: &[LayerId], clipped: bool) -> Result<(), String> {
        let mut picked: Vec<usize> = ids.iter().filter_map(|id| self.layer_index(*id)).collect();
        picked.sort_unstable();
        picked.dedup();
        let Some(&top) = picked.last() else {
            return Err(tr("Select a layer first.").into());
        };
        if !clipped {
            let mut release = picked.clone();
            for index in picked {
                release.extend(index + 1..=index + self.clipped_above(index));
            }
            for index in release {
                self.layers[index].clipped = false;
            }
            return Ok(());
        }
        if picked.len() == 1 {
            if top == 0 {
                return Err(tr("There is no layer below to clip to.").into());
            }
            self.layers[top].clipped = true;
            return Ok(());
        }
        let at = picked[0];
        let mut moved: Vec<_> = picked
            .iter()
            .rev()
            .map(|i| self.layers.remove(*i))
            .collect();
        // Top first: that one is the mask, the rest keep their order.
        let mut mask = moved.remove(0);
        mask.clipped = false;
        moved.reverse();
        for layer in &mut moved {
            layer.clipped = true;
        }
        moved.insert(0, mask);
        for (offset, layer) in moved.into_iter().enumerate() {
            self.layers.insert(at + offset, layer);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::command::{Command, Target};
    use crate::geom::Rect;
    use crate::model::{Document, LayerId, LayerKind, Scope};
    use crate::props::{Props, Value};
    use crate::text::TextEngine;

    fn add(doc: &mut Document, kind: LayerKind, x: f32, fill: [u8; 4]) -> LayerId {
        let feed = doc.formats[0].id;
        doc.add_layer(
            kind,
            feed,
            Rect::new(x, 100.0, 200.0, 200.0),
            Props {
                fill,
                ..Props::default()
            },
        )
    }

    fn pixel(doc: &Document, x: u32, y: u32) -> [u8; 3] {
        let mut text = TextEngine::bundled_only();
        let feed = doc.formats[0].id;
        let picture = crate::render::render_format(doc, feed, &mut text, 1.0).unwrap();
        let p = picture.pixel(x, y).unwrap();
        [p.red(), p.green(), p.blue()]
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    #[test]
    fn clipped_layers_show_only_inside_the_mask() {
        let mut doc = Document::new_social();
        // A circle, and a square that hangs over its right side.
        let circle = add(&mut doc, LayerKind::Ellipse, 100.0, RED);
        let square = add(&mut doc, LayerKind::Rect, 200.0, BLUE);
        assert_eq!(pixel(&doc, 350, 200), [0, 0, 255]);
        doc.set_clipped(&[square], true).unwrap();
        assert_eq!(pixel(&doc, 250, 200), [0, 0, 255]);
        assert_eq!(pixel(&doc, 150, 200), [255, 0, 0]);
        assert_eq!(pixel(&doc, 350, 200), [255, 255, 255]);

        // A hidden mask hides what it clips.
        let feed = doc.formats[0].id;
        doc.set_prop(circle, feed, Scope::All, Value::Visible(false));
        assert_eq!(pixel(&doc, 250, 200), [255, 255, 255]);

        doc.set_clipped(&[circle], false).unwrap();
        assert!(!doc.layer(square).unwrap().clipped);
    }

    #[test]
    fn removing_the_mask_releases_what_it_clipped() {
        let mut doc = Document::new_social();
        let under = add(&mut doc, LayerKind::Rect, 600.0, RED);
        let mask = add(&mut doc, LayerKind::Ellipse, 100.0, RED);
        let photo = add(&mut doc, LayerKind::Rect, 200.0, BLUE);
        doc.set_clipped(&[photo], true).unwrap();
        doc.remove_layers(&[mask]);
        assert!(!doc.layer(photo).unwrap().clipped);
        assert!(!doc.layer(under).unwrap().clipped);
    }

    #[test]
    fn several_selected_layers_clip_to_the_top_one() {
        let mut doc = Document::new_social();
        let photo = add(&mut doc, LayerKind::Rect, 0.0, BLUE);
        let other = add(&mut doc, LayerKind::Rect, 600.0, RED);
        let shape = add(&mut doc, LayerKind::Ellipse, 100.0, RED);
        let feed = doc.formats[0].id;
        let command = Command::SetClipped {
            ids: vec![photo, shape],
            clipped: true,
        };
        let target = Target {
            format: feed,
            scope: Scope::Format,
        };
        command.apply(&mut doc, target).unwrap();
        let order: Vec<_> = doc.layers.iter().map(|l| (l.id, l.clipped)).collect();
        assert_eq!(order, vec![(shape, false), (photo, true), (other, false)]);
        assert_eq!(doc.clip_base(1), Some(0));
        assert_eq!(doc.clipped_above(0), 1);

        let back = crate::io::from_json(&crate::io::to_json(&doc).unwrap()).unwrap();
        assert!(back.layer(photo).unwrap().clipped);
        assert!(doc.set_clipped(&[shape], true).is_err());
    }
}
