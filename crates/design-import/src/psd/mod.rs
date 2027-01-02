//! Photoshop documents (PSD and PSB).
//!
//! Groups, artboards, names, visibility, opacity, blend modes, masks,
//! clipping, live text and shape layers are kept. Effects, adjustment layers
//! and other things that have no counterpart are reported.

mod adjustments;
mod descriptor;
mod effects;
mod engine;
mod patterns;
pub(crate) mod pixels;
mod reader;
mod soften;
mod text;
mod vector;

use crate::ImportOptions;
use crate::color::{self, Profile};
use crate::error::{ImportError, Result};
use crate::report::{At, Report};
use crate::types::*;
use descriptor::{Descriptor, Value};
use moxcms::DataColorSpace;
use pixels::ColorMode;
use reader::Reader;
use std::collections::HashMap;
use tandem_i18n::{noop, tr, trf};

/// Deepest group nesting that is kept.
const MAX_DEPTH: usize = 100;
/// Largest width or height the format allows.
const MAX_SIDE: u32 = 300_000;

fn bad(what: &str) -> ImportError {
    ImportError::Malformed(tr(what).into())
}

struct Header {
    /// PSB: lengths are 8 bytes.
    wide: bool,
    channels: usize,
    width: u32,
    height: u32,
    depth: u16,
    mode: ColorMode,
}

#[derive(Default)]
struct MaskInfo {
    top: i32,
    left: i32,
    bottom: i32,
    right: i32,
    default_value: u8,
    flags: u8,
    /// The hand-painted mask, stored separately when there is also a vector
    /// mask: (top, left, bottom, right, default, flags).
    real: Option<(i32, i32, i32, i32, u8, u8)>,
    /// Density and feather of the painted mask.
    density: Option<u8>,
    feather: f64,
    /// Density and feather of the vector mask.
    vector_density: Option<u8>,
    vector_feather: f64,
}

struct Record<'a> {
    top: i32,
    left: i32,
    bottom: i32,
    right: i32,
    channels: Vec<(i16, usize)>,
    blend: [u8; 4],
    opacity: u8,
    clipping: u8,
    flags: u8,
    mask: Option<MaskInfo>,
    blend_if: bool,
    name: String,
    blocks: Vec<([u8; 4], &'a [u8])>,
    /// Channel id and its stored bytes.
    data: Vec<(i16, &'a [u8])>,
}

impl<'a> Record<'a> {
    fn block(&self, key: &[u8; 4]) -> Option<&'a [u8]> {
        self.blocks.iter().find(|(k, _)| k == key).map(|(_, d)| *d)
    }

    fn any(&self, keys: &[&[u8; 4]]) -> Option<&'a [u8]> {
        keys.iter().find_map(|k| self.block(k))
    }

    /// Section divider type and, when present, its blend mode.
    fn section(&self) -> Option<(u32, Option<[u8; 4]>)> {
        let mut r = Reader::new(self.any(&[b"lsct", b"lsdk"])?);
        let kind = r.u32().ok()?;
        let blend = r.skip(4).and_then(|()| r.array()).ok();
        Some((kind, blend))
    }
}

/// Keys whose length takes 8 bytes in a PSB file.
const WIDE_KEYS: &[&[u8; 4]] = &[
    b"LMsk", b"Lr16", b"Lr32", b"Layr", b"Mt16", b"Mt32", b"Mtrn", b"Alph", b"FMsk", b"lnk2",
    b"FEid", b"FXid", b"PxSD", b"cinf",
];

/// The tagged blocks that follow a layer record or the layer section.
fn read_blocks<'a>(mut r: Reader<'a>, wide: bool) -> Vec<([u8; 4], &'a [u8])> {
    let mut blocks = Vec::new();
    while r.remaining() >= 12 && blocks.len() < 1000 {
        let rest = r.rest();
        if !(rest.starts_with(b"8BIM") || rest.starts_with(b"8B64")) {
            // Padding differs between writers.
            if r.skip(1).is_err() {
                break;
            }
            continue;
        }
        let next = (|| -> Result<([u8; 4], &'a [u8])> {
            r.skip(4)?;
            let key: [u8; 4] = r.array()?;
            let len = r.length(wide && WIDE_KEYS.contains(&&key))?;
            Ok((key, r.bytes(len)?))
        })();
        match next {
            Ok(block) => blocks.push(block),
            Err(_) => break,
        }
    }
    blocks
}

fn read_header(r: &mut Reader<'_>) -> Result<Header> {
    r.skip(4)?;
    let version = r.u16()?;
    if version != 1 && version != 2 {
        return Err(bad(noop("unknown PSD version")));
    }
    r.skip(6)?;
    let channels = usize::from(r.u16()?);
    let height = r.u32()?;
    let width = r.u32()?;
    let depth = r.u16()?;
    let code = r.u16()?;
    let mode = ColorMode::from_code(code).ok_or_else(|| {
        ImportError::Unsupported(trf!("color mode {code} is not supported", code))
    })?;
    if !(1..=56).contains(&channels)
        || !(1..=MAX_SIDE).contains(&width)
        || !(1..=MAX_SIDE).contains(&height)
        || !matches!(depth, 1 | 8 | 16 | 32)
        || (depth == 1) != (mode == ColorMode::Bitmap)
    {
        return Err(bad(noop("invalid PSD header")));
    }
    Ok(Header {
        wide: version == 2,
        channels,
        width,
        height,
        depth,
        mode,
    })
}

#[derive(Default)]
struct Resources {
    dpi: Option<f64>,
    /// The file says its flattened image is only a blank placeholder.
    no_merged_image: bool,
    /// The ICC profile, unless it is plain sRGB.
    profile: Option<Vec<u8>>,
    light: effects::Light,
    guides: Vec<Guide>,
}

/// Far more than a person places by hand.
const MAX_GUIDES: u32 = 500;

/// The grid and guides resource: a version, the grid's spacing, then each
/// guide's position in 32nds of a pixel and whether it lies across.
fn read_guides(mut r: Reader<'_>) -> Vec<Guide> {
    let mut guides = Vec::new();
    let count = r.skip(12).and_then(|()| r.u32()).unwrap_or(0);
    for _ in 0..count.min(MAX_GUIDES) {
        let (Ok(at), Ok(direction)) = (r.i32(), r.u8()) else {
            break;
        };
        guides.push(Guide {
            vertical: direction == 0,
            position: f64::from(at) / 32.0,
        });
    }
    guides
}

