//! Channel decompression and color conversion to 8-bit RGBA.

use super::reader::Reader;
use crate::color::Profile;
use crate::error::{ImportError, Result};
use std::io::Read;
use tandem_i18n::{noop, tr};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ColorMode {
    Bitmap,
    Gray,
    Indexed,
    Rgb,
    Cmyk,
    Multichannel,
    Duotone,
    Lab,
}

impl ColorMode {
    pub fn from_code(code: u16) -> Option<Self> {
        Some(match code {
            0 => ColorMode::Bitmap,
            1 => ColorMode::Gray,
            2 => ColorMode::Indexed,
            3 => ColorMode::Rgb,
            4 => ColorMode::Cmyk,
            7 => ColorMode::Multichannel,
            8 => ColorMode::Duotone,
            9 => ColorMode::Lab,
            _ => return None,
        })
    }

    /// Number of channels that hold color.
    pub fn color_channels(self) -> usize {
        match self {
            ColorMode::Bitmap | ColorMode::Gray | ColorMode::Indexed | ColorMode::Duotone => 1,
            ColorMode::Multichannel => 1,
            ColorMode::Rgb | ColorMode::Lab => 3,
            ColorMode::Cmyk => 4,
        }
    }
}

fn bad(what: &str) -> ImportError {
    ImportError::Malformed(tr(what).into())
}

/// Bytes in one row of a channel.
pub(super) fn row_bytes(width: usize, depth: u16) -> usize {
    match depth {
        1 => width.div_ceil(8),
        d => width * usize::from(d / 8),
    }
}

/// PackBits.
fn unpack_row(mut src: &[u8], dst: &mut [u8]) {
    let mut o = 0;
    while o < dst.len() {
        let Some((&n, rest)) = src.split_first() else {
            break;
        };
        src = rest;
        let n = n as i8;
        if n >= 0 {
            let len = (n as usize + 1).min(dst.len() - o).min(src.len());
            dst[o..o + len].copy_from_slice(&src[..len]);
            src = &src[len..];
            o += len;
            if len == 0 {
                break;
            }
        } else if n != -128 {
            let len = (1 - isize::from(n)) as usize;
            let Some((&value, rest)) = src.split_first() else {
                break;
            };
            src = rest;
            let len = len.min(dst.len() - o);
            dst[o..o + len].fill(value);
            o += len;
        }
    }
}

/// Decompresses `rows` rows of one or more channels into raw bytes. `r` is
/// positioned after the compression code.
pub(super) fn decompress(
    r: &mut Reader<'_>,
    compression: u16,
    width: usize,
    rows: usize,
    depth: u16,
    wide: bool,
) -> Result<Vec<u8>> {
    let row = row_bytes(width, depth);
    let total = row
        .checked_mul(rows)
        .ok_or_else(|| bad(noop("image size")))?;
    if total == 0 {
        return Ok(Vec::new());
    }
    match compression {
        0 => Ok(r.bytes(total)?.to_vec()),
        1 => {
            let mut counts = Vec::with_capacity(rows.min(r.remaining() / 2));
            for _ in 0..rows {
                counts.push(if wide {
                    r.u32()? as usize
                } else {
                    usize::from(r.u16()?)
                });
            }
            // PackBits expands at most 64 times, which bounds the allocation.
            if total / 128 > r.remaining() + 1 {
                return Err(bad(noop("compressed image data is too short")));
            }
            let mut out = vec![0; total];
            for (dst, count) in out.chunks_exact_mut(row).zip(counts) {
                unpack_row(r.bytes(count)?, dst);
            }
            Ok(out)
        }
        2 | 3 => {
            let src = r.rest();
            if total / 1100 > src.len() + 1 {
                return Err(bad(noop("compressed image data is too short")));
            }
            let mut out = Vec::new();
            flate2::read::ZlibDecoder::new(src)
                .take(total as u64)
                .read_to_end(&mut out)
                .map_err(|_| bad(noop("compressed image data is damaged")))?;
            out.resize(total, 0);
            r.skip(src.len())?;
            if compression == 3 {
                for line in out.chunks_exact_mut(row) {
                    unpredict(line, width, depth);
                }
            }
            Ok(out)
        }
        _ => Err(bad(noop("unknown compression"))),
    }
}

/// Undoes the delta coding applied to a row before compression.
fn unpredict(line: &mut [u8], width: usize, depth: u16) {
    match depth {
        16 => {
            let mut previous = 0u16;
            for pair in line.chunks_exact_mut(2) {
                previous = previous.wrapping_add(u16::from_be_bytes([pair[0], pair[1]]));
                pair.copy_from_slice(&previous.to_be_bytes());
            }
        }
        32 => {
            // Bytes are delta coded, then stored plane by plane.
            for i in 1..line.len() {
                line[i] = line[i].wrapping_add(line[i - 1]);
            }
            let planes = line.to_vec();
            for x in 0..width {
                for byte in 0..4 {
                    line[x * 4 + byte] = planes[byte * width + x];
                }
            }
        }
        _ => {
            for i in 1..line.len() {
                line[i] = line[i].wrapping_add(line[i - 1]);
            }
        }
    }
}

