//! Image Trace: turns a picture layer into filled paths, one for each colour,
//! traced separately from what each format shows of the picture.

use std::sync::Arc;
use tandem_i18n::{tr, trf};

use serde::{Deserialize, Serialize};
use tiny_skia::Pixmap;
use vector_tools::contour::{self, ContourOptions};
use vector_tools::kurbo::Affine;
use vector_tools::{FillRule, Path};

use crate::asset::Asset;
use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
use crate::outline::differs;
use crate::photo;
use crate::props::{Prop, Props, Rgba, Value};

/// The longest side, in pixels, that a picture is traced at.
const SIDE: f32 = 1024.0;
/// The most colours a trace keeps.
pub const MAX_COLORS: u8 = 32;
/// Palette colours nearer to each other than this are one colour.
const SAME_COLOR: i32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Trace {
    /// The parts darker than `threshold` (0 to 255) as one black shape.
    BlackAndWhite { threshold: u8 },
    /// Up to `count` flat colours, one shape for each. Good for logos and
    /// drawings; photographs come out as posters.
    Colors { count: u8 },
}

type Rgb = [u8; 3];

/// The picture's pixels as straight colour, `None` where it is see-through.
fn pixels(picture: &Pixmap) -> Vec<Option<Rgb>> {
    picture
        .pixels()
        .iter()
        .map(|p| {
            (p.alpha() >= 128).then(|| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue()]
            })
        })
        .collect()
}

fn distance(a: Rgb, b: Rgb) -> i32 {
    a.iter()
        .zip(b)
        .map(|(&a, b)| (i32::from(a) - i32::from(b)).pow(2))
        .sum()
}

fn nearest(palette: &[Rgb], c: Rgb) -> usize {
    (0..palette.len())
        .min_by_key(|&i| distance(palette[i], c))
        .unwrap_or(0)
}

/// Up to `count` colours that stand for `colors`, the most used first: median
/// cut, settled by a few rounds of k-means.
fn palette(colors: &[Rgb], count: usize) -> Vec<Rgb> {
    if colors.is_empty() {
        return Vec::new();
    }
    // Every few pixels are plenty to choose colours by.
    let step = colors.len() / 40_000 + 1;
    let sample: Vec<Rgb> = colors.iter().copied().step_by(step).collect();
    let spread = |b: &[Rgb]| {
        (0..3)
            .map(|c| {
                let low = b.iter().map(|p| p[c]).min().unwrap_or(0);
                let high = b.iter().map(|p| p[c]).max().unwrap_or(0);
                (high - low, c)
            })
            .max()
            .unwrap_or((0, 0))
    };
    let mut boxes = vec![sample.clone()];
    while boxes.len() < count {
        let widest = (0..boxes.len()).max_by_key(|&i| {
            let (wide, _) = spread(&boxes[i]);
            (wide, boxes[i].len())
        });
        let Some(i) = widest else { break };
        let (wide, channel) = spread(&boxes[i]);
        if wide == 0 {
            break;
        }
        let mut whole = boxes.swap_remove(i);
        whole.sort_by_key(|p| p[channel]);
        // Split between two different values, as near the middle as there is.
        let middle = whole[whole.len() / 2][channel];
        let mut at = whole.partition_point(|p| p[channel] < middle);
        if at == 0 {
            at = whole.partition_point(|p| p[channel] <= middle);
        }
        let upper = whole.split_off(at);
        boxes.extend([whole, upper]);
    }
    let mean = |sum: [u64; 3], n: u64| sum.map(|s| ((s + n / 2) / n) as u8);
    let average = |b: &[Rgb]| {
        let mut sum = [0u64; 3];
        for p in b {
            for (s, &v) in sum.iter_mut().zip(p) {
                *s += u64::from(v);
            }
        }
        mean(sum, b.len().max(1) as u64)
    };
    let mut palette: Vec<Rgb> = boxes.iter().map(|b| average(b)).collect();
    let mut used = vec![0u64; palette.len()];
    for _ in 0..6 {
        let mut sums = vec![[0u64; 3]; palette.len()];
        used = vec![0; palette.len()];
        for &p in &sample {
            let i = nearest(&palette, p);
            used[i] += 1;
            for (s, &v) in sums[i].iter_mut().zip(&p) {
                *s += u64::from(v);
            }
        }
        for i in 0..palette.len() {
            if used[i] > 0 {
                palette[i] = mean(sums[i], used[i]);
            }
        }
    }
    let mut ranked: Vec<(u64, Rgb)> = used.into_iter().zip(palette).filter(|c| c.0 > 0).collect();
    ranked.sort_by_key(|c| std::cmp::Reverse(c.0));
    let mut kept: Vec<Rgb> = Vec::new();
    for (_, c) in ranked {
        if kept.iter().all(|&k| distance(k, c) > SAME_COLOR.pow(2)) {
            kept.push(c);
        }
    }
    kept
}