/// Reads the image resources section.
fn read_resources(mut r: Reader<'_>) -> Resources {
    let mut out = Resources::default();
    while r.remaining() >= 12 {
        let entry = (|| -> Result<(u16, &[u8])> {
            r.skip(4)?;
            let id = r.u16()?;
            let name = usize::from(r.u8()?);
            // The name and its length byte are padded to an even size.
            r.skip(name + (name + 1) % 2)?;
            let len = r.u32()? as usize;
            let data = r.bytes(len)?;
            if len % 2 == 1 && r.remaining() > 0 {
                r.skip(1)?;
            }
            Ok((id, data))
        })();
        let Ok((id, data)) = entry else { break };
        match id {
            1005 => {
                if let Ok(v) = Reader::new(data).u32() {
                    let v = f64::from(v) / 65536.0;
                    out.dpi = (v > 0.0).then(|| (v * 100.0).round() / 100.0);
                }
            }
            1039 if !color::is_srgb(data) => out.profile = Some(data.to_vec()),
            1037 => {
                if let Ok(v) = Reader::new(data).i32() {
                    out.light.angle = v as f32;
                }
            }
            1049 => {
                if let Ok(v) = Reader::new(data).i32() {
                    out.light.altitude = v as f32;
                }
            }
            1032 => out.guides = read_guides(Reader::new(data)),
            // Version information: a version number, then "has real merged data".
            1057 => out.no_merged_image = data.get(4) == Some(&0),
            _ => {}
        }
    }
    out
}

/// Reads layer records and locates their channel data. The second value is
/// true when the merged image carries transparency.
fn read_layer_info<'a>(
    mut r: Reader<'a>,
    header: &Header,
    options: &ImportOptions,
) -> Result<(Vec<Record<'a>>, bool)> {
    if r.remaining() < 2 {
        return Ok((Vec::new(), false));
    }
    let count = r.i16()?;
    let transparency = count < 0;
    let count = usize::from(count.unsigned_abs());
    if count > options.max_layers {
        return Err(ImportError::TooLarge(trf!("{count} layers", count)));
    }
    let mut records = Vec::new();
    for _ in 0..count {
        let (top, left, bottom, right) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
        let n = usize::from(r.u16()?);
        if n > 60 {
            return Err(bad(noop("too many channels in a layer")));
        }
        let mut channels = Vec::with_capacity(n);
        for _ in 0..n {
            channels.push((r.i16()?, r.length(header.wide)?));
        }
        if r.array::<4>()? != *b"8BIM" {
            return Err(bad(noop("damaged layer record")));
        }
        let blend = r.array()?;
        let opacity = r.u8()?;
        let clipping = r.u8()?;
        let flags = r.u8()?;
        r.skip(1)?;
        let extra_len = r.u32()? as usize;
        let mut extra = r.sub(extra_len)?;

        let mask_len = extra.u32()? as usize;
        let painted_too = channels.iter().any(|&(id, _)| id == -3);
        let mask = read_mask(extra.sub(mask_len)?, painted_too);
        let ranges_len = extra.u32()? as usize;
        // Each range is "black low, black high, white low, white high".
        let blend_if = extra
            .bytes(ranges_len)?
            .chunks_exact(4)
            .any(|c| c != [0, 0, 255, 255]);
        let name_len = usize::from(extra.u8()?);
        let name = String::from_utf8_lossy(extra.bytes(name_len)?).into_owned();
        // Name and length byte are padded to a multiple of four.
        let padding = (4 - (name_len + 1) % 4) % 4;
        extra.skip(padding.min(extra.remaining()))?;
        let blocks = read_blocks(extra, header.wide);

        records.push(Record {
            top,
            left,
            bottom,
            right,
            channels,
            blend,
            opacity,
            clipping,
            flags,
            mask,
            blend_if,
            name,
            blocks,
            data: Vec::new(),
        });
    }
    for record in &mut records {
        for &(id, len) in &record.channels {
            record.data.push((id, r.bytes(len)?));
        }
        if let Some(mut unicode) = record.block(b"luni").map(Reader::new)
            && let Ok(name) = unicode.unicode()
        {
            record.name = name;
        }
    }
    Ok((records, transparency))
}

/// `has_real` says whether the layer stores the second, painted mask.
fn read_mask(mut r: Reader<'_>, has_real: bool) -> Option<MaskInfo> {
    let total = r.remaining();
    let mut mask = MaskInfo {
        top: r.i32().ok()?,
        left: r.i32().ok()?,
        bottom: r.i32().ok()?,
        right: r.i32().ok()?,
        default_value: r.u8().ok()?,
        flags: r.u8().ok()?,
        ..MaskInfo::default()
    };
    // The second mask comes before the settings, whatever the specification
    // says. A layer with settings alone can be this long too.
    if has_real && total >= 36 {
        let flags = r.u8().ok()?;
        let default_value = r.u8().ok()?;
        let (t, l, b, rt) = (r.i32().ok()?, r.i32().ok()?, r.i32().ok()?, r.i32().ok()?);
        mask.real = Some((t, l, b, rt, default_value, flags));
    }
    if mask.flags & 16 != 0 {
        let which = r.u8().ok()?;
        if which & 1 != 0 {
            mask.density = Some(r.u8().ok()?);
        }
        if which & 2 != 0 {
            mask.feather = soften::radius(r.f64().ok()?);
        }
        if which & 4 != 0 {
            mask.vector_density = Some(r.u8().ok()?);
        }
        if which & 8 != 0 {
            mask.vector_feather = soften::radius(r.f64().ok()?);
        }
    }
    Some(mask)
}

