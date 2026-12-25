//! The bytes of each image format.

use std::borrow::Cow;
use tandem_i18n::tr;

use crate::error::ExportError;
use crate::raster::Raster;

fn encode_error(e: impl std::fmt::Display) -> ExportError {
    ExportError::Encode(e.to_string())
}

pub(crate) struct PngMeta<'a> {
    /// `Some` embeds an ICC profile.
    pub icc: Option<&'a [u8]>,
    /// Write the compact sRGB chunk instead of a profile.
    pub srgb_chunk: bool,
    pub dpi: Option<f32>,
}

fn png_writer<'a>(
    out: &'a mut Vec<u8>,
    width: u32,
    height: u32,
    meta: &PngMeta<'_>,
    color: png::ColorType,
    depth: png::BitDepth,
    palette: Option<(Vec<u8>, Vec<u8>)>,
) -> Result<png::Writer<&'a mut Vec<u8>>, ExportError> {
    let mut info = png::Info::with_size(width, height);
    if meta.srgb_chunk {
        info.srgb = Some(png::SrgbRenderingIntent::Perceptual);
    } else if let Some(icc) = meta.icc {
        info.icc_profile = Some(Cow::Owned(icc.to_vec()));
    }
    if let Some(dpi) = meta.dpi {
        let per_meter = (f64::from(dpi) / 0.0254).round() as u32;
        info.pixel_dims = Some(png::PixelDimensions {
            xppu: per_meter,
            yppu: per_meter,
            unit: png::Unit::Meter,
        });
    }
    info.color_type = color;
    info.bit_depth = depth;
    if let Some((rgb, alpha)) = palette {
        info.palette = Some(Cow::Owned(rgb));
        if alpha.iter().any(|a| *a != 255) {
            info.trns = Some(Cow::Owned(alpha));
        }
    }
    let mut encoder = png::Encoder::with_info(out, info).map_err(encode_error)?;
    // `High` takes twice as long for files a few percent smaller.
    encoder.set_compression(png::Compression::Balanced);
    encoder.write_header().map_err(encode_error)
}

/// Lossless true-color PNG. The alpha channel is left out when nothing uses it.
pub(crate) fn png_truecolor(raster: &Raster, meta: &PngMeta<'_>) -> Result<Vec<u8>, ExportError> {
    let mut out = Vec::new();
    let (color, data) = if raster.has_transparency() {
        (png::ColorType::Rgba, Cow::Borrowed(raster.data()))
    } else {
        (png::ColorType::Rgb, Cow::Owned(raster.rgb()))
    };
    let mut writer = png_writer(
        &mut out,
        raster.width(),
        raster.height(),
        meta,
        color,
        png::BitDepth::Eight,
        None,
    )?;
    writer.write_image_data(&data).map_err(encode_error)?;
    writer.finish().map_err(encode_error)?;
    Ok(out)
}

/// An image as indices into at most 256 colors.
pub(crate) struct Indexed {
    pub palette: Vec<[u8; 4]>,
    pub pixels: Vec<u8>,
}

/// The palette of an image that already has 256 colors or fewer. Lossless.
pub(crate) fn exact_palette(raster: &Raster) -> Option<Indexed> {
    let mut seen = std::collections::HashMap::<[u8; 4], u8>::new();
    let mut palette = Vec::new();
    let mut pixels = Vec::with_capacity(raster.data().len() / 4);
    for p in raster.data().chunks_exact(4) {
        let key = [p[0], p[1], p[2], p[3]];
        let index = match seen.get(&key) {
            Some(i) => *i,
            None => {
                if palette.len() == 256 {
                    return None;
                }
                let i = palette.len() as u8;
                seen.insert(key, i);
                palette.push(key);
                i
            }
        };
        pixels.push(index);
    }
    Some(Indexed { palette, pixels })
}

