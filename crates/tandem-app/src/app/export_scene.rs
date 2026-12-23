//! Describes a format as shapes, text and images for PDF and SVG, following
//! what `tandem_core::render` draws on the canvas.

use std::collections::HashMap;
use std::sync::Arc;

use design_export::Raster;
use design_export::scene::{
    Align, Blend as SceneBlend, Content, FontFace, ImageBox, ImageData, LineJoin, Node, Paint,
    PathCmd, Scene, Shape, Stroke, Text, TextRun, Transform,
};
use tandem_core::render::layer_rect;
use tandem_core::text::{FAKE_ITALIC_DEGREES, FontId, TextPiece};
use tandem_core::{
    Asset, Blend, Document, Format, LayerKind, Props, Rect, Rgba, TextAlign, TextEngine,
};

/// Builds scenes, sharing fonts and images between formats.
#[derive(Default)]
pub(super) struct SceneBuilder {
    fonts: HashMap<FontId, Option<FontFace>>,
    images: HashMap<u64, ImageData>,
    /// Layers whose text had to become shapes.
    pub outlined: Vec<String>,
}

fn with_opacity(c: Rgba, opacity: f32) -> Rgba {
    let a = (f32::from(c[3]) * opacity.clamp(0.0, 1.0)).round() as u8;
    [c[0], c[1], c[2], a]
}

fn blend(blend: Blend) -> SceneBlend {
    match blend {
        Blend::Normal => SceneBlend::Normal,
        Blend::Multiply => SceneBlend::Multiply,
        Blend::Screen => SceneBlend::Screen,
        Blend::Overlay => SceneBlend::Overlay,
        Blend::Darken => SceneBlend::Darken,
        Blend::Lighten => SceneBlend::Lighten,
        Blend::SoftLight => SceneBlend::SoftLight,
        Blend::Difference => SceneBlend::Difference,
    }
}

fn image_data(asset: &Asset) -> Option<ImageData> {
    if asset.original_is_faithful() {
        let data = Arc::new(asset.data.clone());
        Some(if asset.data.starts_with(b"\x89PNG") {
            ImageData::Png(data)
        } else {
            ImageData::Jpeg(data)
        })
    } else {
        let pixels = asset.mips.first()?;
        let raster = Raster::from_premultiplied_rgba8(
            pixels.width(),
            pixels.height(),
            pixels.data().to_vec(),
        )
        .ok()?;
        Some(ImageData::Pixels(Arc::new(raster)))
    }
}

fn path_commands(path: &tiny_skia::Path, dx: f32, dy: f32) -> Vec<PathCmd> {
    use tiny_skia::PathSegment as S;
    path.segments()
        .map(|segment| match segment {
            S::MoveTo(p) => PathCmd::MoveTo(p.x + dx, p.y + dy),
            S::LineTo(p) => PathCmd::LineTo(p.x + dx, p.y + dy),
            S::QuadTo(c, p) => PathCmd::QuadTo(c.x + dx, c.y + dy, p.x + dx, p.y + dy),
            S::CubicTo(a, b, p) => {
                PathCmd::CubicTo(a.x + dx, a.y + dy, b.x + dx, b.y + dy, p.x + dx, p.y + dy)
            }
            S::Close => PathCmd::Close,
        })
        .collect()
}