pub(crate) fn import(data: &[u8], options: &ImportOptions) -> Result<ImportedDocument> {
    let mut report = Report::default();
    let mut r = Reader::new(data);
    let header = read_header(&mut r)?;
    let canvas_pixels = u64::from(header.width) * u64::from(header.height);
    if canvas_pixels > options.max_pixels {
        return Err(ImportError::TooLarge(trf!(
            "{width} × {height} pixels",
            width = header.width,
            height = header.height
        )));
    }
    if header.depth > 8 {
        report.approximated(
            "psd.bit-depth",
            None,
            trf!(
                "{bits}-bit color was reduced to 8-bit.",
                bits = header.depth
            ),
        );
    }
    let mode_note = match header.mode {
        ColorMode::Cmyk => Some(tr(
            "CMYK colors were converted to RGB without a color profile.",
        )),
        ColorMode::Lab => Some(tr("Lab colors were converted to RGB.")),
        ColorMode::Duotone => Some(tr("Duotone colors were imported as grayscale.")),
        ColorMode::Multichannel => Some(tr(
            "Only the first channel of a multichannel image was imported.",
        )),
        _ => None,
    };
    let len = r.u32()? as usize;
    let palette = r.bytes(len)?;
    let len = r.u32()? as usize;
    let resources = read_resources(r.sub(len)?);
    let dpi = resources.dpi;

    // 32 bit files hold linear light, which their profile does not describe.
    let profile = resources
        .profile
        .as_deref()
        .filter(|_| header.depth != 32)
        .and_then(Profile::parse)
        .filter(|p| {
            p.space()
                == match header.mode {
                    ColorMode::Cmyk => DataColorSpace::Cmyk,
                    ColorMode::Gray | ColorMode::Duotone | ColorMode::Bitmap => {
                        DataColorSpace::Gray
                    }
                    _ => DataColorSpace::Rgb,
                }
        });
    if resources.profile.is_some() && profile.is_none() {
        report.approximated(
            "psd.color-profile",
            None,
            tr("The document's color profile was not applied, so colors may shift slightly."),
        );
    }
    let (cmyk, profile) = match profile {
        Some(p) if p.space() == DataColorSpace::Cmyk => (Some(p), None),
        other => (None, other),
    };
    let mode_note = mode_note.filter(|_| cmyk.is_none());

    if let Some(note) = mode_note {
        report.approximated("psd.color-mode", None, note);
    }

    let len = r.length(header.wide)?;
    let mut section = r.sub(len)?;
    let mut records = Vec::new();
    let mut transparency = false;
    let mut stored_patterns = HashMap::new();
    if section.remaining() > 0 {
        let info_len = section.length(header.wide)?;
        let info = section.sub(info_len)?;
        (records, transparency) = read_layer_info(info, &header, options)?;
        // Global mask information, then document-wide blocks. 16 and 32 bit
        // files keep their layers in one of those.
        if let Ok(n) = section.u32()
            && section.skip(n as usize).is_ok()
        {
            for (key, block) in read_blocks(section, header.wide) {
                if matches!(&key, b"Patt" | b"Pat2" | b"Pat3") {
                    patterns::index(block, &mut stored_patterns);
                }
                if records.is_empty() && matches!(&key, b"Lr16" | b"Lr32" | b"Layr") {
                    (records, transparency) =
                        read_layer_info(Reader::new(block), &header, options)?;
                }
            }
        }
    }

    let mut decoder = Decoder {
        header: &header,
        options,
        report,
        palette,
        pixels: 0,
        dpi: dpi.unwrap_or(72.0),
        cmyk,
        light: resources.light,
        patterns: stored_patterns,
        overlays: Vec::new(),
        added: records.len() as u32,
    };

    // The merged image that follows the layers.
    let composite = match decoder.composite(r, transparency) {
        // A placeholder is worse than none: it would show as a blank design.
        _ if resources.no_merged_image && !records.is_empty() => None,
        Ok(composite) => Some(composite),
        Err(e @ ImportError::TooLarge(_)) => return Err(e),
        Err(_) if !records.is_empty() => {
            decoder.report.dropped(
                "psd.composite",
                None,
                tr("The flattened preview is damaged."),
            );
            None
        }
        Err(e) => return Err(e),
    };

    let mut layers = decoder.tree(&records)?;
    if records.is_empty()
        && let Some(image) = composite.clone()
    {
        // A flattened file: the merged image is the only content.
        let mut layer = blank_layer(1, tr("Background").into());
        layer.bounds = Some(Rect::new(
            0.0,
            0.0,
            f64::from(image.width),
            f64::from(image.height),
        ));
        layer.kind = LayerKind::Image(image);
        layers.push(layer);
    }

    let mut composite = composite;
    if let Some(profile) = &profile {
        profile.apply_to(&mut layers, composite.as_mut());
    }

    Ok(ImportedDocument {
        format: SourceFormat::Psd,
        width: f64::from(header.width),
        height: f64::from(header.height),
        dpi,
        layers,
        composite,
        guides: resources.guides,
        warnings: decoder.report.finish(),
    })
}

fn blank_layer(id: u32, name: String) -> Layer {
    Layer {
        id,
        name,
        visible: true,
        opacity: 1.0,
        blend_mode: BlendMode::Normal,
        locked: false,
        clipped: false,
        transform: Transform::IDENTITY,
        bounds: None,
        mask: None,
        soft_mask: None,
        blur: 0.0,
        clip: None,
        preview: None,
        style: None,
        kind: LayerKind::Group(Group {
            children: Vec::new(),
            artboard: None,
            pass_through: false,
            solid: false,
        }),
    }
}

fn blend_mode(key: &[u8; 4]) -> Option<BlendMode> {
    use BlendMode as B;
    Some(match key {
        b"norm" | b"pass" => B::Normal,
        b"diss" => B::Dissolve,
        b"dark" => B::Darken,
        b"mul " => B::Multiply,
        b"idiv" => B::ColorBurn,
        b"lbrn" => B::LinearBurn,
        b"dkCl" => B::DarkerColor,
        b"lite" => B::Lighten,
        b"scrn" => B::Screen,
        b"div " => B::ColorDodge,
        b"lddg" => B::LinearDodge,
        b"lgCl" => B::LighterColor,
        b"over" => B::Overlay,
        b"sLit" => B::SoftLight,
        b"hLit" => B::HardLight,
        b"vLit" => B::VividLight,
        b"lLit" => B::LinearLight,
        b"pLit" => B::PinLight,
        b"hMix" => B::HardMix,
        b"diff" => B::Difference,
        b"smud" => B::Exclusion,
        b"fsub" => B::Subtract,
        b"fdiv" => B::Divide,
        b"hue " => B::Hue,
        b"sat " => B::Saturation,
        b"colr" => B::Color,
        b"lum " => B::Luminosity,
        _ => return None,
    })
}

/// The parts of a layer's effects that a warning names, in the person's language.
fn listed(names: &[&str]) -> String {
    let names: Vec<&str> = names.iter().map(|name| tr(name)).collect();
    tandem_i18n::join(&names)
}

