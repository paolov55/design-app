//! Path layers: their geometry is stored in a unit box and stretched over the
//! placement rectangle of each format, so it adapts and can be overridden like
//! any other property.

use vector_tools::boolean::{self, BooleanOp};
use vector_tools::shapes::Shape;
use vector_tools::{Affine, FillRule, Path, Rect as KRect};

use crate::geom::Rect;
use crate::model::{Document, FormatId, LayerId, LayerKind};
use crate::props::{Prop, Value};

/// Smallest box side, in pixels, so that straight lines can still be resized.
const MIN_SIDE: f64 = 1.0;

/// Splits a path in format pixels into its unit-box form and its box.
pub fn split(path: &Path) -> Option<(Path, Rect)> {
    if !path.is_finite() {
        return None;
    }
    let mut b = path.bounds()?;
    if b.width() < MIN_SIDE {
        b = b.inflate((MIN_SIDE - b.width()) / 2.0, 0.0);
    }
    if b.height() < MIN_SIDE {
        b = b.inflate(0.0, (MIN_SIDE - b.height()) / 2.0);
    }
    let unit = path.transformed(
        Affine::scale_non_uniform(1.0 / b.width(), 1.0 / b.height())
            * Affine::translate((-b.x0, -b.y0)),
    );
    let rect = Rect::new(
        b.x0 as f32,
        b.y0 as f32,
        b.width() as f32,
        b.height() as f32,
    );
    Some((unit, rect))
}

/// The stored unit-box path stretched over `rect`.
pub fn place(unit: &Path, rect: Rect) -> Path {
    unit.transformed(
        Affine::translate((f64::from(rect.x), f64::from(rect.y)))
            * Affine::scale_non_uniform(f64::from(rect.w), f64::from(rect.h)),
    )
}

/// The outline of a rectangle or ellipse layer as drawn in one box.
fn shape_of(kind: LayerKind, rect: Rect, radius: f32) -> Path {
    let r = KRect::new(0.0, 0.0, f64::from(rect.w), f64::from(rect.h));
    let shape = match kind {
        LayerKind::Ellipse => Shape::ellipse(r),
        _ => Shape::rounded_rectangle(r, f64::from(radius)),
    };
    let path = shape.to_path();
    path.transformed(Affine::scale_non_uniform(
        1.0 / r.width().max(MIN_SIDE),
        1.0 / r.height().max(MIN_SIDE),
    ))
}

/// The outline of a rectangle or ellipse stretched over its box.
pub(crate) fn shape_in(kind: LayerKind, rect: Rect, radius: f32) -> Path {
    place(&shape_of(kind, rect, radius), rect)
}

/// How far two unit paths are apart, for deciding whether a format needs its
/// own outline.
fn differs(a: &Path, b: &Path) -> bool {
    let points = |p: &Path| {
        p.subpaths
            .iter()
            .flat_map(|s| &s.anchors)
            .flat_map(|a| {
                [
                    a.pos,
                    a.handle_in.unwrap_or(a.pos),
                    a.handle_out.unwrap_or(a.pos),
                ]
            })
            .collect::<Vec<_>>()
    };
    let (a, b) = (points(a), points(b));
    a.len() != b.len() || a.iter().zip(&b).any(|(p, q)| p.distance(*q) > 0.002)
}

/// One format's share of a combined shape.
struct Combined {
    format: FormatId,
    /// Unit path and box; `None` when nothing is left in this format.
    shape: Option<(Path, Rect)>,
    custom: bool,
}

impl Document {
    /// The outline a rectangle, ellipse or path layer has in a format, in its
    /// pixels.
    pub fn outline_in(&self, id: LayerId, format: FormatId) -> Option<Path> {
        let layer = self.layer(id)?;
        let p = layer.placements.get(&format)?;
        let props = layer.props(format);
        match layer.kind {
            LayerKind::Path => props.outline.map(|unit| place(&unit, p.rect)),
            LayerKind::Rect | LayerKind::Ellipse => {
                Some(shape_in(layer.kind, p.rect, props.corner_radius * p.scale))
            }
            LayerKind::Text | LayerKind::Image => None,
        }
    }

