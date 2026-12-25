//! Repeat: copies of the selection laid out in a grid or around a circle.

use serde::{Deserialize, Serialize};
use tandem_i18n::{tr, trf};

use crate::geom::{Rect, turn, wrap_degrees};
use crate::model::{Document, FormatId, LayerId, Scope};
use crate::props::{Prop, Value};
use crate::render::layer_rect;
use crate::text::TextEngine;

/// The most layers one repeat may add.
pub const MAX_COPIES: u32 = 200;

/// How the copies are laid out. Lengths are design units, so each format spaces
/// them by its own size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Pattern {
    /// The selection is the top left cell; `gap` is the space between cells.
    Grid { columns: u32, rows: u32, gap: f32 },
    /// The selection is at the top of a circle of `radius`, and `count` of them,
    /// each turned to follow it, go around.
    Radial { count: u32, radius: f32 },
}

impl Pattern {
    /// How many times the selection shows afterwards, the original included.
    fn count(&self) -> Result<u32, String> {
        match *self {
            Pattern::Grid { columns, rows, gap } if gap.is_finite() => columns
                .checked_mul(rows)
                .filter(|n| columns > 0 && rows > 0 && *n > 1)
                .ok_or_else(|| tr("A grid needs at least two cells.").into()),
            Pattern::Radial { count, radius } if radius.is_finite() && radius > 0.0 => (count > 1)
                .then_some(count)
                .ok_or_else(|| tr("A circle needs at least two copies.").into()),
            _ => Err(tr("Those repeat settings are not valid.").into()),
        }
    }
}

impl Document {
    /// Repeats layers, keeping their arrangement, in every format. Returns the
    /// copies, which are ordinary layers.
    pub fn repeat(
        &mut self,
        ids: &[LayerId],
        pattern: Pattern,
        format: FormatId,
        scope: Scope,
        text: &mut TextEngine,
    ) -> Result<Vec<LayerId>, String> {
        let count = pattern.count()?;
        // Bottom to top, whatever order they were picked in.
        let sources: Vec<(usize, LayerId)> = self
            .layers
            .iter()
            .enumerate()
            .filter(|(_, l)| ids.contains(&l.id))
            .map(|(i, l)| (i, l.id))
            .collect();
        let Some(&(top, _)) = sources.last() else {
            return Err(tr("Select something to repeat.").into());
        };
        if (count - 1).saturating_mul(sources.len() as u32) > MAX_COPIES {
            return Err(trf!(
                "That is more than {max} new layers.",
                max = MAX_COPIES
            ));
        }
        let ids: Vec<LayerId> = sources.iter().map(|s| s.1).collect();
        // A layer copied without its mask is no longer clipped.
        let loose: Vec<bool> = sources
            .iter()
            .map(|&(i, _)| {
                self.clip_base(i)
                    .is_some_and(|base| !ids.contains(&self.layers[base].id))
            })
            .collect();
        let same_group = sources
            .iter()
            .all(|&(i, _)| self.layers[i].group == self.layers[top].group);

        // In each format, the box around the selection and its scale.
        let mut frames: Vec<(FormatId, Rect, f32)> = Vec::new();
        for f in &self.formats {
            let mut around: Option<(Rect, f32)> = None;
            for &(i, _) in &sources {
                let layer = &self.layers[i];
                let (Some(p), Some(r)) =
                    (layer.placements.get(&f.id), layer_rect(text, layer, f.id))
                else {
                    continue;
                };
                around = Some(match around {
                    None => (r, p.scale),
                    Some((a, scale)) => {
                        let (x, y) = (a.x.min(r.x), a.y.min(r.y));
                        let w = a.right().max(r.right()) - x;
                        let h = a.bottom().max(r.bottom()) - y;
                        (Rect::new(x, y, w, h), scale)
                    }
                });
            }
            if let Some((rect, scale)) = around {
                frames.push((f.id, rect, scale));
            }
        }

        let clip = self.copy(&ids);
        let first_new = self.layers.len();
        let mut made = Vec::new();
        for k in 1..count {
            let copies = self.paste(&clip, 0.0);
            for (&id, &loose) in copies.iter().zip(&loose) {
                let Some(index) = self.layer_index(id) else {
                    continue;
                };
                // Where each format's copy goes, worked out before moving it.
                let moves: Vec<(FormatId, f32, f32, f32)> = frames
                    .iter()
                    .filter_map(|&(f, around, scale)| match pattern {
                        Pattern::Grid { columns, gap, .. } => {
                            let dx = (k % columns) as f32 * (around.w + gap * scale);
                            let dy = (k / columns) as f32 * (around.h + gap * scale);
                            Some((f, dx, dy, 0.0))
                        }
                        Pattern::Radial { radius, .. } => {
                            let degrees = 360.0 * k as f32 / count as f32;
                            let (x, y) = around.center();
                            let hub = (x, y + radius * scale);
                            let at = layer_rect(text, &self.layers[index], f)?.center();
                            let to = turn(at, hub, degrees);
                            Some((f, to.0 - at.0, to.1 - at.1, degrees))
                        }
                    })
                    .collect();
                let layer = &mut self.layers[index];
                layer.locked = false;
                layer.clipped &= !loose;
                for (f, dx, dy, degrees) in moves {
                    if let Some(p) = layer.placements.get_mut(&f) {
                        p.rect = p.rect.translated(dx, dy);
                        p.rotation = wrap_degrees(p.rotation + degrees);
                    }
                }
                // In "This format" the copies show only there.
                if scope == Scope::Format {
                    let shown = layer.props(format).visible;
                    layer.shared.visible = false;
                    for (f, p) in layer.placements.iter_mut() {
                        p.overrides.clear(Prop::Visible);
                        if *f == format && shown {
                            p.overrides.set(Value::Visible(true));
                        }
                    }
                }
                made.push(id);
            }
        }

        // Keep the copies just above what they copy, not above everything.
        if same_group {
            let mut at = top + 1;
            while at < first_new && self.layers[at].clipped {
                at += 1;
            }
            let copies: Vec<_> = self.layers.drain(first_new..).collect();
            self.layers.splice(at..at, copies);
        }
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::LayerKind;
    use crate::props::Props;

    fn setup() -> (Document, FormatId, FormatId, LayerId, LayerId) {
        let mut doc = Document::default();
        let feed = doc.add_format("Feed", 1080, 1350);
        let story = doc.add_format("Story", 1080, 1920);
        let dot = doc.add_layer(
            LayerKind::Ellipse,
            feed,
            Rect::new(100.0, 100.0, 50.0, 50.0),
            Props::default(),
        );
        let above = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Props::default(),
        );
        (doc, feed, story, dot, above)
    }

