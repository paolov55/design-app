//! Layered Photoshop files (PSD). Layers keep their names, blend modes,
//! opacity, visibility, clipping masks and folders. Their content is pixels.

use std::cmp::Reverse;
use std::ops::Range;

use raster_tools::{Adjustment, Effect};
use tandem_i18n::{tr, trf};

use crate::color::{ColorProfile, Model, Target};
use crate::error::ExportError;
use crate::psd_adjustment::{self, Blocks};
use crate::psd_effects;
use crate::psd_shape::{self, PsdShape};
use crate::psd_text::{self, PsdText};
use crate::raster::{Raster, check_size};
use crate::report::{Note, NoteKind, Notes};
use crate::scene::Blend;

/// The blend modes of Photoshop, which are more than PDF and SVG have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PsdBlend {
    #[default]
    Normal,
    Dissolve,
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    DarkerColor,
    Lighten,
    Screen,
    ColorDodge,
    LinearDodge,
    LighterColor,
    Overlay,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    Difference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl PsdBlend {
    /// How the file names the mode.
    fn key(self) -> &'static [u8; 4] {
        match self {
            Self::Normal => b"norm",
            Self::Dissolve => b"diss",
            Self::Darken => b"dark",
            Self::Multiply => b"mul ",
            Self::ColorBurn => b"idiv",
            Self::LinearBurn => b"lbrn",
            Self::DarkerColor => b"dkCl",
            Self::Lighten => b"lite",
            Self::Screen => b"scrn",
            Self::ColorDodge => b"div ",
            Self::LinearDodge => b"lddg",
            Self::LighterColor => b"lgCl",
            Self::Overlay => b"over",
            Self::SoftLight => b"sLit",
            Self::HardLight => b"hLit",
            Self::VividLight => b"vLit",
            Self::LinearLight => b"lLit",
            Self::PinLight => b"pLit",
            Self::HardMix => b"hMix",
            Self::Difference => b"diff",
            Self::Exclusion => b"smud",
            Self::Subtract => b"fsub",
            Self::Divide => b"fdiv",
            Self::Hue => b"hue ",
            Self::Saturation => b"sat ",
            Self::Color => b"colr",
            Self::Luminosity => b"lum ",
        }
    }
}

impl From<Blend> for PsdBlend {
    fn from(blend: Blend) -> Self {
        match blend {
            Blend::Normal => Self::Normal,
            Blend::Multiply => Self::Multiply,
            Blend::Screen => Self::Screen,
            Blend::Overlay => Self::Overlay,
            Blend::Darken => Self::Darken,
            Blend::Lighten => Self::Lighten,
            Blend::ColorDodge => Self::ColorDodge,
            Blend::ColorBurn => Self::ColorBurn,
            Blend::HardLight => Self::HardLight,
            Blend::SoftLight => Self::SoftLight,
            Blend::Difference => Self::Difference,
            Blend::Exclusion => Self::Exclusion,
            Blend::Hue => Self::Hue,
            Blend::Saturation => Self::Saturation,
            Blend::Color => Self::Color,
            Blend::Luminosity => Self::Luminosity,
        }
    }
}

/// One layer of a [`LayeredImage`].
#[derive(Clone, Debug)]
pub struct PsdLayer {
    pub name: String,
    /// The layer alone, without its opacity or blend mode. `None` for a layer
    /// with nothing to show.
    pub pixels: Option<Raster>,
    /// Where the top left corner of `pixels` is in the image.
    pub left: i32,
    pub top: i32,
    /// 0 to 1.
    pub opacity: f32,
    pub blend: PsdBlend,
    pub visible: bool,
    /// Shows only where the first unclipped layer below it has pixels.
    pub clipped: bool,
    /// Set for a layer that is plain text. Written as editable text when
    /// [`PsdSettings::editable_text`] asks for it.
    pub text: Option<PsdText>,
    /// Makes this an adjustment layer, which has no pixels and changes what is
    /// under it. [`psd_can_adjust`](crate::psd_can_adjust) says which ones
    /// Photoshop has.
    pub adjustment: Option<Adjustment>,
    /// Where the layer has an effect. Without one, everywhere.
    pub mask: Option<PsdMask>,
    /// Layer styles for Photoshop to draw, so `pixels` is the layer without
    /// them. Lengths are in pixels of the image.
    /// [`psd_can_style`](crate::psd_can_style) says which ones it has.
    pub effects: Vec<Effect>,
    /// Makes this a shape layer, with `pixels` as the picture of it.
    pub shape: Option<PsdShape>,
}

