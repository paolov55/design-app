//! Text as geometry: running along a path, and turned into paths.
//!
//! A text path is stored on the text layer in its box's units, so it adapts to
//! every format and can differ per format like any property.

use tandem_i18n::{tr, trf};
use tiny_skia::{Path as SkPath, PathBuilder, PathSegment, Transform};
use vector_tools::kurbo::BezPath;
use vector_tools::stroke::{Align as StrokeAlign, Join};
use vector_tools::text_path::{TextAlign as RunAlign, TextPathOptions, distance_at, layout};
use vector_tools::{Path, Point, Subpath};

use crate::geom::Rect;
use crate::model::{Document, FormatId, Layer, LayerId, LayerKind};
use crate::outline::{differs, place, split};
use crate::props::{FillStyle, LineStyle, OnPath, Prop, Props, Rgba, TextAlign, Value, WarpStyle};
use crate::render::layer_rect;
use crate::text::{ColourLetter, TextEngine};

/// The outlines of the text laid along its path, in format pixels.
pub fn glyphs_on_path(
    text: &mut TextEngine,
    props: &Props,
    size: f32,
    rect: Rect,
) -> Option<SkPath> {
    let mut whole = PathBuilder::new();
    for (_, path) in coloured_on_path(text, props, size, rect) {
        whole.push_path(&path);
    }
    whole.finish()
}

/// The picture letters of text on a path, in format pixels, which
/// `coloured_on_path` leaves out.
pub fn colour_letters_on_path(
    text: &mut TextEngine,
    props: &Props,
    size: f32,
    rect: Rect,
    zoom: f32,
) -> Vec<ColourLetter> {
    if !text.may_have_pictures(props) {
        return Vec::new();
    }
    let advances: Vec<f64> = (text.coloured_glyphs(props, size).iter())
        .map(|g| f64::from(g.0))
        .collect();
    let mut letters = text.glyph_pictures(props, size, zoom);
    (placements(props, rect, &advances).into_iter())
        .filter_map(|(index, along)| {
            let mut letter = letters.get_mut(index)?.take()?;
            letter.place = letter.place.post_concat(along);
            Some(letter)
        })
        .collect()
}

/// Where each glyph of text on a path goes: its number and what takes it from
/// the left end of its baseline to there.
fn placements(props: &Props, rect: Rect, advances: &[f64]) -> Vec<(usize, Transform)> {
    let placed = place(&props.on_path.path, rect);
    let Some(line) = placed.subpaths.first() else {
        return Vec::new();
    };

    let flip = props.on_path.flip;
    let length = Path::new(vec![line.clone()]).length();
    let align = match props.align {
        TextAlign::Left => (RunAlign::Start, 0.0),
        TextAlign::Center => (RunAlign::Center, 0.5),
        TextAlign::Right => (RunAlign::End, 1.0),
    };
    let mut start = f64::from(props.on_path.offset) * length;
    if line.closed {
        // Around a shape, the text is placed from the top, or from the bottom
        // when flipped, so that it reads upright.
        start += top_of(line, flip) - length * align.1;
    }
    let options = TextPathOptions {
        start,
        align: align.0,
        flip,
        ..TextPathOptions::default()
    };

    (layout(line, advances, options).into_iter())
        .map(|glyph| {
            let [a, b, c, d, e, f] = glyph.transform.as_coeffs().map(|v| v as f32);
            (glyph.index, Transform::from_row(a, b, c, d, e, f))
        })
        .collect()
}

/// `glyphs_on_path` cut by colour, as `TextEngine::coloured_paths` cuts text in
/// a box.
pub fn coloured_on_path(
    text: &mut TextEngine,
    props: &Props,
    size: f32,
    rect: Rect,
) -> Vec<(Option<Rgba>, SkPath)> {
    let glyphs = text.coloured_glyphs(props, size);
    let advances: Vec<f64> = glyphs.iter().map(|g| f64::from(g.0)).collect();
    let mut groups: Vec<(Option<Rgba>, PathBuilder)> = Vec::new();
    for (index, along) in placements(props, rect, &advances) {
        let Some((_, Some(outline), colour)) = glyphs.get(index) else {
            continue;
        };
        let Some(moved) = outline.clone().transform(along) else {
            continue;
        };
        let i = groups
            .iter()
            .position(|g| g.0 == *colour)
            .unwrap_or_else(|| {
                groups.push((*colour, PathBuilder::new()));
                groups.len() - 1
            });
        groups[i].1.push_path(&moved);
    }
    groups
        .into_iter()
        .filter_map(|(colour, path)| Some((colour, path.finish()?)))
        .collect()
}

