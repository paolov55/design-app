//! PDF with real shapes, gradients and text.

use std::hash::{Hash, Hasher};
use std::sync::Arc;
use tandem_i18n::{tr, trf};

use krilla::blend::BlendMode;
use krilla::color::{cmyk, rgb};
use krilla::geom::{Path, PathBuilder, Point, Rect, Size, Transform as PdfTransform};
use krilla::image::{BitsPerComponent, CustomImage, Image, ImageColorspace};
use krilla::metadata::Metadata;
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{
    Fill, FillRule, LineCap, LineJoin, LinearGradient, Paint as PdfPaint, RadialGradient,
    SpreadMethod, Stop as PdfStop, Stroke as PdfStroke, StrokeDash,
};
use krilla::surface::Surface;
use krilla::text::{Font, GlyphId, KrillaGlyph};
use krilla::{Document, SerializeSettings};

use crate::color::{CmykConverter, ColorProfile, Model};
use crate::error::ExportError;
use crate::report::{Note, NoteKind, Notes};
use crate::scene::{
    Blend, Color, Content, Effect, FallbackMode, ImageData, Node, Paint, PathCmd, Scene, Shape,
    Stroke, Text, Transform,
};
use crate::text::{self, Face};
use crate::vector::{self, TextMode};

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct PdfSettings {
    /// sRGB, or a CMYK profile for print.
    pub color: ColorProfile,
    pub text: TextMode,
    /// Pixels per inch: 72 makes 1 px one point, 300 suits print.
    pub dpi: f32,
    /// One document with a page per format instead of one file each.
    pub combine: bool,
    /// Millimetres added around each page for the printer to cut into.
    pub bleed_mm: f32,
    /// Draw lines that show where to cut.
    pub crop_marks: bool,
}

impl Default for PdfSettings {
    fn default() -> Self {
        Self {
            color: ColorProfile::Srgb,
            text: TextMode::Editable,
            dpi: 72.0,
            combine: false,
            bleed_mm: 0.0,
            crop_marks: false,
        }
    }
}

#[derive(Debug)]
/// A finished PDF and what it could not keep.
pub struct Pdf {
    pub bytes: Vec<u8>,
    pub notes: Vec<Note>,
}

/// Write one page per scene.
///
/// The scenes are drawn as they are; nothing is rasterized except images and
/// the fallbacks of layers whose effects PDF has no vector form for.
pub fn to_pdf(scenes: &[&Scene], title: &str, settings: &PdfSettings) -> Result<Pdf, ExportError> {
    let pages: Vec<Page<'_>> = scenes.iter().map(|s| Page::whole(s)).collect();
    pages_to_pdf(&pages, title, settings)
}

/// One page: a scene, or an upright strip of one.
pub(crate) struct Page<'a> {
    pub scene: &'a Scene,
    /// Where the page starts across the scene, in the scene's pixels.
    pub left: f32,
    pub width: f32,
}

impl<'a> Page<'a> {
    pub fn whole(scene: &'a Scene) -> Self {
        Page {
            scene,
            left: 0.0,
            width: scene.width,
        }
    }
}