impl SceneBuilder {
    pub fn scene(&mut self, doc: &Document, format: &Format, text: &mut TextEngine) -> Scene {
        let (width, height) = format.size();
        let mut scene = Scene {
            width,
            height,
            background: Some(doc.background_of(format.id)),
            fonts: Vec::new(),
            nodes: Vec::new(),
        };
        // Which entry of `scene.fonts` each font has.
        let mut used: HashMap<FontId, usize> = HashMap::new();
        for layer in &doc.layers {
            let Some(placement) = layer.placements.get(&format.id) else {
                continue;
            };
            let props = layer.props(format.id);
            if !props.visible || props.opacity <= 0.0 {
                continue;
            }
            let node = if layer.kind == LayerKind::Text {
                let Some(rect) = layer_rect(text, layer, format.id) else {
                    continue;
                };
                let pieces =
                    text.pieces(&props, props.font_size * placement.scale, placement.rect.w);
                self.text_node(
                    &layer.name,
                    &props,
                    rect,
                    placement.scale,
                    pieces,
                    text,
                    &mut scene.fonts,
                    &mut used,
                )
            } else {
                self.shape_node(
                    doc,
                    &layer.name,
                    layer.kind,
                    &props,
                    placement.rect,
                    placement.scale,
                )
            };
            if let Some(mut node) = node {
                node.blend = blend(props.blend);
                scene.nodes.push(node);
            }
        }
        scene
    }

    fn shape_node(
        &mut self,
        doc: &Document,
        name: &str,
        kind: LayerKind,
        props: &Props,
        rect: Rect,
        scale: f32,
    ) -> Option<Node> {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return None;
        }
        let Rect { x, y, w, h } = rect;
        let shape = if kind == LayerKind::Ellipse {
            Shape::Ellipse {
                cx: x + w / 2.0,
                cy: y + h / 2.0,
                rx: w / 2.0,
                ry: h / 2.0,
            }
        } else {
            Shape::Rect {
                x,
                y,
                w,
                h,
                radius: props.corner_radius * scale,
            }
        };
        let stroke = (props.stroke_width * scale > 0.0 && props.stroke[3] > 0).then(|| {
            Stroke::new(
                with_opacity(props.stroke, props.opacity),
                props.stroke_width * scale,
            )
        });

        let asset = props.asset.and_then(|id| doc.asset(id));
        if let (LayerKind::Image, Some(asset)) = (kind, asset) {
            let data = match self.images.get(&asset.id) {
                Some(data) => data.clone(),
                None => {
                    let data = image_data(asset)?;
                    self.images.insert(asset.id, data.clone());
                    data
                }
            };
            // Cover the box, cropping what does not fit.
            let (iw, ih) = (asset.width() as f32, asset.height() as f32);
            let cover = (w / iw).max(h / ih);
            let mut image = Node::new(
                name,
                Content::Image(ImageBox {
                    data,
                    x: x + (w - iw * cover) / 2.0,
                    y: y + (h - ih * cover) / 2.0,
                    w: iw * cover,
                    h: ih * cover,
                }),
            );
            image.clip = Some(shape.clone());
            image.opacity = props.opacity;
            return Some(match stroke {
                None => image,
                Some(stroke) => {
                    let outline = Node::new(
                        format!("{name} outline"),
                        Content::Shape {
                            shape,
                            fill: None,
                            even_odd: false,
                            stroke: Some(stroke),
                        },
                    );
                    Node::new(name, Content::Group(vec![image, outline]))
                }
            });
        }