/// How far along the line, in the direction the text runs, its highest point is
/// (its lowest when flipped).
fn top_of(line: &Subpath, flip: bool) -> f64 {
    let mut run = line.clone();
    if flip {
        run.reverse();
    }
    let Some(bounds) = Path::new(vec![run.clone()]).bounds() else {
        return 0.0;
    };
    let y = if flip { bounds.y1 } else { bounds.y0 };
    distance_at(&run, Point::new(bounds.center().x, y))
}

/// In one format: its letters as a shape and box, and the box the layer was
/// turning about.
type Outlined = (FormatId, Option<(Path, Rect)>, Rect);

/// The letters of a text layer in one format, cut by colour: in format pixels
/// on a path, otherwise from the corner of the box.
fn text_groups(
    text: &mut TextEngine,
    layer: &Layer,
    format: FormatId,
) -> Vec<(Option<Rgba>, SkPath)> {
    let Some(p) = layer.placements.get(&format) else {
        return Vec::new();
    };
    let props = layer.props(format);
    let size = props.font_size * p.scale;
    if props.is_on_path() {
        coloured_on_path(text, &props, size, p.rect)
    } else {
        text.coloured_paths(&props, size, p.rect.w)
    }
}

/// A drawn path as an editable one.
pub(crate) fn editable(path: &SkPath) -> Path {
    let at = |p: tiny_skia::Point| Point::new(f64::from(p.x), f64::from(p.y));
    let mut bez = BezPath::new();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => bez.move_to(at(p)),
            PathSegment::LineTo(p) => bez.line_to(at(p)),
            PathSegment::QuadTo(c, p) => bez.quad_to(at(c), at(p)),
            PathSegment::CubicTo(a, b, p) => bez.curve_to(at(a), at(b), at(p)),
            PathSegment::Close => bez.close_path(),
        }
    }
    Path::from_bez(&bez)
}

impl Document {
    /// The letters of a text layer as they lie in one format, before any turn.
    pub fn lettering(&self, id: LayerId, format: FormatId, text: &mut TextEngine) -> Option<Path> {
        let layer = self.layer(id)?;
        let p = layer.placements.get(&format)?;
        let props = layer.props(format);
        let size = props.font_size * p.scale;
        let drawn = if props.is_on_path() {
            glyphs_on_path(text, &props, size, p.rect)
        } else {
            let lines = text.seated(&props, size, p.rect);
            let place = Transform::from_translate(lines.x, lines.y);
            text.path(&props, size, p.rect.w)
                .and_then(|glyphs| glyphs.transform(place))
        };
        drawn.map(|d| editable(&d))
    }

    /// "Create outlines": turns a text layer into a path layer that looks the
    /// same in every format. The words can no longer be edited.
    pub fn create_outlines(&mut self, id: LayerId, text: &mut TextEngine) -> Result<(), String> {
        let layer = self.layer(id).ok_or(tr("The layer disappeared"))?;
        if layer.kind != LayerKind::Text {
            return Err(tr("Only text can be outlined.").into());
        }
        if layer.locked {
            return Err(trf!("{name} is locked.", name = layer.name));
        }
        let looks: Vec<Props> = layer.placements.keys().map(|&f| layer.props(f)).collect();
        // Outlining would leave the emoji out of the design without a word.
        if looks.iter().any(|props| text.has_pictures(props)) {
            return Err(tr("Emoji have no outlines. Remove them to outline this text.").into());
        }
        let mut colours: Vec<Rgba> = Vec::new();
        for colour in looks.iter().flat_map(|p| &p.runs).filter_map(|r| r.fill) {
            if !colours.contains(&colour) {
                colours.push(colour);
            }
        }
        if colours.is_empty() {
            return self.outline_letters(id, text, None);
        }
        // A shape has one colour, so words with their own get their own shape.
        let plain_letters = layer.placements.keys().any(|&format| {
            let groups = text_groups(text, layer, format);
            groups.iter().any(|g| g.0.is_none())
        });
        let mut made = Vec::new();
        for colour in colours {
            let copy = self.duplicate_layers(&[id], 0.0);
            let Some(&copy) = copy.first() else {
                continue;
            };
            // A colour no letter shows, such as on a space, makes no shape.
            if self
                .outline_letters(copy, text, Some(Some(colour)))
                .is_err()
            {
                self.remove_layers(&[copy]);
                continue;
            }
            if let Some(layer) = self.layer_mut(copy) {
                layer.shared.fill = colour;
                layer.shared.fill_style = FillStyle::Solid;
                for p in layer.placements.values_mut() {
                    p.overrides.clear(Prop::Fill);
                    p.overrides.clear(Prop::FillStyle);
                }
            }
            made.push(copy);
        }
        if plain_letters {
            self.outline_letters(id, text, Some(None))?;
            made.push(id);
        } else {
            self.remove_layers(&[id]);
        }
        if made.len() > 1 {
            self.group_layers(&made)?;
        }
        Ok(())
    }