pub(crate) fn pages_to_pdf(
    pages: &[Page<'_>],
    title: &str,
    settings: &PdfSettings,
) -> Result<Pdf, ExportError> {
    if pages.is_empty() {
        return Err(ExportError::Invalid(
            tr("there is nothing to export").into(),
        ));
    }
    if !(settings.dpi.is_finite() && settings.dpi >= 1.0) {
        return Err(ExportError::Invalid(tr("DPI must be at least 1").into()));
    }
    if !(settings.bleed_mm.is_finite() && (0.0..=100.0).contains(&settings.bleed_mm)) {
        return Err(ExportError::Invalid(tr("bleed is 0 to 100 mm").into()));
    }
    let mut notes = Notes::default();
    let mut serialize = SerializeSettings {
        // Tag colors with a profile rather than leaving them device dependent.
        no_device_cs: true,
        ..SerializeSettings::default()
    };
    let target = settings.color.target()?;
    let cmyk = match (&settings.color, &target.model) {
        (ColorProfile::Srgb, _) => None,
        (ColorProfile::Untagged, _) => {
            serialize.no_device_cs = false;
            None
        }
        (_, Model::Cmyk) => {
            let icc = target.icc.as_deref().unwrap_or_default();
            serialize.cmyk_profile = krilla::icc::ICCProfile::new(icc);
            if serialize.cmyk_profile.is_none() {
                return Err(ExportError::Invalid(trf!(
                    "color profile \"{name}\" can't be used in a PDF",
                    name = target.name
                )));
            }
            notes.info(
                NoteKind::Color,
                None,
                trf!(
                    "colors converted to CMYK with \"{profile}\"",
                    profile = target.name
                ),
            );
            Some(target.cmyk_converter()?)
        }
        (_, Model::Rgb) => {
            notes.changed(
                NoteKind::Color,
                None,
                trf!(
                    "PDF colors are written as sRGB; the {profile} setting applies to images only",
                    profile = target.name
                ),
            );
            None
        }
    };

    let mut document = Document::new_with(serialize);
    document.set_metadata(Metadata::new().title(title.to_owned()));
    let points = 72.0 / settings.dpi;
    // All in points. Crop marks sit beyond the bleed, at least 2 mm from the
    // cut, so that they are trimmed away with the rest.
    const POINTS_PER_MM: f32 = 72.0 / 25.4;
    let bleed = settings.bleed_mm * POINTS_PER_MM;
    let mark_from = bleed.max(2.0 * POINTS_PER_MM);
    let mark_length = 5.0 * POINTS_PER_MM;
    let margin = if settings.crop_marks {
        mark_from + mark_length
    } else {
        bleed
    };
    if bleed > 0.0 {
        notes.info(
            NoteKind::Layers,
            None,
            tr(
                "the bleed is filled by the background and whatever reaches past the edges; \
                 pictures that stop at the edge need to be made larger",
            ),
        );
    }

    for &Page { scene, left, width } in pages {
        vector::check_scene(scene)?;
        let (trim_w, trim_h) = (width * points, scene.height * points);
        let invalid = || ExportError::Invalid(tr("the page size is not valid").into());
        let mut size = PageSettings::from_wh(trim_w + 2.0 * margin, trim_h + 2.0 * margin)
            .ok_or_else(invalid)?;
        if margin > 0.0 {
            // Where to cut, and how far the artwork goes, for the printer.
            let boxed = |out: f32| {
                Rect::from_xywh(
                    margin - out,
                    margin - out,
                    trim_w + 2.0 * out,
                    trim_h + 2.0 * out,
                )
            };
            size = size.with_trim_box(boxed(0.0)).with_bleed_box(boxed(bleed));
        }
        let fonts = scene
            .fonts
            .iter()
            .map(|f| Loaded {
                face: Face::parse(f),
                font: Font::new(f.data.clone().into(), f.index),
            })
            .collect();
        let mut writer = Writer {
            scene,
            fonts,
            cmyk: cmyk.as_ref(),
            cmyk_icc: cmyk.as_ref().and(target.icc.clone()).map(Arc::new),
            text_mode: settings.text,
            notes: &mut notes,
        };
        let mut page = document.start_page_with(size);
        let mut surface = page.surface();
        surface.push_transform(&PdfTransform::from_translate(margin, margin));
        surface.push_transform(&PdfTransform::from_scale(points, points));
        let out = bleed / points;
        surface.push_transform(&PdfTransform::from_translate(-left, 0.0));
        let art = Shape::Rect {
            x: left - out,
            y: -out,
            w: width + 2.0 * out,
            h: scene.height + 2.0 * out,
            radius: 0.0,
        };
        // With a margin, artwork past the bleed must not run into the marks.
        let clip = (margin > 0.0).then(|| path(&art.to_path())).flatten();
        if let Some(clip) = &clip {
            surface.push_clip_path(clip, &FillRule::NonZero);
        }
        if let Some(background) = scene.background {
            writer.draw_shape(&mut surface, &art, Some(&background.into()), false, None)?;
        }
        for node in &scene.nodes {
            writer.draw_node(&mut surface, node)?;
        }
        if clip.is_some() {
            surface.pop();
        }
        surface.pop();
        surface.pop();
        surface.pop();
        if settings.crop_marks {
            let line = Stroke::new([0, 0, 0, 255], 0.25);
            let (near, far) = (mark_from, mark_from + mark_length);
            // Two marks at each corner, in line with the cuts.
            for (x, dx) in [(margin, -1.0), (margin + trim_w, 1.0)] {
                for (y, dy) in [(margin, -1.0), (margin + trim_h, 1.0)] {
                    for (from, to) in [
                        ((x + dx * near, y), (x + dx * far, y)),
                        ((x, y + dy * near), (x, y + dy * far)),
                    ] {
                        let mark = [PathCmd::MoveTo(from.0, from.1), PathCmd::LineTo(to.0, to.1)];
                        writer.draw_cmds(&mut surface, &mark, None, false, Some(&line))?;
                    }
                }
            }
        }
        surface.finish();
        page.finish();
    }

    let bytes = document
        .finish()
        .map_err(|e| ExportError::Encode(format!("PDF: {e:?}")))?;
    if settings.text == TextMode::Editable && pages.iter().any(|p| !p.scene.fonts.is_empty()) {
        notes.info(
            NoteKind::Editability,
            None,
            tr("text stays editable line by line; typing new characters needs the font installed"),
        );
    }
    notes.info(NoteKind::Layers, None, tr("PDF does not keep layer names"));
    Ok(Pdf {
        bytes,
        notes: notes.0,
    })
}

struct Loaded<'a> {
    face: Option<Face<'a>>,
    font: Option<Font>,
}

