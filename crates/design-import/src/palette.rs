//! Colour palettes saved from Adobe programs: `.aco` from Photoshop's swatches
//! and `.ase` from "Save swatch library for exchange".

use crate::error::{ImportError, Result};
use crate::psd::pixels::{cmyk_to_rgb, lab_to_rgb};
use crate::types::Color;
use tandem_i18n::tr;

/// File extensions [`read_palette`] understands.
pub const PALETTE_EXTENSIONS: [&str; 2] = ["ase", "aco"];

/// More colours than any palette someone keeps by hand.
const MAX_COLORS: usize = 1000;

/// One colour of a palette, with its name if it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteColor {
    pub name: String,
    pub color: Color,
}

/// Reads an `.ase` or `.aco` file, told apart by their contents. Colours in
/// spaces other than RGB are converted without a profile.
pub fn read_palette(data: &[u8]) -> Result<Vec<PaletteColor>> {
    let colors = match data.strip_prefix(b"ASEF") {
        Some(rest) => ase(Bytes(rest)),
        None => aco(Bytes(data)),
    };
    match colors {
        Some(colors) if !colors.is_empty() => Ok(colors),
        _ => Err(ImportError::Malformed(
            tr("no colours could be read from the palette").into(),
        )),
    }
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }

    /// `units` UTF-16 code units, ending in a zero that is not kept.
    fn name(&mut self, units: usize) -> Option<String> {
        let bytes = self.take(units.checked_mul(2)?)?;
        let units = bytes
            .chunks_exact(2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
            .take_while(|&unit| unit != 0);
        Some(
            char::decode_utf16(units)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect(),
        )
    }
}

fn rgb(channels: [f32; 3]) -> Color {
    let [r, g, b] = channels.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8);
    Color::rgb(r, g, b)
}

fn opaque([r, g, b]: [u8; 3]) -> Color {
    Color::rgb(r, g, b)
}

/// What was read before a damaged block is kept.
fn ase(mut file: Bytes<'_>) -> Option<Vec<PaletteColor>> {
    file.take(4)?; // Version.
    let blocks = file.u32()?;
    let mut colors = Vec::new();
    for _ in 0..blocks {
        if colors.len() >= MAX_COLORS {
            break;
        }
        let Some((kind, mut block)) = (|| {
            let kind = file.u16()?;
            let length = file.u32()? as usize;
            Some((kind, Bytes(file.take(length)?)))
        })() else {
            break;
        };
        // The other kinds open and close groups.
        if kind != 1 {
            continue;
        }
        if let Some(color) = ase_color(&mut block) {
            colors.push(color);
        }
    }
    Some(colors)
}

fn ase_color(block: &mut Bytes<'_>) -> Option<PaletteColor> {
    let units = usize::from(block.u16()?);
    let name = block.name(units)?;
    let color = match block.take(4)? {
        b"RGB " => rgb([block.f32()?, block.f32()?, block.f32()?]),
        b"CMYK" => opaque(cmyk_to_rgb(
            block.f32()?,
            block.f32()?,
            block.f32()?,
            block.f32()?,
        )),
        b"LAB " => opaque(lab_to_rgb(block.f32()? * 100.0, block.f32()?, block.f32()?)),
        b"Gray" => {
            let v = block.f32()?;
            rgb([v, v, v])
        }
        _ => return None,
    };
    Some(PaletteColor { name, color })
}

/// A file holds the colours without names, then usually again with them.
fn aco(mut file: Bytes<'_>) -> Option<Vec<PaletteColor>> {
    let mut colors = aco_part(&mut file)?;
    if let Some(named) = aco_part(&mut file)
        && !named.is_empty()
    {
        colors = named;
    }
    Some(colors)
}

fn aco_part(file: &mut Bytes<'_>) -> Option<Vec<PaletteColor>> {
    let version = file.u16()?;
    if !(1..=2).contains(&version) {
        return None;
    }
    let count = file.u16()?;
    let mut colors = Vec::new();
    for _ in 0..count {
        if colors.len() >= MAX_COLORS {
            break;
        }
        let entry = (|| {
            let space = file.u16()?;
            let values = [file.u16()?, file.u16()?, file.u16()?, file.u16()?];
            let name = if version == 2 {
                let units = file.u32()? as usize;
                file.name(units)?
            } else {
                String::new()
            };
            Some((space, values, name))
        })();
        let Some((space, values, name)) = entry else {
            break;
        };
        // Colours from printed swatch books give only their number.
        if let Some(color) = aco_color(space, values) {
            colors.push(PaletteColor { name, color });
        }
    }
    Some(colors)
}

fn aco_color(space: u16, [w, x, y, z]: [u16; 4]) -> Option<Color> {
    let share = |v: u16| f32::from(v) / 65535.0;
    let hundredth = |v: u16| f32::from(v.cast_signed()) / 100.0;
    Some(match space {
        // RGB.
        0 => rgb([share(w), share(x), share(y)]),
        // Hue, saturation, brightness.
        1 => {
            let (h, s, v) = (share(w) * 6.0, share(x), share(y));
            let channel = |n: f32| {
                let k = (n + h) % 6.0;
                v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
            };
            rgb([channel(5.0), channel(3.0), channel(1.0)])
        }
        // CMYK, where zero is full ink.
        2 => opaque(cmyk_to_rgb(
            1.0 - share(w),
            1.0 - share(x),
            1.0 - share(y),
            1.0 - share(z),
        )),
        // Lab.
        7 => opaque(lab_to_rgb(f32::from(w) / 100.0, hundredth(x), hundredth(y))),
        // Gray, as an amount of black ink.
        8 => {
            let v = 1.0 - f32::from(w) / 10_000.0;
            rgb([v, v, v])
        }
        // CMYK in ten thousandths of ink.
        9 => {
            let ink = |v: u16| f32::from(v) / 10_000.0;
            opaque(cmyk_to_rgb(ink(w), ink(x), ink(y), ink(z)))
        }
        _ => return None,
    })
}
