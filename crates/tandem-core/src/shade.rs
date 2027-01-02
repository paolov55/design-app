//! Keeps words readable where a format's layout lays the photo behind them: a
//! shade on the photo, on the side the words are, and light type for words that
//! were dark. Both belong to the layout and go when another one is chosen; what
//! the person sets for the format comes on top.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use raster_tools::effects::GradientOverlay;
use raster_tools::image::Image;
use raster_tools::subject::subject;
use raster_tools::suggest_focus;
use raster_tools::{BlendMode, Effect};

use crate::adapt::{self, LayoutOption, with_text};
use crate::asset::Asset;
use crate::geom::Rect;
use crate::model::{Document, Format, FormatId, LayerId, LayerKind, Placement};
use crate::photo;
use crate::props::{FillStyle, Overrides, Props, Rgba};
use raster_tools::Framing;

/// What the shade multiplies the photo by at its darkest: white type on the
/// palest photo still stands out by more than 4.5 to 1.
const SHADE: [u8; 3] = [105, 105, 105];
/// The focus nobody has moved.
const CENTRE: [f32; 2] = [0.5, 0.5];

impl Document {
    /// Sets what `format`'s layout changes in the look of its layers.
    pub(crate) fn dress(&mut self, format: FormatId) {
        for layer in &mut self.layers {
            if let Some(p) = layer.placements.get_mut(&format) {
                p.styled = Overrides::default();
            }
        }
        self.hide_later_slides(format);
        self.keep_in_view(format);
        let Some(f) = self.format(format) else {
            return;
        };
        if f.arrangement != LayoutOption::PictureBehind {
            return;
        }
        // Each slide of a carousel has its own photo and words, though one
        // photo may run behind several.
        let mut shaded: BTreeMap<usize, Rect> = BTreeMap::new();
        for window in self.windows(format) {
            if let Some((picture, words)) = self.behind_words(format, window) {
                shaded
                    .entry(picture)
                    .and_modify(|all| *all = all.union(&words))
                    .or_insert(words);
            }
        }
        for (picture, words) in shaded {
            self.shade_picture(format, picture, words);
        }
    }

    /// The slides of `format`, or the whole of one that is no carousel.
    fn windows(&self, format: FormatId) -> Vec<Rect> {
        let Some(f) = self.format(format) else {
            return Vec::new();
        };
        let (slides, (w, h)) = (f.slides(), f.size());
        let one = w / slides as f32;
        (0..slides)
            .map(|k| Rect::new(k as f32 * one, 0.0, one, h))
            .collect()
    }

    /// Hides what is on the slides of a carousel that `format` has no room
    /// for: a story made from one shows its cover.
    fn hide_later_slides(&mut self, format: FormatId) {
        let Some(slides) = self.format(format).map(Format::slides) else {
            return;
        };
        let mut beyond: BTreeMap<FormatId, BTreeSet<LayerId>> = BTreeMap::new();
        for i in 0..self.layers.len() {
            let Some(source) = self.source_of(i, Some(format)) else {
                continue;
            };
            let id = self.layers[i].id;
            if self.layers[i].home == format
                || !beyond
                    .entry(source)
                    .or_insert_with(|| adapt::beyond(self, source, slides))
                    .contains(&id)
            {
                continue;
            }
            if let Some(p) = self.layers[i].placements.get_mut(&format) {
                p.styled.visible = Some(false);
            }
        }
    }

