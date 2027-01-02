//! Carousels: a format several slides wide, each slide `SLIDE_WIDTH` across.
//! The format's size says how many slides it holds, so a picture or shape can
//! run from one slide into the next and nothing extra is stored in the file.
//!
//! Slides are added, copied, moved and removed by shifting layers sideways. A
//! layer belongs to the slide that holds most of it; one that runs across
//! slides stays where it is.

use std::collections::{BTreeMap, BTreeSet};

use crate::geom::Rect;
use crate::groups::GroupId;
use crate::model::{Document, Format, FormatId, Layer, LayerId, LayerKind, Scope};
use tandem_i18n::{tr, trf};

/// The width of one slide, in pixels.
pub const SLIDE_WIDTH: u32 = 1080;

/// As many slides as fit in the widest format.
pub const MAX_SLIDES: u32 = 16_000 / SLIDE_WIDTH;

/// Taller than a story, a wide format is a banner or a print, not a carousel.
const TALLEST: u32 = 1920;

/// How much of a layer a slide has to hold for the layer to move with it.
const MOSTLY: f32 = 0.75;

const WIDE: f32 = SLIDE_WIDTH as f32;

/// How many slides a format of this size holds: one for any but a carousel.
pub fn slides_in(width: u32, height: u32) -> u32 {
    if width.is_multiple_of(SLIDE_WIDTH) && height <= TALLEST {
        (width / SLIDE_WIDTH).max(1)
    } else {
        1
    }
}

impl Format {
    /// Whether the format is one or more slides wide.
    pub fn can_hold_slides(&self) -> bool {
        self.width > 0 && self.width.is_multiple_of(SLIDE_WIDTH) && self.height <= TALLEST
    }

    /// How many slides the format holds: one for any other format.
    pub fn slides(&self) -> u32 {
        slides_in(self.width, self.height)
    }

    /// The size of one slide of the format, which is what things on it are
    /// measured against.
    pub fn slide_size(&self) -> (f32, f32) {
        (self.width as f32 / self.slides() as f32, self.height as f32)
    }

    /// A box of `width` by `height` in the middle of the format, or of its
    /// middle slide, so that it isn't cut in two.
    pub fn in_middle(&self, width: f32, height: f32) -> Rect {
        let (slide, tall) = self.slide_size();
        let left = slide * ((self.slides() - 1) / 2) as f32;
        Rect::new(
            left + (slide - width) / 2.0,
            (tall - height) / 2.0,
            width,
            height,
        )
    }

    /// Pixels per design unit of what is made in the format. A carousel is no
    /// bigger to draw on than one of its slides.
    pub fn unit(&self) -> f32 {
        crate::adapt::unit(self.slide_size())
    }
}

/// The slide that holds most of `rect`, or `None` when it runs across slides.
pub fn slide_of(rect: Rect, slides: u32) -> Option<u32> {
    let slides = slides.max(1);
    // What hangs off the ends of the canvas is not seen.
    let across = slides as f32 * WIDE;
    let (left, right) = (
        rect.x.clamp(0.0, across),
        (rect.x + rect.w).clamp(0.0, across),
    );
    let centre = rect.x + rect.w / 2.0;
    let slide = ((centre / WIDE).floor().max(0.0) as u32).min(slides - 1);
    let start = slide as f32 * WIDE;
    let held = right.min(start + WIDE) - left.max(start);
    (right - left <= 0.0 || held >= MOSTLY * (right - left)).then_some(slide)
}