/// Reduce to `colors` colors (lossy).
pub(crate) fn quantized(raster: &Raster, colors: usize) -> Indexed {
    let quant = color_quant::NeuQuant::new(10, colors, raster.data());
    let flat = quant.color_map_rgba();
    let palette = flat
        .chunks_exact(4)
        .map(|c| [c[0], c[1], c[2], c[3]])
        .collect();
    let mut cache = std::collections::HashMap::<[u8; 4], u8>::new();
    let pixels = raster
        .data()
        .chunks_exact(4)
        .map(|p| {
            *cache
                .entry([p[0], p[1], p[2], p[3]])
                .or_insert_with(|| quant.index_of(p) as u8)
        })
        .collect();
    Indexed { palette, pixels }
}

pub(crate) fn png_indexed(
    width: u32,
    height: u32,
    image: &Indexed,
    meta: &PngMeta<'_>,
) -> Result<Vec<u8>, ExportError> {
    let bits: u8 = match image.palette.len() {
        0..=2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        _ => 8,
    };
    let depth = match bits {
        1 => png::BitDepth::One,
        2 => png::BitDepth::Two,
        4 => png::BitDepth::Four,
        _ => png::BitDepth::Eight,
    };
    let data = if bits == 8 {
        Cow::Borrowed(&image.pixels[..])
    } else {
        let per_byte = usize::from(8 / bits);
        let packed: Vec<u8> = image
            .pixels
            .chunks(width as usize)
            .flat_map(|row| {
                row.chunks(per_byte).map(|group| {
                    group
                        .iter()
                        .enumerate()
                        .fold(0u8, |byte, (i, v)| byte | (v << (8 - bits * (i as u8 + 1))))
                })
            })
            .collect();
        Cow::Owned(packed)
    };
    let rgb = image
        .palette
        .iter()
        .flat_map(|c| [c[0], c[1], c[2]])
        .collect();
    let alpha = image.palette.iter().map(|c| c[3]).collect();
    let mut out = Vec::new();
    let mut writer = png_writer(
        &mut out,
        width,
        height,
        meta,
        png::ColorType::Indexed,
        depth,
        Some((rgb, alpha)),
    )?;
    writer.write_image_data(&data).map_err(encode_error)?;
    writer.finish().map_err(encode_error)?;
    Ok(out)
}

/// A still GIF with at most `max_colors` colors, one of them "see-through" if
/// the picture needs it. Also says how many colors it was cut down to, if the
/// picture had more.
pub(crate) fn gif(
    raster: &Raster,
    max_colors: usize,
) -> Result<(Vec<u8>, Option<u16>), ExportError> {
    let (width, height) = (raster.width(), raster.height());
    let size = u16::try_from(width).and_then(|w| Ok((w, u16::try_from(height)?)));
    let Ok((w, h)) = size else {
        return Err(ExportError::Invalid(
            tr("GIF can't be larger than 65535 pixels on a side").into(),
        ));
    };
    // A GIF pixel is either solid or not there at all.
    let mut data = raster.data().to_vec();
    for p in data.chunks_exact_mut(4) {
        if p[3] < 128 {
            p.fill(0);
        } else {
            p[3] = 255;
        }
    }
    let solid = Raster::from_rgba8(width, height, data)?;
    let exact = exact_palette(&solid).filter(|i| i.palette.len() <= max_colors);
    let (image, reduced) = match exact {
        Some(image) => (image, None),
        None => (dithered(&solid, max_colors), Some(max_colors as u16)),
    };

    let palette: Vec<u8> = image
        .palette
        .iter()
        .flat_map(|c| [c[0], c[1], c[2]])
        .collect();
    let mut out = Vec::new();
    let mut encoder = gif::Encoder::new(&mut out, w, h, &palette).map_err(encode_error)?;
    let frame = gif::Frame {
        width: w,
        height: h,
        transparent: image
            .palette
            .iter()
            .position(|c| c[3] == 0)
            .map(|i| i as u8),
        buffer: Cow::Borrowed(&image.pixels),
        ..Default::default()
    };
    encoder.write_frame(&frame).map_err(encode_error)?;
    drop(encoder);
    Ok((out, reduced))
}