    /// The picture that fills `window` and what is written straight on it,
    /// with that writing turned light.
    fn behind_words(&mut self, format: FormatId, window: Rect) -> Option<(usize, Rect)> {
        let fills = |r: Rect| {
            r.right().min(window.right()) - r.x.max(window.x) >= 0.98 * window.w
                && r.h >= 0.98 * window.h
        };
        let picture = self.layers.iter().rposition(|l| {
            l.kind == LayerKind::Image
                && l.props(format).visible
                && l.placements.get(&format).is_some_and(|p| fills(p.rect))
        })?;

        self.look_at_subject(format, picture);
        self.lift_buttons(format, picture, window);

        // What is drawn over the photo, and the opaque things some of it sits on.
        let alone = self.format(format).is_none_or(|f| f.slides() == 1);
        let mut panels: Vec<Rect> = Vec::new();
        let mut bare: Vec<Rect> = Vec::new();
        let mut light: Vec<usize> = Vec::new();
        for (i, layer) in self.layers.iter().enumerate().skip(picture + 1) {
            let Some(p) = layer.placements.get(&format) else {
                continue;
            };
            let props = layer.props(format);
            let (cx, cy) = p.rect.center();
            if !props.visible || !(alone || window.contains(cx, window.y)) {
                continue;
            }
            let on_panel = panels.iter().any(|r| r.contains(cx, cy));
            match layer.kind {
                LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path => {
                    let opaque = f32::from(props.fill[3]) * props.opacity >= 190.0;
                    if opaque && !fills(p.rect) {
                        panels.push(p.rect);
                    }
                }
                LayerKind::Text | LayerKind::Image if !on_panel => {
                    bare.push(p.rect);
                    if layer.kind == LayerKind::Text {
                        light.push(i);
                    }
                }
                _ => {}
            }
        }
        let words = bare.into_iter().reduce(|a, b| a.union(&b))?;

        for i in light {
            let layer = &mut self.layers[i];
            let props = layer.props(format);
            let Some(p) = layer.placements.get_mut(&format) else {
                continue;
            };
            if props.fill_style == FillStyle::Solid && dark(props.fill) {
                p.styled.fill = Some([255, 255, 255, props.fill[3]]);
            }
            let mut runs = props.runs;
            let mut changed = false;
            for run in &mut runs {
                if run.fill.is_some_and(dark) {
                    run.fill = None;
                    changed = true;
                }
            }
            if changed {
                p.styled.runs = Some(runs);
            }
        }
        Some((picture, words))
    }

    /// Darkens `picture` behind `words`, and lets them run over it.
    fn shade_picture(&mut self, format: FormatId, picture: usize, words: Rect) {
        let Some(f) = self.format(format) else {
            return;
        };
        // On one canvas the picture stands for the canvas.
        let (words, w, h) = match self.layers[picture].placements.get(&format) {
            Some(p) if f.slides() > 1 => {
                let r = p.rect;
                let at = Rect::new(words.x - r.x, words.y - r.y, words.w, words.h);
                (at, r.w, r.h)
            }
            _ => (words, f.width as f32, f.height as f32),
        };

        // Words are meant to run over the photo now, not round it.
        let mut wrap = self.layers[picture].props(format).wrap;
        if wrap.on
            && let Some(p) = self.layers[picture].placements.get_mut(&format)
        {
            wrap.on = false;
            p.styled.wrap = Some(wrap);
        }

        let mut effects = self.layers[picture].props(format).effects;
        effects.push(Effect::GradientOverlay(shade(words, w, h)));
        if let Some(p) = self.layers[picture].placements.get_mut(&format) {
            p.styled.effects = Some(effects);
        }
    }
}

impl Document {
    /// Where the layout cuts much off a picture and nobody said which part to
    /// keep, moves the crop to the face or other subject it would have cut.
    pub(crate) fn keep_in_view(&mut self, format: FormatId) {
        for i in 0..self.layers.len() {
            let layer = &self.layers[i];
            if layer.kind != LayerKind::Image || self.chosen_focus(i, format) != CENTRE {
                continue;
            }
            let props = layer.props(format);
            let Some(area) = layer.placements.get(&format).map(|p| p.rect) else {
                continue;
            };
            if !props.visible || props.framing != Framing::default() {
                continue;
            }
            let Some(asset) = props.asset.and_then(|a| self.asset(a)) else {
                continue;
            };
            let (w, h) = (asset.width() as f32, asset.height() as f32);
            let (frame, picture) = (area.w / area.h.max(1.0), w / h.max(1.0));
            let lost = 1.0 - (frame / picture).min(picture / frame);
            if lost.is_nan() || lost < 0.12 {
                continue;
            }
            let subject = subject_of(asset, CENTRE);
            // Nothing stood out: the middle is as good a guess as any.
            if subject.points.is_empty() {
                continue;
            }
            let shown = photo::shown(asset.width(), asset.height(), &props.framing, CENTRE, frame);
            let crop = shown.crop_or_full(asset.width(), asset.height());
            let head = subject.head;
            let kept = |from: f32, len: f32, start: f32, part: f32| {
                ((from + len).min(start + part) - from.max(start)).max(0.0) / len.max(1.0)
            };
            let across = kept(head.x * w, head.w * w, crop.x, crop.w);
            let down = kept(head.y * h, head.h * h, crop.y, crop.h);
            if across * down >= 0.9 {
                continue;
            }
            let (x, y) = head.center();
            if let Some(p) = self.layers[i].placements.get_mut(&format) {
                p.styled.focus = Some([x, y]);
            }
        }
    }