/// Where each layer of a format sits: its slide, and where its box starts.
/// Clipped content goes wherever its mask goes. A table, a chart and an auto
/// layout move as one, and so does another group that fits on a slide.
pub(crate) fn seats(doc: &Document, format: FormatId) -> BTreeMap<LayerId, (Option<u32>, f32)> {
    let slides = doc.format(format).map_or(1, Format::slides);
    let boxes: Vec<(&Layer, Rect, Vec<GroupId>)> = doc
        .layers
        .iter()
        .enumerate()
        .filter_map(|(i, layer)| {
            let by = doc.clip_base(i).map_or(layer, |base| &doc.layers[base]);
            let rect = by.placements.get(&format)?.rect;
            Some((layer, rect, doc.group_chain(by.group)))
        })
        .collect();
    let mut groups: BTreeMap<GroupId, Rect> = BTreeMap::new();
    for (_, rect, chain) in &boxes {
        for group in chain {
            groups
                .entry(*group)
                .and_modify(|r| *r = r.union(rect))
                .or_insert(*rect);
        }
    }
    let as_one = |id: GroupId| {
        doc.group(id)
            .is_some_and(|g| g.table.is_some() || g.chart.is_some() || g.auto.is_some())
            || slide_of(groups[&id], slides).is_some()
    };
    boxes
        .iter()
        .map(|(layer, rect, chain)| {
            let rect = chain
                .iter()
                .find(|g| as_one(**g))
                .map_or(*rect, |g| groups[g]);
            (layer.id, (slide_of(rect, slides), rect.x))
        })
        .collect()
}

impl Document {
    /// The slide of `format` that holds layer `id`, unless it runs across slides.
    pub fn slide_holding(&self, format: FormatId, id: LayerId) -> Option<u32> {
        seats(self, format).get(&id)?.0
    }
}

/// What happens to the slides: each old slide's new place, or `None` for the
/// one that goes. `edge` is where layers running across slides start to shift.
struct Change {
    to: Vec<Option<u32>>,
    slides: u32,
    edge: Option<(f32, f32)>,
}

impl Change {
    fn shift(&self, slide: Option<u32>, x: f32) -> f32 {
        match slide {
            Some(s) => self.to[s as usize].map_or(0.0, |new| (new as f32 - s as f32) * WIDE),
            None => self
                .edge
                .filter(|(edge, _)| x >= *edge - 0.5)
                .map_or(0.0, |(_, by)| by),
        }
    }
}

impl Document {
    /// The formats a change to the slides of `format` reaches: in `Scope::All`,
    /// every format holding as many slides as it does.
    fn slide_formats(&self, format: FormatId, scope: Scope) -> Result<Vec<FormatId>, String> {
        let current = self
            .format(format)
            .ok_or(trf!("There is no format {format}.", format))?;
        if !current.can_hold_slides() {
            return Err(
                tr("A carousel is 1080 wide per slide and no taller than a story.").to_string(),
            );
        }
        let slides = current.slides();
        Ok(match scope {
            Scope::Format => vec![format],
            Scope::All => self
                .formats
                .iter()
                .filter(|f| f.can_hold_slides() && f.slides() == slides)
                .map(|f| f.id)
                .collect(),
        })
    }

    /// The formats of one slide that show the cover of one of `carousels` just
    /// as automatic layout made it. They are laid out again when the slides
    /// change, so that they go on showing the first one.
    fn covers(&self, carousels: &[FormatId], scope: Scope) -> Vec<FormatId> {
        if scope == Scope::Format {
            return Vec::new();
        }
        self.formats
            .iter()
            .filter(|f| f.slides() == 1 && !carousels.contains(&f.id))
            .filter(|f| {
                self.main_source(f.id)
                    .is_some_and(|source| carousels.contains(&source))
                    && self.follows_layout(f.id)
            })
            .map(|f| f.id)
            .collect()
    }

    fn lay_out_again(&mut self, covers: Vec<FormatId>) {
        for id in covers {
            if let Some(option) = self.format(id).map(|f| f.arrangement) {
                self.arrange_format(id, option);
            }
        }
    }

    fn slide_number(&self, format: FormatId, index: u32) -> Result<(), String> {
        let slides = self.format(format).map_or(1, Format::slides);
        if index < slides {
            Ok(())
        } else {
            let slide = index + 1;
            Err(trf!("There is no slide {slide}.", slide))
        }
    }