struct Writer<'a, 'n> {
    scene: &'a Scene,
    fonts: Vec<Loaded<'a>>,
    cmyk: Option<&'a CmykConverter>,
    cmyk_icc: Option<Arc<Vec<u8>>>,
    text_mode: TextMode,
    notes: &'n mut Notes,
}

fn unit(v: f32) -> NormalizedF32 {
    NormalizedF32::new(v.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE)
}

fn path(cmds: &[PathCmd]) -> Option<Path> {
    let mut b = PathBuilder::new();
    for cmd in cmds {
        match *cmd {
            PathCmd::MoveTo(x, y) => b.move_to(x, y),
            PathCmd::LineTo(x, y) => b.line_to(x, y),
            PathCmd::QuadTo(x1, y1, x, y) => b.quad_to(x1, y1, x, y),
            PathCmd::CubicTo(x1, y1, x2, y2, x, y) => b.cubic_to(x1, y1, x2, y2, x, y),
            PathCmd::Close => b.close(),
        }
    }
    b.finish()
}

fn transform(t: Transform) -> PdfTransform {
    let [a, b, c, d, e, f] = t.0;
    PdfTransform::from_row(a, b, c, d, e, f)
}

fn blend_mode(blend: Blend) -> Option<BlendMode> {
    Some(match blend {
        Blend::Normal => return None,
        Blend::Multiply => BlendMode::Multiply,
        Blend::Screen => BlendMode::Screen,
        Blend::Overlay => BlendMode::Overlay,
        Blend::Darken => BlendMode::Darken,
        Blend::Lighten => BlendMode::Lighten,
        Blend::ColorDodge => BlendMode::ColorDodge,
        Blend::ColorBurn => BlendMode::ColorBurn,
        Blend::HardLight => BlendMode::HardLight,
        Blend::SoftLight => BlendMode::SoftLight,
        Blend::Difference => BlendMode::Difference,
        Blend::Exclusion => BlendMode::Exclusion,
        Blend::Hue => BlendMode::Hue,
        Blend::Saturation => BlendMode::Saturation,
        Blend::Color => BlendMode::Color,
        Blend::Luminosity => BlendMode::Luminosity,
    })
}

#[derive(Clone)]
struct CmykImage {
    ink: Arc<Vec<u8>>,
    alpha: Option<Arc<Vec<u8>>>,
    icc: Option<Arc<Vec<u8>>>,
    size: (u32, u32),
}

impl Hash for CmykImage {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.ink.hash(state);
        self.alpha.hash(state);
        self.size.hash(state);
    }
}