    /// Turns the letters of a text layer into its shape: all of them, or only
    /// those of one colour (`Some(None)` for those that follow the layer).
    fn outline_letters(
        &mut self,
        id: LayerId,
        text: &mut TextEngine,
        only: Option<Option<Rgba>>,
    ) -> Result<(), String> {
        let layer = self.layer(id).ok_or(tr("The layer disappeared"))?;
        let home = layer.home;
        let letters: Vec<Outlined> = layer
            .placements
            .iter()
            .filter_map(|(&format, p)| {
                let props = layer.props(format);
                let size = props.font_size * p.scale;
                let drawn = match only {
                    Some(colour) => {
                        let mut wanted = PathBuilder::new();
                        for (_, path) in text_groups(text, layer, format)
                            .into_iter()
                            .filter(|g| g.0 == colour)
                        {
                            wanted.push_path(&path);
                        }
                        wanted.finish()
                    }
                    None if props.is_on_path() => glyphs_on_path(text, &props, size, p.rect),
                    None => text.path(&props, size, p.rect.w),
                };
                let drawn = if props.is_on_path() {
                    drawn
                } else {
                    let lines = text.seated(&props, size, p.rect);
                    let place = Transform::from_translate(lines.x, lines.y);
                    drawn.and_then(|glyphs| glyphs.transform(place))
                };
                let shape = drawn.and_then(|d| split(&editable(&d)));
                Some((format, shape, layer_rect(text, layer, format)?))
            })
            .collect();
        let shared = letters
            .iter()
            .filter(|l| l.0 == home)
            .chain(&letters)
            .find_map(|l| l.1.as_ref())
            .map(|(unit, _)| unit.clone())
            .ok_or(tr("There is no text to outline."))?;

        let layer = self.layer_mut(id).ok_or(tr("The layer disappeared"))?;
        layer.kind = LayerKind::Path;
        layer.shared.outline = Some(shared.clone());
        layer.shared.on_path = OnPath::default();
        layer.shared.warp = WarpStyle::default();
        layer.shared.runs.clear();
        // A line around text shows only outside the letters.
        layer.shared.line = LineStyle {
            join: Join::Round,
            align: StrokeAlign::Outside,
            ..LineStyle::default()
        };
        for (format, shape, before) in letters {
            let Some(p) = layer.placements.get_mut(&format) else {
                continue;
            };
            for prop in [
                Prop::Outline,
                Prop::OnPath,
                Prop::Warp,
                Prop::Line,
                Prop::Runs,
            ] {
                p.overrides.clear(prop);
            }
            match shape {
                Some((unit, rect)) => {
                    p.rect = rect.pinned(&before, p.rotation);
                    if differs(&unit, &shared) {
                        p.overrides.set(Value::Outline(Some(unit)));
                    }
                }
                None => p.overrides.set(Value::Visible(false)),
            }
        }
        Ok(())
    }

    /// Moves the shape of `path` onto the text layer `text`, in every format,
    /// and removes the shape's own layer.
    pub fn text_on_path(&mut self, text: LayerId, path: LayerId) -> Result<(), String> {
        let layer = self.layer(text).ok_or(tr("The layer disappeared"))?;
        if layer.kind != LayerKind::Text {
            return Err(tr("Pick a text layer and a shape or path.").into());
        }
        let shape = self.layer(path).ok_or(tr("The layer disappeared"))?;
        if matches!(shape.kind, LayerKind::Text | LayerKind::Image) {
            return Err(tr("Text can only follow a shape or path.").into());
        }
        if layer.locked || shape.locked {
            return Err(tr("Unlock both layers first.").into());
        }
        let home = shape.home;
        let lines: Vec<_> = self
            .formats
            .iter()
            .filter_map(|f| {
                let line = split(&self.outline_in(path, f.id)?)?;
                let turned = shape.placements.get(&f.id)?.rotation;
                Some((f.id, line, turned))
            })
            .collect();
        let shared = lines
            .iter()
            .find(|l| l.0 == home)
            .or_else(|| lines.first())
            .map(|l| l.1.0.clone())
            .ok_or(tr("That path is empty."))?;

        self.remove_layers(&[path]);
        let layer = self.layer_mut(text).ok_or(tr("The layer disappeared"))?;
        layer.shared.on_path = OnPath {
            path: shared.clone(),
            ..OnPath::default()
        };
        for (format, (unit, rect), turned) in lines {
            let Some(p) = layer.placements.get_mut(&format) else {
                continue;
            };
            p.rect = rect;
            p.rotation = turned;
            p.overrides.clear(Prop::OnPath);
            // Rounding alone must not count as a change.
            if differs(&unit, &shared) {
                p.overrides.set(Value::OnPath(OnPath {
                    path: unit,
                    ..OnPath::default()
                }));
            }
        }
        Ok(())
    }