/// The colours of the pixels that look like their four neighbours, so that the
/// soft edges between two colours do not become colours of their own. All the
/// colours when hardly any pixel is like that, as in grain.
fn flat_colors(pixels: &[Option<Rgb>], width: usize) -> Vec<Rgb> {
    let flat: Vec<Rgb> = (0..pixels.len())
        .filter_map(|i| {
            let c = pixels[i]?;
            let alike = |j: usize| {
                pixels
                    .get(j)
                    .copied()
                    .flatten()
                    .is_some_and(|n| distance(n, c) <= (SAME_COLOR / 2).pow(2))
            };
            let inside = i % width > 0 && i % width + 1 < width && i >= width;
            (inside && alike(i - 1) && alike(i + 1) && alike(i - width) && alike(i + width))
                .then_some(c)
        })
        .collect();
    if flat.len() * 10 >= pixels.iter().flatten().count() {
        flat
    } else {
        pixels.iter().flatten().copied().collect()
    }
}

/// What one pixel is made of: a palette colour, or two of them mixed, as on
/// the soft edge between them. `share` is how much is the second.
#[derive(Clone, Copy)]
struct Mix {
    first: usize,
    second: usize,
    share: f32,
}

fn mix_of(palette: &[Rgb], c: Rgb) -> Mix {
    let plain = nearest(palette, c);
    let mut best = Mix {
        first: plain,
        second: plain,
        share: 0.0,
    };
    let mut off = distance(palette[plain], c) as f32;
    // A colour of the palette itself is not taken for a mix of two others.
    if off <= (SAME_COLOR / 2).pow(2) as f32 {
        return best;
    }
    let float = |c: Rgb| c.map(f32::from);
    let p = float(c);
    for i in 0..palette.len() {
        for j in i + 1..palette.len() {
            let (a, b) = (float(palette[i]), float(palette[j]));
            let along: [f32; 3] = std::array::from_fn(|k| b[k] - a[k]);
            let length: f32 = along.iter().map(|v| v * v).sum();
            if length <= 0.0 {
                continue;
            }
            let dot: f32 = (0..3).map(|k| (p[k] - a[k]) * along[k]).sum();
            let share = (dot / length).clamp(0.0, 1.0);
            let miss: f32 = (0..3)
                .map(|k| (p[k] - a[k] - along[k] * share).powi(2))
                .sum();
            if miss < off {
                off = miss;
                best = Mix {
                    first: i,
                    second: j,
                    share,
                };
            }
        }
    }
    best
}

/// How much of each pixel is covered by the palette colours from each one up,
/// one field for each colour.
fn coverage(picture: &Pixmap, palette: &[Rgb]) -> Vec<Vec<f32>> {
    let mut fields = vec![vec![0.0; picture.pixels().len()]; palette.len()];
    if palette.is_empty() {
        return fields;
    }
    // Pixels alike to five bits a channel are worked out once.
    let mut known: Vec<Option<Mix>> = vec![None; 1 << 15];
    for (at, pixel) in picture.pixels().iter().enumerate() {
        let alpha = f32::from(pixel.alpha()) / 255.0;
        if alpha <= 0.0 {
            continue;
        }
        let c = pixel.demultiply();
        let c = [c.red(), c.green(), c.blue()];
        let key = c.iter().fold(0, |k, &v| k << 5 | usize::from(v >> 3));
        let mix = *known[key].get_or_insert_with(|| mix_of(palette, c));
        for (k, field) in fields.iter_mut().enumerate() {
            let first = if mix.first >= k { 1.0 - mix.share } else { 0.0 };
            let second = if mix.second >= k { mix.share } else { 0.0 };
            field[at] = (first + second) * alpha;
        }
    }
    fields
}

/// The least (`grow` false) or greatest value within `radius` of each pixel.
fn spread(field: &[f32], width: usize, radius: usize, grow: bool) -> Vec<f32> {
    let pick = if grow { f32::max } else { f32::min };
    let height = field.len() / width.max(1);
    let mut out = field.to_vec();
    let mut line = Vec::new();
    let mut pass = |out: &mut [f32], start: usize, step: usize, len: usize| {
        line.clear();
        line.extend((0..len).map(|i| out[start + i * step]));
        for i in 0..len {
            let near = &line[i.saturating_sub(radius)..(i + radius + 1).min(len)];
            out[start + i * step] = near.iter().copied().fold(line[i], pick);
        }
    };
    for y in 0..height {
        pass(&mut out, y * width, 1, width);
    }
    for x in 0..width {
        pass(&mut out, x, width, height);
    }
    out
}

