//! PowerPoint presentations (`.pptx`), which Canva and Google Slides export
//! too. Each slide becomes an artboard with its words, pictures and shapes.

mod chart;
mod geometry;
mod paint;
mod text;
mod xml;

use std::collections::HashMap;
use std::io::{Cursor, Read};

use zip::ZipArchive;

use crate::ImportOptions;
use crate::error::{ImportError, Result};
use crate::report::{At, Report};
use crate::types::*;
use geometry::Guides;
use paint::{ColorMap, Fill, Palette, Theme};
use tandem_i18n::{tr, trf};
use xml::Node;

/// English Metric Units, which the format measures in, to a pixel.
const EMU_PER_PX: f64 = 9525.0;
/// Most slides opened from one file.
const MAX_SLIDES: usize = 50;
/// Deepest groups inside groups.
const MAX_GROUPS: usize = 32;
const MAX_XML_DEPTH: usize = 256;
/// Space left between slides on the canvas.
const GAP: f64 = 100.0;

/// Whether a zip file is a presentation.
pub(crate) fn looks_like_pptx(data: &[u8]) -> bool {
    match ZipArchive::new(Cursor::new(data)) {
        Ok(zip) => zip.index_for_name("ppt/presentation.xml").is_some(),
        // A presentation cut short still says what it was, and is then called
        // damaged and not unknown.
        Err(_) => {
            const NAME: &[u8] = b"ppt/presentation.xml";
            data.windows(NAME.len()).any(|w| w == NAME)
        }
    }
}

/// What a part points at, by the id it uses.
type Rels = HashMap<String, Rel>;

struct Rel {
    kind: String,
    target: String,
}

fn of_kind<'a>(rels: &'a Rels, kind: &str) -> Option<&'a str> {
    rels.values()
        .find(|r| r.kind.rsplit('/').next() == Some(kind))
        .map(|r| r.target.as_str())
}

/// The path `target` written in the part at `from` points at.
fn resolve(from: &str, target: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !target.starts_with('/') {
        parts = from.split('/').collect();
        parts.pop();
    }
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

struct Package<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
    /// Bytes that may still be unpacked.
    left: u64,
}

impl Package<'_> {
    fn bytes(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        let Ok(file) = self.zip.by_name(name) else {
            return Ok(None);
        };
        let mut out = Vec::new();
        file.take(self.left.saturating_add(1))
            .read_to_end(&mut out)
            .map_err(|e| ImportError::Malformed(e.to_string()))?;
        self.left = self
            .left
            .checked_sub(out.len() as u64)
            .ok_or_else(|| ImportError::TooLarge(tr("it unpacks to too much").into()))?;
        Ok(Some(out))
    }

    fn text(&mut self, name: &str) -> Result<Option<String>> {
        let Some(bytes) = self.bytes(name)? else {
            return Ok(None);
        };
        let text = String::from_utf8(bytes)
            .map_err(|_| ImportError::Malformed(trf!("{name} is not text", name)))?;
        Ok(Some(text.trim_start_matches('\u{feff}').to_string()))
    }

    fn rels(&mut self, part: &str) -> Result<Rels> {
        let file = part.rsplit_once('/').map_or(part, |(_, file)| file);
        let Some(text) = self.text(&resolve(part, &format!("_rels/{file}.rels")))? else {
            return Ok(Rels::new());
        };
        let xml = parse(&text)?;
        Ok(xml::elements(xml.root_element())
            .filter(|n| xml::attr(*n, "TargetMode") != Some("External"))
            .filter_map(|n| {
                let rel = Rel {
                    kind: xml::attr(n, "Type")?.to_string(),
                    target: resolve(part, xml::attr(n, "Target")?),
                };
                Some((xml::attr(n, "Id")?.to_string(), rel))
            })
            .collect())
    }
}

fn parse(text: &str) -> Result<roxmltree::Document<'_>> {
    if crate::svg::xml_depth(text) > MAX_XML_DEPTH {
        return Err(ImportError::Malformed(
            tr("elements are nested too deeply").into(),
        ));
    }
    let options = roxmltree::ParsingOptions {
        nodes_limit: 2_000_000,
        ..Default::default()
    };
    roxmltree::Document::parse_with_options(text, options)
        .map_err(|e| ImportError::Malformed(e.to_string()))
}

pub(crate) fn import(data: &[u8], options: &ImportOptions) -> Result<ImportedDocument> {
    let zip =
        ZipArchive::new(Cursor::new(data)).map_err(|e| ImportError::Malformed(e.to_string()))?;
    let mut package = Package {
        zip,
        left: options.max_file_bytes,
    };
    const PRESENTATION: &str = "ppt/presentation.xml";
    let missing = || ImportError::Malformed(tr("the presentation has no slides").into());
    let text = package.text(PRESENTATION)?.ok_or_else(missing)?;
    let presentation = parse(&text)?;
    let presentation = presentation.root_element();
    let rels = package.rels(PRESENTATION)?;
    let size = |name: &str| {
        xml::child(presentation, "sldSz")
            .and_then(|s| xml::number(s, name))
            .map(|v| v / EMU_PER_PX)
            .filter(|v| *v >= 1.0)
    };
    let (width, height) = size("cx")
        .zip(size("cy"))
        .ok_or_else(|| ImportError::Malformed(tr("the slides have no size").into()))?;
    if width * height > options.max_pixels as f64 {
        return Err(ImportError::TooLarge(trf!(
            "slides of {width} × {height} pixels",
            width = width.round(),
            height = height.round()
        )));
    }
    let slides: Vec<&str> = xml::child(presentation, "sldIdLst")
        .into_iter()
        .flat_map(xml::elements)
        .filter_map(|id| xml::relation(id, "id"))
        .filter_map(|id| rels.get(id).map(|r| r.target.as_str()))
        .collect();
    if slides.is_empty() {
        return Err(missing());
    }

    let mut reader = Reader {
        package,
        options,
        report: Report::default(),
        next_id: 1,
        pixels: 0,
        pictures: HashMap::new(),
    };
    if slides.len() > MAX_SLIDES {
        reader.report.dropped(
            "pptx.many-slides",
            None,
            trf!(
                "Only the first {count} slides were opened.",
                count = MAX_SLIDES
            ),
        );
    }
    let defaults = xml::child(presentation, "defaultTextStyle");
    let mut layers = Vec::new();
    for (i, part) in slides.iter().take(MAX_SLIDES).enumerate() {
        let x = i as f64 * (width + GAP);
        let slide = reader.slide(part, i + 1, (x, width, height), defaults)?;
        layers.push(slide);
    }
    let count = layers.len() as f64;
    Ok(ImportedDocument {
        format: SourceFormat::Pptx,
        width: count * width + (count - 1.0) * GAP,
        height,
        dpi: Some(96.0),
        layers,
        composite: None,
        guides: Vec::new(),
        warnings: reader.report.finish(),
    })
}

/// What the layers of one slide, layout or master are read with.
#[derive(Clone, Copy)]
struct Page<'a> {
    palette: Palette<'a>,
    layout: Option<Node<'a>>,
    master: Option<Node<'a>>,
    /// The master's styles for titles, body text and the rest.
    master_styles: Option<Node<'a>>,
    defaults: Option<Node<'a>>,
    rels: &'a Rels,
    /// Whether this is the slide itself, rather than what it is based on.
    own: bool,
    number: usize,
    /// The slide's background, for shapes that take it as their own fill.
    behind: Option<Behind<'a>>,
}

#[derive(Clone, Copy)]
struct Behind<'a> {
    fill: Fill<'a>,
    /// With the color a theme's fill is asked for in.
    palette: Palette<'a>,
    rels: &'a Rels,
    whole: Placed,
}