    /// The pathfinder: replaces several shapes with one path, worked out
    /// separately in every format. Like Illustrator, "subtract" keeps the look
    /// of the bottom shape and the others keep that of the top one.
    pub fn combine(&mut self, ids: &[LayerId], op: BooleanOp) -> Result<LayerId, String> {
        // Bottom to top, whatever order they were picked in.
        let inputs: Vec<LayerId> = self
            .layers
            .iter()
            .filter(|l| ids.contains(&l.id))
            .map(|l| l.id)
            .collect();
        if inputs.len() < 2 {
            return Err("Select two or more shapes to combine.".into());
        }
        for id in &inputs {
            let layer = self.layer(*id).ok_or("The layer disappeared")?;
            if layer.locked {
                return Err(format!("{} is locked.", layer.name));
            }
            if matches!(layer.kind, LayerKind::Text | LayerKind::Image) {
                return Err("Only shapes and paths can be combined.".into());
            }
        }
        let keep = match op {
            BooleanOp::Subtract => inputs[0],
            _ => inputs[inputs.len() - 1],
        };

        // Work out every format before changing anything.
        let mut results = Vec::new();
        for format in &self.formats {
            let format = format.id;
            let visible = |id: &LayerId| self.layer(*id).is_some_and(|l| l.props(format).visible);
            let base_hidden = op == BooleanOp::Subtract && !visible(&keep);
            let shown: Vec<LayerId> = inputs.iter().copied().filter(visible).collect();
            let used = if shown.is_empty() || base_hidden {
                &inputs
            } else {
                &shown
            };
            let paths: Vec<Path> = used
                .iter()
                .filter_map(|id| self.outline_in(*id, format))
                .collect();
            let result = match op {
                BooleanOp::Unite => boolean::unite(&paths),
                BooleanOp::Subtract => boolean::minus_front(&paths),
                BooleanOp::Intersect => boolean::intersect(&paths),
                BooleanOp::Exclude => boolean::exclude(&paths),
            }
            .map_err(|e| format!("Those shapes could not be combined: {e}"))?;
            let custom = inputs.iter().any(|id| {
                self.layer(*id)
                    .and_then(|l| l.placements.get(&format))
                    .is_some_and(|p| p.custom)
            });
            results.push(Combined {
                format,
                shape: split(&result).filter(|_| !shown.is_empty() && !base_hidden),
                custom,
            });
        }

        let home = self.layer(keep).ok_or("The layer disappeared")?.home;
        let shared = results
            .iter()
            .find(|r| r.format == home && r.shape.is_some())
            .or_else(|| results.iter().find(|r| r.shape.is_some()))
            .and_then(|r| r.shape.as_ref())
            .map(|(unit, _)| unit.clone())
            .ok_or("Those shapes leave nothing behind.")?;

        let layer = self.layer_mut(keep).ok_or("The layer disappeared")?;
        layer.kind = LayerKind::Path;
        layer.shared.outline = Some(shared.clone());
        layer.shared.corner_radius = 0.0;
        for result in results {
            let Some(p) = layer.placements.get_mut(&result.format) else {
                continue;
            };
            p.custom = result.custom;
            p.overrides.clear(Prop::CornerRadius);
            p.overrides.clear(Prop::Outline);
            p.overrides.clear(Prop::Visible);
            let visible = result.shape.is_some();
            if visible != layer.shared.visible {
                p.overrides.set(Value::Visible(visible));
            }
            if let Some((unit, rect)) = result.shape {
                p.rect = rect;
                if differs(&unit, &shared) {
                    p.overrides.set(Value::Outline(Some(unit)));
                }
            }
        }
        self.layers
            .retain(|l| l.id == keep || !inputs.contains(&l.id));
        Ok(keep)
    }