/// Draws each shape back under the ones above it, except where its own colour
/// is beside them. Two outlines of one edge are never quite alike, and the
/// lower colour would show as a thin rim.
fn tuck_under(fields: &mut [Vec<f32>], width: usize, radius: usize) {
    for k in 1..fields.len() {
        let (lower, above) = fields.split_at_mut(k + 1);
        let (Some(field), Some(next)) = (lower.last_mut(), above.first()) else {
            continue;
        };
        let own: Vec<f32> = field
            .iter()
            .zip(next)
            .map(|(&all, &upper)| if all - upper > 0.5 { 1.0 } else { 0.0 })
            .collect();
        // Specks of noise are not a colour beside: they go first.
        let own = spread(&own, width, 1, false);
        let beside = spread(&own, width, radius * 2 + 1, true);
        let inner = spread(field, width, radius, false);
        for ((value, beside), inner) in field.iter_mut().zip(beside).zip(inner) {
            if beside < 0.5 {
                *value = inner;
            }
        }
    }
}

/// The outline of the covered part of a `width` wide field, in a 1 by 1 box.
/// `enlarged` is how many traced pixels stand for one of the picture's own.
fn outline(field: Vec<f32>, width: u32, height: u32, enlarged: f32) -> Option<Path> {
    let (w, h) = (width as usize, height as usize);
    let options = ContourOptions {
        tolerance: f64::from(enlarged * 0.3).clamp(1.0, 2.5),
        corner_angle_deg: 50.0,
        smallest: f64::from(enlarged * enlarged).clamp(12.0, 80.0),
    };
    let path = contour::outlines(&field, w, h, options);
    if path.subpaths.is_empty() {
        return None;
    }
    let unit = Affine::scale_non_uniform(1.0 / f64::from(width), 1.0 / f64::from(height));
    let mut path = path.transformed(unit);
    path.fill_rule = FillRule::EvenOdd;
    Some(path)
}

/// The picture as a box of shape `w` to `h` shows it, at tracing size.
fn view(asset: &Arc<Asset>, props: &Props, w: f32, h: f32) -> Option<Arc<Pixmap>> {
    let k = SIDE / w.max(h);
    photo::picture(asset, props, w * k, h * k)
}

/// The colours of a trace, bottom first, and each one's outline.
struct Traced {
    colors: Vec<Rgb>,
    outlines: Vec<Option<Path>>,
}

/// Traces one view. `colors` is the palette to keep to, chosen from this view
/// when empty.
fn traced(picture: &Pixmap, trace: Trace, colors: &[Rgb], enlarged: f32) -> Traced {
    let (width, height) = (picture.width(), picture.height());
    let count = match trace {
        Trace::Colors { count } => count,
        Trace::BlackAndWhite { threshold } => {
            // Half covered exactly at the threshold, and softly either side.
            let dark = picture
                .pixels()
                .iter()
                .map(|p| {
                    let c = p.demultiply();
                    let light = 0.299 * f32::from(c.red())
                        + 0.587 * f32::from(c.green())
                        + 0.114 * f32::from(c.blue());
                    let dark = (0.5 + (f32::from(threshold) - light) / 64.0).clamp(0.0, 1.0);
                    dark * f32::from(p.alpha()) / 255.0
                })
                .collect();
            return Traced {
                colors: vec![[0, 0, 0]],
                outlines: vec![outline(dark, width, height, enlarged)],
            };
        }
    };
    let colors = if colors.is_empty() {
        let seen = flat_colors(&pixels(picture), width as usize);
        palette(&seen, usize::from(count.clamp(2, MAX_COLORS)))
    } else {
        colors.to_vec()
    };
    // Each shape also covers those above it, so no gaps show between them.
    let mut fields = coverage(picture, &colors);
    let rim = (enlarged.round() as usize).clamp(2, 4);
    tuck_under(&mut fields, width as usize, rim);
    let outlines = fields
        .into_iter()
        .map(|field| outline(field, width, height, enlarged))
        .collect();
    Traced { colors, outlines }
}