    fn rect(doc: &Document, id: LayerId, f: FormatId) -> Rect {
        doc.layer(id).unwrap().placements[&f].rect
    }

    #[test]
    fn a_grid_is_spaced_by_each_formats_own_size() {
        let (mut doc, feed, story, dot, above) = setup();
        let grid = Pattern::Grid {
            columns: 3,
            rows: 2,
            gap: 10.0,
        };
        let mut text = TextEngine::bundled_only();
        let made = doc
            .repeat(&[dot], grid, feed, Scope::All, &mut text)
            .unwrap();
        assert_eq!(made.len(), 5);
        for f in [feed, story] {
            let first = rect(&doc, dot, f);
            let scale = doc.layer(dot).unwrap().placements[&f].scale;
            let last = rect(&doc, made[4], f);
            let step = first.w + 10.0 * scale;
            assert!((last.x - first.x - 2.0 * step).abs() < 0.01);
            assert!((last.y - first.y - (first.h + 10.0 * scale)).abs() < 0.01);
        }
        // Copies sit with their source, under what was above it.
        assert_eq!(doc.layers.last().unwrap().id, above);
    }

    #[test]
    fn a_circle_turns_each_copy_and_one_format_keeps_its_copies() {
        let (mut doc, feed, story, dot, _) = setup();
        let ring = Pattern::Radial {
            count: 4,
            radius: 100.0,
        };
        let mut text = TextEngine::bundled_only();
        let made = doc
            .repeat(&[dot], ring, feed, Scope::Format, &mut text)
            .unwrap();
        // Half way round is straight below, two radii down, upside down.
        let (top, bottom) = (rect(&doc, dot, feed), rect(&doc, made[1], feed));
        assert!((bottom.x - top.x).abs() < 0.01);
        assert!((bottom.y - top.y - 200.0).abs() < 0.01);
        assert_eq!(
            doc.layer(made[1]).unwrap().placements[&feed].rotation,
            180.0
        );
        let copy = doc.layer(made[0]).unwrap();
        assert!(copy.props(feed).visible && !copy.props(story).visible);
    }

    #[test]
    fn silly_amounts_are_refused() {
        let (mut doc, feed, _, dot, _) = setup();
        let mut text = TextEngine::bundled_only();
        for pattern in [
            Pattern::Grid {
                columns: 1,
                rows: 1,
                gap: 0.0,
            },
            Pattern::Grid {
                columns: 100_000,
                rows: 100_000,
                gap: 0.0,
            },
            Pattern::Radial {
                count: 1000,
                radius: 10.0,
            },
        ] {
            assert!(
                doc.repeat(&[dot], pattern, feed, Scope::All, &mut text)
                    .is_err()
            );
        }
        assert_eq!(doc.layers.len(), 2);
    }
}
