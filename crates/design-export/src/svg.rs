//! SVG with named layers, editable shapes, gradients and text.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use tandem_i18n::{tr, trf};

use base64::Engine;

use crate::encode::{self, PngMeta};
use crate::error::ExportError;
use crate::report::{Note, NoteKind, Notes};
use crate::scene::{
    Align, Blend, Color, Content, Effect, ImageBox, ImageData, LineCap, LineJoin, Node, Paint,
    PathCmd, Scene, Shape, Stroke, Text, TextRun,
};
use crate::text::{self, Face};
use crate::vector::{self, TextMode};

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct SvgSettings {
    pub text: TextMode,
    /// Put the font files inside the SVG, so browsers show it correctly on a
    /// computer without them. Makes the file much larger.
    pub embed_fonts: bool,
}

/// A finished SVG and what it could not keep.
#[derive(Debug)]
pub struct Svg {
    pub text: String,
    pub notes: Vec<Note>,
}

pub fn to_svg(scene: &Scene, settings: &SvgSettings) -> Result<Svg, ExportError> {
    vector::check_scene(scene)?;
    let mut writer = Writer {
        scene,
        settings,
        faces: scene.fonts.iter().map(Face::parse).collect(),
        defs: String::new(),
        body: String::new(),
        ids: HashSet::new(),
        next_def: 0,
        used_fonts: BTreeSet::new(),
        pictures: HashMap::new(),
        notes: Notes::default(),
    };
    count_pictures(&scene.nodes, &mut writer.pictures);
    if let Some(background) = scene.background {
        let id = writer.unique_id("Background");
        let _ = write!(
            writer.body,
            r#"<rect id="{id}" width="{}" height="{}"{}/>"#,
            num(scene.width),
            num(scene.height),
            color_attributes("fill", background)
        );
        writer.body.push('\n');
    }
    for node in &scene.nodes {
        writer.node(node, true)?;
    }
    writer.finish()
}

struct Writer<'a> {
    scene: &'a Scene,
    settings: &'a SvgSettings,
    faces: Vec<Option<Face<'a>>>,
    defs: String,
    body: String,
    ids: HashSet<String>,
    next_def: u32,
    used_fonts: BTreeSet<usize>,
    pictures: HashMap<Picture<'a>, Placed>,
    notes: Notes,
}

/// A picture by what it holds: its kind, the width of bare pixels, and bytes.
type Picture<'a> = (u8, u32, &'a [u8]);

#[derive(Default)]
struct Placed {
    times: u32,
    /// Set once the picture is in `<defs>`, with the size it has there.
    shared: Option<(String, f32, f32)>,
}

fn picture(data: &ImageData) -> Picture<'_> {
    match data {
        ImageData::Png(d) => (0, 0, d),
        ImageData::Jpeg(d) => (1, 0, d),
        ImageData::Pixels(r) => (2, r.width(), r.data()),
    }
}

fn count_pictures<'a>(nodes: &'a [Node], pictures: &mut HashMap<Picture<'a>, Placed>) {
    for node in nodes {
        match &node.content {
            Content::Group(children) => count_pictures(children, pictures),
            Content::Image(image) => pictures.entry(picture(&image.data)).or_default().times += 1,
            _ => {}
        }
    }
}

fn num(v: f32) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let mut s = format!("{v:.3}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s == "-0" { "0".into() } else { s }
}

/// Escape for element content and attribute values, dropping characters XML
/// does not allow.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c if c < ' ' || c == '\u{fffe}' || c == '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