    pub fn release_text_path(&mut self, id: LayerId) {
        if let Some(layer) = self.layer_mut(id) {
            layer.shared.on_path = OnPath::default();
            for p in layer.placements.values_mut() {
                p.overrides.clear(Prop::OnPath);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::model::Scope;
    use crate::outline;

    fn setup() -> (Document, LayerId, LayerId) {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let circle = doc.add_layer(
            LayerKind::Ellipse,
            feed,
            Rect::new(240.0, 300.0, 600.0, 600.0),
            Props::default(),
        );
        let words = doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(0.0, 0.0, 500.0, 80.0),
            Props {
                text: "ROUND AND ROUND".into(),
                fill: [0, 0, 0, 255],
                font_size: 60.0,
                align: TextAlign::Center,
                ..Props::default()
            },
        );
        (doc, words, circle)
    }

    /// The box around the dark pixels of the feed.
    fn ink(doc: &Document) -> (u32, u32, u32, u32) {
        let mut text = TextEngine::bundled_only();
        let feed = doc.formats[0].id;
        let picture = crate::render::render_format(doc, feed, &mut text, 1.0).unwrap();
        let mut found = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..picture.height() {
            for x in 0..picture.width() {
                if picture.pixel(x, y).unwrap().red() < 100 {
                    found = (
                        found.0.min(x),
                        found.1.min(y),
                        found.2.max(x),
                        found.3.max(y),
                    );
                }
            }
        }
        found
    }

    #[test]
    fn the_path_under_words_can_be_reshaped_and_they_stay_on_it() {
        let (mut doc, words, circle) = setup();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        doc.text_on_path(words, circle).unwrap();
        let rect = |doc: &Document, f| doc.layer(words).unwrap().placements[&f].rect;
        let before = (rect(&doc, feed), rect(&doc, story));
        let path = outline::place(
            &doc.layer(words).unwrap().props(feed).on_path.path,
            before.0,
        );
        let mut wider = path.transformed(vector_tools::kurbo::Affine::translate((50.0, 0.0)));
        wider.subpaths[0].anchors.pop();
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        Command::SetOutline {
            id: words,
            path: Box::new(wider.clone()),
        }
        .apply(&mut doc, target)
        .unwrap();
        let layer = doc.layer(words).unwrap();
        assert_eq!(layer.kind, LayerKind::Text);
        let stored = outline::place(&layer.props(feed).on_path.path, rect(&doc, feed));
        assert_eq!(
            stored.subpaths[0].anchors.len(),
            wider.subpaths[0].anchors.len()
        );
        assert_ne!(rect(&doc, feed), before.0);
        assert_ne!(rect(&doc, story), before.1);
    }

    #[test]
    fn text_sits_on_top_of_a_circle_and_takes_its_place() {
        let (mut doc, words, circle) = setup();
        let feed = doc.formats[0].id;
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        let command = Command::TextOnPath {
            text: words,
            path: circle,
        };
        command.apply(&mut doc, target).unwrap();
        assert_eq!(doc.layers.len(), 1);
        let story = doc.formats[1].id;
        assert!(!doc.layer(words).unwrap().is_custom(story));
        assert_eq!(
            doc.layer(words).unwrap().placements[&feed].rect,
            Rect::new(240.0, 300.0, 600.0, 600.0)
        );
        let (left, top, right, bottom) = ink(&doc);
        // Centred over the top of the circle, above its upper half.
        assert!(top < 300 && bottom < 600, "{top} {bottom}");
        assert!(
            (i64::from(left + right) / 2 - 540).abs() < 15,
            "{left} {right}"
        );

        let back = crate::io::from_json(&crate::io::to_json(&doc).unwrap()).unwrap();
        assert_eq!(back.layer(words), doc.layer(words));

        doc.release_text_path(words);
        assert!(!doc.layer(words).unwrap().props(feed).is_on_path());
    }

    #[test]
    fn flipped_text_reads_along_the_bottom() {
        let (mut doc, words, circle) = setup();
        doc.text_on_path(words, circle).unwrap();
        let feed = doc.formats[0].id;
        let mut on_path = doc.layer(words).unwrap().props(feed).on_path;
        on_path.flip = true;
        doc.set_prop(words, feed, Scope::All, Value::OnPath(on_path));
        let (_, top, _, bottom) = ink(&doc);
        assert!(top > 750 && bottom > 850, "{top} {bottom}");
    }

    #[test]
    fn outlined_text_looks_the_same_and_is_a_path() {
        for (turn, on_circle, bend) in [
            (0.0, false, 0.0),
            (30.0, false, 0.0),
            (0.0, true, 0.0),
            (30.0, false, 0.6),
        ] {
            let (mut doc, words, circle) = setup();
            let feed = doc.formats[0].id;
            if on_circle {
                doc.text_on_path(words, circle).unwrap();
            } else {
                doc.remove_layers(&[circle]);
                doc.set_rotation(words, feed, Scope::All, turn);
            }
            if bend != 0.0 {
                let warp = Value::Warp(WarpStyle {
                    bend,
                    ..WarpStyle::default()
                });
                doc.layer_mut(words).unwrap().shared.set(warp);
            }
            let before = ink(&doc);
            let target = Target {
                format: feed,
                scope: Scope::All,
            };
            Command::ConvertToPath { id: words }
                .apply(&mut doc, target)
                .unwrap();
            let layer = doc.layer(words).unwrap();
            assert_eq!(layer.kind, LayerKind::Path);
            assert!(!layer.props(feed).is_on_path() && !layer.props(feed).is_warped());
            let after = ink(&doc);
            for (a, b) in [
                (before.0, after.0),
                (before.1, after.1),
                (before.2, after.2),
                (before.3, after.3),
            ] {
                assert!(a.abs_diff(b) <= 2, "{turn} {before:?} {after:?}");
            }
        }
    }

    #[test]
    fn outlined_text_keeps_its_lines_filled() {
        let (mut doc, words, circle) = setup();
        let feed = doc.formats[0].id;
        doc.remove_layers(&[circle]);
        doc.layer_mut(words).unwrap().shared.underline = true;
        doc.layer_mut(words).unwrap().shared.strikethrough = true;
        let dark = |doc: &Document| {
            let mut text = TextEngine::bundled_only();
            let picture = crate::render::render_format(doc, feed, &mut text, 1.0).unwrap();
            picture.pixels().iter().filter(|p| p.red() < 100).count()
        };
        let before = dark(&doc);
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        Command::ConvertToPath { id: words }
            .apply(&mut doc, target)
            .unwrap();
        let after = dark(&doc);
        assert!(before.abs_diff(after) < before / 50, "{before} {after}");
    }

    #[test]
    fn letter_spacing_widens_straight_and_curved_text() {
        for on_circle in [false, true] {
            let (mut doc, words, circle) = setup();
            if on_circle {
                doc.text_on_path(words, circle).unwrap();
            } else {
                doc.remove_layers(&[circle]);
            }
            let feed = doc.formats[0].id;
            // Wide enough that the spaced line does not wrap.
            doc.set_rect(
                words,
                feed,
                Scope::All,
                Rect::new(0.0, 300.0, 1080.0, 600.0),
            );
            let (left, _, right, _) = ink(&doc);
            doc.set_prop(words, feed, Scope::All, Value::Tracking(100.0));
            let (wide_left, _, wide_right, _) = ink(&doc);
            assert!(
                wide_right - wide_left > right - left + 40,
                "{on_circle}: {left}..{right} {wide_left}..{wide_right}"
            );
        }
    }

    #[test]
    fn only_text_can_follow_a_path() {
        let (mut doc, words, circle) = setup();
        assert!(doc.text_on_path(circle, words).is_err());
        assert_eq!(doc.layers.len(), 2);
    }

    #[test]
    fn the_text_turns_with_the_shape_it_takes_over() {
        let (mut doc, words, circle) = setup();
        let feed = doc.formats[0].id;
        doc.set_rotation(circle, feed, Scope::All, 90.0);
        doc.text_on_path(words, circle).unwrap();
        assert_eq!(doc.layer(words).unwrap().placements[&feed].rotation, 90.0);
        let (left, _, right, _) = ink(&doc);
        // What ran over the top now runs down the right side.
        assert!(left > 540 && right > 840, "{left} {right}");
    }
}