        let fill =
            (props.fill[3] > 0).then(|| Paint::Solid(with_opacity(props.fill, props.opacity)));
        (fill.is_some() || stroke.is_some()).then(|| {
            Node::new(
                name,
                Content::Shape {
                    shape,
                    fill,
                    even_odd: false,
                    stroke,
                },
            )
        })
    }

    fn font(
        &mut self,
        id: FontId,
        text: &TextEngine,
        fonts: &mut Vec<FontFace>,
        used: &mut HashMap<FontId, usize>,
    ) -> Option<usize> {
        if let Some(index) = used.get(&id) {
            return Some(*index);
        }
        let face = self
            .fonts
            .entry(id)
            .or_insert_with(|| {
                text.font_file(id).map(|f| FontFace {
                    family: f.family,
                    weight: f.weight,
                    italic: f.italic,
                    data: Arc::new(f.data),
                    index: f.index,
                })
            })
            .clone()?;
        fonts.push(face);
        used.insert(id, fonts.len() - 1);
        Some(fonts.len() - 1)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_node(
        &mut self,
        name: &str,
        props: &Props,
        rect: Rect,
        scale: f32,
        pieces: Vec<TextPiece>,
        text: &TextEngine,
        fonts: &mut Vec<FontFace>,
        used: &mut HashMap<FontId, usize>,
    ) -> Option<Node> {
        let fill = with_opacity(props.fill, props.opacity);
        let outline_width = props.stroke_width * scale;
        let align = match props.align {
            TextAlign::Left => Align::Left,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::Right,
        };
        // The canvas draws the outline first, twice as wide, then the fill
        // over it, so each is its own object here too.
        let mut passes = Vec::new();
        if outline_width > 0.0 && props.stroke[3] > 0 {
            let mut stroke = Stroke::new(
                with_opacity(props.stroke, props.opacity),
                outline_width * 2.0,
            );
            stroke.join = LineJoin::Round;
            passes.push((format!("{name} outline"), [0, 0, 0, 0], Some(stroke)));
        }
        passes.push((name.to_string(), fill, None));

        let mut nodes = Vec::new();
        for (label, color, stroke) in passes {
            let mut runs = Vec::new();
            for piece in &pieces {
                if let Some(path) = &piece.outline {
                    if !self.outlined.iter().any(|n| n == name) {
                        self.outlined.push(name.to_string());
                    }
                    nodes.push(Node::new(
                        label.clone(),
                        Content::Shape {
                            shape: Shape::Path(path_commands(path, rect.x, rect.y)),
                            fill: Some(color.into()),
                            even_odd: false,
                            stroke: stroke.clone(),
                        },
                    ));
                    continue;
                }
                let Some(font) = self.font(piece.font, text, fonts, used) else {
                    continue;
                };
                let baseline = rect.y + piece.baseline;
                let run = TextRun {
                    text: piece.text.clone(),
                    x: rect.x + piece.x,
                    y: baseline,
                    width: Some(piece.width),
                    font,
                    size: piece.size,
                    fill: color.into(),
                    stroke: stroke.clone(),
                    letter_spacing: 0.0,
                    underline: false,
                    strikethrough: false,
                };
                if piece.fake_italic {
                    let slant = FAKE_ITALIC_DEGREES.to_radians().tan();
                    let mut node = Node::new(
                        label.clone(),
                        Content::Text(Text {
                            align,
                            runs: vec![run],
                        }),
                    );
                    node.transform = Transform([1.0, 0.0, -slant, 1.0, slant * baseline, 0.0]);
                    nodes.push(node);
                } else {
                    runs.push(run);
                }
            }
            if !runs.is_empty() {
                nodes.push(Node::new(label, Content::Text(Text { align, runs })));
            }
        }
        match nodes.len() {
            0 => None,
            1 => nodes.pop().map(|mut node| {
                node.name = name.to_string();
                node
            }),
            _ => Some(Node::new(name, Content::Group(nodes))),
        }
    }
}

#[cfg(test)]
mod tests {
    use design_export::{PdfSettings, Severity, SvgSettings, to_pdf, to_svg};

    use super::*;
    use crate::sample;

    #[test]
    fn the_sample_design_loses_nothing_in_pdf_or_svg() {
        let doc = sample::document();
        let mut text = TextEngine::bundled_only();
        let mut builder = SceneBuilder::default();
        for format in &doc.formats {
            let scene = builder.scene(&doc, format, &mut text);
            assert!(!scene.nodes.is_empty());
            let pdf = to_pdf(&[&scene], "Sample", &PdfSettings::default()).unwrap();
            let svg = to_svg(&scene, &SvgSettings::default()).unwrap();
            for note in pdf.notes.iter().chain(&svg.notes) {
                assert!(note.severity != Severity::Lost, "{}", note.message);
            }
        }
    }
}