/// Whether a shape has neither words nor a picture of its own.
fn is_empty(shape: Node<'_>) -> bool {
    let words = xml::child(shape, "txBody")
        .is_some_and(|b| b.descendants().any(|n| n.tag_name().name() == "t"));
    let picture = xml::child(shape, "spPr").is_some_and(|p| xml::child(p, "blipFill").is_some());
    !words && !picture
}

/// `picture` redrawn between two colors by how light each pixel is.
fn two_tone(mut picture: Raster, (dark, light): (Color, Color)) -> Raster {
    for pixel in picture.rgba.chunks_exact_mut(4) {
        let light_share =
            (u32::from(pixel[0]) * 54 + u32::from(pixel[1]) * 183 + u32::from(pixel[2]) * 19) / 256;
        let mix = |a: u8, b: u8| {
            ((u32::from(a) * (255 - light_share) + u32::from(b) * light_share) / 255) as u8
        };
        pixel[0] = mix(dark.r, light.r);
        pixel[1] = mix(dark.g, light.g);
        pixel[2] = mix(dark.b, light.b);
    }
    picture
}

/// Where a box ends up on the canvas.
#[derive(Clone, Copy)]
struct Placed {
    center: (f64, f64),
    width: f64,
    height: f64,
    /// In radians, clockwise.
    angle: f64,
    flip: (bool, bool),
}

impl Placed {
    /// From the box's own pixels to the canvas.
    fn transform(&self, flip: (bool, bool)) -> Transform {
        let (sin, cos) = self.angle.sin_cos();
        let turn = Transform {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: self.center.0,
            f: self.center.1,
        };
        let sign = |flipped| if flipped { -1.0 } else { 1.0 };
        turn.then_inner(&Transform::scale(sign(flip.0), sign(flip.1)))
            .then_inner(&Transform::translate(-self.width / 2.0, -self.height / 2.0))
    }

    fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width, self.height).transformed(&self.transform(self.flip))
    }
}

#[derive(Clone, Copy)]
struct Box2 {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    angle: f64,
    flip: (bool, bool),
}

/// The place an `a:xfrm` gives, in the units of the shape's parent.
fn read_box(xfrm: Node<'_>) -> Option<Box2> {
    let pair = |name: &str, x: &str, y: &str| {
        let node = xml::child(xfrm, name)?;
        Some((xml::number(node, x)?, xml::number(node, y)?))
    };
    let (x, y) = pair("off", "x", "y")?;
    let (width, height) = pair("ext", "cx", "cy")?;
    let flip = |name| xml::attr(xfrm, name).is_some_and(xml::flag);
    Some(Box2 {
        x,
        y,
        width: width.max(0.0),
        height: height.max(0.0),
        angle: (xml::number(xfrm, "rot").unwrap_or(0.0) / 60_000.0).to_radians(),
        flip: (flip("flipH"), flip("flipV")),
    })
}

/// Where `own`, given in a group's units, is on the canvas. `space` maps those
/// units to it.
fn place(space: &Transform, own: &Box2) -> Placed {
    let center = space.apply(own.x + own.width / 2.0, own.y + own.height / 2.0);
    let mirrored = space.a * space.d - space.b * space.c < 0.0;
    let (angle, turn) = if mirrored {
        ((-space.b).atan2(-space.a), -own.angle)
    } else {
        (space.b.atan2(space.a), own.angle)
    };
    Placed {
        center: (center.x, center.y),
        width: own.width * space.a.hypot(space.b),
        height: own.height * space.c.hypot(space.d),
        angle: angle + turn,
        flip: (own.flip.0 != mirrored, own.flip.1),
    }
}

/// The placeholder a shape stands in, if it is one.
fn placeholder<'a>(shape: Node<'a>) -> Option<Node<'a>> {
    let properties = xml::elements(shape).find(|n| n.tag_name().name().starts_with("nv"))?;
    xml::path(properties, &["nvPr", "ph"])
}

/// The shape of `tree` that `wanted`, a slide's placeholder, is based on.
fn based_on<'a>(tree: Option<Node<'a>>, wanted: Node<'_>, master: bool) -> Option<Node<'a>> {
    let kind = |ph: Node<'_>| match xml::attr(ph, "type").unwrap_or("obj") {
        "title" | "ctrTitle" => "title",
        "dt" => "dt",
        "ftr" => "ftr",
        "sldNum" => "sldNum",
        _ if master => "body",
        "subTitle" => "subTitle",
        "body" => "body",
        _ => "obj",
    };
    let tree = tree?;
    let shapes = || xml::elements(tree).filter_map(|s| Some((s, placeholder(s)?)));
    let index = xml::attr(wanted, "idx");
    // A layout tells its placeholders apart by number, a master by kind.
    let numbered = index
        .filter(|_| !master)
        .and_then(|i| shapes().find(|(_, ph)| xml::attr(*ph, "idx") == Some(i)));
    numbered
        .or_else(|| shapes().find(|(_, ph)| kind(*ph) == kind(wanted)))
        .map(|(shape, _)| shape)
}

/// The name of a shape and whether it is hidden.
fn named(shape: Node<'_>) -> (String, bool) {
    let properties = xml::elements(shape)
        .find(|n| n.tag_name().name().starts_with("nv"))
        .and_then(|n| xml::child(n, "cNvPr"));
    let name = properties
        .and_then(|p| xml::attr(p, "name"))
        .unwrap_or_default();
    // Google Slides names everything "Google Shape;55;p13".
    let name = if name.is_empty() || name.starts_with("Google Shape") {
        "Shape"
    } else {
        name
    };
    let hidden = properties
        .and_then(|p| xml::attr(p, "hidden"))
        .is_some_and(xml::flag);
    (name.chars().take(200).collect(), hidden)
}

struct Reader<'a, 'o> {
    package: Package<'a>,
    options: &'o ImportOptions,
    report: Report,
    next_id: u32,
    /// Pixels of all pictures used so far.
    pixels: u64,
    /// Decoded once, however often a picture is used.
    pictures: HashMap<String, Option<Raster>>,
}

/// The `p:spTree` of a slide, layout or master.
fn tree<'a>(root: Node<'a>) -> Option<Node<'a>> {
    xml::path(root, &["cSld", "spTree"])
}

fn color_map(root: Node<'_>, map: &mut ColorMap) {
    let given = xml::child(root, "clrMap")
        .or_else(|| xml::path(root, &["clrMapOvr", "overrideClrMapping"]));
    if let Some(given) = given {
        for a in given.attributes() {
            map.insert(a.name().to_string(), a.value().to_string());
        }
    }
}

impl Reader<'_, '_> {
    fn layer(&mut self, name: String, transform: Transform, kind: LayerKind) -> Result<Layer> {
        if self.next_id as usize > self.options.max_layers {
            return Err(ImportError::TooLarge(tr("too many layers").into()));
        }
        let id = self.next_id;
        self.next_id += 1;
        Ok(Layer {
            id,
            name,
            visible: true,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            locked: false,
            clipped: false,
            transform,
            bounds: None,
            mask: None,
            soft_mask: None,
            clip: None,
            preview: None,
            style: None,
            blur: 0.0,
            kind,
        })
    }