impl CustomImage for CmykImage {
    fn color_channel(&self) -> &[u8] {
        &self.ink
    }
    fn alpha_channel(&self) -> Option<&[u8]> {
        self.alpha.as_ref().map(|a| a.as_slice())
    }
    fn bits_per_component(&self) -> BitsPerComponent {
        BitsPerComponent::Eight
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn icc_profile(&self) -> Option<&[u8]> {
        self.icc.as_ref().map(|a| a.as_slice())
    }
    fn color_space(&self) -> ImageColorspace {
        ImageColorspace::Cmyk
    }
}

impl<'a> Writer<'a, '_> {
    fn color(&mut self, c: Color) -> Result<krilla::color::Color, ExportError> {
        Ok(match self.cmyk {
            None => rgb::Color::new(c[0], c[1], c[2]).into(),
            Some(converter) => {
                let ink = converter.convert(&c[..3])?;
                cmyk::Color::new(ink[0], ink[1], ink[2], ink[3]).into()
            }
        })
    }

    /// The paint and the opacity to apply with it.
    fn paint(&mut self, paint: &Paint) -> Result<(PdfPaint, NormalizedF32), ExportError> {
        let stops =
            |w: &mut Self, stops: &[crate::scene::Stop]| -> Result<Vec<PdfStop>, ExportError> {
                let mut out = Vec::with_capacity(stops.len());
                let mut last = 0.0f32;
                for s in stops {
                    last = s.offset.clamp(last, 1.0);
                    out.push(PdfStop {
                        offset: unit(last),
                        color: w.color(s.color)?,
                        opacity: unit(f32::from(s.color[3]) / 255.0),
                    });
                }
                Ok(out)
            };
        Ok(match paint {
            Paint::Solid(c) => (self.color(*c)?.into(), unit(f32::from(c[3]) / 255.0)),
            Paint::Linear { from, to, stops: s } => (
                LinearGradient {
                    x1: from.0,
                    y1: from.1,
                    x2: to.0,
                    y2: to.1,
                    transform: PdfTransform::identity(),
                    spread_method: SpreadMethod::Pad,
                    stops: stops(self, s)?,
                    anti_alias: false,
                }
                .into(),
                NormalizedF32::ONE,
            ),
            Paint::Radial {
                center,
                radius,
                stops: s,
            } => (
                RadialGradient {
                    fx: center.0,
                    fy: center.1,
                    fr: 0.0,
                    cx: center.0,
                    cy: center.1,
                    cr: radius.max(0.001),
                    transform: PdfTransform::identity(),
                    spread_method: SpreadMethod::Pad,
                    stops: stops(self, s)?,
                    anti_alias: false,
                }
                .into(),
                NormalizedF32::ONE,
            ),
        })
    }

    /// Set the surface's fill and stroke. False when there is nothing to paint.
    fn set_paints(
        &mut self,
        surface: &mut Surface<'_>,
        fill: Option<&Paint>,
        even_odd: bool,
        stroke: Option<&Stroke>,
    ) -> Result<bool, ExportError> {
        let fill = match fill {
            Some(p) => {
                let (paint, opacity) = self.paint(p)?;
                let rule = if even_odd {
                    FillRule::EvenOdd
                } else {
                    FillRule::NonZero
                };
                Some(Fill {
                    paint,
                    opacity,
                    rule,
                })
            }
            None => None,
        };
        let stroke = match stroke.filter(|s| s.width > 0.0) {
            Some(s) => {
                let (paint, opacity) = self.paint(&s.paint)?;
                Some(PdfStroke {
                    paint,
                    opacity,
                    width: s.width,
                    miter_limit: s.miter_limit.max(1.0),
                    line_cap: match s.cap {
                        crate::scene::LineCap::Butt => LineCap::Butt,
                        crate::scene::LineCap::Round => LineCap::Round,
                        crate::scene::LineCap::Square => LineCap::Square,
                    },
                    line_join: match s.join {
                        crate::scene::LineJoin::Miter => LineJoin::Miter,
                        crate::scene::LineJoin::Round => LineJoin::Round,
                        crate::scene::LineJoin::Bevel => LineJoin::Bevel,
                    },
                    dash: vector::dashes(&s.dash).map(|d| StrokeDash {
                        array: d.to_vec(),
                        offset: s.dash_offset,
                    }),
                })
            }
            None => None,
        };
        let visible = fill.is_some() || stroke.is_some();
        surface.set_fill(fill);
        surface.set_stroke(stroke);
        Ok(visible)
    }

