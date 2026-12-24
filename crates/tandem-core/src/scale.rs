//! Resizing several layers as one, such as a group.
//!
//! Each format scales the layers about the same corner or side of their own
//! box, so an arrangement that differs between formats keeps its shape in each.

use crate::geom::Rect;
use crate::model::{Document, FormatId, LayerId, Scope};

impl Document {
    /// Scales `ids` by `sx` and `sy` as seen in `format`. `anchor` is the point
    /// that stays put, as fractions of the box around the layers: (0, 0) is
    /// its top left and (1, 1) its bottom right. Lettering, strokes and
    /// corners follow the smaller of the two factors.
    pub fn scale_layers(
        &mut self,
        ids: &[LayerId],
        format: FormatId,
        scope: Scope,
        anchor: (f32, f32),
        (sx, sy): (f32, f32),
    ) {
        let formats: Vec<FormatId> = self
            .formats
            .iter()
            .map(|f| f.id)
            .filter(|f| *f == format || scope == Scope::All)
            .collect();
        for at in formats {
            let bounds = self
                .layers
                .iter()
                .filter(|l| ids.contains(&l.id))
                .filter_map(|l| l.placements.get(&at))
                .map(|p| p.rect.turned_bounds(p.rotation))
                .reduce(|a, b| a.union(&b));
            let Some(bounds) = bounds else { continue };
            let (ax, ay) = (
                bounds.x + bounds.w * anchor.0,
                bounds.y + bounds.h * anchor.1,
            );
            for layer in self.layers.iter_mut().filter(|l| ids.contains(&l.id)) {
                let Some(p) = layer.placements.get_mut(&at) else {
                    continue;
                };
                // Positions arranged by hand in another format stay.
                if at != format && p.custom {
                    continue;
                }
                p.rect = Rect::new(
                    ax + (p.rect.x - ax) * sx,
                    ay + (p.rect.y - ay) * sy,
                    p.rect.w * sx,
                    p.rect.h * sy,
                );
                p.scale = (p.scale * sx.min(sy)).clamp(0.01, 100.0);
                p.custom |= scope == Scope::Format;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::LayerKind;
    use crate::props::Props;

    fn two(doc: &mut Document) -> Vec<LayerId> {
        let feed = doc.formats[0].id;
        [100.0, 300.0]
            .into_iter()
            .map(|x| {
                let at = Rect::new(x, 100.0, 100.0, 100.0);
                doc.add_layer(LayerKind::Rect, feed, at, Props::default())
            })
            .collect()
    }

    #[test]
    fn every_format_scales_about_its_own_corner() {
        let mut doc = Document::new_social();
        let ids = two(&mut doc);
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let before = doc.layer(ids[0]).unwrap().placements[&story].rect;
        doc.scale_layers(&ids, feed, Scope::All, (0.0, 0.0), (2.0, 2.0));
        let at = |doc: &Document, i: usize, f| doc.layer(ids[i]).unwrap().placements[&f].rect;
        assert_eq!(at(&doc, 0, feed), Rect::new(100.0, 100.0, 200.0, 200.0));
        assert_eq!(at(&doc, 1, feed), Rect::new(500.0, 100.0, 200.0, 200.0));
        // In the story the pair grows from where it was there.
        let after = at(&doc, 0, story);
        assert_eq!((after.x, after.y), (before.x, before.y));
        assert_eq!(after.w, before.w * 2.0);
    }

    #[test]
    fn one_format_scales_alone_and_is_then_arranged_by_hand() {
        let mut doc = Document::new_social();
        let ids = two(&mut doc);
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let before = doc.layer(ids[1]).unwrap().placements[&feed].clone();
        doc.scale_layers(&ids, story, Scope::Format, (1.0, 1.0), (0.5, 0.5));
        let layer = doc.layer(ids[1]).unwrap();
        assert_eq!(layer.placements[&feed], before);
        assert!(layer.placements[&story].custom);
    }
}