fn color_attributes(property: &str, c: Color) -> String {
    let mut s = format!(r##" {property}="#{:02x}{:02x}{:02x}""##, c[0], c[1], c[2]);
    if c[3] != 255 {
        let _ = write!(
            s,
            r#" {property}-opacity="{}""#,
            num(f32::from(c[3]) / 255.0)
        );
    }
    s
}

fn path_data(cmds: &[PathCmd]) -> String {
    let mut d = String::new();
    for cmd in cmds {
        let _ = match *cmd {
            PathCmd::MoveTo(x, y) => write!(d, "M{} {}", num(x), num(y)),
            PathCmd::LineTo(x, y) => write!(d, "L{} {}", num(x), num(y)),
            PathCmd::QuadTo(x1, y1, x, y) => {
                write!(d, "Q{} {} {} {}", num(x1), num(y1), num(x), num(y))
            }
            PathCmd::CubicTo(x1, y1, x2, y2, x, y) => write!(
                d,
                "C{} {} {} {} {} {}",
                num(x1),
                num(y1),
                num(x2),
                num(y2),
                num(x),
                num(y)
            ),
            PathCmd::Close => write!(d, "Z"),
        };
    }
    d
}

/// A shape as an element, without paint: `<rect .../` minus the closing.
fn shape_start(shape: &Shape) -> String {
    match *shape {
        Shape::Rect { x, y, w, h, radius } => {
            let mut s = format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}""#,
                num(x),
                num(y),
                num(w.max(0.0)),
                num(h.max(0.0))
            );
            if radius > 0.0 {
                let _ = write!(s, r#" rx="{}""#, num(radius.min(w / 2.0).min(h / 2.0)));
            }
            s
        }
        Shape::Ellipse { cx, cy, rx, ry } => format!(
            r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}""#,
            num(cx),
            num(cy),
            num(rx.max(0.0)),
            num(ry.max(0.0))
        ),
        Shape::Line { x1, y1, x2, y2 } => format!(
            r#"<line x1="{}" y1="{}" x2="{}" y2="{}""#,
            num(x1),
            num(y1),
            num(x2),
            num(y2)
        ),
        Shape::Path(ref cmds) => format!(r#"<path d="{}""#, path_data(cmds)),
    }
}

fn blend_name(blend: Blend) -> Option<&'static str> {
    Some(match blend {
        Blend::Normal => return None,
        Blend::Multiply => "multiply",
        Blend::Screen => "screen",
        Blend::Overlay => "overlay",
        Blend::Darken => "darken",
        Blend::Lighten => "lighten",
        Blend::ColorDodge => "color-dodge",
        Blend::ColorBurn => "color-burn",
        Blend::HardLight => "hard-light",
        Blend::SoftLight => "soft-light",
        Blend::Difference => "difference",
        Blend::Exclusion => "exclusion",
        Blend::Hue => "hue",
        Blend::Saturation => "saturation",
        Blend::Color => "color",
        Blend::Luminosity => "luminosity",
    })
}

impl<'a> Writer<'a> {
    fn unique_id(&mut self, name: &str) -> String {
        let mut base: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if !base.starts_with(|c: char| c.is_alphabetic() || c == '_') {
            base.insert_str(0, "layer_");
        }
        let mut id = base.clone();
        let mut n = 2;
        while !self.ids.insert(id.clone()) {
            id = format!("{base}-{n}");
            n += 1;
        }
        id
    }

    fn def_id(&mut self, kind: &str) -> String {
        loop {
            self.next_def += 1;
            let id = format!("{kind}{}", self.next_def);
            if self.ids.insert(id.clone()) {
                return id;
            }
        }
    }