    fn draw_cmds(
        &mut self,
        surface: &mut Surface<'_>,
        cmds: &[PathCmd],
        fill: Option<&Paint>,
        even_odd: bool,
        stroke: Option<&Stroke>,
    ) -> Result<(), ExportError> {
        // With neither paint set the library would fill black, so skip instead.
        if let Some(path) = path(cmds)
            && self.set_paints(surface, fill, even_odd, stroke)?
        {
            surface.draw_path(&path);
        }
        Ok(())
    }

    fn draw_shape(
        &mut self,
        surface: &mut Surface<'_>,
        shape: &Shape,
        fill: Option<&Paint>,
        even_odd: bool,
        stroke: Option<&Stroke>,
    ) -> Result<(), ExportError> {
        // A line has no inside.
        let fill = if matches!(shape, Shape::Line { .. }) {
            None
        } else {
            fill
        };
        self.draw_cmds(surface, &shape.to_path(), fill, even_odd, stroke)
    }

    fn image(&mut self, data: &ImageData) -> Result<Image, ExportError> {
        let bad = |e: String| ExportError::Invalid(trf!("unreadable image: {error}", error = e));
        if let Some(converter) = self.cmyk {
            let raster = vector::decode(data)?;
            let ink = converter.convert(&raster.rgb())?;
            let alpha = raster
                .has_transparency()
                .then(|| Arc::new(raster.data().chunks_exact(4).map(|p| p[3]).collect()));
            let image = CmykImage {
                ink: Arc::new(ink),
                alpha,
                icc: self.cmyk_icc.clone(),
                size: (raster.width(), raster.height()),
            };
            return Image::from_custom(image, true).map_err(bad);
        }
        match data {
            ImageData::Png(bytes) => Image::from_png(bytes.clone().into(), true).map_err(bad),
            ImageData::Jpeg(bytes) => Image::from_jpeg(bytes.clone().into(), true).map_err(bad),
            ImageData::Pixels(r) => Ok(Image::from_rgba8(r.data().to_vec(), r.width(), r.height())),
        }
    }

    fn draw_bitmap(
        &mut self,
        surface: &mut Surface<'_>,
        data: &ImageData,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) -> Result<(), ExportError> {
        if let Some(size) = Size::from_wh(w, h) {
            let image = self.image(data)?;
            surface.push_transform(&PdfTransform::from_translate(x, y));
            surface.draw_image(image, size);
            surface.pop();
        }
        Ok(())
    }

    fn draw_node(&mut self, surface: &mut Surface<'_>, node: &Node) -> Result<(), ExportError> {
        if node.opacity <= 0.0 {
            return Ok(());
        }
        let mut pushed = 0;
        if let Some(mode) = blend_mode(node.blend) {
            surface.push_blend_mode(mode);
            pushed += 1;
            if matches!(node.content, Content::Group(_)) {
                surface.push_isolated();
                pushed += 1;
            }
        }
        if !node.effects.is_empty() {
            let what = describe_effects(&node.effects);
            match &node.fallback {
                Some(fallback) => {
                    let replaces = fallback.mode == FallbackMode::Replace;
                    let message = if replaces {
                        trf!(
                            "PDF can't hold a {what} as a vector, so this layer is a picture",
                            what
                        )
                    } else {
                        trf!(
                            "PDF can't hold a {what} as a vector, so it is a picture behind the layer",
                            what
                        )
                    };
                    self.notes
                        .changed(NoteKind::Effect, Some(&node.name), message);
                    let data = ImageData::Pixels(fallback.image.clone());
                    self.draw_bitmap(
                        surface, &data, fallback.x, fallback.y, fallback.w, fallback.h,
                    )?;
                    if replaces {
                        for _ in 0..pushed {
                            surface.pop();
                        }
                        return Ok(());
                    }
                }
                None => {
                    self.notes.lost(
                        NoteKind::Effect,
                        Some(&node.name),
                        trf!("the {what} is not in the PDF", what),
                    );
                }
            }
        }

        if !node.transform.is_identity() {
            surface.push_transform(&transform(node.transform));
            pushed += 1;
        }
        if node.opacity < 1.0 {
            surface.push_opacity(unit(node.opacity));
            pushed += 1;
        }
        let mut hidden = false;
        if let Some(clip) = &node.clip {
            match path(&clip.to_path()) {
                Some(p) => {
                    surface.push_clip_path(&p, &FillRule::NonZero);
                    pushed += 1;
                }
                // An empty clip shows nothing.
                None => hidden = true,
            }
        }
        if !hidden {
            match &node.content {
                Content::Group(children) => {
                    for child in children {
                        self.draw_node(surface, child)?;
                    }
                }
                Content::Shape {
                    shape,
                    fill,
                    even_odd,
                    stroke,
                } => {
                    self.draw_shape(surface, shape, fill.as_ref(), *even_odd, stroke.as_ref())?;
                }
                Content::Text(t) => self.draw_text(surface, &node.name, t)?,
                Content::Image(i) => self.draw_bitmap(surface, &i.data, i.x, i.y, i.w, i.h)?,
            }
        }
        for _ in 0..pushed {
            surface.pop();
        }
        Ok(())
    }