    fn slide(
        &mut self,
        part: &str,
        number: usize,
        (x, width, height): (f64, f64, f64),
        defaults: Option<Node<'_>>,
    ) -> Result<Layer> {
        let gone = || ImportError::Malformed(trf!("slide {number} is missing", number));
        let slide_text = self.package.text(part)?.ok_or_else(gone)?;
        let slide_rels = self.package.rels(part)?;
        let mut based: [(Option<String>, Rels); 3] = Default::default();
        // The layout, its master and the master's theme, each naming the next.
        let mut from = of_kind(&slide_rels, "slideLayout").map(str::to_string);
        for (i, next) in ["slideMaster", "theme", ""].iter().enumerate() {
            let Some(part) = from.take() else {
                break;
            };
            let rels = self.package.rels(&part)?;
            from = of_kind(&rels, next).map(str::to_string);
            based[i] = (self.package.text(&part)?, rels);
        }
        let [
            (layout, layout_rels),
            (master, master_rels),
            (theme, theme_rels),
        ] = based;
        let slide = parse(&slide_text)?;
        let layout = layout.as_deref().map(parse).transpose()?;
        let master = master.as_deref().map(parse).transpose()?;
        let theme_doc = theme.as_deref().map(parse).transpose()?;
        // The theme's fills for backgrounds, which `bgRef` counts from 1001.
        let themed_backgrounds = theme_doc.as_ref().and_then(|d| {
            xml::path(
                d.root_element(),
                &["themeElements", "fmtScheme", "bgFillStyleLst"],
            )
        });
        let slide = slide.root_element();
        let layout = layout.as_ref().map(|d| d.root_element());
        let master = master.as_ref().map(|d| d.root_element());
        let theme: Theme = theme_doc
            .as_ref()
            .map(|d| paint::theme(d.root_element()))
            .unwrap_or_default();
        let mut map = ColorMap::new();
        for root in [master, layout, Some(slide)].into_iter().flatten() {
            color_map(root, &mut map);
        }
        let page = Page {
            palette: Palette {
                theme: &theme,
                map: &map,
                placeholder: None,
            },
            layout: layout.and_then(tree),
            master: master.and_then(tree),
            master_styles: master.and_then(|m| xml::child(m, "txStyles")),
            defaults,
            rels: &slide_rels,
            own: true,
            number,
            behind: None,
        };
        let mut page = page;

        let mut space = Transform::translate(x, 0.0);
        space = space.then_inner(&Transform::scale(1.0 / EMU_PER_PX, 1.0 / EMU_PER_PX));
        let mut layers = Vec::new();
        let mut background = None;

        // The first of the three that says anything about the background.
        let found = [
            (Some(slide), &slide_rels),
            (layout, &layout_rels),
            (master, &master_rels),
        ]
        .into_iter()
        .find_map(|(root, rels)| Some((xml::path(root?, &["cSld", "bg"])?, rels)));
        match found {
            Some((bg, rels)) => {
                let mut rels = rels;
                let mut palette = page.palette;
                let fill = if let Some(properties) = xml::child(bg, "bgPr") {
                    palette.fill(properties)
                } else {
                    xml::child(bg, "bgRef").and_then(|r| {
                        let color = palette.color(r);
                        let themed = xml::attr(r, "idx")
                            .and_then(|i| i.parse::<usize>().ok()?.checked_sub(1001))
                            .and_then(|i| xml::elements(themed_backgrounds?).nth(i));
                        let themed = themed.and_then(|n| {
                            let palette = Palette {
                                placeholder: color,
                                ..page.palette
                            };
                            Some((palette.as_fill(n)?, palette))
                        });
                        match themed {
                            Some((fill, with_color)) => {
                                palette = with_color;
                                rels = &theme_rels;
                                Some(fill)
                            }
                            None => color.map(Fill::Solid),
                        }
                    })
                };
                let whole = Placed {
                    center: (x + width / 2.0, height / 2.0),
                    width,
                    height,
                    angle: 0.0,
                    flip: (false, false),
                };
                match fill {
                    Some(Fill::Solid(color)) => {
                        background = Some(color);
                        let fill = Fill::Solid(color);
                        page.behind = Some(Behind {
                            fill,
                            palette,
                            rels,
                            whole,
                        });
                    }
                    Some(fill @ (Fill::Gradient(_) | Fill::Picture(_))) => {
                        page.behind = Some(Behind {
                            fill,
                            palette,
                            rels,
                            whole,
                        });
                        let outline = Geometry::Rect {
                            rect: Rect::new(0.0, 0.0, width, height),
                            rx: 0.0,
                            ry: 0.0,
                        };
                        let page = Page {
                            rels,
                            palette,
                            ..page
                        };
                        let layer = self.filled(
                            "Background".into(),
                            &whole,
                            (outline, FillRule::NonZero),
                            Some(fill),
                            None,
                            &page,
                        )?;
                        layers.extend(layer);
                    }
                    _ => background = Some(Color::WHITE),
                }
            }
            None => background = Some(Color::WHITE),
        }
        // A slide that says nothing is white behind such shapes too.
        page.behind.get_or_insert_with(|| Behind {
            fill: Fill::Solid(Color::WHITE),
            palette: page.palette,
            rels: &slide_rels,
            whole: Placed {
                center: (x + width / 2.0, height / 2.0),
                width,
                height,
                angle: 0.0,
                flip: (false, false),
            },
        });

        // What the master and the layout draw themselves lies under the slide.
        let shows = |root: Option<Node<'_>>| {
            root.and_then(|r| xml::attr(r, "showMasterSp"))
                .is_none_or(xml::flag)
        };
        let under = [
            (master, &master_rels, shows(Some(slide)) && shows(layout)),
            (layout, &layout_rels, shows(Some(slide))),
        ];
        for (root, rels, shown) in under {
            if let Some(tree) = root.and_then(tree).filter(|_| shown) {
                let page = Page {
                    rels,
                    own: false,
                    ..page
                };
                self.shapes(tree, &space, &page, None, 0, &mut layers)?;
            }
        }
        if let Some(tree) = tree(slide) {
            self.shapes(tree, &space, &page, None, 0, &mut layers)?;
        }