    /// Moves layers and comments of `format` as `change` says and gives the
    /// format its new width.
    fn reseat(&mut self, format: FormatId, change: &Change) {
        let seats = seats(self, format);
        let old = change.to.len() as u32;
        let Some(before) = self.format(format).map(Format::size) else {
            return;
        };
        let after = ((change.slides * SLIDE_WIDTH) as f32, before.1);
        // A band or ground shape from one end to the other still reaches both.
        let grown = after.0 - before.0;
        // Guides of this format alone stay with their slide. Those of every
        // format keep their distance to the edges, as when a format is resized.
        self.guides.retain_mut(|guide| {
            if !guide.vertical || guide.format != Some(format) {
                return true;
            }
            let at = guide.position(before);
            let slide = slide_of(Rect::new(at, 0.0, 0.0, 0.0), old).unwrap_or(0);
            if change.to[slide as usize].is_none() {
                return false;
            }
            guide.place(at + change.shift(Some(slide), at), after);
            true
        });
        for layer in &mut self.layers {
            let Some(&(slide, x)) = seats.get(&layer.id) else {
                continue;
            };
            let shape = matches!(
                layer.kind,
                LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path
            );
            if let Some(p) = layer.placements.get_mut(&format) {
                if shape && p.rect.x <= 0.5 && p.rect.right() >= before.0 - 0.5 {
                    p.rect.w += grown;
                } else {
                    p.rect.x += change.shift(slide, x);
                }
            }
        }
        self.comments.retain_mut(|comment| {
            if comment.format != format {
                return true;
            }
            let slide = slide_of(Rect::new(comment.x, comment.y, 0.0, 0.0), old).unwrap_or(0);
            if change.to[slide as usize].is_none() {
                return false;
            }
            comment.x += change.shift(Some(slide), comment.x);
            true
        });
        if let Some(f) = self.format_mut(format) {
            f.width = change.slides * SLIDE_WIDTH;
        }
    }

    /// Puts an empty slide before slide `at` (counted from 0), or after the
    /// last one.
    pub fn add_slide(
        &mut self,
        format: FormatId,
        scope: Scope,
        at: Option<u32>,
    ) -> Result<(), String> {
        let formats = self.slide_formats(format, scope)?;
        let slides = self.format(format).map_or(1, Format::slides);
        if slides >= MAX_SLIDES {
            let most = MAX_SLIDES;
            return Err(trf!("A carousel holds at most {most} slides.", most));
        }
        let at = at.unwrap_or(slides).min(slides);
        let covers = self.covers(&formats, scope);
        for id in formats {
            let count = self.format(id).map_or(1, Format::slides);
            let at = at.min(count);
            let change = Change {
                to: (0..count)
                    .map(|s| Some(if s < at { s } else { s + 1 }))
                    .collect(),
                slides: count + 1,
                edge: Some((at as f32 * WIDE, WIDE)),
            };
            self.reseat(id, &change);
        }
        self.lay_out_again(covers);
        Ok(())
    }

    /// Puts a copy of slide `index` right after it and returns the new layers.
    pub fn duplicate_slide(
        &mut self,
        format: FormatId,
        scope: Scope,
        index: u32,
    ) -> Result<Vec<LayerId>, String> {
        let formats = self.slide_formats(format, scope)?;
        self.slide_number(format, index)?;
        let on = seats(self, format);
        let originals: Vec<LayerId> = self
            .layers
            .iter()
            .filter(|l| {
                on.get(&l.id).is_some_and(|s| s.0 == Some(index)) && l.props(format).visible
            })
            .map(|l| l.id)
            .collect();
        self.add_slide(format, scope, Some(index + 1))?;
        let copies = self.duplicate_layers(&originals, 0.0);
        for f in self.formats.clone() {
            let on = seats(self, f.id);
            for (original, copy) in originals.iter().zip(&copies) {
                let there = self.layer(*original).and_then(|l| l.placements.get(&f.id));
                let (there, seat) = (there.cloned(), on.get(original).copied());
                let Some(layer) = self.layers.iter_mut().find(|l| l.id == *copy) else {
                    continue;
                };
                let (Some(mut placement), Some((slide, _))) = (there, seat) else {
                    continue;
                };
                if formats.contains(&f.id) {
                    placement.rect.x +=
                        slide.map_or(WIDE, |s| (index as f32 + 1.0 - s as f32) * WIDE);
                } else {
                    // Without a slide of its own it would lie on the original.
                    placement.overrides.visible = Some(false);
                }
                layer.placements.insert(f.id, placement);
            }
        }
        Ok(copies)
    }