    fn draw_text(
        &mut self,
        surface: &mut Surface<'_>,
        layer: &str,
        block: &Text,
    ) -> Result<(), ExportError> {
        let scene = self.scene;
        for run in &block.runs {
            let source = &scene.fonts[run.font];
            let Some(face) = &self.fonts[run.font].face else {
                self.notes.lost(
                    NoteKind::Font,
                    Some(layer),
                    trf!(
                        "the font {family} could not be read, so its text is missing",
                        family = source.family
                    ),
                );
                continue;
            };
            let shaped = face.shape(run);
            text::report_missing(self.notes, layer, source, &shaped.missing);
            let x = shaped.start_x(run, block.align);
            let decorations = face.decorations(run);

            let mut font = None;
            if self.text_mode == TextMode::Editable {
                if face.embedding_forbidden() {
                    self.notes.changed(
                        NoteKind::Font,
                        Some(layer),
                        trf!(
                            "the license of {family} forbids embedding, so its text became shapes",
                            family = source.family
                        ),
                    );
                } else {
                    font = self.fonts[run.font].font.clone();
                    if font.is_none() {
                        self.notes.changed(
                            NoteKind::Font,
                            Some(layer),
                            trf!(
                                "{family} can't be embedded, so its text became shapes",
                                family = source.family
                            ),
                        );
                    }
                }
            }
            match font {
                Some(font) => {
                    let glyphs: Vec<KrillaGlyph> = shaped
                        .glyphs
                        .iter()
                        .map(|g| {
                            KrillaGlyph::new(
                                GlyphId::new(u32::from(g.id)),
                                g.x_advance / run.size,
                                g.x_offset / run.size,
                                g.y_offset / run.size,
                                0.0,
                                g.cluster.clone(),
                                None,
                            )
                        })
                        .collect();
                    if self.set_paints(surface, Some(&run.fill), false, run.stroke.as_ref())? {
                        surface.draw_glyphs(
                            Point::from_xy(x, run.y),
                            &glyphs,
                            font,
                            &run.text,
                            run.size,
                            false,
                        );
                    }
                }
                None => {
                    let face = self.fonts[run.font].face.as_ref().expect("checked above");
                    let outline = face.outline(&shaped, run.size, x, run.y);
                    self.draw_cmds(
                        surface,
                        &outline,
                        Some(&run.fill),
                        false,
                        run.stroke.as_ref(),
                    )?;
                }
            }
            for (top, thickness) in decorations {
                let line = Shape::Rect {
                    x,
                    y: top,
                    w: shaped.width,
                    h: thickness,
                    radius: 0.0,
                };
                self.draw_shape(surface, &line, Some(&run.fill), false, None)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn describe_effects(effects: &[Effect]) -> String {
    let mut names: Vec<&str> = effects
        .iter()
        .map(|e| match e {
            Effect::DropShadow { .. } => tr("drop shadow"),
            Effect::Blur { .. } => tr("blur"),
        })
        .collect();
    names.dedup();
    names
        .into_iter()
        .map(str::to_owned)
        .reduce(|first, second| trf!("{first} and {second}", first, second))
        .unwrap_or_default()
}