    /// Makes a rectangle or ellipse an editable path. Each format keeps the
    /// look it had; formats whose corners come out differently get their own
    /// outline.
    pub fn convert_to_path(&mut self, id: LayerId) -> Result<(), String> {
        let home = {
            let Some(layer) = self.layer(id) else {
                return Err(format!("There is no layer {id}."));
            };
            match layer.kind {
                LayerKind::Rect | LayerKind::Ellipse => {}
                LayerKind::Path => return Ok(()),
                _ => return Err("Only rectangles and ellipses can become paths.".into()),
            }
            layer.home
        };
        let layer = self.layer(id).ok_or("The layer disappeared")?;
        let kind = layer.kind;
        let outlines: Vec<_> = layer
            .placements
            .iter()
            .map(|(format, p)| {
                let props = layer.props(*format);
                let radius = props.corner_radius * p.scale;
                (*format, shape_of(kind, p.rect, radius))
            })
            .collect();
        let shared = outlines
            .iter()
            .find(|(f, _)| *f == home)
            .or_else(|| outlines.first())
            .map(|(_, p)| p.clone())
            .ok_or("The layer is not in any format")?;
        let layer = self.layer_mut(id).ok_or("The layer disappeared")?;
        layer.kind = LayerKind::Path;
        layer.shared.outline = Some(shared.clone());
        layer.shared.corner_radius = 0.0;
        for (format, outline) in outlines {
            if let Some(p) = layer.placements.get_mut(&format) {
                p.overrides.clear(Prop::CornerRadius);
                if differs(&outline, &shared) {
                    p.overrides.set(Value::Outline(Some(outline)));
                }
            }
        }
        Ok(())
    }
}