impl Document {
    /// Traces a picture layer into path layers above it, grouped, and hides the
    /// picture. With scope "all" every format traces what it shows; with
    /// "this format" only the target changes. Returns the new layers.
    pub fn trace(
        &mut self,
        id: LayerId,
        trace: Trace,
        format: FormatId,
        scope: Scope,
    ) -> Result<Vec<LayerId>, String> {
        let index = self.layer_index(id).ok_or(tr("The layer disappeared"))?;
        let layer = self.layers[index].clone();
        if layer.kind != LayerKind::Image {
            return Err(tr("Only pictures can be traced.").into());
        }
        if layer.locked {
            return Err(trf!("{name} is locked.", name = layer.name));
        }
        if self.clipped_above(index) > 0 {
            return Err(tr("Release the clipping mask on this picture first.").into());
        }
        // The format whose view gives the colours and the shared outline.
        let lead = match scope {
            Scope::Format => format,
            Scope::All if layer.placements.contains_key(&layer.home) => layer.home,
            Scope::All => format,
        };
        let formats = layer
            .placements
            .keys()
            .copied()
            .filter(|&f| scope == Scope::All || f == format);
        let mut views: Vec<FormatId> = std::iter::once(lead)
            .chain(formats.filter(|&f| f != lead))
            .collect();
        views.retain(|f| layer.placements.contains_key(f));

        let mut colors: Vec<Rgb> = Vec::new();
        let mut done: Vec<(FormatId, Vec<Option<Path>>)> = Vec::new();
        // The last view traced, so that formats showing the same are not redone.
        let mut seen: Vec<(Arc<Pixmap>, usize)> = Vec::new();
        for f in views {
            let placement = &layer.placements[&f];
            let props = layer.props(f);
            let asset = props
                .asset
                .and_then(|a| self.assets.iter().find(|r| r.0.id == a))
                .map(|r| r.0.clone())
                .ok_or(tr("That picture is missing."))?;
            let (w, h) = (placement.rect.w, placement.rect.h);
            let picture =
                view(&asset, &props, w, h).ok_or(tr("That picture could not be read."))?;
            let same = seen
                .iter()
                .find(|(p, _)| p.width() == picture.width() && p.data() == picture.data());
            let outlines = match same {
                Some(&(_, i)) => done[i].1.clone(),
                None => {
                    let longest = picture.width().max(picture.height()) as f32;
                    let enlarged = longest / asset.width().max(asset.height()).max(1) as f32;
                    let result = traced(&picture, trace, &colors, enlarged.max(1.0));
                    colors = result.colors;
                    seen.push((picture, done.len()));
                    result.outlines
                }
            };
            done.push((f, outlines));
        }
        let Some((_, shared)) = done.first().cloned() else {
            return Err(tr("The picture does not show in this format.").into());
        };
        if shared.iter().all(Option::is_none) {
            return Err(tr("There is nothing to trace in this picture.").into());
        }

        let mut made = Vec::new();
        for (k, &[r, g, b]) in colors.iter().enumerate() {
            // A colour that no traced format has gets no layer.
            if done
                .iter()
                .all(|(_, o)| o.get(k).is_none_or(Option::is_none))
            {
                continue;
            }
            let fill: Rgba = [r, g, b, 255];
            let mut shape = layer.clone();
            shape.id = self.take_id();
            shape.kind = LayerKind::Path;
            shape.name = trf!(
                "{name} trace {number}",
                name = layer.name,
                number = made.len() + 1
            );
            let first = shared.get(k).cloned().flatten();
            let spare = done.iter().find_map(|(_, o)| o.get(k).cloned().flatten());
            shape.shared = Props {
                fill,
                outline: first.clone().or(spare),
                visible: layer.shared.visible && scope == Scope::All,
                opacity: layer.shared.opacity,
                blend: layer.shared.blend,
                effects: layer.shared.effects.clone(),
                ..Props::default()
            };
            for (f, p) in shape.placements.iter_mut() {
                let before = layer.props(*f);
                p.overrides = Default::default();
                let traced = done.iter().find(|d| d.0 == *f);
                let own = traced.and_then(|(_, o)| o.get(k).cloned().flatten());
                match (&own, &shape.shared.outline) {
                    (Some(own), Some(shared)) if differs(own, shared) => {
                        p.overrides.set(Value::Outline(Some(own.clone())));
                    }
                    _ => {}
                }
                let missing = traced.is_some() && own.is_none();
                let visible = before.visible && !missing && (scope == Scope::All || *f == format);
                if visible != shape.shared.visible {
                    p.overrides.set(Value::Visible(visible));
                }
                for prop in [Prop::Opacity, Prop::BlendMode, Prop::Effects] {
                    if layer.placements[f].overrides.has(prop) {
                        p.overrides.set(before.get(prop));
                    }
                }
            }
            let at = index + 1 + made.len();
            made.push(shape.id);
            self.layers.insert(at, shape);
        }

        let image = &mut self.layers[index];
        match scope {
            Scope::All => {
                image.shared.visible = false;
                for p in image.placements.values_mut() {
                    p.overrides.clear(Prop::Visible);
                }
            }
            Scope::Format => {
                if let Some(p) = image.placements.get_mut(&format) {
                    p.overrides.set(Value::Visible(false));
                }
            }
        }
        if made.len() > 1 {
            self.group_layers(&made)?;
        }
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::text::TextEngine;

    /// A see-through picture with soft edges: a red ring around a blue square.
    fn logo() -> Vec<u8> {
        let large = image::RgbaImage::from_fn(800, 800, |x, y| {
            let (dx, dy) = (x as i32 - 400, y as i32 - 400);
            let d = dx * dx + dy * dy;
            if dx.abs() < 101 && dy.abs() < 101 {
                image::Rgba([20, 40, 200, 255])
            } else if (240 * 240..360 * 360).contains(&d) {
                image::Rgba([220, 30, 40, 255])
            } else if d < 240 * 240 {
                image::Rgba([250, 250, 240, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        });
        let picture =
            image::imageops::resize(&large, 200, 200, image::imageops::FilterType::Triangle);
        let mut png = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
        png.into_inner()
    }

    fn setup() -> (Document, FormatId, FormatId, LayerId) {
        let mut doc = Document::default();
        let feed = doc.add_format("Feed", 1080, 1350);
        let story = doc.add_format("Story", 1080, 1920);
        let asset = doc.add_asset(Asset::decode("logo.png", logo()).unwrap());
        let props = Props {
            asset: Some(asset),
            ..Props::default()
        };
        let id = doc.add_layer(
            LayerKind::Image,
            feed,
            Rect::new(100.0, 100.0, 400.0, 400.0),
            props,
        );
        (doc, feed, story, id)
    }

    fn pixel(doc: &Document, format: FormatId, x: u32, y: u32) -> [u8; 3] {
        let mut text = TextEngine::bundled_only();
        let picture = crate::render::render_format(doc, format, &mut text, 1.0).unwrap();
        let p = picture.pixel(x, y).unwrap();
        [p.red(), p.green(), p.blue()]
    }

    fn near(a: [u8; 3], b: [u8; 3]) -> bool {
        distance(a, b) < 20 * 20
    }

    #[test]
    fn a_logo_becomes_one_shape_for_each_colour_that_looks_like_it() {
        let (mut doc, feed, story, id) = setup();
        let made = doc
            .trace(id, Trace::Colors { count: 6 }, feed, Scope::All)
            .unwrap();
        assert_eq!(made.len(), 3);
        assert!(!doc.layer(id).unwrap().props(feed).visible);
        assert!(doc.layer(made[0]).unwrap().group.is_some());
        for f in [feed, story] {
            let r = doc.layer(made[0]).unwrap().placements[&f].rect;
            let at =
                |u: f32, v: f32| pixel(&doc, f, (r.x + r.w * u) as u32, (r.y + r.h * v) as u32);
            assert!(near(at(0.5, 0.5), [20, 40, 200]), "{:?}", at(0.5, 0.5));
            assert!(near(at(0.5, 0.12), [220, 30, 40]), "{:?}", at(0.5, 0.12));
            assert!(near(at(0.5, 0.3), [250, 250, 240]), "{:?}", at(0.5, 0.3));
            // Outside the ring the board shows through.
            assert!(
                near(at(0.04, 0.04), [255, 255, 255]),
                "{:?}",
                at(0.04, 0.04)
            );
        }
    }

    #[test]
    fn black_and_white_in_one_format_leaves_the_others() {
        let (mut doc, feed, story, id) = setup();
        let trace = Trace::BlackAndWhite { threshold: 128 };
        let made = doc.trace(id, trace, feed, Scope::Format).unwrap();
        assert_eq!(made.len(), 1);
        let shape = doc.layer(made[0]).unwrap();
        assert!(shape.props(feed).visible && !shape.props(story).visible);
        let image = doc.layer(id).unwrap();
        assert!(!image.props(feed).visible && image.props(story).visible);
    }

    #[test]
    fn only_pictures_can_be_traced() {
        let (mut doc, feed, _, _) = setup();
        let rect = doc.add_layer(LayerKind::Rect, feed, Rect::default(), Props::default());
        assert!(
            doc.trace(rect, Trace::Colors { count: 4 }, feed, Scope::All)
                .is_err()
        );
    }
}