/// Picks `colors` colors for a picture whose alpha is all 0 or 255, and spreads
/// the error of each pixel over its neighbours so that gradients do not band.
fn dithered(raster: &Raster, colors: usize) -> Indexed {
    let data = raster.data();
    let see_through = data.chunks_exact(4).any(|p| p[3] == 0);
    let solid: Vec<u8> = data
        .chunks_exact(4)
        .filter(|p| p[3] != 0)
        .flatten()
        .copied()
        .collect();
    let colors = colors - usize::from(see_through);
    let quant = color_quant::NeuQuant::new(10, colors, &solid);
    let mut palette: Vec<[u8; 4]> = quant
        .color_map_rgba()
        .chunks_exact(4)
        .map(|c| [c[0], c[1], c[2], 255])
        .collect();

    let width = raster.width() as usize;
    let mut pixels = Vec::with_capacity(data.len() / 4);
    // What is left over for each pixel of this row and the next, in sixteenths.
    let mut carried = vec![[0i32; 3]; width + 2];
    let mut below = vec![[0i32; 3]; width + 2];
    for row in data.chunks_exact(width * 4) {
        for (x, p) in row.chunks_exact(4).enumerate() {
            if p[3] == 0 {
                pixels.push(colors as u8);
                continue;
            }
            let want: [u8; 3] = std::array::from_fn(|i| {
                (i32::from(p[i]) + carried[x + 1][i] / 16).clamp(0, 255) as u8
            });
            let index = quant.index_of(&[want[0], want[1], want[2], 255]);
            pixels.push(index as u8);
            for i in 0..3 {
                let error = i32::from(want[i]) - i32::from(palette[index][i]);
                carried[x + 2][i] += error * 7;
                below[x][i] += error * 3;
                below[x + 1][i] += error * 5;
                below[x + 2][i] += error;
            }
        }
        std::mem::swap(&mut carried, &mut below);
        below.fill([0; 3]);
    }
    if see_through {
        palette.push([0; 4]);
    }
    Indexed { palette, pixels }
}

/// An AVIF in sRGB, with transparency if the picture has any.
pub(crate) fn avif(raster: &Raster, quality: u8) -> Result<Vec<u8>, ExportError> {
    let pixels: Vec<rgb::RGBA8> = raster
        .data()
        .chunks_exact(4)
        .map(|p| rgb::RGBA8::new(p[0], p[1], p[2], p[3]))
        .collect();
    let image = ravif::Img::new(
        &pixels[..],
        raster.width() as usize,
        raster.height() as usize,
    );
    let encoded = ravif::Encoder::new()
        .with_quality(f32::from(quality))
        .with_alpha_quality(f32::from(quality))
        .with_speed(6)
        .encode_rgba(image)
        .map_err(encode_error)?;
    Ok(encoded.avif_file)
}

pub(crate) struct JpegOptions<'a> {
    pub quality: u8,
    /// Keep color at full resolution (sharper text, larger file).
    pub full_chroma: bool,
    pub progressive: bool,
    pub icc: Option<&'a [u8]>,
    pub dpi: Option<f32>,
}