/// A layer mask: gray values, row by row, over a part of the image. Black
/// hides the layer, as does everything outside that part.
#[derive(Clone, Debug)]
pub struct PsdMask {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub values: Vec<u8>,
}

/// An image with its layers, at the size it is written.
#[derive(Clone, Debug)]
pub struct LayeredImage {
    /// The finished picture, which apps show without reading the layers.
    pub composite: Raster,
    /// Bottom to top.
    pub layers: Vec<PsdLayer>,
    /// Photoshop's layer groups. One that crosses another, or reaches past the
    /// layers, is left out.
    pub folders: Vec<PsdFolder>,
}

/// A folder of layers.
#[derive(Clone, Debug, PartialEq)]
pub struct PsdFolder {
    pub name: String,
    /// Which of the image's layers are in it. Those of a folder inside this one
    /// are among them.
    pub layers: Range<usize>,
    pub visible: bool,
    pub opacity: f32,
    /// `None` is "Pass Through": the layers blend with what is under the
    /// folder, as if it were not there.
    pub blend: Option<PsdBlend>,
}

/// A layer as the file lists it: folders are marked by records of their own.
enum Entry<'a> {
    Layer(&'a PsdLayer),
    /// The bottom of a folder.
    End,
    /// The top of a folder, which carries its name.
    Folder(&'a PsdFolder),
}

/// The layers with the records of their folders around them, bottom to top.
fn entries(image: &LayeredImage) -> Vec<Entry<'_>> {
    let mut folders: Vec<&PsdFolder> = image
        .folders
        .iter()
        .filter(|f| f.layers.start < f.layers.end && f.layers.end <= image.layers.len())
        .collect();
    // Outer ones first.
    folders.sort_by_key(|f| (f.layers.start, Reverse(f.layers.end)));
    let mut entries = Vec::with_capacity(image.layers.len() + 2 * folders.len());
    let mut folders = folders.into_iter().peekable();
    let mut open: Vec<&PsdFolder> = Vec::new();
    for (i, layer) in image.layers.iter().enumerate() {
        while let Some(folder) = folders.next_if(|f| f.layers.start <= i) {
            let inside = open
                .last()
                .is_none_or(|o| folder.layers.end <= o.layers.end);
            if folder.layers.start == i && inside {
                open.push(folder);
                entries.push(Entry::End);
            }
        }
        entries.push(Entry::Layer(layer));
        while let Some(folder) = open.pop_if(|f| f.layers.end == i + 1) {
            entries.push(Entry::Folder(folder));
        }
    }
    entries
}