        let group = LayerKind::Group(Group {
            children: layers,
            artboard: Some(Artboard {
                rect: Rect::new(x, 0.0, width, height),
                background,
            }),
            pass_through: false,
            solid: false,
        });
        let mut board = self.layer(format!("Slide {number}"), Transform::IDENTITY, group)?;
        board.bounds = Some(Rect::new(x, 0.0, width, height));
        Ok(board)
    }

    fn shapes<'a>(
        &mut self,
        tree: Node<'a>,
        space: &Transform,
        page: &Page<'a>,
        group_fill: Option<Node<'a>>,
        depth: usize,
        out: &mut Vec<Layer>,
    ) -> Result<()> {
        for node in xml::elements(tree) {
            match node.tag_name().name() {
                "sp" | "cxnSp" => self.shape(node, space, page, group_fill, out)?,
                "pic" => self.picture(node, space, page, out)?,
                "grpSp" => self.group(node, space, page, group_fill, depth, out)?,
                "graphicFrame" => self.frame(node, space, page, out)?,
                "AlternateContent" => {
                    // What the file offers to programs that know less.
                    let content =
                        xml::child(node, "Fallback").or_else(|| xml::child(node, "Choice"));
                    if let Some(content) = content
                        && depth < MAX_GROUPS
                    {
                        self.shapes(content, space, page, group_fill, depth + 1, out)?;
                    }
                }
                "contentPart" => self.report.dropped(
                    "pptx.ink",
                    None,
                    tr("Drawings made with a pen were not opened."),
                ),
                _ => {}
            }
        }
        Ok(())
    }

    fn group<'a>(
        &mut self,
        node: Node<'a>,
        space: &Transform,
        page: &Page<'a>,
        group_fill: Option<Node<'a>>,
        depth: usize,
        out: &mut Vec<Layer>,
    ) -> Result<()> {
        if depth >= MAX_GROUPS {
            self.report.dropped(
                "pptx.nesting",
                None,
                tr("Groups nested very deeply were left out."),
            );
            return Ok(());
        }
        let (name, hidden) = named(node);
        let properties = xml::child(node, "grpSpPr");
        let mut inner = *space;
        if let Some(xfrm) = properties.and_then(|p| xml::child(p, "xfrm"))
            && let Some(own) = read_box(xfrm)
        {
            let pair = |name: &str, x: &str, y: &str, or: (f64, f64)| {
                xml::child(xfrm, name)
                    .and_then(|n| Some((xml::number(n, x)?, xml::number(n, y)?)))
                    .unwrap_or(or)
            };
            let from = pair("chOff", "x", "y", (own.x, own.y));
            let size = pair("chExt", "cx", "cy", (own.width, own.height));
            let ratio = |new: f64, old: f64| if old > 0.0 { new / old } else { 1.0 };
            let (sin, cos) = own.angle.sin_cos();
            let sign = |flipped| if flipped { -1.0 } else { 1.0 };
            let turn = Transform {
                a: cos,
                b: sin,
                c: -sin,
                d: cos,
                e: own.x + own.width / 2.0,
                f: own.y + own.height / 2.0,
            };
            inner = inner
                .then_inner(&turn)
                .then_inner(&Transform::scale(sign(own.flip.0), sign(own.flip.1)))
                .then_inner(&Transform::translate(-own.width / 2.0, -own.height / 2.0))
                .then_inner(&Transform::scale(
                    ratio(own.width, size.0),
                    ratio(own.height, size.1),
                ))
                .then_inner(&Transform::translate(-from.0, -from.1));
        }
        if !inner.is_finite() {
            return Ok(());
        }
        // Shapes inside may take the group's fill as their own.
        let fill = properties
            .filter(|p| !matches!(page.palette.fill(*p), None | Some(Fill::Group)))
            .or(group_fill);
        let mut children = Vec::new();
        self.shapes(node, &inner, page, fill, depth + 1, &mut children)?;
        if !children.is_empty() {
            let mut layer = self.together(name, children)?;
            layer.visible = !hidden;
            out.push(layer);
        }
        Ok(())
    }

    fn together(&mut self, name: String, children: Vec<Layer>) -> Result<Layer> {
        let bounds = children.iter().filter_map(|l| l.bounds).reduce(Rect::union);
        let group = LayerKind::Group(Group {
            children,
            artboard: None,
            pass_through: true,
            solid: false,
        });
        let mut layer = self.layer(name, Transform::IDENTITY, group)?;
        layer.bounds = bounds;
        Ok(layer)
    }

    fn shape<'a>(
        &mut self,
        node: Node<'a>,
        space: &Transform,
        page: &Page<'a>,
        group_fill: Option<Node<'a>>,
        out: &mut Vec<Layer>,
    ) -> Result<()> {
        let holder = placeholder(node);
        // A layout's placeholders are only filled in by slides.
        if holder.is_some() && !page.own {
            return Ok(());
        }
        let from_layout = holder.and_then(|ph| based_on(page.layout, ph, false));
        let from_master = holder.and_then(|ph| based_on(page.master, ph, true));
        let chain: Vec<Node<'a>> = [Some(node), from_layout, from_master]
            .into_iter()
            .flatten()
            .collect();
        let properties: Vec<Node<'a>> = chain
            .iter()
            .filter_map(|s| xml::child(*s, "spPr"))
            .collect();
        let (name, hidden) = named(node);
        // PowerPoint doesn't show a placeholder nobody filled in. It is kept,
        // hidden, for whoever wants its box.
        let hidden = hidden || (holder.is_some() && is_empty(node));
        let Some(own) = properties
            .iter()
            .find_map(|p| xml::child(*p, "xfrm"))
            .and_then(read_box)
        else {
            self.report.dropped(
                "pptx.unplaced",
                None,
                tr("A shape without a place on the slide was left out."),
            );
            return Ok(());
        };
        let placed = place(space, &own);
        let style = xml::child(node, "style");
        let reference = |which: &str| {
            let node = xml::child(style?, which)?;
            let index = xml::attr(node, "idx").unwrap_or("0");
            (index != "0").then(|| Some((page.palette.color(node)?, index)))?
        };

        let outline = properties.iter().find(|p| {
            xml::child(**p, "custGeom").is_some() || xml::child(**p, "prstGeom").is_some()
        });
        let (filled_outline, drawn_outline, rule) =
            self.outline(outline.copied(), &own, &placed, &name);

        let fill = match properties.iter().find_map(|p| page.palette.fill(*p)) {
            Some(Fill::Group) => group_fill.and_then(|p| page.palette.fill(p)),
            Some(fill) => Some(fill),
            None => reference("fillRef").map(|(color, _)| Fill::Solid(color)),
        };
        let line = properties.iter().find_map(|p| xml::child(*p, "ln"));
        let themed = reference("lnRef").and_then(|(c, i)| Some((c, i.parse().ok()?)));
        let stroke = page.palette.stroke(line, themed);
        // What the shape says about effects counts, even to say there are none.
        let shadow = match properties
            .iter()
            .find(|p| xml::child(**p, "effectLst").is_some())
        {
            Some(p) => page.palette.shadow(*p),
            None => style
                .and_then(|s| xml::child(s, "effectRef"))
                .and_then(|r| xml::attr(r, "idx")?.parse::<usize>().ok())
                .and_then(|i| page.palette.theme.shadows.get(i.checked_sub(1)?)?.clone()),
        };

        let mut layers = Vec::new();
        let same = filled_outline == drawn_outline;
        let drawn_stroke = stroke.clone().filter(|_| same);
        let background = xml::attr(node, "useBgFill").is_some_and(xml::flag);
        let behind = page.behind.filter(|_| background);
        if let (Some(outline), Some(behind)) = (&filled_outline, behind) {
            layers.extend(self.through(
                name.clone(),
                &placed,
                (outline.clone(), rule),
                drawn_stroke,
                behind,
                page,
            )?);
        } else if let Some(outline) = filled_outline {
            layers.extend(self.filled(
                name.clone(),
                &placed,
                (outline, rule),
                fill,
                drawn_stroke,
                page,
            )?);
        }
        if !same && let (Some(outline), Some(stroke)) = (drawn_outline, stroke.clone()) {
            layers.extend(self.filled(
                name.clone(),
                &placed,
                (outline, rule),
                None,
                Some(stroke),
                page,
            )?);
        }
        if let Some(line) = line
            && let Some(stroke) = &stroke
        {
            self.arrows(line, stroke, &placed, outline.copied(), &name, &mut layers)?;
        }

        let body = xml::child(node, "txBody");
        let lists = chain
            .iter()
            .filter_map(|s| xml::path(*s, &["txBody", "lstStyle"]))
            .collect();
        let bodies = chain
            .iter()
            .filter_map(|s| xml::path(*s, &["txBody", "bodyPr"]))
            .collect();
        let kind = holder.map(|ph| xml::attr(ph, "type").unwrap_or("obj"));
        let heading = matches!(kind, Some("title" | "ctrTitle"));
        let master_style = kind.and_then(|kind| {
            let which = match kind {
                "title" | "ctrTitle" => "titleStyle",
                "dt" | "ftr" | "sldNum" => "otherStyle",
                _ => "bodyStyle",
            };
            xml::child(page.master_styles?, which)
        });
        let font = style.and_then(|s| xml::child(s, "fontRef"));
        let sources = text::Sources {
            lists,
            weak: master_style.into_iter().chain(page.defaults).collect(),
            bodies,
            color: font.and_then(|f| page.palette.color(f)),
            heading: heading || font.and_then(|f| xml::attr(f, "idx")) == Some("major"),
            bold: false,
            slide_number: page.number,
        };
        let plain = layers.is_empty();
        // A diagram's shapes may give their words a box of their own, turned
        // from the shape's.
        let room = xml::child(node, "txXfrm")
            .and_then(read_box)
            .map_or(placed, |own| Placed {
                angle: placed.angle + own.angle,
                ..place(space, &own)
            });
        if let Some(mut layer) = self.words(body, &sources, &room, &name, page)? {
            if plain {
                layer.style = shadow.clone();
            }
            layers.push(layer);
        }
        if let Some(first) = layers.first_mut()
            && !plain
        {
            first.style = shadow;
        }
        self.finish(name, hidden, layers, out)
    }

    /// Adds the layers one shape became, as a group when there are several.
    fn finish(
        &mut self,
        name: String,
        hidden: bool,
        mut layers: Vec<Layer>,
        out: &mut Vec<Layer>,
    ) -> Result<()> {
        let mut layer = match layers.len() {
            0 => return Ok(()),
            1 => layers.remove(0),
            _ => self.together(name, layers)?,
        };
        layer.visible = !hidden;
        out.push(layer);
        Ok(())
    }

    /// [`Self::finish`] for a drawing that is one object, as a chart is.
    fn whole(
        &mut self,
        name: String,
        hidden: bool,
        layers: Vec<Layer>,
        out: &mut Vec<Layer>,
    ) -> Result<()> {
        self.finish(name, hidden, layers, out)?;
        if let Some(LayerKind::Group(group)) = out.last_mut().map(|l| &mut l.kind) {
            group.solid = true;
        }
        Ok(())
    }

    /// The layer for the words of a box, if it has any.
    fn words(
        &mut self,
        body: Option<Node<'_>>,
        sources: &text::Sources<'_>,
        placed: &Placed,
        name: &str,
        page: &Page<'_>,
    ) -> Result<Option<Layer>> {
        let at = At {
            id: self.next_id,
            path: name,
        };
        let size = (placed.width, placed.height);
        let Some((text, x, y)) =
            text::read(body, sources, page.palette, size, &mut self.report, at)
        else {
            return Ok(None);
        };
        // Words are never mirrored; upside down, they turn with the shape.
        let mut upright = *placed;
        if placed.flip.1 {
            upright.angle += std::f64::consts::PI;
        }
        let transform = upright
            .transform((false, false))
            .then_inner(&Transform::translate(x, y));
        let mut layer = self.layer(name.to_string(), transform, LayerKind::Text(text))?;
        layer.bounds = Some(placed.bounds());
        Ok(Some(layer))
    }

    /// The outline of a shape, to fill and to draw around.
    fn outline(
        &mut self,
        properties: Option<Node<'_>>,
        own: &Box2,
        placed: &Placed,
        name: &str,
    ) -> (Option<Geometry>, Option<Geometry>, FillRule) {
        let (w, h) = (placed.width.max(0.01), placed.height.max(0.01));
        if let Some(custom) = properties.and_then(|p| xml::child(p, "custGeom")) {
            let guides = Guides::new(own.width, own.height);
            let (filled, drawn) = geometry::custom(custom, guides, w, h);
            let path = |p: Vec<PathSegment>| (!p.is_empty()).then_some(Geometry::Path(p));
            return (path(filled), path(drawn), FillRule::EvenOdd);
        }
        let preset = properties.and_then(|p| xml::child(p, "prstGeom"));
        let kind = preset.and_then(|p| xml::attr(p, "prst")).unwrap_or("rect");
        let adjust = preset.and_then(|p| xml::child(p, "avLst"));
        let shape = geometry::preset(kind, adjust, w, h).unwrap_or_else(|| {
            self.report.approximated(
                "pptx.shape",
                Some(At {
                    id: self.next_id,
                    path: name,
                }),
                trf!("The shape \"{kind}\" became a rectangle.", kind),
            );
            Geometry::Rect {
                rect: Rect::new(0.0, 0.0, w, h),
                rx: 0.0,
                ry: 0.0,
            }
        });
        // A line has nothing inside.
        let open = matches!(
            kind,
            "line"
                | "straightConnector1"
                | "bentConnector2"
                | "bentConnector3"
                | "curvedConnector3"
                | "arc"
                | "leftBrace"
                | "rightBrace"
        );
        (
            (!open).then(|| shape.clone()),
            Some(shape),
            FillRule::NonZero,
        )
    }

    /// The layer for an outline with its fill and line, if it shows at all.
    fn filled(
        &mut self,
        name: String,
        placed: &Placed,
        (geometry, fill_rule): (Geometry, FillRule),
        fill: Option<Fill<'_>>,
        stroke: Option<Stroke>,
        page: &Page<'_>,
    ) -> Result<Option<Layer>> {
        let transform = placed.transform(placed.flip);
        let paint = match fill {
            Some(Fill::Solid(color)) => Some(Paint::Solid(color)),
            Some(Fill::Gradient(g)) => page.palette.gradient(g, placed.width, placed.height),
            Some(Fill::Picture(blip)) => {
                let picture = self.blip(blip, placed, &name, page)?;
                let Some(mut layer) = picture else {
                    return Ok(None);
                };
                // The picture shows through the outline only.
                let whole = matches!(&geometry, Geometry::Rect { rx, .. } if *rx == 0.0);
                if !whole {
                    layer.clip = Some(Clip {
                        shapes: vec![ClipShape {
                            geometry: geometry.clone(),
                            transform,
                            fill_rule,
                        }],
                    });
                }
                if stroke.is_none() {
                    return Ok(Some(layer));
                }
                let around = LayerKind::Shape(Shape {
                    geometry,
                    fill: None,
                    fill_rule,
                    stroke,
                });
                let mut around = self.layer(name.clone(), transform, around)?;
                around.bounds = Some(placed.bounds());
                return Ok(Some(self.together(name, vec![layer, around])?));
            }
            _ => None,
        };
        if paint.is_none() && stroke.is_none() {
            return Ok(None);
        }
        let kind = LayerKind::Shape(Shape {
            geometry,
            fill: paint,
            fill_rule,
            stroke,
        });
        let mut layer = self.layer(name, transform, kind)?;
        layer.bounds = Some(placed.bounds());
        Ok(Some(layer))
    }

    /// A shape filled with its part of the slide's background.
    fn through(
        &mut self,
        name: String,
        placed: &Placed,
        (geometry, fill_rule): (Geometry, FillRule),
        stroke: Option<Stroke>,
        behind: Behind<'_>,
        page: &Page<'_>,
    ) -> Result<Option<Layer>> {
        let transform = placed.transform(placed.flip);
        let whole = behind.whole;
        match behind.fill {
            Fill::Gradient(g) => {
                let mut paint = behind.palette.gradient(g, whole.width, whole.height);
                // The gradient stays where the slide has it.
                let back = Transform::translate(
                    (whole.center.0 - whole.width / 2.0) - (placed.center.0 - placed.width / 2.0),
                    (whole.center.1 - whole.height / 2.0) - (placed.center.1 - placed.height / 2.0),
                );
                if let Some(
                    Paint::LinearGradient { transform, .. }
                    | Paint::RadialGradient { transform, .. },
                ) = &mut paint
                {
                    *transform = back;
                }
                let kind = LayerKind::Shape(Shape {
                    geometry,
                    fill: paint,
                    fill_rule,
                    stroke,
                });
                let mut layer = self.layer(name, transform, kind)?;
                layer.bounds = Some(placed.bounds());
                Ok(Some(layer))
            }
            Fill::Picture(blip) => {
                let behind = Page {
                    rels: behind.rels,
                    palette: behind.palette,
                    ..*page
                };
                let Some(mut picture) = self.blip(blip, &whole, &name, &behind)? else {
                    return Ok(None);
                };
                picture.clip = Some(Clip {
                    shapes: vec![ClipShape {
                        geometry: geometry.clone(),
                        transform,
                        fill_rule,
                    }],
                });
                if stroke.is_none() {
                    return Ok(Some(picture));
                }
                let around = self.filled(
                    name.clone(),
                    placed,
                    (geometry, fill_rule),
                    None,
                    stroke,
                    page,
                )?;
                let Some(around) = around else {
                    return Ok(Some(picture));
                };
                Ok(Some(self.together(name, vec![picture, around])?))
            }
            fill => self.filled(
                name,
                placed,
                (geometry, fill_rule),
                Some(fill),
                stroke,
                page,
            ),
        }
    }

    /// Triangles for the arrowheads of a straight line.
    fn arrows(
        &mut self,
        line: Node<'_>,
        stroke: &Stroke,
        placed: &Placed,
        properties: Option<Node<'_>>,
        name: &str,
        out: &mut Vec<Layer>,
    ) -> Result<()> {
        let end = |which: &str| {
            xml::child(line, which)
                .and_then(|n| xml::attr(n, "type"))
                .is_some_and(|t| t != "none")
        };
        let (head, tail) = (end("headEnd"), end("tailEnd"));
        if !head && !tail {
            return Ok(());
        }
        let kind = properties
            .and_then(|p| xml::child(p, "prstGeom"))
            .and_then(|p| xml::attr(p, "prst"));
        let (w, h) = (placed.width, placed.height);
        let length = w.hypot(h);
        if !matches!(kind, Some("line" | "straightConnector1")) || length <= 0.0 {
            self.report.approximated(
                "pptx.arrowheads",
                None,
                tr("Some arrowheads were not kept."),
            );
            return Ok(());
        }
        let size = (stroke.width * 3.0).max(6.0);
        let (dx, dy) = (w / length, h / length);
        let mut path = Vec::new();
        // The head is at the line's start and the tail at its end.
        for (wanted, tip, way) in [(head, (0.0, 0.0), -1.0), (tail, (w, h), 1.0)] {
            if !wanted {
                continue;
            }
            let back = (tip.0 - dx * size * way, tip.1 - dy * size * way);
            let point = |x, y| Point { x, y };
            path.extend([
                PathSegment::MoveTo(point(tip.0, tip.1)),
                PathSegment::LineTo(point(back.0 - dy * size / 2.0, back.1 + dx * size / 2.0)),
                PathSegment::LineTo(point(back.0 + dy * size / 2.0, back.1 - dx * size / 2.0)),
                PathSegment::Close,
            ]);
        }
        let kind = LayerKind::Shape(Shape {
            geometry: Geometry::Path(path),
            fill: Some(stroke.paint.clone()),
            fill_rule: FillRule::NonZero,
            stroke: None,
        });
        let mut layer = self.layer(name.to_string(), placed.transform(placed.flip), kind)?;
        layer.bounds = Some(placed.bounds());
        out.push(layer);
        Ok(())
    }

    fn picture<'a>(
        &mut self,
        node: Node<'a>,
        space: &Transform,
        page: &Page<'a>,
        out: &mut Vec<Layer>,
    ) -> Result<()> {
        let holder = placeholder(node);
        if holder.is_some() && !page.own {
            return Ok(());
        }
        let from_layout = holder.and_then(|ph| based_on(page.layout, ph, false));
        let from_master = holder.and_then(|ph| based_on(page.master, ph, true));
        let properties: Vec<Node<'a>> = [Some(node), from_layout, from_master]
            .into_iter()
            .flatten()
            .filter_map(|s| xml::child(s, "spPr"))
            .collect();
        let (name, hidden) = named(node);
        let Some(blip) = xml::child(node, "blipFill") else {
            return Ok(());
        };
        let Some(own) = properties
            .iter()
            .find_map(|p| xml::child(*p, "xfrm"))
            .and_then(read_box)
        else {
            return Ok(());
        };
        let placed = place(space, &own);
        let moving = xml::path(node, &["nvPicPr", "nvPr"])
            .is_some_and(|p| xml::child(p, "videoFile").is_some());
        if moving {
            self.report.approximated(
                "pptx.video",
                None,
                tr("A video shows as its still picture."),
            );
        }
        let outline = properties.iter().find(|p| {
            xml::child(**p, "custGeom").is_some() || xml::child(**p, "prstGeom").is_some()
        });
        let (filled, _, rule) = self.outline(outline.copied(), &own, &placed, &name);
        let Some(outline) = filled else {
            return Ok(());
        };
        let line = properties.iter().find_map(|p| xml::child(*p, "ln"));
        let stroke = page.palette.stroke(line, None);
        let layer = self.filled(
            name.clone(),
            &placed,
            (outline, rule),
            Some(Fill::Picture(blip)),
            stroke,
            page,
        )?;
        let mut layers: Vec<Layer> = layer.into_iter().collect();
        if let Some(layer) = layers.first_mut() {
            layer.style = properties.iter().find_map(|p| page.palette.shadow(*p));
        }
        self.finish(name, hidden, layers, out)
    }

    /// The pixels of the picture stored at `part`.
    fn pixels(&mut self, part: &str) -> Result<Option<Raster>> {
        if let Some(known) = self.pictures.get(part) {
            return Ok(known.clone());
        }
        let data = self.package.bytes(part)?;
        let raster = match data {
            Some(data) => match crate::detect_format(&data) {
                Some(
                    format @ (SourceFormat::Png
                    | SourceFormat::Jpeg
                    | SourceFormat::Gif
                    | SourceFormat::WebP
                    | SourceFormat::Tiff
                    | SourceFormat::Bmp),
                ) => crate::raster::decode(
                    &data,
                    format,
                    self.options.max_pixels,
                    &mut self.report,
                    None,
                )
                .ok(),
                _ => None,
            },
            None => None,
        };
        self.pictures.insert(part.to_string(), raster.clone());
        Ok(raster)
    }

    /// The picture of an `a:blipFill`, cut and stretched over a box.
    fn blip(
        &mut self,
        fill: Node<'_>,
        placed: &Placed,
        name: &str,
        page: &Page<'_>,
    ) -> Result<Option<Layer>> {
        let blip = xml::child(fill, "blip");
        let part = blip
            .and_then(|b| xml::relation(b, "embed"))
            .and_then(|id| page.rels.get(id));
        let picture = match part {
            Some(part) => self.pixels(&part.target)?,
            None => None,
        };
        let at = At {
            id: self.next_id,
            path: name,
        };
        let Some(picture) = picture else {
            self.report.dropped(
                "pptx.picture",
                Some(at),
                tr("A picture in a format that cannot be read, or kept outside the file, was left out."),
            );
            return Ok(None);
        };
        if xml::child(fill, "tile").is_some() {
            self.report.approximated(
                "pptx.tiled-picture",
                Some(at),
                tr("A repeated picture was stretched once over its shape."),
            );
        }
        // Two colors the picture is redrawn in, from its darks to its lights.
        let duotone = blip.and_then(|b| xml::child(b, "duotone")).and_then(|d| {
            let mut colors = xml::elements(d).filter_map(|n| page.palette.one(n));
            Some((colors.next()?, colors.next()?))
        });
        let gray = blip.is_some_and(|b| xml::child(b, "grayscl").is_some());
        let duotone = duotone.or(gray.then_some((Color::BLACK, Color::WHITE)));
        let changed = blip.is_some_and(|b| {
            xml::elements(b).any(|n| matches!(n.tag_name().name(), "lum" | "biLevel" | "clrChange"))
        });
        if changed {
            self.report.approximated(
                "pptx.picture-colors",
                Some(at),
                tr("Color changes to a picture were not kept."),
            );
        }

        let sides = |node: Option<Node<'_>>| {
            ["l", "t", "r", "b"].map(|side| {
                node.and_then(|n| xml::share(n, side))
                    .unwrap_or(0.0)
                    .clamp(-10.0, 10.0)
            })
        };
        // The part of the picture used, as shares of it, and the box it fills.
        let [l, t, r, b] = sides(xml::child(fill, "srcRect"));
        let used = Rect::new(l, t, 1.0 - l - r, 1.0 - t - b);
        let [l, t, r, b] = sides(xml::path(fill, &["stretch", "fillRect"]));
        let into = Rect::new(
            l * placed.width,
            t * placed.height,
            (1.0 - l - r) * placed.width,
            (1.0 - t - b) * placed.height,
        );
        // What of the picture's width or height shows, and where in the box.
        let along = |from: f64, length: f64, start: f64, size: f64, room: f64, pixels: u32| {
            if length <= 0.0 || size <= 0.0 {
                return None;
            }
            let scale = size / length;
            let first = from.max(0.0).max(from - start / scale);
            let last = (from + length).min(1.0).min(from + (room - start) / scale);
            let a = (first * f64::from(pixels)).round() as u32;
            let b = ((last * f64::from(pixels)).round() as u32).min(pixels);
            (b > a).then(|| {
                let place = |px: u32| start + (f64::from(px) / f64::from(pixels) - from) * scale;
                (a, b - a, place(a), place(b) - place(a))
            })
        };
        let across = along(
            used.x,
            used.width,
            into.x,
            into.width,
            placed.width,
            picture.width,
        );
        let down = along(
            used.y,
            used.height,
            into.y,
            into.height,
            placed.height,
            picture.height,
        );
        let (Some((px, width, x, w)), Some((py, height, y, h))) = (across, down) else {
            return Ok(None);
        };
        self.pixels += u64::from(width) * u64::from(height);
        if self.pixels > self.options.max_total_pixels {
            return Err(ImportError::TooLarge(
                tr("its pictures are too large").into(),
            ));
        }
        let cut = if (width, height) == (picture.width, picture.height) {
            picture
        } else {
            let row = picture.width as usize * 4;
            let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
            for line in py..py + height {
                let start = line as usize * row + px as usize * 4;
                rgba.extend_from_slice(&picture.rgba[start..start + width as usize * 4]);
            }
            Raster {
                width,
                height,
                rgba,
            }
        };
        let cut = match duotone {
            Some(colors) => two_tone(cut, colors),
            None => cut,
        };
        let transform = placed
            .transform(placed.flip)
            .then_inner(&Transform::translate(x, y))
            .then_inner(&Transform::scale(
                w / f64::from(width),
                h / f64::from(height),
            ));
        let bounds = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        let mut layer = self.layer(name.to_string(), transform, LayerKind::Image(cut))?;
        layer.bounds = Some(bounds.transformed(&transform));
        layer.opacity = blip
            .and_then(|b| xml::child(b, "alphaModFix"))
            .and_then(|a| xml::share(a, "amt"))
            .unwrap_or(1.0)
            .clamp(0.0, 1.0) as f32;
        Ok(Some(layer))
    }

    /// A table becomes a rectangle and words for each of its cells. Charts and
    /// diagrams are not drawn.
    /// The shapes of a SmartArt diagram, from the drawing PowerPoint saves
    /// next to it. `None` if the file has no such drawing.
    fn diagram(
        &mut self,
        ids: Node<'_>,
        own: &Box2,
        space: &Transform,
        page: &Page<'_>,
    ) -> Result<Option<Vec<Layer>>> {
        let part = |id: &str| page.rels.get(id).map(|r| r.target.clone());
        let Some(data) = xml::relation(ids, "dm").and_then(part) else {
            return Ok(None);
        };
        let Some(data) = self.package.text(&data)? else {
            return Ok(None);
        };
        let data = parse(&data)?;
        // The data says which drawing is its own.
        let drawing = data
            .descendants()
            .find(|n| n.tag_name().name() == "dataModelExt")
            .and_then(|n| part(n.attribute("relId")?));
        let Some(drawing) = drawing else {
            return Ok(None);
        };
        let Some(text) = self.package.text(&drawing)? else {
            return Ok(None);
        };
        let rels = self.package.rels(&drawing)?;
        let xml = parse(&text)?;
        let Some(tree) = xml::child(xml.root_element(), "spTree") else {
            return Ok(None);
        };
        let page = Page {
            rels: &rels,
            ..*page
        };
        // The drawing measures from the corner of the frame.
        let space = space.then_inner(&Transform::translate(own.x, own.y));
        let mut layers = Vec::new();
        self.shapes(tree, &space, &page, None, 1, &mut layers)?;
        if layers.is_empty() {
            return Ok(None);
        }
        // The color behind the whole diagram is in its data.
        if let Some(fill) = xml::child(data.root_element(), "bg").and_then(|b| page.palette.fill(b))
        {
            let whole = Box2 {
                x: 0.0,
                y: 0.0,
                ..*own
            };
            let placed = place(&space, &whole);
            let outline = Geometry::Rect {
                rect: Rect::new(0.0, 0.0, placed.width, placed.height),
                rx: 0.0,
                ry: 0.0,
            };
            let behind = self.filled(
                "Background".into(),
                &placed,
                (outline, FillRule::NonZero),
                Some(fill),
                None,
                &page,
            )?;
            layers.splice(0..0, behind);
        }
        Ok(Some(layers))
    }

    /// A chart drawn from the numbers kept with it, if it is of a kind that
    /// can be.
    fn chart(
        &mut self,
        reference: Node<'_>,
        own: &Box2,
        space: &Transform,
        page: &Page<'_>,
        name: &str,
    ) -> Result<Option<Vec<Layer>>> {
        let part = xml::relation(reference, "id").and_then(|id| page.rels.get(id));
        let Some(source) = part.map(|r| r.target.clone()) else {
            return Ok(None);
        };
        let Some(text) = self.package.text(&source)? else {
            return Ok(None);
        };
        let xml = parse(&text)?;
        let placed = place(space, own);
        let size = (placed.width.max(1.0), placed.height.max(1.0));
        let rels = self.package.rels(&source)?;
        let mut theme = None;
        if let Some(own) = of_kind(&rels, "themeOverride")
            && let Some(text) = self.package.text(own)?
        {
            let own = parse(&text)?;
            theme = Some(paint::overridden(page.palette.theme, own.root_element()));
        }
        // A chart can also say for itself which theme color "bg1" and the
        // like stand for, whatever the slide under it says.
        let mut map = page.palette.map.clone();
        if let Some(own) = xml::child(xml.root_element(), "clrMapOvr") {
            for a in own.attributes() {
                map.insert(a.name().to_string(), a.value().to_string());
            }
        }
        let palette = Palette {
            theme: theme.as_ref().unwrap_or(page.palette.theme),
            map: &map,
            ..page.palette
        };
        // A chart pasted from a sheet still points at that file, and its text
        // starts at the sheet's size rather than the slide's.
        let linked = xml::child(xml.root_element(), "externalData")
            .and_then(|d| xml::relation(d, "id"))
            .is_some_and(|id| !rels.contains_key(id));
        let usual = if linked { 10.0 } else { 18.0 };
        let Some(parts) = chart::draw(xml.root_element(), palette, size, usual) else {
            return Ok(None);
        };
        let transform = placed.transform((false, false));
        let mut layers = Vec::new();
        // A picture behind the chart is kept with the chart itself.
        let picture =
            xml::child(xml.root_element(), "spPr").and_then(|p| xml::child(p, "blipFill"));
        if let Some(picture) = picture {
            let outline = Geometry::Rect {
                rect: Rect::new(0.0, 0.0, placed.width, placed.height),
                rx: 0.0,
                ry: 0.0,
            };
            layers.extend(self.filled(
                name.to_string(),
                &placed,
                (outline, FillRule::NonZero),
                Some(Fill::Picture(picture)),
                None,
                &Page {
                    rels: &rels,
                    ..*page
                },
            )?);
        }
        for part in parts {
            let layer = match part {
                chart::Part::Shape {
                    name,
                    geometry,
                    fill,
                    stroke,
                } => {
                    let bounds = geometry.bounds().map(|b| b.transformed(&transform));
                    let kind = LayerKind::Shape(Shape {
                        geometry,
                        fill,
                        fill_rule: FillRule::NonZero,
                        stroke,
                    });
                    let mut layer = self.layer(name, transform, kind)?;
                    layer.bounds = bounds;
                    layer
                }
                chart::Part::Words {
                    text,
                    area,
                    align,
                    turn,
                    style,
                    anchor,
                } => {
                    let (sin, cos) = turn.sin_cos();
                    let middle = (area.x + area.width / 2.0, area.y + area.height / 2.0);
                    let turned = Transform {
                        a: cos,
                        b: sin,
                        c: -sin,
                        d: cos,
                        e: middle.0,
                        f: middle.1,
                    };
                    let local = transform
                        .then_inner(&turned)
                        .then_inner(&Transform::translate(-area.width / 2.0, -area.height / 2.0));
                    let kind = LayerKind::Text(Text {
                        runs: vec![TextRun {
                            start: 0,
                            end: text.len(),
                            style,
                        }],
                        content: text.clone(),
                        align,
                        frame: TextFrame::Area {
                            width: area.width,
                            height: area.height,
                        },
                        anchor,
                        line_height: None,
                        warp: None,
                        gradient: None,
                        path: None,
                    });
                    let mut layer = self.layer(text, local, kind)?;
                    let inside = Rect::new(0.0, 0.0, area.width, area.height);
                    layer.bounds = Some(inside.transformed(&local));
                    layer
                }
            };
            layers.push(layer);
        }
        self.report.approximated(
            "pptx.chart-drawn",
            Some(At {
                id: self.next_id,
                path: name,
            }),
            tr("Charts were drawn as shapes and text. Their numbers cannot be edited."),
        );
        Ok((!layers.is_empty()).then_some(layers))
    }

    fn frame<'a>(
        &mut self,
        node: Node<'a>,
        space: &Transform,
        page: &Page<'a>,
        out: &mut Vec<Layer>,
    ) -> Result<()> {
        let (name, hidden) = named(node);
        let data = xml::path(node, &["graphic", "graphicData"]);
        let table = data.and_then(|d| xml::child(d, "tbl"));
        let own = xml::child(node, "xfrm").and_then(read_box);
        if let (Some(ids), Some(own)) = (data.and_then(|d| xml::child(d, "relIds")), &own)
            && let Some(layers) = self.diagram(ids, own, space, page)?
        {
            return self.whole(name, hidden, layers, out);
        }
        if let (Some(reference), Some(own)) = (data.and_then(|d| xml::child(d, "chart")), &own)
            && let Some(layers) = self.chart(reference, own, space, page, &name)?
        {
            return self.whole(name, hidden, layers, out);
        }
        let (Some(table), Some(own)) = (table, own) else {
            self.report.dropped(
                "pptx.chart",
                Some(At {
                    id: self.next_id,
                    path: &name,
                }),
                tr("Charts, diagrams and embedded files were not opened."),
            );
            return Ok(());
        };
        let widths: Vec<f64> = xml::child(table, "tblGrid")
            .into_iter()
            .flat_map(xml::elements)
            .map(|c| xml::number(c, "w").unwrap_or(0.0).max(0.0))
            .collect();
        let rows: Vec<Node<'a>> = xml::elements(table)
            .filter(|n| n.tag_name().name() == "tr")
            .collect();
        let heights: Vec<f64> = rows
            .iter()
            .map(|r| xml::number(*r, "h").unwrap_or(0.0).max(0.0))
            .collect();
        let settings = xml::child(table, "tblPr");
        // The built-in table styles are not part of the file; this is close to
        // the one new tables get.
        let styled = settings.is_some_and(|s| xml::child(s, "tableStyleId").is_some());
        if styled {
            self.report.approximated(
                "pptx.table-style",
                None,
                tr("A table's built-in style was drawn in the usual colors."),
            );
        }
        let wants = |name| {
            settings
                .and_then(|s| xml::attr(s, name))
                .is_some_and(xml::flag)
        };
        let accent = page.palette.theme_color("accent1");
        let paler = |keep: f64| {
            accent.map(|c| {
                let mix = |v: u8| (f64::from(v) * keep + 255.0 * (1.0 - keep)).round() as u8;
                Color::rgb(mix(c.r), mix(c.g), mix(c.b))
            })
        };
        let mut layers = Vec::new();
        let mut y = own.y;
        for (row, (cells, height)) in rows.iter().zip(&heights).enumerate() {
            let header = row == 0 && wants("firstRow");
            let mut x = own.x;
            let cells = xml::elements(*cells).filter(|n| n.tag_name().name() == "tc");
            for (column, cell) in cells.enumerate().take(widths.len()) {
                let left = x;
                x += widths[column];
                if ["hMerge", "vMerge"]
                    .iter()
                    .any(|m| xml::attr(cell, m).is_some_and(xml::flag))
                {
                    continue;
                }
                let span = |name: &str, max: usize| {
                    (xml::number(cell, name).unwrap_or(1.0) as usize).clamp(1, max.max(1))
                };
                let cols = span("gridSpan", widths.len() - column);
                let lines = span("rowSpan", heights.len() - row);
                let part = Box2 {
                    x: left,
                    y,
                    width: widths[column..column + cols].iter().sum(),
                    height: if lines > 1 {
                        heights[row..row + lines].iter().sum()
                    } else {
                        *height
                    },
                    angle: 0.0,
                    flip: (false, false),
                };
                let placed = place(space, &part);
                let properties = xml::child(cell, "tcPr");
                let fill = properties.and_then(|p| page.palette.fill(p)).or_else(|| {
                    let color = if header {
                        accent
                    } else if wants("bandRow") && row % 2 == 1 {
                        paler(0.3)
                    } else {
                        paler(0.15)
                    };
                    color.filter(|_| styled).map(Fill::Solid)
                });
                let line = properties.and_then(|p| {
                    ["lnB", "lnT", "lnL", "lnR"].iter().find_map(|side| {
                        let line = xml::child(p, side)?;
                        page.palette.stroke(Some(line), None)
                    })
                });
                let line = line.or_else(|| {
                    styled.then(|| Stroke {
                        paint: Paint::Solid(Color::WHITE),
                        width: 1.0,
                        cap: LineCap::Butt,
                        join: LineJoin::Miter,
                        miter_limit: 8.0,
                        dash: Vec::new(),
                        dash_offset: 0.0,
                        align: StrokeAlign::Center,
                    })
                });
                let outline = Geometry::Rect {
                    rect: Rect::new(0.0, 0.0, placed.width, placed.height),
                    rx: 0.0,
                    ry: 0.0,
                };
                layers.extend(self.filled(
                    name.clone(),
                    &placed,
                    (outline, FillRule::NonZero),
                    fill,
                    line,
                    page,
                )?);
                let body = xml::child(cell, "txBody");
                let sources = text::Sources {
                    lists: body
                        .and_then(|b| xml::child(b, "lstStyle"))
                        .into_iter()
                        .collect(),
                    weak: page.defaults.into_iter().collect(),
                    bodies: body
                        .and_then(|b| xml::child(b, "bodyPr"))
                        .into_iter()
                        .collect(),
                    color: (styled && header).then_some(Color::WHITE),
                    heading: false,
                    bold: header,
                    slide_number: page.number,
                };
                layers.extend(self.words(body, &sources, &placed, &name, page)?);
            }
            y += height;
        }
        self.finish(name, hidden, layers, out)
    }
}
