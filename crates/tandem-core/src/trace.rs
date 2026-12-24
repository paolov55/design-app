//! Image Trace: turns a picture layer into filled paths, one for each colour,
//! traced separately from what each format shows of the picture.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tiny_skia::Pixmap;
use vector_tools::kurbo::{Affine, BezPath};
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

/// The outline of the `true` pixels of a `width` wide mask, in a 1 by 1 box.
fn outline(mask: &[bool], width: u32, height: u32) -> Result<Option<Path>, String> {
    if !mask.contains(&true) {
        return Ok(None);
    }
    let image = vtracer::ColorImage {
        pixels: mask
            .iter()
            .flat_map(|&on| if on { [0, 0, 0, 255] } else { [255; 4] })
            .collect(),
        width: width as usize,
        height: height as usize,
    };
    let config = vtracer::Config {
        clustering: vtracer::Clustering::Binary,
        ..vtracer::Config::default()
    };
    let traced = config
        .build()
        .and_then(|p| p.run(&image))
        .map_err(|e| format!("The picture could not be traced: {e}"))?;
    let mut bez = BezPath::new();
    let at = |p: vtracer::PointF64| (p.x, p.y);
    for shape in &traced.shapes {
        for sub in &shape.path.subpaths {
            for command in &sub.commands {
                use vtracer::ir::PathCmd as C;
                match *command {
                    C::MoveTo(p) => bez.move_to(at(p)),
                    C::LineTo(p) => bez.line_to(at(p)),
                    C::CubicTo(a, b, p) => bez.curve_to(at(a), at(b), at(p)),
                    C::Close => bez.close_path(),
                }
            }
        }
    }
    if bez.elements().is_empty() {
        return Ok(None);
    }
    bez.apply_affine(Affine::scale_non_uniform(
        1.0 / f64::from(width),
        1.0 / f64::from(height),
    ));
    let mut path = Path::from_bez(&bez);
    // Holes are inner outlines, whichever way they run.
    path.fill_rule = FillRule::EvenOdd;
    Ok(Some(path))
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
fn traced(picture: &Pixmap, trace: Trace, colors: &[Rgb]) -> Result<Traced, String> {
    let pixels = pixels(picture);
    let (width, height) = (picture.width(), picture.height());
    let count = match trace {
        Trace::Colors { count } => count,
        Trace::BlackAndWhite { threshold } => {
            let dark: Vec<bool> = pixels
                .iter()
                .map(|p| {
                    p.is_some_and(|[r, g, b]| {
                        let light = 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b);
                        light < 1000 * u32::from(threshold)
                    })
                })
                .collect();
            return Ok(Traced {
                colors: vec![[0, 0, 0]],
                outlines: vec![outline(&dark, width, height)?],
            });
        }
    };
    let colors = if colors.is_empty() {
        let seen = flat_colors(&pixels, width as usize);
        palette(&seen, usize::from(count.clamp(2, MAX_COLORS)))
    } else {
        colors.to_vec()
    };
    let which: Vec<Option<usize>> = pixels
        .iter()
        .map(|p| p.map(|c| nearest(&colors, c)))
        .collect();
    // Each shape also covers those above it, so no gaps show between them.
    let outlines = (0..colors.len())
        .map(|k| {
            let mask: Vec<bool> = which.iter().map(|w| w.is_some_and(|i| i >= k)).collect();
            outline(&mask, width, height)
        })
        .collect::<Result<_, _>>()?;
    Ok(Traced { colors, outlines })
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
        let index = self.layer_index(id).ok_or("The layer disappeared")?;
        let layer = self.layers[index].clone();
        if layer.kind != LayerKind::Image {
            return Err("Only pictures can be traced.".into());
        }
        if layer.locked {
            return Err(format!("{} is locked.", layer.name));
        }
        if self.clipped_above(index) > 0 {
            return Err("Release the clipping mask on this picture first.".into());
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
                .ok_or("That picture is missing.")?;
            let (w, h) = (placement.rect.w, placement.rect.h);
            let picture = view(&asset, &props, w, h).ok_or("That picture could not be read.")?;
            let same = seen
                .iter()
                .find(|(p, _)| p.width() == picture.width() && p.data() == picture.data());
            let outlines = match same {
                Some(&(_, i)) => done[i].1.clone(),
                None => {
                    let result = traced(&picture, trace, &colors)?;
                    colors = result.colors;
                    seen.push((picture, done.len()));
                    result.outlines
                }
            };
            done.push((f, outlines));
        }
        let Some((_, shared)) = done.first().cloned() else {
            return Err("The picture does not show in this format.".into());
        };
        if shared.iter().all(Option::is_none) {
            return Err("There is nothing to trace in this picture.".into());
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
            shape.name = format!("{} trace {}", layer.name, made.len() + 1);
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