    /// Attributes that paint `property` ("fill" or "stroke").
    fn paint(&mut self, property: &str, paint: &Paint) -> String {
        let (id, element, stops) = match paint {
            Paint::Solid(c) => return color_attributes(property, *c),
            Paint::Linear { from, to, stops } => {
                let id = self.def_id("gradient");
                let element = format!(
                    r#"linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}""#,
                    num(from.0),
                    num(from.1),
                    num(to.0),
                    num(to.1)
                );
                (id, element, stops)
            }
            Paint::Radial {
                center,
                radius,
                stops,
            } => {
                let id = self.def_id("gradient");
                let element = format!(
                    r#"radialGradient id="{id}" gradientUnits="userSpaceOnUse" cx="{}" cy="{}" r="{}""#,
                    num(center.0),
                    num(center.1),
                    num(*radius)
                );
                (id, element, stops)
            }
        };
        let closing = element.split(' ').next().unwrap_or_default().to_owned();
        let _ = write!(self.defs, "<{element}>");
        for s in stops {
            let _ = write!(
                self.defs,
                r##"<stop offset="{}" stop-color="#{:02x}{:02x}{:02x}""##,
                num(s.offset.clamp(0.0, 1.0)),
                s.color[0],
                s.color[1],
                s.color[2]
            );
            if s.color[3] != 255 {
                let _ = write!(
                    self.defs,
                    r#" stop-opacity="{}""#,
                    num(f32::from(s.color[3]) / 255.0)
                );
            }
            self.defs.push_str("/>");
        }
        let _ = writeln!(self.defs, "</{closing}>");
        format!(r#" {property}="url(#{id})""#)
    }

    fn paints(&mut self, fill: Option<&Paint>, even_odd: bool, stroke: Option<&Stroke>) -> String {
        let mut s = match fill {
            Some(p) => self.paint("fill", p),
            None => r#" fill="none""#.into(),
        };
        if even_odd {
            s.push_str(r#" fill-rule="evenodd""#);
        }
        if let Some(stroke) = stroke.filter(|s| s.width > 0.0) {
            s.push_str(&self.paint("stroke", &stroke.paint));
            let _ = write!(s, r#" stroke-width="{}""#, num(stroke.width));
            match stroke.cap {
                LineCap::Butt => {}
                LineCap::Round => s.push_str(r#" stroke-linecap="round""#),
                LineCap::Square => s.push_str(r#" stroke-linecap="square""#),
            }
            match stroke.join {
                LineJoin::Miter => {
                    let _ = write!(
                        s,
                        r#" stroke-miterlimit="{}""#,
                        num(stroke.miter_limit.max(1.0))
                    );
                }
                LineJoin::Round => s.push_str(r#" stroke-linejoin="round""#),
                LineJoin::Bevel => s.push_str(r#" stroke-linejoin="bevel""#),
            }
            if let Some(dash) = vector::dashes(&stroke.dash) {
                let dash: Vec<String> = dash.iter().map(|d| num(*d)).collect();
                let _ = write!(s, r#" stroke-dasharray="{}""#, dash.join(" "));
                if stroke.dash_offset != 0.0 {
                    let _ = write!(s, r#" stroke-dashoffset="{}""#, num(stroke.dash_offset));
                }
            }
        }
        s
    }

    fn filter(&mut self, effects: &[Effect]) -> String {
        let id = self.def_id("effect");
        let (w, h) = (self.scene.width, self.scene.height);
        let _ = write!(
            self.defs,
            r#"<filter id="{id}" filterUnits="userSpaceOnUse" x="{}" y="{}" width="{}" height="{}" color-interpolation-filters="sRGB">"#,
            num(-w),
            num(-h),
            num(3.0 * w),
            num(3.0 * h)
        );
        let mut input = "SourceGraphic".to_owned();
        for (i, effect) in effects.iter().enumerate() {
            let result = format!("step{i}");
            match *effect {
                Effect::DropShadow {
                    dx,
                    dy,
                    blur,
                    color,
                } => {
                    let _ = write!(
                        self.defs,
                        r##"<feDropShadow in="{input}" result="{result}" dx="{}" dy="{}" stdDeviation="{}" flood-color="#{:02x}{:02x}{:02x}" flood-opacity="{}"/>"##,
                        num(dx),
                        num(dy),
                        num(blur.max(0.0)),
                        color[0],
                        color[1],
                        color[2],
                        num(f32::from(color[3]) / 255.0)
                    );
                }
                Effect::Blur { radius } => {
                    let _ = write!(
                        self.defs,
                        r#"<feGaussianBlur in="{input}" result="{result}" stdDeviation="{}"/>"#,
                        num(radius.max(0.0))
                    );
                }
            }
            input = result;
        }
        self.defs.push_str("</filter>\n");
        id
    }

    fn node(&mut self, node: &'a Node, top_level: bool) -> Result<(), ExportError> {
        let id = self.unique_id(&node.name);
        let name = escape(&node.name);
        let mut open = format!(r#"<g id="{id}" data-name="{name}""#);
        if top_level {
            let _ = write!(
                open,
                r#" inkscape:groupmode="layer" inkscape:label="{name}""#
            );
        }
        if node.opacity < 1.0 {
            let _ = write!(open, r#" opacity="{}""#, num(node.opacity.max(0.0)));
        }
        if let Some(mode) = blend_name(node.blend) {
            let _ = write!(open, r#" style="mix-blend-mode:{mode}""#);
            self.notes.changed(
                NoteKind::BlendMode,
                Some(&node.name),
                tr("blend modes show in browsers; some design apps ignore them in SVG"),
            );
        }
        if !node.effects.is_empty() {
            let filter = self.filter(&node.effects);
            let _ = write!(open, r#" filter="url(#{filter})""#);
            self.notes.changed(
                NoteKind::Effect,
                Some(&node.name),
                trf!(
                    "the {what} is an SVG filter; some design apps turn it into pixels or drop it",
                    what = crate::pdf::describe_effects(&node.effects)
                ),
            );
        }
        let _ = writeln!(self.body, "{open}>");

        // Transform and clip sit inside, so a clip does not cut off a shadow.
        let mut inner = String::new();
        if !node.transform.is_identity() {
            let m: Vec<String> = node.transform.0.iter().map(|v| format!("{}", *v)).collect();
            let _ = write!(inner, r#" transform="matrix({})""#, m.join(" "));
        }
        if let Some(clip) = &node.clip {
            let clip_id = self.def_id("clip");
            let _ = writeln!(
                self.defs,
                r#"<clipPath id="{clip_id}">{}/></clipPath>"#,
                shape_start(clip)
            );
            let _ = write!(inner, r#" clip-path="url(#{clip_id})""#);
        }
        if !inner.is_empty() {
            let _ = writeln!(self.body, "<g{inner}>");
        }

        match &node.content {
            Content::Group(children) => {
                for child in children {
                    self.node(child, false)?;
                }
            }
            Content::Shape {
                shape,
                fill,
                even_odd,
                stroke,
            } => {
                let fill = if matches!(shape, Shape::Line { .. }) {
                    None
                } else {
                    fill.as_ref()
                };
                let paints = self.paints(fill, *even_odd, stroke.as_ref());
                let _ = writeln!(self.body, "{}{paints}/>", shape_start(shape));
            }
            Content::Text(t) => self.text(&node.name, t),
            Content::Image(image) => self.image(image)?,
        }

        if !inner.is_empty() {
            self.body.push_str("</g>\n");
        }
        self.body.push_str("</g>\n");
        Ok(())
    }

    /// A picture placed more than once, such as a logo, is written once and
    /// pointed to from each place, so that the file does not grow with every use.
    fn image(&mut self, image: &'a ImageBox) -> Result<(), ExportError> {
        let (x, y) = (image.x, image.y);
        let (w, h) = (image.w.max(0.0), image.h.max(0.0));
        let key = picture(&image.data);
        let placed = self.pictures.get(&key);
        if let Some((id, dw, dh)) = placed.and_then(|p| p.shared.as_ref()) {
            let (sx, sy) = (w / dw, h / dh);
            let _ = writeln!(
                self.body,
                r##"<use xlink:href="#{id}" transform="matrix({sx} 0 0 {sy} {} {})"/>"##,
                num(x),
                num(y)
            );
            return Ok(());
        }
        let share = placed.is_some_and(|p| p.times > 1) && w > 0.0 && h > 0.0;
        let (mime, data) = match &image.data {
            ImageData::Png(d) => ("image/png", d.as_ref().clone()),
            ImageData::Jpeg(d) => ("image/jpeg", d.as_ref().clone()),
            ImageData::Pixels(r) => {
                let meta = PngMeta {
                    icc: None,
                    srgb_chunk: true,
                    dpi: None,
                };
                ("image/png", encode::png_truecolor(r, &meta)?)
            }
        };
        let data = base64::engine::general_purpose::STANDARD.encode(data);
        let (w_text, h_text) = (num(w), num(h));
        if !share {
            let _ = writeln!(
                self.body,
                r#"<image x="{}" y="{}" width="{w_text}" height="{h_text}" preserveAspectRatio="none" xlink:href="data:{mime};base64,{data}"/>"#,
                num(x),
                num(y)
            );
            return Ok(());
        }
        let id = self.def_id("image");
        let _ = writeln!(
            self.defs,
            r#"<image id="{id}" width="{w_text}" height="{h_text}" preserveAspectRatio="none" xlink:href="data:{mime};base64,{data}"/>"#
        );
        if let Some(placed) = self.pictures.get_mut(&key) {
            placed.shared = Some((id, w, h));
        }
        self.image(image)
    }

    fn outlined(&mut self, layer: &str, run: &TextRun, align: Align) {
        let scene = self.scene;
        let Some(face) = &self.faces[run.font] else {
            return;
        };
        let shaped = face.shape(run);
        text::report_missing(
            &mut self.notes,
            layer,
            &scene.fonts[run.font],
            &shaped.missing,
        );
        let x = shaped.start_x(run, align);
        let mut cmds = face.outline(&shaped, run.size, x, run.y);
        for (top, thickness) in face.decorations(run) {
            cmds.extend(
                Shape::Rect {
                    x,
                    y: top,
                    w: shaped.width,
                    h: thickness,
                    radius: 0.0,
                }
                .to_path(),
            );
        }
        if !cmds.is_empty() {
            let paints = self.paints(Some(&run.fill), false, run.stroke.as_ref());
            let _ = writeln!(
                self.body,
                r#"<path aria-label="{}" d="{}"{paints}/>"#,
                escape(&run.text),
                path_data(&cmds)
            );
        }
    }

    fn text(&mut self, layer: &str, block: &Text) {
        let scene = self.scene;
        // Runs that stay text, and runs that must become shapes.
        let mut editable = Vec::new();
        for run in &block.runs {
            let source = &scene.fonts[run.font];
            let restricted = self.faces[run.font]
                .as_ref()
                .is_some_and(Face::embedding_forbidden);
            let outline = self.settings.text == TextMode::Outlines
                || (self.settings.embed_fonts && restricted);
            if !outline {
                editable.push(run);
                continue;
            }
            if self.settings.text == TextMode::Editable {
                self.notes.changed(
                    NoteKind::Font,
                    Some(layer),
                    trf!(
                        "the license of {family} forbids embedding, so its text became shapes",
                        family = source.family
                    ),
                );
            }
            if self.faces[run.font].is_none() {
                self.notes.lost(
                    NoteKind::Font,
                    Some(layer),
                    trf!(
                        "the font {family} could not be read, so its text is missing",
                        family = source.family
                    ),
                );
            }
            self.outlined(layer, run, block.align);
        }
        if editable.is_empty() {
            return;
        }

        self.body.push_str(r#"<text xml:space="preserve">"#);
        for (at, run) in editable.iter().enumerate() {
            let source = &scene.fonts[run.font];
            self.used_fonts.insert(run.font);
            // Anchoring keeps the alignment if the reader's font differs, but
            // only works when the run is alone on its line.
            let alone = block.runs.iter().filter(|r| r.y == run.y).count() == 1;
            let shaped = self.faces[run.font].as_ref().map(|f| f.shape(run));
            if let Some(shaped) = &shaped {
                text::report_missing(&mut self.notes, layer, source, &shaped.missing);
            }
            let width = run.width.or(shaped.as_ref().map(|s| s.width));
            let (x, anchor) = match (block.align, width) {
                (Align::Center, Some(w)) if alone => (run.x + w / 2.0, r#" text-anchor="middle""#),
                (Align::Right, Some(w)) if alone => (run.x + w, r#" text-anchor="end""#),
                _ => (run.x, ""),
            };
            // Quotes and backslashes would end the CSS string early.
            let family: String = source
                .family
                .chars()
                .filter(|c| !matches!(c, '\'' | '\\'))
                .collect();
            let mut attributes = format!(
                r#" x="{}" y="{}"{anchor} font-family="'{}'" font-size="{}""#,
                num(x),
                num(run.y),
                escape(&family),
                num(run.size)
            );
            if source.weight != 400 {
                let _ = write!(attributes, r#" font-weight="{}""#, source.weight);
            }
            if source.italic {
                attributes.push_str(r#" font-style="italic""#);
            }
            if run.letter_spacing != 0.0 {
                let _ = write!(
                    attributes,
                    r#" letter-spacing="{}""#,
                    num(run.letter_spacing)
                );
            }
            let decoration = match (run.underline, run.strikethrough) {
                (true, true) => "underline line-through",
                (true, false) => "underline",
                (false, true) => "line-through",
                _ => "",
            };
            if !decoration.is_empty() {
                let _ = write!(attributes, r#" text-decoration="{decoration}""#);
            }
            // Words placed apart, such as a list's marker and its item, need a
            // space for other programs to read them apart. The next run has its
            // own position, so it does not move.
            let apart = width.zip(editable.get(at + 1)).is_some_and(|(w, next)| {
                next.y == run.y
                    && next.x - (run.x + w) > 0.18 * run.size
                    && !run.text.ends_with(' ')
                    && !next.text.starts_with(' ')
            });
            let space = if apart { " " } else { "" };
            let paints = self.paints(Some(&run.fill), false, run.stroke.as_ref());
            let _ = write!(
                self.body,
                "<tspan{attributes}{paints}>{}{space}</tspan>",
                escape(&run.text)
            );
        }
        self.body.push_str("</text>\n");
    }

    fn finish(mut self) -> Result<Svg, ExportError> {
        let mut style = String::new();
        let mut not_embedded = BTreeSet::new();
        for index in &self.used_fonts {
            let font = &self.scene.fonts[*index];
            // A browser can't load one face out of a font collection this way.
            let collection = font.data.starts_with(b"ttcf");
            let restricted = self.faces[*index]
                .as_ref()
                .is_some_and(Face::embedding_forbidden);
            if !self.settings.embed_fonts || collection || restricted {
                not_embedded.insert(font.family.clone());
                continue;
            }
            let (mime, format) = if font.data.starts_with(b"OTTO") {
                ("font/otf", "opentype")
            } else {
                ("font/ttf", "truetype")
            };
            let family: String = font
                .family
                .chars()
                .filter(|c| !matches!(c, '\'' | '\\' | '<' | '>' | '&'))
                .collect();
            let _ = writeln!(
                style,
                "@font-face{{font-family:'{family}';font-weight:{};font-style:{};src:url(data:{mime};base64,{}) format('{format}')}}",
                font.weight,
                if font.italic { "italic" } else { "normal" },
                base64::engine::general_purpose::STANDARD.encode(font.data.as_slice())
            );
        }
        if !not_embedded.is_empty() {
            let list: Vec<String> = not_embedded.into_iter().collect();
            self.notes.changed(
                NoteKind::Font,
                None,
                trf!(
                    "fonts are not inside the file; opening it needs: {fonts}",
                    fonts = list.join(", ")
                ),
            );
        }

        let (w, h) = (num(self.scene.width), num(self.scene.height));
        let mut out = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                "\n",
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" "#,
                r#"xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" "#,
                r#"width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#,
                "\n"
            ),
            w = w,
            h = h
        );
        if !style.is_empty() || !self.defs.is_empty() {
            out.push_str("<defs>\n");
            if !style.is_empty() {
                let _ = write!(out, "<style>\n{style}</style>\n");
            }
            out.push_str(&self.defs);
            out.push_str("</defs>\n");
        }
        out.push_str(&self.body);
        out.push_str("</svg>\n");
        Ok(Svg {
            text: out,
            notes: self.notes.0,
        })
    }
}