/// Whether the rule fills holes, for renderers.
pub fn even_odd(path: &Path) -> bool {
    path.fill_rule == FillRule::EvenOdd
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::model::{FormatId, Scope};
    use crate::props::Props;
    use vector_tools::Subpath;

    fn triangle(x: f64, y: f64, w: f64, h: f64) -> Path {
        Path::new(vec![Subpath::polyline(
            [(x, y + h), (x + w / 2.0, y), (x + w, y + h)],
            true,
        )])
    }

    fn setup() -> (Document, FormatId, FormatId, LayerId) {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let (unit, rect) = split(&triangle(100.0, 100.0, 200.0, 100.0)).unwrap();
        let id = doc.add_layer(
            LayerKind::Path,
            feed,
            rect,
            Props {
                outline: Some(unit),
                ..Props::default()
            },
        );
        (doc, feed, story, id)
    }

    fn rect(doc: &Document, id: LayerId, f: FormatId) -> Rect {
        doc.layer(id).unwrap().placements[&f].rect
    }

    fn edit(doc: &mut Document, format: FormatId, scope: Scope, command: Command) {
        command.apply(doc, Target { format, scope }).unwrap();
    }

    #[test]
    fn split_and_place_round_trip_even_for_a_flat_line() {
        let line = Path::new(vec![Subpath::polyline([(10.0, 50.0), (90.0, 50.0)], false)]);
        let (unit, rect) = split(&line).unwrap();
        assert_eq!(rect, Rect::new(10.0, 49.5, 80.0, 1.0));
        let back = place(&unit, rect);
        assert_eq!(back.subpaths[0].anchors[1].pos.y, 50.0);
        assert!(split(&Path::default()).is_none());
    }

    #[test]
    fn a_shape_edit_reaches_followers_and_hand_placed_formats() {
        let (mut doc, feed, story, id) = setup();
        edit(
            &mut doc,
            story,
            Scope::Format,
            Command::SetRect {
                id,
                rect: Rect::new(0.0, 0.0, 400.0, 200.0),
            },
        );
        // Make the feed shape twice as wide.
        let wider = Box::new(triangle(100.0, 100.0, 400.0, 100.0));
        edit(
            &mut doc,
            feed,
            Scope::All,
            Command::SetOutline { id, path: wider },
        );
        assert_eq!(rect(&doc, id, feed).w, 400.0);
        assert_eq!(rect(&doc, id, story), Rect::new(0.0, 0.0, 800.0, 200.0));
    }

    #[test]
    fn a_shape_edit_in_one_format_stays_there_and_can_be_reset() {
        let (mut doc, feed, story, id) = setup();
        let tall = Box::new(triangle(100.0, 100.0, 200.0, 300.0));
        edit(
            &mut doc,
            story,
            Scope::Format,
            Command::SetOutline { id, path: tall },
        );
        assert_eq!(rect(&doc, id, story).h, 300.0);
        assert_eq!(rect(&doc, id, feed).h, 100.0);
        assert!(doc.layer(id).unwrap().is_custom(story));
        edit(
            &mut doc,
            story,
            Scope::Format,
            Command::ResetProp {
                id,
                prop: Prop::Outline,
            },
        );
        assert_eq!(rect(&doc, id, story).h, 100.0);
        assert!(!doc.layer(id).unwrap().is_custom(story));
    }

    #[test]
    fn converting_a_rounded_rectangle_keeps_round_corners_everywhere() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let wide = doc.add_format("Wide", 1920, 1080);
        let id = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(0.0, 0.0, 1080.0, 200.0),
            Props {
                corner_radius: 40.0,
                ..Props::default()
            },
        );
        edit(&mut doc, feed, Scope::All, Command::ConvertToPath { id });
        let layer = doc.layer(id).unwrap();
        assert_eq!(layer.kind, LayerKind::Path);
        // The stretched full-bleed box has other proportions.
        assert!(layer.placements[&wide].overrides.has(Prop::Outline));
        let text = doc.add_layer(LayerKind::Text, feed, Rect::default(), Props::default());
        assert!(doc.convert_to_path(text).is_err());
    }

    fn square(doc: &mut Document, format: FormatId, x: f32, fill: [u8; 4]) -> LayerId {
        doc.add_layer(
            LayerKind::Rect,
            format,
            Rect::new(x, 100.0, 200.0, 200.0),
            Props {
                fill,
                ..Props::default()
            },
        )
    }

    #[test]
    fn combining_replaces_the_shapes_in_every_format() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let red = square(&mut doc, feed, 100.0, [255, 0, 0, 255]);
        let blue = square(&mut doc, feed, 200.0, [0, 0, 255, 255]);
        let ids = vec![blue, red];
        let op = BooleanOp::Unite;
        edit(&mut doc, feed, Scope::All, Command::Combine { ids, op });
        assert_eq!(doc.layers.len(), 1);
        let layer = doc.layer(blue).expect("the top shape's look");
        assert_eq!(layer.kind, LayerKind::Path);
        assert_eq!(layer.props(feed).fill, [0, 0, 255, 255]);
        assert_eq!(
            rect(&doc, blue, feed),
            Rect::new(100.0, 100.0, 300.0, 200.0)
        );
        assert!(layer.props(story).visible);
        assert!(doc.outline_in(blue, story).is_some());
    }

    #[test]
    fn a_format_where_nothing_is_left_hides_the_result() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let below = square(&mut doc, feed, 100.0, [255, 0, 0, 255]);
        let above = square(&mut doc, feed, 200.0, [0, 0, 255, 255]);
        // Move them apart in the story only.
        edit(
            &mut doc,
            story,
            Scope::Format,
            Command::SetRect {
                id: above,
                rect: Rect::new(700.0, 900.0, 200.0, 200.0),
            },
        );
        let ids = vec![below, above];
        let op = BooleanOp::Intersect;
        edit(&mut doc, feed, Scope::All, Command::Combine { ids, op });
        let layer = &doc.layers[0];
        assert!(layer.props(feed).visible);
        assert!(!layer.props(story).visible);
        assert_eq!(rect(&doc, layer.id, feed).w, 100.0);
    }

    #[test]
    fn combining_refuses_text_and_changes_nothing() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let shape = square(&mut doc, feed, 100.0, [255, 0, 0, 255]);
        let text = doc.add_layer(LayerKind::Text, feed, Rect::default(), Props::default());
        assert!(doc.combine(&[shape, text], BooleanOp::Unite).is_err());
        assert_eq!(doc.layers.len(), 2);
    }

    #[test]
    fn dashed_lines_leave_gaps() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let line = Path::new(vec![Subpath::polyline(
            [(100.0, 500.0), (900.0, 500.0)],
            false,
        )]);
        let (unit, rect) = split(&line).unwrap();
        let mut props = Props {
            outline: Some(unit),
            fill: [0, 0, 0, 0],
            stroke: [0, 0, 0, 255],
            stroke_width: 20.0,
            ..Props::default()
        };
        props.line.dash = 100.0;
        props.line.gap = 100.0;
        doc.add_layer(LayerKind::Path, feed, rect, props);
        let mut text = crate::text::TextEngine::bundled_only();
        let picture = crate::render::render_format(&doc, feed, &mut text, 1.0).unwrap();
        let dark = |x| picture.pixel(x, 500).unwrap().red() < 128;
        assert!(dark(150));
        assert!(!dark(250));
        assert!(dark(350));
    }

    #[test]
    fn path_layers_survive_saving() {
        let (doc, _, _, id) = setup();
        let back = crate::io::from_json(&crate::io::to_json(&doc).unwrap()).unwrap();
        assert_eq!(back.layer(id), doc.layer(id));
    }
}
