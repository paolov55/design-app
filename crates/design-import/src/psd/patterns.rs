//! The patterns stored in the file (`Patt`, `Pat2`, `Pat3`), which pattern
//! overlays repeat over their layers.

use std::collections::HashMap;

use super::pixels::{ColorMode, decompress, to_8bit, to_rgba};
use super::reader::Reader;
use crate::color::Profile;
use crate::error::Result;
use crate::types::Raster;

/// The largest side of a pattern that is read.
const MAX_SIDE: usize = 4096;
/// Far more patterns than a design uses.
const MAX_PATTERNS: usize = 256;

/// Adds each pattern of a block to `found` under its id, still undecoded.
pub(super) fn index<'a>(block: &'a [u8], found: &mut HashMap<String, &'a [u8]>) {
    let mut r = Reader::new(block);
    while r.remaining() > 4 && found.len() < MAX_PATTERNS {
        let Ok(length) = r.u32().map(|n| n as usize) else {
            break;
        };
        let Ok(body) = r.bytes(length) else {
            break;
        };
        // Each is padded to four bytes.
        let _ = r.skip((4 - length % 4) % 4);
        if let Ok((id, ..)) = head(&mut Reader::new(body)) {
            found.insert(id, body);
        }
    }
}

/// The id and color mode, leaving the reader at what follows them.
fn head(r: &mut Reader<'_>) -> Result<(String, u32)> {
    r.u32()?; // Version.
    let mode = r.u32()?;
    r.u32()?; // Size, which the pixels repeat.
    let name = r.u32()? as usize;
    r.skip(name.saturating_mul(2))?;
    let length = usize::from(r.u8()?);
    let id = String::from_utf8_lossy(r.bytes(length)?).into_owned();
    Ok((id.trim_end_matches('\0').to_string(), mode))
}

/// The pixels of a pattern, or `None` if they cannot be read.
pub(super) fn decode(body: &[u8], cmyk: Option<&Profile>) -> Option<Raster> {
    let mut r = Reader::new(body);
    let (_, mode) = head(&mut r).ok()?;
    let mode = match mode {
        1 => ColorMode::Gray,
        2 => ColorMode::Indexed,
        3 => ColorMode::Rgb,
        4 => ColorMode::Cmyk,
        9 => ColorMode::Lab,
        _ => return None,
    };
    // The palette is stored as colors, not channel after channel.
    let mut palette = vec![0; 768];
    if mode == ColorMode::Indexed {
        for i in 0..256 {
            for channel in 0..3 {
                palette[channel * 256 + i] = r.u8().ok()?;
            }
        }
        r.skip(4).ok()?;
    }
    r.skip(4).ok()?; // Version of the channel list.
    let length = r.u32().ok()? as usize;
    let mut list = r.sub(length).ok()?;
    list.skip(16).ok()?; // Bounds.
    let slots = list.u32().ok()?.min(56) + 2;

    let mut size = None;
    let mut planes = Vec::new();
    for _ in 0..slots {
        if list.remaining() < 4 || list.u32().ok()? == 0 {
            continue;
        }
        let length = list.u32().ok()? as usize;
        if length == 0 {
            continue;
        }
        let mut channel = list.sub(length).ok()?;
        channel.skip(4).ok()?; // Depth.
        let (top, left) = (channel.i32().ok()?, channel.i32().ok()?);
        let (bottom, right) = (channel.i32().ok()?, channel.i32().ok()?);
        let width = usize::try_from(right.checked_sub(left)?).ok()?;
        let height = usize::try_from(bottom.checked_sub(top)?).ok()?;
        if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
            return None;
        }
        if size
            .replace((width, height))
            .is_some_and(|s| s != (width, height))
        {
            return None;
        }
        let depth = channel.u16().ok()?;
        if !matches!(depth, 8 | 16) {
            return None;
        }
        let compression = u16::from(channel.u8().ok()?);
        let raw = decompress(&mut channel, compression, width, height, depth, false).ok()?;
        planes.push(to_8bit(raw, width, depth, false));
        if planes.len() > 5 {
            break;
        }
    }
    let (width, height) = size?;
    let colors = match mode {
        ColorMode::Gray | ColorMode::Indexed => 1,
        ColorMode::Cmyk => 4,
        _ => 3,
    };
    if planes.len() < colors {
        return None;
    }
    // One channel beyond the colors holds how see-through the pattern is.
    let alpha = planes.get(colors).cloned();
    planes.truncate(colors);
    Some(Raster {
        width: width as u32,
        height: height as u32,
        rgba: to_rgba(
            mode,
            &planes,
            alpha.as_deref(),
            &palette,
            width * height,
            cmyk,
        ),
    })
}
