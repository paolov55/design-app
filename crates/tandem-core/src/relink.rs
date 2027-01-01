//! Putting a newer version of a picture wherever the old one is used: every
//! layer, in every format, and the symbols they came from.

use crate::geom::Rect;
use crate::model::{Document, Layer, LayerKind};
use crate::props::{FillStyle, Overrides, Props, Value};

impl Document {
    /// Shows picture `new` wherever picture `old` was shown. Crops, masks and
    /// photo edits stay. A picture that showed whole, and changed its
    /// proportions, is fitted into the box it had.
    pub fn update_picture(&mut self, old: u64, new: u64) {
        let proportions = |id| {
            self.asset(id)
                .map(|a| a.width() as f32 / a.height().max(1) as f32)
        };
        let shapes = proportions(old).zip(proportions(new));
        if let Some((before, after)) = shapes
            && (after / before - 1.0).abs() > 0.005
        {
            for layer in &mut self.layers {
                refit(layer, old, before, after);
            }
            for symbol in &mut self.symbols {
                for layer in &mut symbol.layers {
                    refit(layer, old, before, after);
                }
            }
        }
        for layer in &mut self.layers {
            repoint(layer, old, new);
        }
        for symbol in &mut self.symbols {
            for layer in &mut symbol.layers {
                repoint(layer, old, new);
            }
            let values = symbol
                .variants
                .iter_mut()
                .flat_map(|v| v.parts.values_mut());
            for value in values.flatten() {
                match value {
                    Value::Asset(asset) if *asset == Some(old) => *asset = Some(new),
                    Value::FillStyle(style) => swap_pattern(style, old, new),
                    _ => {}
                }
            }
        }
    }
}

/// Gives the boxes that show the whole of `old` the new proportions, around the
/// same centres and no larger. Boxes that crop it are left: the new picture
/// fills them as the old one did.
fn refit(layer: &mut Layer, old: u64, before: f32, after: f32) {
    if layer.kind != LayerKind::Image {
        return;
    }
    let plain = Props::default();
    let whole: Vec<_> = (layer.placements.iter())
        .filter(|(format, p)| {
            let props = layer.props(**format);
            props.asset == Some(old)
                && props.framing == plain.framing
                && (p.rect.w / p.rect.h.max(f32::EPSILON) / before - 1.0).abs() < 0.02
        })
        .map(|(format, _)| *format)
        .collect();
    for format in whole {
        if let Some(p) = layer.placements.get_mut(&format) {
            let Rect { x, y, w, h } = p.rect;
            let (width, height) = if after > w / h {
                (w, w / after)
            } else {
                (h * after, h)
            };
            p.rect = Rect::new(x + (w - width) / 2.0, y + (h - height) / 2.0, width, height);
        }
    }
}

fn repoint(layer: &mut Layer, old: u64, new: u64) {
    if layer.shared.asset == Some(old) {
        layer.shared.asset = Some(new);
    }
    swap_pattern(&mut layer.shared.fill_style, old, new);
    let in_format = |o: &mut Overrides| {
        if o.asset == Some(Some(old)) {
            o.asset = Some(Some(new));
        }
        if let Some(style) = &mut o.fill_style {
            swap_pattern(style, old, new);
        }
    };
    for p in layer.placements.values_mut() {
        in_format(&mut p.overrides);
        in_format(&mut p.styled);
    }
}

fn swap_pattern(style: &mut FillStyle, old: u64, new: u64) {
    if let FillStyle::Pattern(pattern) = style
        && pattern.asset == old
    {
        pattern.asset = new;
    }
}

#[cfg(test)]
mod tests {
    use crate::asset::Asset;
    use crate::command::{Command, Target};
    use crate::geom::Rect;
    use crate::model::{Document, Scope};
    use crate::props::Props;
    use std::sync::Arc;

    fn picture(width: u32, height: u32) -> Arc<Asset> {
        let mut data = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(width, height)
            .write_to(&mut data, image::ImageFormat::Png)
            .unwrap();
        Arc::new(Asset::decode("logo.png", data.into_inner()).unwrap())
    }

    #[test]
    fn a_newer_picture_reaches_every_format() {
        let mut doc = Document::new_social();
        let [first, second] = [doc.formats[0].id, doc.formats[1].id];
        let target = Target {
            format: first,
            scope: Scope::All,
        };
        let add = Command::AddImage {
            asset: picture(40, 40),
            rect: Rect::new(100.0, 100.0, 200.0, 200.0),
            name: None,
        };
        let id = add.apply(&mut doc, target).unwrap()[0];
        let old = doc.layer(id).unwrap().shared.asset.unwrap();
        for (format, rect) in [
            (first, Rect::new(100.0, 100.0, 200.0, 200.0)),
            // This one crops the picture.
            (second, Rect::new(0.0, 0.0, 300.0, 100.0)),
        ] {
            let layer = doc.layer_mut(id).unwrap();
            layer.placements.get_mut(&format).unwrap().rect = rect;
        }
        let update = Command::UpdatePicture {
            old,
            asset: picture(80, 40),
        };
        update.apply(&mut doc, target).unwrap();

        let layer = doc.layer(id).unwrap();
        let new = layer.props(first).asset.unwrap();
        assert_ne!(new, old);
        assert_eq!(layer.props(second).asset, Some(new));
        assert_eq!(
            layer.placements[&first].rect,
            Rect::new(100.0, 150.0, 200.0, 100.0)
        );
        assert_eq!(
            layer.placements[&second].rect,
            Rect::new(0.0, 0.0, 300.0, 100.0)
        );
        assert_eq!(layer.props(first).framing, Props::default().framing);
    }
}