/// sRGB encoding of a linear value.
pub(super) fn encode_srgb(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let v = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0).round() as u8
}

/// Reduces one decompressed channel to 8 bits per pixel. `linear` marks a
/// 32-bit color channel, which needs gamma encoding.
pub(super) fn to_8bit(raw: Vec<u8>, width: usize, depth: u16, linear: bool) -> Vec<u8> {
    match depth {
        8 => raw,
        16 => raw.chunks_exact(2).map(|p| p[0]).collect(),
        32 => raw
            .chunks_exact(4)
            .map(|p| {
                let v = f32::from_be_bytes([p[0], p[1], p[2], p[3]]);
                if linear {
                    encode_srgb(v)
                } else {
                    (v.clamp(0.0, 1.0) * 255.0).round() as u8
                }
            })
            .collect(),
        // Bitmap: a set bit is black.
        1 if width > 0 => raw
            .chunks_exact(row_bytes(width, 1))
            .flat_map(|row| {
                (0..width).map(move |x| {
                    if row[x / 8] & (0x80 >> (x % 8)) == 0 {
                        255
                    } else {
                        0
                    }
                })
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn cmyk_to_rgb(c: f32, m: f32, y: f32, k: f32) -> [u8; 3] {
    [c, m, y].map(|v| ((1.0 - v) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// CIE Lab (D50) to sRGB.
pub(crate) fn lab_to_rgb(l: f32, a: f32, b: f32) -> [u8; 3] {
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let f = |t: f32| {
        if t > 6.0 / 29.0 {
            t * t * t
        } else {
            (t - 16.0 / 116.0) / 7.787
        }
    };
    let (x, y, z) = (f(fx) * 0.9642, f(fy), f(fz) * 0.8249);
    [
        encode_srgb(3.133_856 * x - 1.616_867 * y - 0.490_615 * z),
        encode_srgb(-0.978_768 * x + 1.916_142 * y + 0.033_454 * z),
        encode_srgb(0.071_945 * x - 0.228_991 * y + 1.405_243 * z),
    ]
}

/// Interleaves 8-bit planes into RGBA. Missing planes read as opaque alpha or
/// zero color.
pub(super) fn to_rgba(
    mode: ColorMode,
    color: &[Vec<u8>],
    alpha: Option<&[u8]>,
    palette: &[u8],
    pixels: usize,
    cmyk: Option<&Profile>,
) -> Vec<u8> {
    let at = |channel: usize, i: usize| {
        color
            .get(channel)
            .and_then(|c| c.get(i))
            .copied()
            .unwrap_or(0)
    };
    let mut out = vec![0; pixels * 4];
    if mode == ColorMode::Cmyk
        && let Some(profile) = cmyk
    {
        // Stored inverted: 0 means full ink.
        let inks: Vec<u8> = (0..pixels)
            .flat_map(|i| [0, 1, 2, 3].map(|c| 255 - at(c, i)))
            .collect();
        profile.inks(&inks, &mut out);
        for (i, px) in out.chunks_exact_mut(4).enumerate() {
            px[3] = alpha.and_then(|a| a.get(i)).copied().unwrap_or(255);
        }
        return out;
    }
    for (i, px) in out.chunks_exact_mut(4).enumerate() {
        let rgb = match mode {
            ColorMode::Rgb => [at(0, i), at(1, i), at(2, i)],
            ColorMode::Gray | ColorMode::Duotone | ColorMode::Multichannel | ColorMode::Bitmap => {
                [at(0, i); 3]
            }
            ColorMode::Indexed => {
                let n = usize::from(at(0, i));
                [0, 256, 512].map(|o| palette.get(o + n).copied().unwrap_or(0))
            }
            // Stored inverted: 0 means full ink.
            ColorMode::Cmyk => {
                let v = |c| 1.0 - f32::from(at(c, i)) / 255.0;
                cmyk_to_rgb(v(0), v(1), v(2), v(3))
            }
            ColorMode::Lab => lab_to_rgb(
                f32::from(at(0, i)) * 100.0 / 255.0,
                f32::from(at(1, i)) - 128.0,
                f32::from(at(2, i)) - 128.0,
            ),
        };
        px[..3].copy_from_slice(&rgb);
        px[3] = alpha.and_then(|a| a.get(i)).copied().unwrap_or(255);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_runs_and_literals() {
        let mut out = [0; 6];
        unpack_row(&[0xFE, 7, 2, 1, 2, 3], &mut out);
        assert_eq!(out, [7, 7, 7, 1, 2, 3]);
    }
}