fn adjustment_name(record: &Record<'_>) -> Option<&'static str> {
    const ADJUSTMENTS: &[(&[u8; 4], &str)] = &[
        (b"brit", noop("Brightness/Contrast")),
        (b"levl", noop("Levels")),
        (b"curv", noop("Curves")),
        (b"expA", noop("Exposure")),
        (b"vibA", noop("Vibrance")),
        (b"hue2", noop("Hue/Saturation")),
        (b"hue ", noop("Hue/Saturation")),
        (b"blnc", noop("Color Balance")),
        (b"blwh", noop("Black & White")),
        (b"phfl", noop("Photo Filter")),
        (b"mixr", noop("Channel Mixer")),
        (b"clrL", noop("Color Lookup")),
        (b"nvrt", noop("Invert")),
        (b"post", noop("Posterize")),
        (b"thrs", noop("Threshold")),
        (b"grdm", noop("Gradient Map")),
        (b"selc", noop("Selective Color")),
    ];
    ADJUSTMENTS
        .iter()
        .find(|(k, _)| record.block(k).is_some())
        .map(|(_, n)| *n)
}

/// A block holding a version number followed by a descriptor.
fn block_descriptor(data: &[u8]) -> Option<Descriptor> {
    descriptor::read_versioned(&mut Reader::new(data)).ok()
}

/// Rewrites every CMYK color in a descriptor as the RGB it prints as.
fn convert_inks(d: &mut Descriptor, profile: &Profile) {
    let ink = ["Cyn", "Mgnt", "Ylw", "Blck"].map(|key| d.number(key));
    if let [Some(c), Some(m), Some(y), Some(k)] = ink {
        let rgb = profile.ink([c, m, y, k].map(|v| v as f32 / 100.0));
        d.items = ["Rd", "Grn", "Bl"]
            .iter()
            .zip(rgb)
            .map(|(key, v)| (key.to_string(), Value::Number(f64::from(v))))
            .collect();
        return;
    }
    let mut pending: Vec<&mut Value> = d.items.iter_mut().map(|(_, v)| v).collect();
    while let Some(value) = pending.pop() {
        match value {
            Value::Object(inner) => convert_inks(inner, profile),
            Value::List(values) => pending.extend(values),
            _ => {}
        }
    }
}

fn artboard(record: &Record<'_>, cmyk: Option<&Profile>) -> Option<Artboard> {
    let mut d = block_descriptor(record.any(&[b"artb", b"artd", b"abdd"])?)?;
    if let Some(profile) = cmyk {
        convert_inks(&mut d, profile);
    }
    let r = d.object("artboardRect")?;
    let (top, left) = (r.number("Top")?, r.number("Left")?);
    let (bottom, right) = (r.number("Btom")?, r.number("Rght")?);
    let background = match d.number("artboardBackgroundType").map_or(1, |v| v as i64) {
        1 => Some(Color::WHITE),
        2 => Some(Color::BLACK),
        4 => d.object("Clr").and_then(vector::color),
        _ => None,
    };
    Some(Artboard {
        rect: Rect::new(left, top, right - left, bottom - top),
        background,
    })
}

struct Decoder<'a> {
    header: &'a Header,
    options: &'a ImportOptions,
    report: Report,
    palette: &'a [u8],
    /// Pixels decoded so far.
    pixels: u64,
    dpi: f64,
    /// The profile of a CMYK document.
    cmyk: Option<Profile>,
    light: effects::Light,
    /// The file's patterns by id.
    patterns: HashMap<String, &'a [u8]>,
    /// Pattern overlays of the layer being read.
    overlays: Vec<effects::PatternOverlay>,
    /// The last id given to a layer, or to one made from a layer's styles.
    added: u32,
}