/// The record that marks the bottom or the top of a folder.
fn divider(record: &mut Vec<u8>, pixels: &mut Vec<u8>, folder: Option<&PsdFolder>) {
    let mut data = Vec::new();
    match folder {
        // The kind: 3 ends a folder, 1 is an open one with its blend mode.
        None => u32_be(&mut data, 3),
        Some(folder) => {
            u32_be(&mut data, 1);
            data.extend_from_slice(b"8BIM");
            data.extend_from_slice(folder.blend.map_or(&b"pass"[..], |mode| mode.key()));
        }
    }
    let marker = PsdLayer {
        name: folder.map_or("</Layer group>", |f| &f.name).into(),
        pixels: None,
        left: 0,
        top: 0,
        opacity: folder.map_or(1.0, |f| f.opacity),
        blend: folder.and_then(|f| f.blend).unwrap_or(PsdBlend::Normal),
        visible: folder.is_none_or(|f| f.visible),
        clipped: false,
        text: None,
        adjustment: None,
        mask: None,
        effects: Vec::new(),
        shape: None,
    };
    layer(record, pixels, &marker, None, vec![(*b"lsct", data)]);
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct PsdSettings {
    /// RGB profiles only; a CMYK profile is replaced by sRGB.
    pub color: ColorProfile,
    pub dpi: f32,
    /// Keep plain text layers editable. Photoshop needs the same fonts.
    pub editable_text: bool,
    /// Asks whoever gives the layers ([`Artboard::with_layers`](crate::Artboard::with_layers))
    /// for adjustment layers where Photoshop has them, rather than pictures of
    /// the result. The writer keeps whatever it is given.
    pub editable_adjustments: bool,
    /// The same for layer effects: layer styles Photoshop draws, rather than
    /// effects that are part of the pixels.
    pub editable_effects: bool,
    /// The same for shapes: shape layers with their outlines, rather than
    /// pixels alone.
    pub editable_shapes: bool,
}

impl Default for PsdSettings {
    fn default() -> Self {
        Self {
            color: ColorProfile::Srgb,
            dpi: 72.0,
            editable_text: false,
            editable_adjustments: false,
            editable_effects: false,
            editable_shapes: false,
        }
    }
}

#[derive(Debug)]
pub struct Psd {
    pub bytes: Vec<u8>,
    pub notes: Vec<Note>,
}

fn u16_be(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn i16_be(out: &mut Vec<u8>, v: i16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn u32_be(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn i32_be(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_be_bytes());
}

/// Writes a block with its length in front, padded to a multiple of `align`.
fn block(out: &mut Vec<u8>, align: usize, fill: impl FnOnce(&mut Vec<u8>)) {
    let at = out.len();
    u32_be(out, 0);
    fill(out);
    while !(out.len() - at - 4).is_multiple_of(align) {
        out.push(0);
    }
    let length = (out.len() - at - 4) as u32;
    out[at..at + 4].copy_from_slice(&length.to_be_bytes());
}

/// PackBits, the run length coding of PSD rows.
fn pack(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < row.len() {
        let mut run = 1;
        while run < 128 && i + run < row.len() && row[i + run] == row[i] {
            run += 1;
        }
        if run >= 3 {
            out.push((257 - run) as u8);
            out.push(row[i]);
            i += run;
            continue;
        }
        // Bytes as they are, up to the next run of three.
        let start = i;
        i += run;
        while i < row.len() && i - start < 128 {
            if i + 2 < row.len() && row[i] == row[i + 1] && row[i] == row[i + 2] {
                break;
            }
            i += 1;
        }
        let length = (i - start).min(128);
        i = start + length;
        out.push((length - 1) as u8);
        out.extend_from_slice(&row[start..i]);
    }
}

/// One channel as packed rows: the length of each row, and the rows.
fn packed_rows(plane: &[u8], width: usize) -> (Vec<u8>, Vec<u8>) {
    let mut lengths = Vec::new();
    let mut rows = Vec::new();
    if width > 0 {
        for row in plane.chunks_exact(width) {
            let before = rows.len();
            pack(row, &mut rows);
            u16_be(&mut lengths, (rows.len() - before) as u16);
        }
    }
    (lengths, rows)
}

fn plane(raster: &Raster, channel: usize) -> Vec<u8> {
    raster.data().chunks_exact(4).map(|p| p[channel]).collect()
}

/// The layer's record, and its channels in the order the record lists them.
fn layer(
    record: &mut Vec<u8>,
    pixels: &mut Vec<u8>,
    layer: &PsdLayer,
    text: Option<Vec<u8>>,
    blocks: Blocks,
) {
    let (width, height) = layer
        .pixels
        .as_ref()
        .map_or((0, 0), |r| (r.width(), r.height()));
    let (left, top) = if layer.pixels.is_some() {
        (layer.left, layer.top)
    } else {
        (0, 0)
    };
    for v in [top, left, top + height as i32, left + width as i32] {
        i32_be(record, v);
    }
    u16_be(record, 4 + u16::from(layer.mask.is_some()));
    // Alpha is channel -1, then red, green and blue.
    for (id, channel) in [(-1, 3), (0, 0), (1, 1), (2, 2)] {
        let at = pixels.len();
        match &layer.pixels {
            None => u16_be(pixels, 0),
            Some(raster) => {
                u16_be(pixels, 1);
                let (lengths, rows) = packed_rows(&plane(raster, channel), width as usize);
                pixels.extend(lengths);
                pixels.extend(rows);
            }
        }
        i16_be(record, id);
        u32_be(record, (pixels.len() - at) as u32);
    }
    if let Some(mask) = &layer.mask {
        let at = pixels.len();
        if mask.values.is_empty() {
            u16_be(pixels, 0);
        } else {
            u16_be(pixels, 1);
            let (lengths, rows) = packed_rows(&mask.values, mask.width as usize);
            pixels.extend(lengths);
            pixels.extend(rows);
        }
        i16_be(record, -2);
        u32_be(record, (pixels.len() - at) as u32);
    }
    record.extend_from_slice(b"8BIM");
    record.extend_from_slice(layer.blend.key());
    record.push((layer.opacity.clamp(0.0, 1.0) * 255.0).round() as u8);
    record.push(u8::from(layer.clipped));
    // Bit 1 hides the layer; bit 3 says bit 4 means something.
    record.push(if layer.visible { 0x08 } else { 0x0a });
    record.push(0);
    block(record, 2, |extra| {
        match &layer.mask {
            None => u32_be(extra, 0), // no layer mask
            Some(mask) => {
                u32_be(extra, 20);
                let (top, left) = (mask.top, mask.left);
                let bottom = top + mask.height as i32;
                for v in [top, left, bottom, left + mask.width as i32] {
                    i32_be(extra, v);
                }
                // Black outside, no flags, and two bytes of padding.
                extra.extend_from_slice(&[0; 4]);
            }
        }
        u32_be(extra, 0); // no blending ranges

        // The old name field is bytes; the full name follows as UTF-16.
        let short: Vec<u8> = layer
            .name
            .chars()
            .take(255)
            .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
            .collect();
        let at = extra.len();
        extra.push(short.len() as u8);
        extra.extend(short);
        while !(extra.len() - at).is_multiple_of(4) {
            extra.push(0);
        }
        extra.extend_from_slice(b"8BIMluni");
        block(extra, 4, |data| {
            let units: Vec<u16> = layer.name.encode_utf16().collect();
            u32_be(data, units.len() as u32);
            for unit in units {
                u16_be(data, unit);
            }
        });
        for (key, data) in blocks {
            extra.extend_from_slice(b"8BIM");
            extra.extend_from_slice(&key);
            block(extra, 4, |out| out.extend(data));
        }
        if let Some(text) = text {
            extra.extend_from_slice(b"8BIMTySh");
            block(extra, 2, |data| data.extend(text));
        }
    });
}

fn resource(out: &mut Vec<u8>, id: u16, data: &[u8]) {
    out.extend_from_slice(b"8BIM");
    u16_be(out, id);
    u16_be(out, 0); // no name
    u32_be(out, data.len() as u32);
    out.extend_from_slice(data);
    if !data.len().is_multiple_of(2) {
        out.push(0);
    }
}

fn converted(target: &Target, mut layer: PsdLayer) -> Result<PsdLayer, ExportError> {
    if let Some(pixels) = layer.pixels.take() {
        layer.pixels = Some(target.convert_rgba(pixels)?);
    }
    Ok(layer)
}

/// Writes a PSD with every layer of `image`.
pub fn to_psd(image: &LayeredImage, settings: &PsdSettings) -> Result<Psd, ExportError> {
    let (width, height) = (image.composite.width(), image.composite.height());
    check_size(width, height)?;
    let entries = entries(image);
    if entries.len() > i16::MAX as usize {
        return Err(ExportError::Invalid(tr("too many layers for a PSD").into()));
    }
    if !(settings.dpi.is_finite() && settings.dpi >= 1.0 && settings.dpi < 30_000.0) {
        return Err(ExportError::Invalid(tr("DPI must be at least 1").into()));
    }
    let mut notes = Notes::default();
    let editable = settings.editable_text && image.layers.iter().any(|l| l.text.is_some());
    if image.layers.iter().any(|l| l.adjustment.is_some()) {
        notes.changed(
            NoteKind::Editability,
            None,
            tr(
                "adjustment layers stay editable in PSD; Photoshop works some of them out its \
             own way, so colors can differ a little",
            ),
        );
    }
    if image.layers.iter().any(|l| !l.effects.is_empty()) {
        notes.changed(
            NoteKind::Editability,
            None,
            tr(
                "layer effects stay editable in PSD; Photoshop draws them its own way, so they \
             can look a little different",
            ),
        );
    }
    let shapes = image.layers.iter().any(|l| l.shape.is_some());
    notes.changed(
        NoteKind::Editability,
        None,
        match (editable, shapes) {
            (true, true) => tr(
                "plain text and simple shapes stay editable in PSD (Photoshop needs the same \
                 fonts); the rest is pixels",
            ),
            (true, false) => tr(
                "plain text stays editable in PSD (Photoshop needs the same fonts); shapes and \
                 styled text are pixels",
            ),
            (false, true) => tr(
                "simple shapes stay editable in PSD; text and the rest of the drawing are pixels",
            ),
            (false, false) => tr(
                "text and shapes are pixels in PSD; layers, names, blend modes, opacity \
                 and clipping masks are kept",
            ),
        },
    );
    let mut target = settings.color.target()?;
    if matches!(target.model, Model::Cmyk) {
        notes.changed(
            NoteKind::Color,
            None,
            tr("PSD files are written in RGB, so sRGB was used instead of the CMYK profile"),
        );
        target = ColorProfile::Srgb.target()?;
    }
    let composite = target.convert_rgba(image.composite.clone())?;
    let see_through = composite.data().chunks_exact(4).any(|p| p[3] < 255);
    let channels: u16 = if see_through { 4 } else { 3 };

    let mut out = Vec::new();
    out.extend_from_slice(b"8BPS");
    u16_be(&mut out, 1);
    out.extend_from_slice(&[0; 6]);
    u16_be(&mut out, channels);
    u32_be(&mut out, height);
    u32_be(&mut out, width);
    u16_be(&mut out, 8); // bits per channel
    u16_be(&mut out, 3); // RGB
    u32_be(&mut out, 0); // no color table

    block(&mut out, 1, |resources| {
        // Resolution in pixels per inch, as 16.16 fixed point.
        let dpi = (f64::from(settings.dpi) * 65536.0) as u32;
        let mut data = Vec::new();
        for _ in 0..2 {
            u32_be(&mut data, dpi);
            u16_be(&mut data, 1);
            u16_be(&mut data, 1);
        }
        resource(resources, 1005, &data);
        if let Some(icc) = &target.icc {
            resource(resources, 1039, icc);
        }
    });

    let mut records = Vec::new();
    let mut pixels = Vec::new();
    for entry in &entries {
        let source = match *entry {
            Entry::Layer(source) => source,
            Entry::End => {
                divider(&mut records, &mut pixels, None);
                continue;
            }
            Entry::Folder(folder) => {
                divider(&mut records, &mut pixels, Some(folder));
                continue;
            }
        };
        let text = match &source.text {
            Some(text) if settings.editable_text => {
                // The text colors have to match the converted pixels.
                let convert = |[r, g, b]: [u8; 3]| -> Result<[u8; 3], ExportError> {
                    let pixel = Raster::from_rgba8(1, 1, vec![r, g, b, 255])?;
                    let pixel = target.convert_rgba(pixel)?;
                    Ok([pixel.data()[0], pixel.data()[1], pixel.data()[2]])
                };
                let mut text = text.clone();
                text.color = convert(text.color)?;
                for span in &mut text.spans {
                    span.color = convert(span.color)?;
                }
                Some(psd_text::type_tool(&text))
            }
            _ => None,
        };
        if let Some(mask) = &source.mask
            && mask.values.len() as u64 != u64::from(mask.width) * u64::from(mask.height)
        {
            let message = trf!(
                "the mask of \"{name}\" does not fit its size",
                name = source.name
            );
            return Err(ExportError::Invalid(message));
        }
        // Colors in settings have to match the converted pixels too.
        let convert = |[r, g, b]: [u8; 3]| {
            Raster::from_rgba8(1, 1, vec![r, g, b, 255])
                .and_then(|pixel| target.convert_rgba(pixel))
                .map_or([r, g, b], |p| [p.data()[0], p.data()[1], p.data()[2]])
        };
        let mut blocks = match &source.adjustment {
            None => Vec::new(),
            Some(adjustment) => psd_adjustment::blocks(adjustment, convert).ok_or_else(|| {
                let message = trf!(
                    "Photoshop cannot hold the adjustment \"{name}\"",
                    name = source.name
                );
                ExportError::Invalid(message)
            })?,
        };
        if !source.effects.is_empty() {
            if !psd_effects::psd_can_style(&source.effects) {
                let message = trf!(
                    "Photoshop cannot hold the effects of \"{name}\"",
                    name = source.name
                );
                return Err(ExportError::Invalid(message));
            }
            blocks.push(psd_effects::block(&source.effects, convert));
        }
        if let Some(shape) = &source.shape {
            blocks.extend(psd_shape::blocks(shape, width, height, convert));
        }
        layer(
            &mut records,
            &mut pixels,
            &converted(&target, source.clone())?,
            text,
            blocks,
        );
    }
    block(&mut out, 1, |section| {
        block(section, 2, |info| {
            let count = entries.len() as i16;
            // A negative count says the fourth channel is transparency.
            i16_be(info, if see_through { -count } else { count });
            info.extend(records);
            info.extend(pixels);
        });
        u32_be(section, 0); // no global mask
    });

    // The finished picture, one channel after the other. Where it is see
    // through, PSD expects the colors blended with white.
    u16_be(&mut out, 1);
    let mut lengths = Vec::new();
    let mut rows = Vec::new();
    for channel in 0..usize::from(channels) {
        let plane: Vec<u8> = composite
            .data()
            .chunks_exact(4)
            .map(|p| {
                if channel == 3 {
                    p[3]
                } else {
                    let a = u32::from(p[3]);
                    ((u32::from(p[channel]) * a + 255 * (255 - a) + 127) / 255) as u8
                }
            })
            .collect();
        let (l, r) = packed_rows(&plane, width as usize);
        lengths.extend(l);
        rows.extend(r);
    }
    out.extend(lengths);
    out.extend(rows);

    Ok(Psd {
        bytes: out,
        notes: notes.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpack(mut data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some((&n, rest)) = data.split_first() {
            data = rest;
            if n < 128 {
                let count = usize::from(n) + 1;
                out.extend_from_slice(&data[..count]);
                data = &data[count..];
            } else {
                out.extend(std::iter::repeat_n(data[0], 257 - usize::from(n)));
                data = &data[1..];
            }
        }
        out
    }

    #[test]
    fn packed_rows_come_back_unchanged() {
        let mut mixed = Vec::new();
        for i in 0..2000u32 {
            // Runs and single bytes of every length up to past the limit.
            let run = (i % 7 == 0) as u32 * (i % 300) + 1;
            mixed.extend(std::iter::repeat_n((i * 31 % 251) as u8, run as usize));
        }
        for row in [vec![], vec![5], vec![5, 5], vec![9; 1000], mixed] {
            let mut packed = Vec::new();
            pack(&row, &mut packed);
            assert_eq!(unpack(&packed), row);
        }
    }
}
