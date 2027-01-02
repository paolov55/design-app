//! Font names. The interpreter reports them only for some kinds of embedded
//! font, so the rest are found by drawing a probe page that sets two letters in
//! each of the file's fonts in turn.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

use hayro_interpret::font::{Glyph, GlyphRun};
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::hayro_syntax::object::{Dict, Name, Stream};
use hayro_interpret::hayro_syntax::page::Resources;
use hayro_interpret::kurbo::{Affine, BezPath, Rect};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};

use super::{layers, widgets};

/// Object numbers for the probe, above those a real file uses.
const FIRST: u32 = 8_000_000;
const SPACING: f64 = 100.0;
const MAX_FONTS: usize = 500;

/// What the probe's resources say about each font, and its name.
type Fonts = BTreeMap<String, String>;

/// The name of each font, by the key its glyphs carry.
pub(super) fn names(data: &[u8], pdf: &Pdf, pages: usize) -> HashMap<u128, String> {
    let mut fonts = Fonts::new();
    let mut seen = HashSet::new();
    for page in pdf.pages().iter().take(pages) {
        collect(page.resources(), 0, &mut seen, &mut fonts);
        for field in widgets::appearances(page) {
            if let Some(inner) = field.dict().get::<Dict<'_>>(&b"Resources"[..]) {
                collect(&Resources::new(inner), 1, &mut seen, &mut fonts);
            }
        }
    }
    probe(data, pdf, &fonts).unwrap_or_default()
}

/// Fonts used by a page, or by the drawings it holds.
fn collect(
    resources: &Resources<'_>,
    depth: usize,
    seen: &mut HashSet<(u32, i32)>,
    fonts: &mut Fonts,
) {
    for key in resources.fonts.keys() {
        let Some(font) = resources.fonts.get::<Dict<'_>>(key.as_ref()) else {
            continue;
        };
        let text = |entry: &[u8]| {
            font.get::<Name<'_>>(entry)
                .map(|name| String::from_utf8_lossy(name.as_ref()).into_owned())
        };
        let Some(name) = text(b"BaseFont") else {
            continue;
        };
        let value = match resources.fonts.get_ref(key.as_ref()) {
            Some(id) => format!("{} {} R", id.obj_number, id.gen_number),
            // Written out in place. Without font data of its own, the name is
            // all that is needed to build it again.
            None => {
                let plain = |s: &str| {
                    s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-+,_".contains(c))
                };
                let Some(kind) = text(b"Subtype").filter(|kind| plain(kind) && plain(&name)) else {
                    continue;
                };
                format!("<< /Type /Font /Subtype /{kind} /BaseFont /{name} >>")
            }
        };
        if fonts.len() < MAX_FONTS {
            fonts.insert(value, name);
        }
    }
    if depth >= 8 {
        return;
    }
    for drawings in [&resources.x_objects, &resources.patterns] {
        for key in drawings.keys() {
            let Some(id) = drawings.get_ref(key.as_ref()) else {
                continue;
            };
            if !seen.insert((id.obj_number, id.gen_number)) {
                continue;
            }
            let inner = drawings
                .get::<Stream<'_>>(key.as_ref())
                .and_then(|s| s.dict().get::<Dict<'_>>(&b"Resources"[..]));
            if let Some(inner) = inner {
                collect(&Resources::new(inner), depth + 1, seen, fonts);
            }
        }
    }
}

fn probe(data: &[u8], pdf: &Pdf, fonts: &Fonts) -> Option<HashMap<u128, String>> {
    if fonts.is_empty() {
        return None;
    }
    let (mut list, mut content) = (String::new(), String::new());
    for (i, value) in fonts.keys().enumerate() {
        let x = i as f64 * SPACING + 10.0;
        let _ = write!(list, "/F{i} {value} ");
        let _ = writeln!(content, "BT /F{i} 10 Tf 1 0 0 1 {x} 50 Tm (Aa) Tj ET");
    }
    let width = fonts.len() as f64 * SPACING;
    let (pages, page, stream) = (FIRST, FIRST + 1, FIRST + 2);
    let root = pdf.xref().root_id();
    let objects = [
        (
            root.obj_number,
            root.gen_number,
            format!("<< /Type /Catalog /Pages {pages} 0 R >>"),
        ),
        (
            pages,
            0,
            format!("<< /Type /Pages /Kids [{page} 0 R] /Count 1 >>"),
        ),
        (
            page,
            0,
            format!(
                "<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 {width} 100] \
                 /Resources << /Font << {list}>> >> /Contents {stream} 0 R >>"
            ),
        ),
        (
            stream,
            0,
            format!(
                "<< /Length {} >>\nstream\n{content}endstream",
                content.len()
            ),
        ),
    ];
    let probe = Pdf::new(layers::update(data, pdf, &objects)?).ok()?;
    let page = probe.pages().first()?;
    let names: Vec<&String> = fonts.values().collect();
    let cache = InterpreterCache::new();
    let area = Rect::new(0.0, 0.0, width, 100.0);
    let mut context = Context::new(
        Affine::IDENTITY,
        area,
        &cache,
        page.xref(),
        InterpreterSettings::default(),
    );
    let mut reader = Reader {
        names,
        found: HashMap::new(),
    };
    interpret_page(page, &mut context, &mut reader);
    Some(reader.found)
}

struct Reader<'n> {
    names: Vec<&'n String>,
    found: HashMap<u128, String>,
}

impl<'a> Device<'a> for Reader<'_> {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let Glyph::Outline(outline) = &**glyph else {
                continue;
            };
            let x = (props.transform * glyph.transform()).as_coeffs()[4];
            // Which font drew it follows from where it landed.
            if let Some(name) = self.names.get((x / SPACING) as usize) {
                let key = outline.identifier().font_key();
                self.found.entry(key).or_insert_with(|| (*name).clone());
            }
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