impl Decoder<'_> {
    /// A descriptor whose colors are ready to read.
    fn colors(&self, mut d: Descriptor) -> Descriptor {
        if let Some(profile) = &self.cmyk {
            convert_inks(&mut d, profile);
        }
        d
    }

    /// Checks a rectangle's size against the limits and counts it. A single
    /// oversized layer is left out (with a warning); too much in total fails
    /// the import.
    fn area(
        &mut self,
        top: i32,
        left: i32,
        bottom: i32,
        right: i32,
        at: At<'_>,
    ) -> Result<(u32, u32)> {
        let w = (i64::from(right) - i64::from(left)).max(0);
        let h = (i64::from(bottom) - i64::from(top)).max(0);
        if w == 0 || h == 0 {
            return Ok((0, 0));
        }
        if w > i64::from(MAX_SIDE)
            || h > i64::from(MAX_SIDE)
            || (w * h) as u64 > self.options.max_pixels
        {
            self.report.dropped(
                "psd.layer-too-large",
                Some(at),
                trf!(
                    "Pixels of {width} × {height} are too large to import.",
                    width = w,
                    height = h
                ),
            );
            return Ok((0, 0));
        }
        self.pixels += (w * h) as u64;
        if self.pixels > self.options.max_total_pixels {
            return Err(ImportError::TooLarge(
                tr("too many pixels in all layers together").into(),
            ));
        }
        Ok((w as u32, h as u32))
    }

    /// One stored channel as 8-bit values.
    fn channel(&self, data: &[u8], width: u32, height: u32, linear: bool) -> Result<Vec<u8>> {
        let mut r = Reader::new(data);
        let compression = r.u16()?;
        let (w, h) = (width as usize, height as usize);
        let raw = pixels::decompress(
            &mut r,
            compression,
            w,
            h,
            self.header.depth,
            self.header.wide,
        )?;
        Ok(pixels::to_8bit(raw, w, self.header.depth, linear))
    }

    fn composite(&mut self, mut r: Reader<'_>, transparency: bool) -> Result<Raster> {
        let h = self.header;
        let (width, height) = (h.width as usize, h.height as usize);
        self.pixels += (width * height) as u64;
        let compression = r.u16()?;
        let colors = h.mode.color_channels();
        let wanted = (colors + usize::from(transparency)).min(h.channels);
        // All channels are stored one after another and RLE row lengths for
        // all of them come first, so they are decoded together.
        let needed = pixels::row_bytes(width, h.depth) as u64 * height as u64 * h.channels as u64;
        if needed > self.options.max_total_pixels.saturating_mul(4) {
            return Err(ImportError::TooLarge(tr("the flattened preview").into()));
        }
        let raw = pixels::decompress(
            &mut r,
            compression,
            width,
            height * h.channels,
            h.depth,
            h.wide,
        )?;
        let plane = raw.len() / h.channels;
        let mut planes: Vec<Vec<u8>> = raw
            .chunks(plane.max(1))
            .take(wanted)
            .enumerate()
            .map(|(i, c)| pixels::to_8bit(c.to_vec(), width, h.depth, h.depth == 32 && i < colors))
            .collect();
        drop(raw);
        let alpha = (planes.len() > colors).then(|| planes.pop()).flatten();
        let mut rgba = pixels::to_rgba(
            h.mode,
            &planes,
            alpha.as_deref(),
            self.palette,
            width * height,
            self.cmyk.as_ref(),
        );
        if alpha.is_some() {
            // Transparent areas are stored blended with white; undo that.
            for px in rgba.chunks_exact_mut(4) {
                let a = u32::from(px[3]);
                if a != 0 && a != 255 {
                    for c in &mut px[..3] {
                        *c = (u32::from(*c).saturating_sub(255 - a) * 255 / a).min(255) as u8;
                    }
                }
            }
        }
        Ok(Raster {
            width: h.width,
            height: h.height,
            rgba,
        })
    }

    /// The pixels stored for one layer, or `None` when it has none.
    fn layer_pixels(&mut self, record: &Record<'_>, at: At<'_>) -> Result<Option<PlacedRaster>> {
        let (width, height) =
            self.area(record.top, record.left, record.bottom, record.right, at)?;
        if width == 0 {
            return Ok(None);
        }
        let colors = self.header.mode.color_channels();
        let mut planes = vec![Vec::new(); colors];
        let mut alpha = None;
        for &(id, data) in &record.data {
            let color = usize::try_from(id).ok().filter(|i| *i < colors);
            if color.is_none() && id != -1 {
                continue;
            }
            let linear = self.header.depth == 32 && color.is_some();
            match self.channel(data, width, height, linear) {
                Ok(plane) => match color {
                    Some(i) => planes[i] = plane,
                    None => alpha = Some(plane),
                },
                Err(_) => {
                    self.report.dropped(
                        "psd.layer-pixels",
                        Some(at),
                        tr("The layer's pixels are damaged."),
                    );
                    return Ok(None);
                }
            }
        }
        if planes.iter().all(Vec::is_empty) {
            return Ok(None);
        }
        let n = width as usize * height as usize;
        let rgba = pixels::to_rgba(
            self.header.mode,
            &planes,
            alpha.as_deref(),
            self.palette,
            n,
            self.cmyk.as_ref(),
        );
        Ok(Some(PlacedRaster {
            x: record.left,
            y: record.top,
            image: Raster {
                width,
                height,
                rgba,
            },
        }))
    }

    /// The mask of a layer. `vector` is the outline of its vector mask, if it
    /// has one. The flag returned says the mask already holds that outline,
    /// which then must not cut the layer as well: the only way to give it the
    /// outline's feather or density. `soften_outline` allows that.
    fn mask(
        &mut self,
        record: &Record<'_>,
        vector: Option<&vector::VectorPath>,
        soften_outline: bool,
        at: At<'_>,
    ) -> Result<(Option<Mask>, bool)> {
        let Some(info) = &record.mask else {
            return Ok((None, false));
        };
        let has = |channel| record.data.iter().any(|(id, _)| *id == channel);
        let painted = info.real.filter(|_| has(-3));
        let outline = vector.is_some_and(|v| !v.disabled);
        let soft =
            outline && (info.vector_density.is_some_and(|d| d < 255) || info.vector_feather > 0.0);
        // A painted mask that hides nothing leaves the outline on its own.
        let hides = painted.is_some_and(|(t, l, b, r, value, flags)| {
            flags & 2 == 0 && (value != 255 || (b > t && r > l))
        });
        // Bit 3: channel -2 renders the vector mask, with the painted one if
        // there is one, before any density or feather. Two feathers cannot act
        // on the two together, so the painted one keeps its own then.
        let holds_outline = soft
            && soften_outline
            && info.flags & 8 != 0
            && has(-2)
            && !(hides && info.feather > 0.0);
        if soft && !holds_outline {
            self.report.approximated(
                "psd.mask-settings",
                Some(at),
                tr("The density and feather of a vector mask were not applied."),
            );
        }
        // Otherwise, with a vector mask, channel -2 is the two masks combined
        // and -3 the painted one alone, and the vector part is an outline.
        let (channel, (top, left, bottom, right, default_value, flags)) = match painted {
            Some(real) if !holds_outline => (-3, real),
            _ if vector.is_some() && info.flags & 8 != 0 && !holds_outline => {
                return Ok((None, false));
            }
            _ => (
                -2,
                (
                    info.top,
                    info.left,
                    info.bottom,
                    info.right,
                    info.default_value,
                    info.flags,
                ),
            ),
        };
        let mut density = info.density;
        let mut feather = info.feather;
        if holds_outline && hides {
            self.report.approximated(
                "psd.mask-combined",
                Some(at),
                tr("A painted and a vector mask were combined, which may look a little different."),
            );
            density = match (density, info.vector_density) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            feather = info.vector_feather;
        } else if holds_outline {
            density = info.vector_density;
            feather = info.vector_feather;
        }
        let Some(&(_, data)) = record.data.iter().find(|(id, _)| *id == channel) else {
            return Ok((None, false));
        };
        // Bit 0: the position is relative to the layer.
        let (top, left, bottom, right) = if flags & 1 != 0 {
            (
                top.saturating_add(record.top),
                left.saturating_add(record.left),
                bottom.saturating_add(record.top),
                right.saturating_add(record.left),
            )
        } else {
            (top, left, bottom, right)
        };
        let (width, height) = self.area(top, left, bottom, right, at)?;
        // An unreadable mask is left off rather than hiding the whole layer.
        if width == 0 && right > left && bottom > top {
            return Ok((None, false));
        }
        let values = if width == 0 {
            Vec::new()
        } else {
            match self.channel(data, width, height, false) {
                Ok(values) => values,
                Err(_) => {
                    self.report
                        .dropped("psd.mask", Some(at), tr("The layer mask is damaged."));
                    return Ok((None, false));
                }
            }
        };
        let mut mask = Mask {
            x: left,
            y: top,
            width,
            height,
            data: values,
            default_value,
            enabled: flags & 2 == 0,
        };
        let pad = soften::reach(feather);
        if pad > 0 && width > 0 {
            let side = |v: u32| i32::try_from(v + 2 * pad).unwrap_or(i32::MAX);
            if self.area(0, 0, side(height), side(width), at)? != (0, 0) {
                let canvas = (self.header.width, self.header.height);
                soften::feather(&mut mask, feather, canvas);
            }
        }
        if let Some(density) = density {
            soften::thin(&mut mask, density);
        }
        Ok((Some(mask), holds_outline))
    }

    fn vector_path(&mut self, record: &Record<'_>, at: At<'_>) -> Option<vector::VectorPath> {
        let data = record.any(&[b"vmsk", b"vsms"])?;
        let (w, h) = (f64::from(self.header.width), f64::from(self.header.height));
        let path = vector::read_path(data, w, h)
            .ok()
            .filter(|p| !p.segments.is_empty());
        if path.as_ref().is_some_and(|p| p.inverted) {
            self.report.approximated(
                "psd.shape-inverted",
                Some(at),
                tr("An inverted vector mask was not inverted."),
            );
        }
        path
    }

    /// The layer's styles, reporting those that cannot be carried over.
    fn effects(&mut self, record: &Record<'_>, at: At<'_>) -> Vec<Effect> {
        let found = match record.any(&[b"lmfx", b"lfx2"]).map(effects::parse) {
            Some(Some(d)) => effects::read(&self.colors(d), self.light),
            // Unreadable, or the old format, which needs more decoding.
            Some(None) => effects::Effects {
                dropped: vec![noop("layer effects")],
                ..Default::default()
            },
            None if record.block(b"lrFX").is_some() => effects::Effects {
                dropped: vec![noop("layer effects")],
                ..Default::default()
            },
            None => Default::default(),
        };
        if !found.dropped.is_empty() {
            self.report.dropped(
                "psd.layer-effects",
                Some(at),
                trf!(
                    "Layer effects were not imported: {effects}.",
                    effects = listed(&found.dropped)
                ),
            );
        }
        if !found.approximated.is_empty() {
            self.report.approximated(
                "psd.layer-effects-detail",
                Some(at),
                trf!(
                    "Layer effects lost some detail: {effects}.",
                    effects = listed(&found.approximated)
                ),
            );
        }
        // A full color or gradient over the pattern hides it.
        let hidden = found.effects.iter().any(|e| match e {
            Effect::ColorOverlay(o) => o.color.a == 255 && o.blend == BlendMode::Normal,
            Effect::GradientOverlay(g) => g.opacity >= 1.0 && g.blend == BlendMode::Normal,
            _ => false,
        });
        self.overlays = if hidden { Vec::new() } else { found.patterns };
        found.effects
    }

    /// A layer's pattern overlays, each as a shape of that pattern clipped
    /// to the layer.
    fn pattern_layers(
        &mut self,
        record: &Record<'_>,
        base: &Layer,
        overlays: Vec<effects::PatternOverlay>,
        at: At<'_>,
    ) -> Vec<Layer> {
        let mut layers = Vec::new();
        for overlay in overlays {
            let found = self
                .patterns
                .get(&overlay.id)
                .and_then(|body| patterns::decode(body, self.cmyk.as_ref()))
                .filter(|image| {
                    self.pixels += u64::from(image.width) * u64::from(image.height);
                    self.pixels <= self.options.max_total_pixels
                });
            let width = i64::from(record.right) - i64::from(record.left);
            let height = i64::from(record.bottom) - i64::from(record.top);
            let area = if width > 0 && height > 0 {
                Some(Rect::new(
                    f64::from(record.left),
                    f64::from(record.top),
                    width as f64,
                    height as f64,
                ))
            } else {
                base.bounds
            };
            // A layer that is itself clipped would pass the pattern on to the
            // layer below.
            let (Some(image), Some(area), false) = (found, area, base.clipped) else {
                self.report.dropped(
                    "psd.layer-effects",
                    Some(at),
                    tr("Layer effects were not imported: pattern overlay."),
                );
                continue;
            };
            // A linked pattern starts at the layer's reference point, which
            // moves with it; the others start at the canvas corner.
            let anchor = record
                .block(b"fxrp")
                .and_then(|b| {
                    let mut r = Reader::new(b);
                    Some((r.f64().ok()?, r.f64().ok()?))
                })
                .filter(|p| overlay.linked && p.0.is_finite() && p.1.is_finite())
                .unwrap_or_default();
            let (x, y) = (anchor.0 + overlay.phase.0, anchor.1 + overlay.phase.1);
            let (sin, cos) = f64::from(overlay.angle).to_radians().sin_cos();
            let scale = f64::from(overlay.scale);
            let (tile_width, tile_height) = (f64::from(image.width), f64::from(image.height));
            self.added += 2;
            let mut tile = blank_layer(self.added - 1, tr("Pattern").into());
            tile.bounds = Some(Rect::new(0.0, 0.0, tile_width, tile_height));
            tile.kind = LayerKind::Image(image);
            let mut layer = blank_layer(self.added, trf!("{name} pattern", name = base.name));
            layer.visible = base.visible;
            layer.clipped = true;
            layer.opacity = overlay.opacity;
            layer.blend_mode = overlay.blend;
            layer.bounds = Some(area);
            layer.kind = LayerKind::Shape(Shape {
                geometry: Geometry::Rect {
                    rect: area,
                    rx: 0.0,
                    ry: 0.0,
                },
                fill: Some(Paint::Pattern {
                    layers: vec![tile],
                    width: tile_width,
                    height: tile_height,
                    transform: Transform {
                        a: cos * scale,
                        b: -sin * scale,
                        c: sin * scale,
                        d: cos * scale,
                        e: x,
                        f: y,
                    },
                }),
                fill_rule: FillRule::NonZero,
                stroke: None,
            });
            layers.push(layer);
        }
        layers
    }

    /// Settings shared by groups and ordinary layers.
    fn common(&mut self, record: &Record<'_>, id: u32, path: &str, blend: [u8; 4]) -> Layer {
        let at = At { id, path };
        let mut layer = blank_layer(id, record.name.clone());
        layer.visible = record.flags & 2 == 0;
        let fill = record
            .block(b"iOpa")
            .and_then(|b| b.first())
            .copied()
            .unwrap_or(255);
        layer.opacity = f32::from(record.opacity) / 255.0 * (f32::from(fill) / 255.0);
        layer.clipped = record.clipping != 0;
        layer.locked = record
            .block(b"lspf")
            .and_then(|b| Reader::new(b).u32().ok())
            .is_some_and(|f| f & 0x8000_0006 != 0);
        match blend_mode(&blend) {
            Some(mode) => layer.blend_mode = mode,
            None => self.report.approximated(
                "psd.blend-mode",
                Some(at),
                tr("An unknown blend mode became Normal."),
            ),
        }
        let found = self.effects(record, at);
        // A pattern that covers the layer hides what Fill would fade.
        if self
            .overlays
            .iter()
            .any(|o| o.opacity >= 1.0 && o.blend == BlendMode::Normal)
        {
            layer.opacity = f32::from(record.opacity) / 255.0;
        }
        if !found.is_empty() {
            // Fill fades the layer but not its effects.
            layer.opacity = f32::from(record.opacity) / 255.0;
            layer.style = Some(LayerStyle {
                fill_opacity: f32::from(fill) / 255.0,
                effects: found,
            });
        }
        if record.blend_if {
            self.report.dropped(
                "psd.blend-if",
                Some(at),
                tr("\"Blend If\" settings were not imported."),
            );
        }
        layer
    }

    /// Builds the layer tree from the flat, bottom-to-top record list.
    fn tree(&mut self, records: &[Record<'_>]) -> Result<Vec<Layer>> {
        // Group names come after their contents, so find the paths first.
        let mut paths = vec![String::new(); records.len()];
        let mut open: Vec<&str> = Vec::new();
        for (i, record) in records.iter().enumerate().rev() {
            let section = record.section().map(|s| s.0);
            if section == Some(3) {
                open.pop();
                continue;
            }
            let mut path: String = open
                .iter()
                .take(MAX_DEPTH)
                .map(|n| format!("{n} / "))
                .collect();
            path.push_str(&record.name);
            paths[i] = path;
            if matches!(section, Some(1 | 2)) {
                open.push(&record.name);
            }
        }

        let mut stack: Vec<Vec<Layer>> = vec![Vec::new()];
        // Group starts beyond the depth limit, whose ends must be ignored too.
        let mut flattened = 0usize;
        for (i, record) in records.iter().enumerate() {
            let id = i as u32 + 1;
            let path = paths[i].as_str();
            match record.section() {
                Some((3, _)) => {
                    if stack.len() > MAX_DEPTH {
                        flattened += 1;
                    } else {
                        stack.push(Vec::new());
                    }
                }
                Some((1 | 2, section_blend)) => {
                    if flattened > 0 {
                        flattened -= 1;
                        self.report.dropped(
                            "psd.nesting",
                            None,
                            tr("Very deeply nested groups were merged."),
                        );
                        continue;
                    }
                    let children = if stack.len() > 1 {
                        stack.pop().unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    let layer = self.group(record, id, path, section_blend, children)?;
                    if !std::mem::take(&mut self.overlays).is_empty() {
                        self.report.dropped(
                            "psd.layer-effects",
                            Some(At { id, path }),
                            tr("Layer effects were not imported: pattern overlay."),
                        );
                    }
                    if let Some(top) = stack.last_mut() {
                        top.push(layer);
                    }
                }
                _ => {
                    let layer = self.leaf(record, id, path)?;
                    let overlays = std::mem::take(&mut self.overlays);
                    if let Some(layer) = layer
                        && let Some(top) = stack.last_mut()
                    {
                        let over = self.pattern_layers(record, &layer, overlays, At { id, path });
                        top.push(layer);
                        top.extend(over);
                    }
                }
            }
        }
        // Unbalanced files: keep every layer.
        Ok(stack.into_iter().flatten().collect())
    }

    fn group(
        &mut self,
        record: &Record<'_>,
        id: u32,
        path: &str,
        section_blend: Option<[u8; 4]>,
        children: Vec<Layer>,
    ) -> Result<Layer> {
        let blend = section_blend.unwrap_or(record.blend);
        let mut layer = self.common(record, id, path, blend);
        let at = At { id, path };
        let vector = self.vector_path(record, at);
        let (mask, holds_outline) = self.mask(record, vector.as_ref(), true, at)?;
        layer.mask = mask;
        layer.clip = vector
            .filter(|v| !v.disabled && !holds_outline)
            .map(|v| Clip {
                shapes: vec![ClipShape {
                    geometry: Geometry::Path(v.segments),
                    transform: Transform::IDENTITY,
                    fill_rule: v.fill_rule,
                }],
            });
        let artboard = artboard(record, self.cmyk.as_ref());
        layer.bounds = match &artboard {
            Some(a) => Some(a.rect),
            None => children.iter().filter_map(|c| c.bounds).reduce(Rect::union),
        };
        layer.kind = LayerKind::Group(Group {
            children,
            artboard,
            pass_through: blend == *b"pass",
            solid: false,
        });
        Ok(layer)
    }

    fn leaf(&mut self, record: &Record<'_>, id: u32, path: &str) -> Result<Option<Layer>> {
        let at = At { id, path };
        if let Some(name) = adjustment_name(record) {
            // The settings are in the document's own color space, so they
            // only carry over from an RGB document.
            if self.header.mode == ColorMode::Rgb
                && let Some((adjustment, partial)) = adjustments::read(|key| record.block(key))
            {
                if partial {
                    self.report.approximated(
                        "psd.adjustment-detail",
                        Some(at),
                        trf!(
                            "The {name} adjustment lost some of its finer settings.",
                            name = tr(name)
                        ),
                    );
                }
                let mut layer = self.common(record, id, path, record.blend);
                layer.mask = self.mask(record, None, false, at)?.0;
                layer.kind = LayerKind::Adjustment(adjustment);
                return Ok(Some(layer));
            }
            self.report.dropped(
                "psd.adjustment-layer",
                Some(at),
                trf!(
                    "The {name} adjustment layer was not imported, so colors below it are unadjusted.",
                    name = tr(name)
                ),
            );
            return Ok(None);
        }
        let mut layer = self.common(record, id, path, record.blend);
        let vector = self.vector_path(record, at);
        let is_text = record.block(b"TySh").is_some();
        let fill_block = record.any(&[b"SoCo", b"GdFl", b"PtFl"]);
        let is_shape = !is_text && (fill_block.is_some() || record.block(b"vscg").is_some());
        let stroked = record
            .block(b"vstk")
            .and_then(block_descriptor)
            .is_some_and(|d| d.bool("strokeEnabled") == Some(true));
        // A soft outline with a line along it cannot be told apart from it.
        let (mask, holds_outline) =
            self.mask(record, vector.as_ref(), !(is_shape && stroked), at)?;
        layer.mask = mask;
        let pixels = self.layer_pixels(record, at)?;
        let pixel_rect = pixels.as_ref().map(|p| {
            Rect::new(
                f64::from(p.x),
                f64::from(p.y),
                f64::from(p.image.width),
                f64::from(p.image.height),
            )
        });
        let shape_outline = vector.filter(|v| !v.disabled);
        let vector = shape_outline.clone().filter(|_| !holds_outline);

        if is_text {
            if let Some(data) = record.block(b"TySh")
                && let Some((text, transform)) =
                    text::read(data, self.cmyk.as_ref(), &mut self.report, at)
            {
                layer.transform = transform;
                layer.bounds = pixel_rect;
                layer.preview = pixels;
                layer.kind = LayerKind::Text(text);
                self.apply_vector_clip(&mut layer, vector, at);
                return Ok(Some(layer));
            }
            self.report.rasterized(
                "psd.text",
                Some(at),
                tr("The text could not be read; it was imported as pixels."),
            );
        }

        // Subtracted and intersected outlines cannot be expressed as one path,
        // so the pixels Photoshop rendered are kept instead when there are any.
        let combined = shape_outline
            .as_ref()
            .is_some_and(|v| v.boolean_operations || (v.unions && stroked))
            && pixels.is_some();
        if is_shape && combined {
            self.report.rasterized(
                "psd.shape-operations",
                Some(at),
                tr("A shape made of combined outlines was imported as pixels."),
            );
        } else if is_shape {
            if let Some(mut shape) = self.shape(record, shape_outline.as_ref(), at) {
                // A soft outline spreads past itself: the fill covers the whole
                // mask, which gives it its shape.
                if holds_outline && let Some(m) = &layer.mask {
                    shape.geometry = Geometry::Rect {
                        rect: Rect::new(
                            f64::from(m.x),
                            f64::from(m.y),
                            f64::from(m.width),
                            f64::from(m.height),
                        ),
                        rx: 0.0,
                        ry: 0.0,
                    };
                }
                layer.bounds = shape.geometry.bounds();
                layer.preview = pixels;
                layer.kind = LayerKind::Shape(shape);
                return Ok(Some(layer));
            }
            if pixels.is_some() {
                self.report.rasterized(
                    "psd.fill",
                    Some(at),
                    tr("A pattern or unsupported fill was imported as pixels."),
                );
            } else {
                self.report.dropped(
                    "psd.fill",
                    Some(at),
                    tr("A fill layer could not be imported."),
                );
            }
        } else if record.any(&[b"SoLd", b"SoLE", b"PlLd"]).is_some() {
            self.report.rasterized(
                "psd.smart-object",
                Some(at),
                tr("A smart object was imported as pixels; its original contents are not editable."),
            );
        }

        if let Some(placed) = pixels {
            layer.transform = Transform::translate(f64::from(placed.x), f64::from(placed.y));
            layer.bounds = pixel_rect;
            layer.kind = LayerKind::Image(placed.image);
        }
        // Pixels of a shape already have its outline applied.
        if !is_shape {
            self.apply_vector_clip(&mut layer, vector, at);
        }
        Ok(Some(layer))
    }

    fn apply_vector_clip(
        &mut self,
        layer: &mut Layer,
        vector: Option<vector::VectorPath>,
        at: At<'_>,
    ) {
        if vector.as_ref().is_some_and(|v| v.boolean_operations) {
            self.report.approximated(
                "psd.shape-operations",
                Some(at),
                tr("A vector mask with subtracted or intersected shapes may look different."),
            );
        }
        layer.clip = vector.map(|v| Clip {
            shapes: vec![ClipShape {
                geometry: Geometry::Path(v.segments),
                transform: Transform::IDENTITY,
                fill_rule: v.fill_rule,
            }],
        });
    }

    /// A shape or fill layer as editable geometry.
    fn shape(
        &mut self,
        record: &Record<'_>,
        vector: Option<&vector::VectorPath>,
        at: At<'_>,
    ) -> Option<Shape> {
        let canvas = Rect::new(
            0.0,
            0.0,
            f64::from(self.header.width),
            f64::from(self.header.height),
        );
        let (geometry, fill_rule) = match vector {
            Some(v) => {
                let origin = record.block(b"vogk").and_then(|b| {
                    let mut r = Reader::new(b);
                    r.u32().ok()?;
                    descriptor::read_versioned(&mut r).ok()
                });
                let geometry = vector::primitive(&v.segments, origin.as_ref())
                    .unwrap_or_else(|| Geometry::Path(v.segments.clone()));
                (geometry, v.fill_rule)
            }
            // A fill layer without an outline covers the whole canvas.
            None => (
                Geometry::Rect {
                    rect: canvas,
                    rx: 0.0,
                    ry: 0.0,
                },
                FillRule::NonZero,
            ),
        };
        let bounds = geometry.bounds()?;

        // Shapes with a stroke keep their fill in `vscg`, behind a key.
        let content = match record.block(b"vscg") {
            Some(b) => b.get(4..).and_then(block_descriptor),
            None => record
                .any(&[b"SoCo", b"GdFl", b"PtFl"])
                .and_then(block_descriptor),
        };
        let content = content.map(|d| self.colors(d));
        let stroke_data = record
            .block(b"vstk")
            .and_then(block_descriptor)
            .map(|d| self.colors(d));
        let (stroke, filled) = stroke_data
            .as_ref()
            .map_or((None, true), |d| vector::stroke(d, bounds, self.dpi));
        let fill = if filled {
            let fill = vector::fill(content.as_ref()?, bounds)?;
            if let Some(note) = fill.note {
                self.report.approximated("psd.gradient", Some(at), note);
            }
            Some(fill.paint)
        } else {
            None
        };
        Some(Shape {
            geometry,
            fill,
            fill_rule,
            stroke,
        })
    }
}