    /// Moves slide `from` to the place of slide `to`.
    pub fn move_slide(
        &mut self,
        format: FormatId,
        scope: Scope,
        from: u32,
        to: u32,
    ) -> Result<(), String> {
        let formats = self.slide_formats(format, scope)?;
        self.slide_number(format, from)?;
        self.slide_number(format, to)?;
        let covers = self.covers(&formats, scope);
        for id in formats {
            let count = self.format(id).map_or(1, Format::slides);
            if from >= count || to >= count {
                continue;
            }
            let mut order: Vec<u32> = (0..count).collect();
            let moved = order.remove(from as usize);
            order.insert(to as usize, moved);
            let change = Change {
                to: (0..count)
                    .map(|s| order.iter().position(|&o| o == s).map(|p| p as u32))
                    .collect(),
                slides: count,
                edge: None,
            };
            self.reseat(id, &change);
        }
        self.lay_out_again(covers);
        Ok(())
    }

    /// Takes out slide `index` with what is on it.
    pub fn remove_slide(
        &mut self,
        format: FormatId,
        scope: Scope,
        index: u32,
    ) -> Result<(), String> {
        let formats = self.slide_formats(format, scope)?;
        self.slide_number(format, index)?;
        if self.format(format).map_or(1, Format::slides) < 2 {
            return Err(tr("A format keeps at least one slide.").to_string());
        }
        let covers = self.covers(&formats, scope);
        // Where each layer goes with the slide, and whether it shows anywhere else.
        let mut going: BTreeMap<LayerId, BTreeSet<FormatId>> = BTreeMap::new();
        for &id in &formats {
            for (layer, (slide, _)) in seats(self, id) {
                if slide == Some(index) {
                    going.entry(layer).or_default().insert(id);
                }
            }
        }
        let mut gone = Vec::new();
        for layer in &mut self.layers {
            let Some(from) = going.get(&layer.id) else {
                continue;
            };
            // A cover that follows the carousel does not keep a layer alive.
            let kept = layer
                .placements
                .keys()
                .any(|f| !from.contains(f) && !covers.contains(f) && layer.props(*f).visible);
            if kept {
                for f in from.iter().chain(&covers) {
                    if let Some(p) = layer.placements.get_mut(f) {
                        p.overrides.visible = Some(false);
                    }
                }
            } else {
                gone.push(layer.id);
            }
        }
        for id in formats {
            let count = self.format(id).map_or(1, Format::slides);
            if index >= count || count < 2 {
                continue;
            }
            let change = Change {
                to: (0..count)
                    .map(|s| match s.cmp(&index) {
                        std::cmp::Ordering::Less => Some(s),
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => Some(s - 1),
                    })
                    .collect(),
                slides: count - 1,
                edge: Some(((index + 1) as f32 * WIDE, -WIDE)),
            };
            self.reseat(id, &change);
        }
        self.remove_layers(&gone);
        self.lay_out_again(covers);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::props::Props;

    fn doc() -> (Document, FormatId, FormatId) {
        let mut doc = Document::default();
        let feed = doc.add_format("Feed", 1080, 1350);
        let story = doc.add_format("Story", 1080, 1920);
        (doc, feed, story)
    }

    fn all(format: FormatId) -> Target {
        Target {
            format,
            scope: Scope::All,
        }
    }

    fn shape(doc: &mut Document, format: FormatId, x: f32, w: f32) -> LayerId {
        let add = Command::AddLayer {
            kind: LayerKind::Rect,
            rect: Rect::new(x, 200.0, w, 200.0),
            props: Box::default(),
            name: None,
        };
        add.apply(doc, all(format)).unwrap()[0]
    }

    fn x(doc: &Document, id: LayerId, format: FormatId) -> f32 {
        doc.layer(id).unwrap().placements[&format].rect.x
    }

    fn widths(doc: &Document) -> Vec<u32> {
        doc.formats.iter().map(|f| f.width).collect()
    }

    #[test]
    fn a_layer_belongs_to_the_slide_that_holds_most_of_it() {
        let on = |x, w| slide_of(Rect::new(x, 0.0, w, 10.0), 3);
        assert_eq!(on(100.0, 200.0), Some(0));
        assert_eq!(on(1100.0, 200.0), Some(1));
        assert_eq!(on(1000.0, 500.0), Some(1));
        assert_eq!(on(900.0, 360.0), None);
        assert_eq!(on(0.0, 3240.0), None);
        // What hangs off the canvas does not count against its slide.
        assert_eq!(on(-300.0, 400.0), Some(0));
        assert_eq!(on(3000.0, 900.0), Some(2));
    }

    #[test]
    fn adding_a_slide_leaves_what_is_there_where_it_lies() {
        let (mut doc, feed, story) = doc();
        let id = shape(&mut doc, feed, 100.0, 300.0);
        let before = (x(&doc, id, feed), x(&doc, id, story));

        Command::AddSlide { at: None }
            .apply(&mut doc, all(feed))
            .unwrap();
        assert_eq!(widths(&doc), [2160, 2160]);
        assert_eq!((x(&doc, id, feed), x(&doc, id, story)), before);

        Command::AddSlide { at: Some(0) }
            .apply(&mut doc, all(feed))
            .unwrap();
        assert_eq!(x(&doc, id, feed), before.0 + 1080.0);
        assert_eq!(x(&doc, id, story), before.1 + 1080.0);
    }

    #[test]
    fn this_format_changes_only_its_own_slides() {
        let (mut doc, feed, _) = doc();
        let only = Target {
            format: feed,
            scope: Scope::Format,
        };
        Command::AddSlide { at: None }
            .apply(&mut doc, only)
            .unwrap();
        assert_eq!(widths(&doc), [2160, 1080]);
    }

    #[test]
    fn slides_are_moved_copied_and_removed() {
        let (mut doc, feed, story) = doc();
        let first = shape(&mut doc, feed, 100.0, 300.0);
        Command::AddSlide { at: None }
            .apply(&mut doc, all(feed))
            .unwrap();
        let second = shape(&mut doc, feed, 1500.0, 300.0);
        let across = shape(&mut doc, feed, 930.0, 300.0);
        let start = (x(&doc, first, feed), x(&doc, second, feed));
        let bridge = x(&doc, across, feed);

        Command::MoveSlide { from: 1, to: 0 }
            .apply(&mut doc, all(feed))
            .unwrap();
        assert_eq!(x(&doc, first, feed), start.0 + 1080.0);
        assert_eq!(x(&doc, second, feed), start.1 - 1080.0);
        assert_eq!(x(&doc, across, feed), bridge);

        let copies = Command::DuplicateSlide { index: 0 }
            .apply(&mut doc, all(feed))
            .unwrap();
        assert_eq!(copies.len(), 1);
        assert_eq!(widths(&doc), [3240, 3240]);
        assert_eq!(x(&doc, copies[0], feed), x(&doc, second, feed) + 1080.0);
        assert_eq!(x(&doc, copies[0], story), x(&doc, second, story) + 1080.0);
        assert_eq!(x(&doc, first, feed), start.0 + 2160.0);

        Command::RemoveSlide { index: 0 }
            .apply(&mut doc, all(feed))
            .unwrap();
        assert_eq!(widths(&doc), [2160, 2160]);
        assert!(doc.layer(second).is_none());
        assert_eq!(x(&doc, first, feed), start.0 + 1080.0);
        assert!(
            Command::RemoveSlide { index: 5 }
                .apply(&mut doc, all(feed))
                .is_err()
        );
    }

    #[test]
    fn a_slide_removed_in_one_format_is_only_hidden_there() {
        let (mut doc, feed, story) = doc();
        Command::AddSlide { at: None }
            .apply(&mut doc, all(feed))
            .unwrap();
        let second = shape(&mut doc, feed, 1500.0, 300.0);
        let only = Target {
            format: feed,
            scope: Scope::Format,
        };
        Command::RemoveSlide { index: 1 }
            .apply(&mut doc, only)
            .unwrap();
        let layer = doc.layer(second).unwrap();
        assert!(!layer.props(feed).visible);
        assert!(layer.props(story).visible);
    }

    #[test]
    fn a_carousel_opens_again_as_it_was_saved_and_undo_takes_a_step_back() {
        let (mut doc, feed, _) = doc();
        shape(&mut doc, feed, 100.0, 300.0);
        let mut history = crate::history::History::default();
        let mut states = vec![doc.clone()];
        for command in [
            Command::AddSlide { at: None },
            Command::DuplicateSlide { index: 0 },
            Command::MoveSlide { from: 0, to: 2 },
            Command::RemoveSlide { index: 1 },
        ] {
            let before = doc.clone();
            command.apply(&mut doc, all(feed)).unwrap();
            history.push(before);
            states.push(doc.clone());
        }
        let path = std::env::temp_dir().join(format!("slides-{}.kinwell", std::process::id()));
        crate::io::save(&doc, &path).unwrap();
        let opened = crate::io::open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(opened.formats, doc.formats);
        assert_eq!(opened.layers, doc.layers);

        states.pop();
        while let Some(state) = states.pop() {
            assert!(history.undo(&mut doc));
            assert_eq!((&doc.formats, &doc.layers), (&state.formats, &state.layers));
        }
    }

    #[test]
    fn a_group_that_fits_a_slide_moves_as_one() {
        let (mut doc, feed, _) = doc();
        Command::AddSlide { at: None }
            .apply(&mut doc, all(feed))
            .unwrap();
        let left = shape(&mut doc, feed, 200.0, 300.0);
        // By itself it runs across the two slides and would stay put.
        let over = shape(&mut doc, feed, 930.0, 250.0);
        Command::Group {
            ids: vec![left, over],
        }
        .apply(&mut doc, all(feed))
        .unwrap();
        let before = (x(&doc, left, feed), x(&doc, over, feed));
        Command::MoveSlide { from: 0, to: 1 }
            .apply(&mut doc, all(feed))
            .unwrap();
        assert_eq!(x(&doc, left, feed), before.0 + 1080.0);
        assert_eq!(x(&doc, over, feed), before.1 + 1080.0);
    }

    #[test]
    fn a_format_added_to_a_carousel_is_laid_out_slide_by_slide() {
        let (mut doc, feed, _) = doc();
        Command::AddSlide { at: None }
            .apply(&mut doc, all(feed))
            .unwrap();
        let first = shape(&mut doc, feed, 100.0, 300.0);
        let second = shape(&mut doc, feed, 1500.0, 300.0);
        let tall = doc.add_format("Tall", 2160, 1920);
        let at = |id| doc.layer(id).unwrap().placements[&tall].rect;
        assert!(at(first).right() <= 1080.0, "{:?}", at(first));
        assert!(at(second).x >= 1080.0, "{:?}", at(second));
    }

    #[test]
    fn the_guides_of_a_format_stay_with_their_slide() {
        let (mut doc, feed, _) = doc();
        let only = Target {
            format: feed,
            scope: Scope::Format,
        };
        Command::AddSlide { at: None }
            .apply(&mut doc, only)
            .unwrap();
        doc.guides.push(crate::guides::Guide {
            id: 99,
            vertical: true,
            anchor: crate::guides::Anchor::Start,
            offset: 100.0,
            format: Some(feed),
        });
        let size = doc.format(feed).unwrap().size();
        let was = doc.guides[0].position(size);
        Command::AddSlide { at: Some(0) }
            .apply(&mut doc, only)
            .unwrap();
        let size = doc.format(feed).unwrap().size();
        assert_eq!(doc.guides[0].position(size), was + 1080.0);
    }

    fn words(doc: &mut Document, format: FormatId, x: f32) -> LayerId {
        let add = Command::AddLayer {
            kind: LayerKind::Text,
            rect: Rect::new(x, 600.0, 800.0, 100.0),
            props: Box::new(crate::props::Props {
                text: "Calm studios".into(),
                font_size: 80.0,
                ..Default::default()
            }),
            name: None,
        };
        add.apply(doc, all(format)).unwrap()[0]
    }

    /// A two-slide carousel and a story made from it.
    fn with_cover() -> (Document, FormatId, FormatId, LayerId, LayerId) {
        let mut doc = Document::default();
        let feed = doc.add_format("Feed", 2160, 1350);
        let first = words(&mut doc, feed, 140.0);
        let second = words(&mut doc, feed, 1220.0);
        let story = doc.add_format("Story", 1080, 1920);
        (doc, feed, story, first, second)
    }

    fn shows(doc: &Document, id: LayerId, format: FormatId) -> bool {
        doc.layer(id).unwrap().props(format).visible
    }

    #[test]
    fn one_slide_formats_show_the_cover_of_a_carousel() {
        let (mut doc, feed, story, first, second) = with_cover();
        assert!(shows(&doc, first, story) && !shows(&doc, second, story));
        let r = doc.layer(first).unwrap().placements[&story].rect;
        assert!(r.w > 500.0 && r.right() <= 1081.0, "{r:?}");
        // What is drawn later on another slide stays off it.
        let later = words(&mut doc, feed, 1220.0);
        assert!(!shows(&doc, later, story));
    }

    #[test]
    fn a_cover_follows_the_slide_moved_to_the_front() {
        let (mut doc, feed, story, first, second) = with_cover();
        Command::MoveSlide { from: 1, to: 0 }
            .apply(&mut doc, all(feed))
            .unwrap();
        assert!(!shows(&doc, first, story) && shows(&doc, second, story));

        Command::RemoveSlide { index: 0 }
            .apply(&mut doc, all(feed))
            .unwrap();
        assert!(doc.layer(second).is_none(), "nothing keeps it alive");
        assert!(shows(&doc, first, story));
    }

    #[test]
    fn a_cover_arranged_by_hand_is_left_alone() {
        let (mut doc, feed, story, first, second) = with_cover();
        let only = Target {
            format: story,
            scope: Scope::Format,
        };
        let nudge = Command::Translate {
            id: first,
            dx: 0.0,
            dy: 200.0,
        };
        nudge.apply(&mut doc, only).unwrap();
        let before = doc.layer(first).unwrap().placements[&story].rect;
        Command::MoveSlide { from: 1, to: 0 }
            .apply(&mut doc, all(feed))
            .unwrap();
        assert!(shows(&doc, first, story) && !shows(&doc, second, story));
        assert_eq!(doc.layer(first).unwrap().placements[&story].rect, before);
    }

    #[test]
    fn a_nudge_lands_on_the_same_slide_in_a_shorter_carousel() {
        let mut doc = Document::default();
        let feed = doc.add_format("Feed", 3240, 1350);
        let id = words(&mut doc, feed, 140.0);
        let square = doc.add_format("Square", 3240, 1080);
        let before = x(&doc, id, square);
        let across = Command::Translate {
            id,
            dx: 1080.0,
            dy: 0.0,
        };
        across.apply(&mut doc, all(feed)).unwrap();
        assert_eq!(x(&doc, id, square), before + 1080.0);
    }

    #[test]
    fn a_band_from_end_to_end_grows_with_the_carousel() {
        let (mut doc, feed, _) = doc();
        let band = shape(&mut doc, feed, 0.0, 1080.0);
        Command::AddSlide { at: None }
            .apply(&mut doc, all(feed))
            .unwrap();
        assert_eq!(doc.layer(band).unwrap().placements[&feed].rect.w, 2160.0);
        Command::RemoveSlide { index: 1 }
            .apply(&mut doc, all(feed))
            .unwrap();
        assert_eq!(doc.layer(band).unwrap().placements[&feed].rect.w, 1080.0);
    }

    #[test]
    fn what_is_new_on_a_carousel_is_sized_by_one_slide() {
        let mut doc = Document::default();
        let carousel = doc.add_format("Carousel", 3240, 1350);
        let feed = doc.add_format("Feed", 1080, 1350);
        let words = Props {
            font_size: 64.0,
            ..Props::default()
        };
        let area = Rect::new(100.0, 100.0, 600.0, 80.0);
        let id = doc.add_layer(LayerKind::Text, carousel, area, words);
        for format in [carousel, feed] {
            let layer = doc.layer(id).unwrap();
            let shown = layer.props(format).font_size * layer.placements[&format].scale;
            assert_eq!(shown, 64.0);
        }

        let format = doc.format(carousel).unwrap();
        assert_eq!(format.unit(), 1.0);
        // The middle of the middle slide, or of the first of two.
        assert_eq!(format.in_middle(80.0, 50.0).x, 1580.0);
        let two = doc.add_format("Two", 2160, 1350);
        assert_eq!(doc.format(two).unwrap().in_middle(80.0, 50.0).x, 500.0);
    }
}