    /// A small dark button would be lost on the shade: it turns white, and the
    /// words on it take its colour.
    fn lift_buttons(&mut self, format: FormatId, picture: usize, window: Rect) {
        let alone = self.format(format).is_none_or(|f| f.slides() == 1);
        let mut buttons: Vec<(Rect, Rgba)> = Vec::new();
        for layer in self.layers.iter_mut().skip(picture + 1) {
            let props = layer.props(format);
            let Some(p) = layer.placements.get_mut(&format) else {
                continue;
            };
            let (cx, cy) = p.rect.center();
            let here = alone || window.contains(cx, window.y);
            if !here || !props.visible || props.fill_style != FillStyle::Solid {
                continue;
            }
            match layer.kind {
                LayerKind::Rect | LayerKind::Ellipse => {
                    let small = p.rect.w * p.rect.h <= 0.08 * window.w * window.h;
                    if small && props.fill[3] >= 190 && luminance(props.fill) < 0.06 {
                        p.styled.fill = Some([255, 255, 255, props.fill[3]]);
                        buttons.push((p.rect, props.fill));
                    }
                }
                LayerKind::Text => {
                    let on = buttons.iter().rev().find(|b| b.0.contains(cx, cy));
                    if let Some(&(_, colour)) = on
                        && !dark(props.fill)
                    {
                        p.styled.fill = Some(colour);
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether the words or panels of `format` sit on the face or other subject
    /// of the photo behind them.
    /// Where a person asked for the picture to be looked at, leaving out what
    /// the layout set.
    fn chosen_focus(&self, picture: usize, format: FormatId) -> [f32; 2] {
        let layer = &self.layers[picture];
        layer
            .placements
            .get(&format)
            .and_then(|p| p.overrides.focus)
            .unwrap_or(layer.shared.focus)
    }

    /// Keeps the subject in the crop, where nobody said which part to keep.
    fn look_at_subject(&mut self, format: FormatId, picture: usize) {
        let focus = self.chosen_focus(picture, format);
        if focus != CENTRE {
            return;
        }
        let asset = self.layers[picture].props(format).asset;
        let Some(asset) = asset.and_then(|a| self.asset(a)) else {
            return;
        };
        let (x, y) = subject_of(asset, focus).head.center();
        if let Some(p) = self.layers[picture].placements.get_mut(&format) {
            p.styled.focus = Some([x, y]);
        }
    }

    pub(crate) fn covers_subject(&self, format: FormatId) -> bool {
        self.windows(format)
            .into_iter()
            .any(|window| self.covers_subject_in(format, window))
    }

    fn covers_subject_in(&self, format: FormatId, window: Rect) -> bool {
        let fills = |r: Rect| {
            r.right().min(window.right()) - r.x.max(window.x) >= 0.98 * window.w
                && r.h >= 0.98 * window.h
        };
        let found = self.layers.iter().enumerate().rev().find(|(_, l)| {
            l.kind == LayerKind::Image
                && l.props(format).visible
                && l.placements.get(&format).is_some_and(|p| fills(p.rect))
        });
        let Some((picture, layer)) = found else {
            return false;
        };
        let Some(at) = layer.placements.get(&format).map(|p| p.rect) else {
            return false;
        };
        let props = layer.props(format);
        let Some(asset) = props.asset.and_then(|a| self.asset(a)) else {
            return false;
        };
        let subject = subject_of(asset, self.chosen_focus(picture, format));
        // Where the parts of the picture land in the format.
        let shown = photo::shown(
            asset.width(),
            asset.height(),
            &props.framing,
            props.focus,
            at.w / at.h,
        );
        let crop = shown.crop_or_full(asset.width(), asset.height());
        let (pw, ph) = (asset.width() as f32, asset.height() as f32);
        let across = |x: f32| at.x + (x * pw - crop.x) / crop.w * at.w;
        let down = |y: f32| at.y + (y * ph - crop.y) / crop.h * at.h;
        let over: Vec<Rect> = self.layers[picture + 1..]
            .iter()
            .filter(|l| l.props(format).visible)
            .filter_map(|l| {
                let p = l.placements.get(&format)?;
                match l.kind {
                    LayerKind::Text => Some(inked(&l.props(format), p)),
                    LayerKind::Adjustment => None,
                    _ => Some(p.rect),
                }
            })
            .collect();

        let head = Rect::new(
            across(subject.head.x),
            down(subject.head.y),
            subject.head.w * pw / crop.w * at.w,
            subject.head.h * ph / crop.h * at.h,
        );
        let hidden: f32 = over
            .iter()
            .map(|r| {
                let wide = r.right().min(head.right()) - r.x.max(head.x);
                let tall = r.bottom().min(head.bottom()) - r.y.max(head.y);
                wide.max(0.0) * tall.max(0.0)
            })
            .sum();
        // A head is not always at the top, so the rest of the subject counts
        // as well.
        let under = subject
            .points
            .iter()
            .filter(|&&(x, y)| over.iter().any(|r| r.contains(across(x), down(y))))
            .count();
        hidden > 0.17 * head.w * head.h || under as f32 > 0.25 * subject.points.len() as f32
    }
}

/// Where the glyphs of a text are, which may be well inside its box.
fn inked(props: &Props, p: &Placement) -> Rect {
    let size = props.font_size * p.scale;
    match with_text(|t| t.path(props, size, p.rect.w)) {
        Some(path) => {
            let b = path.bounds();
            Rect::new(p.rect.x + b.x(), p.rect.y + b.y(), b.width(), b.height())
        }
        None => p.rect,
    }
}

/// What a photo is of, in fractions of it.
#[derive(Clone)]
pub(crate) struct Subject {
    /// The part that must not be covered at all, such as a face.
    pub(crate) head: Rect,
    /// Points spread over the whole of it. Empty where it was not found.
    points: Vec<(f32, f32)>,
}

thread_local! {
    /// Finding a subject takes a moment, so each picture is looked at once.
    static SUBJECTS: RefCell<HashMap<(u64, usize), Rc<Subject>>> = RefCell::default();
}

/// The part of a picture that must stay in sight. Where the person set a focus,
/// the part around it. Otherwise what stands out in the picture and where its
/// head would be, or the middle when nothing stands out clearly.
pub(crate) fn subject_of(asset: &Asset, focus: [f32; 2]) -> Rc<Subject> {
    if focus != [0.5, 0.5] {
        return Rc::new(Subject {
            head: Rect::new(focus[0] - 0.18, focus[1] - 0.18, 0.36, 0.36),
            points: Vec::new(),
        });
    }
    let key = (asset.id, asset.data.len());
    if let Some(found) = SUBJECTS.with(|s| s.borrow().get(&key).cloned()) {
        return found;
    }
    let found = Rc::new(stands_out(asset).unwrap_or(Subject {
        head: Rect::new(0.32, 0.25, 0.36, 0.38),
        points: Vec::new(),
    }));
    SUBJECTS.with(|s| s.borrow_mut().insert(key, found.clone()));
    found
}

fn stands_out(asset: &Asset) -> Option<Subject> {
    let small = asset.within(800);
    let (w, h) = (small.width(), small.height());
    let image = Image::from_premultiplied(w, h, small.data().to_vec())?;
    let mask = subject(&image);
    let inside: Vec<(u32, u32)> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| mask.get(x, y) > 127)
        .collect();
    // A subject that is nearly all of the picture, or a speck, says little.
    let share = inside.len() as f32 / (w * h) as f32;
    if !(0.01..=0.75).contains(&share) {
        return None;
    }
    let left = inside.iter().map(|p| p.0).min()?;
    let right = inside.iter().map(|p| p.0).max()?;
    let top = inside.first()?.1;
    let bottom = inside.last()?.1;
    let at = suggest_focus(&image);
    let width = 0.6 * (right - left) as f32 / w as f32;
    let height = 0.4 * (bottom - top) as f32 / h as f32;
    let step = (inside.len() / 500).max(1);
    Some(Subject {
        head: Rect::new(at.x - width / 2.0, at.y - height / 2.0, width, height),
        points: inside
            .iter()
            .step_by(step)
            .map(|&(x, y)| ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32))
            .collect(),
    })
}

fn luminance(c: Rgba) -> f32 {
    let linear = |v: u8| (f32::from(v) / 255.0).powf(2.2);
    0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
}

/// Whether a colour would be hard to read on the shade.
fn dark(c: Rgba) -> bool {
    luminance(c) < 0.35
}

/// A shade from the side of a `w` by `h` canvas that `words` are nearest to,
/// as far as they reach and then fading out.
fn shade(words: Rect, w: f32, h: f32) -> GradientOverlay {
    // How far into the canvas the words reach from each side, and the angle of
    // a gradient that starts there.
    let sides = [
        ((h - words.y) / h, 90.0),
        (words.bottom() / h, 270.0),
        (words.right() / w, 0.0),
        ((w - words.x) / w, 180.0),
    ];
    let (reach, angle) = sides
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or((1.0, 90.0));
    let reach = reach.clamp(0.0, 1.0);
    let stops = if reach > 0.8 {
        vec![(0.0, SHADE), (1.0, SHADE)]
    } else {
        let clear = (reach + 0.3).min(1.0);
        vec![(0.0, SHADE), (reach, SHADE), (clear, [255, 255, 255])]
    };
    GradientOverlay {
        blend: BlendMode::Multiply,
        stops,
        angle,
        ..GradientOverlay::default()
    }
}