pub(crate) enum JpegPixels<'a> {
    Rgb(&'a [u8]),
    /// Ink amounts, 0 = no ink.
    Cmyk(&'a [u8]),
}

pub(crate) fn jpeg(
    width: u32,
    height: u32,
    pixels: JpegPixels<'_>,
    options: &JpegOptions<'_>,
) -> Result<Vec<u8>, ExportError> {
    let (w, h) = match (u16::try_from(width), u16::try_from(height)) {
        (Ok(w), Ok(h)) => (w, h),
        _ => {
            return Err(ExportError::Invalid(
                tr("JPG can't be wider or taller than 65535 px").into(),
            ));
        }
    };
    let mut out = Vec::new();
    let mut encoder = jpeg_encoder::Encoder::new(&mut out, options.quality.clamp(1, 100));
    encoder.set_sampling_factor(if options.full_chroma {
        jpeg_encoder::SamplingFactor::F_1_1
    } else {
        jpeg_encoder::SamplingFactor::F_2_2
    });
    encoder.set_optimized_huffman_tables(true);
    encoder.set_progressive(options.progressive);
    if let Some(dpi) = options.dpi {
        let d = dpi.round().clamp(1.0, 65535.0) as u16;
        encoder.set_density(jpeg_encoder::PixelDensity {
            density: (d, d),
            unit: jpeg_encoder::PixelDensityUnit::Inches,
        });
    }
    if let Some(icc) = options.icc {
        encoder.add_icc_profile(icc).map_err(encode_error)?;
    }
    match pixels {
        JpegPixels::Rgb(data) => encoder
            .encode(data, w, h, jpeg_encoder::ColorType::Rgb)
            .map_err(encode_error)?,
        JpegPixels::Cmyk(data) => {
            // Adobe convention, which readers expect: CMYK is stored inverted.
            let inverted: Vec<u8> = data.iter().map(|v| 255 - v).collect();
            encoder
                .encode(&inverted, w, h, jpeg_encoder::ColorType::Cmyk)
                .map_err(encode_error)?
        }
    }
    Ok(out)
}

pub(crate) enum TiffPixels<'a> {
    Rgb(&'a [u8]),
    Rgba(&'a [u8]),
    /// Ink amounts, 0 = no ink.
    Cmyk(&'a [u8]),
}

/// A TIFF compressed without loss.
pub(crate) fn tiff(
    width: u32,
    height: u32,
    pixels: TiffPixels<'_>,
    icc: Option<&[u8]>,
    dpi: f32,
) -> Result<Vec<u8>, ExportError> {
    use tiff::encoder::{Compression, DeflateLevel, Predictor, Rational, TiffEncoder, colortype};
    use tiff::tags::{ResolutionUnit, Tag};

    let mut out = std::io::Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut out)
        .map_err(encode_error)?
        .with_compression(Compression::Deflate(DeflateLevel::Balanced))
        .with_predictor(Predictor::Horizontal);
    // Resolution as a fraction of thousandths.
    let resolution = Rational {
        n: (f64::from(dpi.clamp(1.0, 100_000.0)) * 1000.0).round() as u32,
        d: 1000,
    };
    macro_rules! write {
        ($color:ty, $data:expr, $alpha:expr) => {{
            let mut image = encoder
                .new_image::<$color>(width, height)
                .map_err(encode_error)?;
            if $alpha {
                // RGBA8 already counts the fourth sample; this only says
                // that it is straight (not premultiplied) alpha.
                image
                    .encoder()
                    .write_tag(Tag::ExtraSamples, &[2u16][..])
                    .map_err(encode_error)?;
            }
            image.resolution(ResolutionUnit::Inch, resolution);
            if let Some(icc) = icc {
                image
                    .encoder()
                    .write_tag(Tag::IccProfile, icc)
                    .map_err(encode_error)?;
            }
            image.write_data($data).map_err(encode_error)?;
        }};
    }
    match pixels {
        TiffPixels::Rgb(data) => write!(colortype::RGB8, data, false),
        TiffPixels::Rgba(data) => write!(colortype::RGBA8, data, true),
        TiffPixels::Cmyk(data) => write!(colortype::CMYK8, data, false),
    }
    Ok(out.into_inner())
}

pub(crate) const WEBP_MAX_SIDE: u32 = 16_383;

pub(crate) fn webp(
    raster: &Raster,
    quality: u8,
    lossless: bool,
    icc: Option<&[u8]>,
) -> Result<Vec<u8>, ExportError> {
    if raster.width() > WEBP_MAX_SIDE || raster.height() > WEBP_MAX_SIDE {
        return Err(ExportError::Invalid(
            tr("WebP can't be wider or taller than 16383 px").into(),
        ));
    }
    let failed = || ExportError::Encode(tr("WebP encoder failed").into());
    let mut config = libwebp_sys::WebPConfig::new().map_err(|()| failed())?;
    config.quality = f32::from(quality.min(100));
    config.method = 4;
    if lossless {
        config.lossless = 1;
        config.exact = 0;
        config.quality = 75.0;
    } else {
        // Much cleaner edges on colored text and flat shapes.
        config.use_sharp_yuv = 1;
        config.alpha_quality = 100;
    }
    let mut picture = libwebp_sys::WebPPicture::new().map_err(|()| failed())?;
    picture.width = raster.width() as i32;
    picture.height = raster.height() as i32;
    picture.use_argb = 1;

    // SAFETY: the picture and writer are initialized by libwebp's own init
    // functions, the pixel buffer holds width * height * 4 bytes, and both are
    // released on every path before returning.
    let out = unsafe {
        let mut writer = std::mem::MaybeUninit::<libwebp_sys::WebPMemoryWriter>::uninit();
        libwebp_sys::WebPMemoryWriterInit(writer.as_mut_ptr());
        let mut writer = writer.assume_init();
        picture.writer = Some(libwebp_sys::WebPMemoryWrite);
        picture.custom_ptr = (&mut writer as *mut libwebp_sys::WebPMemoryWriter).cast();
        let ok = libwebp_sys::WebPPictureImportRGBA(
            &mut picture,
            raster.data().as_ptr(),
            raster.width() as i32 * 4,
        ) != 0
            && libwebp_sys::WebPEncode(&config, &mut picture) != 0;
        let out = ok.then(|| std::slice::from_raw_parts(writer.mem, writer.size).to_vec());
        libwebp_sys::WebPPictureFree(&mut picture);
        libwebp_sys::WebPMemoryWriterClear(&mut writer);
        out
    }
    .ok_or_else(failed)?;

    match icc {
        Some(icc) => webp_with_icc(&out, icc, raster.width(), raster.height()),
        None => Ok(out),
    }
}

/// Rebuild a simple or extended WebP container with an ICCP chunk.
fn webp_with_icc(file: &[u8], icc: &[u8], width: u32, height: u32) -> Result<Vec<u8>, ExportError> {
    const ICC_FLAG: u8 = 0x20;
    const ALPHA_FLAG: u8 = 0x10;
    let malformed = || ExportError::Encode(tr("unexpected WebP layout").into());
    let body = file.get(12..).ok_or_else(malformed)?;
    let (vp8x, rest) = if body.starts_with(b"VP8X") {
        let mut chunk: [u8; 18] = body.get(..18).ok_or_else(malformed)?.try_into().unwrap();
        chunk[8] |= ICC_FLAG;
        (chunk, &body[18..])
    } else {
        let mut chunk = [0u8; 18];
        chunk[..4].copy_from_slice(b"VP8X");
        chunk[4..8].copy_from_slice(&10u32.to_le_bytes());
        chunk[8] = ICC_FLAG;
        // A lossless stream says in its header whether it uses alpha.
        if body.starts_with(b"VP8L") && body.get(12).is_some_and(|b| b & 0x10 != 0) {
            chunk[8] |= ALPHA_FLAG;
        }
        chunk[12..15].copy_from_slice(&(width - 1).to_le_bytes()[..3]);
        chunk[15..18].copy_from_slice(&(height - 1).to_le_bytes()[..3]);
        (chunk, body)
    };
    let mut out = Vec::with_capacity(file.len() + icc.len() + 32);
    out.extend_from_slice(b"RIFF\0\0\0\0WEBP");
    out.extend_from_slice(&vp8x);
    out.extend_from_slice(b"ICCP");
    out.extend_from_slice(&(icc.len() as u32).to_le_bytes());
    out.extend_from_slice(icc);
    if icc.len() % 2 == 1 {
        out.push(0);
    }
    out.extend_from_slice(rest);
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}
