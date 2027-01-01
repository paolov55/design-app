//! PNG, JPEG, GIF, WebP, TIFF and BMP.

use crate::ImportOptions;
use crate::color::{self, Profile};
use crate::error::{ImportError, Result};
use crate::report::Report;
use crate::types::*;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use moxcms::DataColorSpace;
use std::io::Cursor;
use tandem_i18n::{tr, trf};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

fn image_format(format: SourceFormat) -> Option<ImageFormat> {
    Some(match format {
        SourceFormat::Png => ImageFormat::Png,
        SourceFormat::Jpeg => ImageFormat::Jpeg,
        SourceFormat::Gif => ImageFormat::Gif,
        SourceFormat::WebP => ImageFormat::WebP,
        SourceFormat::Tiff => ImageFormat::Tiff,
        SourceFormat::Bmp => ImageFormat::Bmp,
        SourceFormat::Svg
        | SourceFormat::Psd
        | SourceFormat::Pdf
        | SourceFormat::Ai
        | SourceFormat::Pptx => {
            return None;
        }
    })
}

/// Decodes one image to RGBA8 with its EXIF rotation applied, recording what
/// the conversion lost.
pub(crate) fn decode(
    data: &[u8],
    format: SourceFormat,
    max_pixels: u64,
    report: &mut Report,
    at: Option<crate::report::At<'_>>,
) -> Result<Raster> {
    let format_id = image_format(format).ok_or(ImportError::UnsupportedFormat)?;
    let mut reader = ImageReader::with_format(Cursor::new(data), format_id);
    let mut limits = Limits::default();
    limits.max_alloc = Some(max_pixels.saturating_mul(16).saturating_add(1 << 20));
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(malformed)?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > max_pixels {
        return Err(ImportError::TooLarge(trf!(
            "{width} × {height} pixels",
            width = w,
            height = h
        )));
    }

    let original = decoder.original_color_type();
    if original.bits_per_pixel() / u16::from(original.channel_count().max(1)) > 8 {
        report.approximated(
            "image.bit-depth",
            at,
            tr("The image has more than 8 bits per channel; it was reduced to 8."),
        );
    }
    // The decoder reports CMYK JPEGs as ordinary RGB, so the header is asked.
    let cmyk = matches!(original, image::ExtendedColorType::Cmyk8)
        || format == SourceFormat::Jpeg && is_cmyk_jpeg(data);
    let gray = matches!(
        decoder.color_type(),
        image::ColorType::L8
            | image::ColorType::La8
            | image::ColorType::L16
            | image::ColorType::La16
    );
    let icc = decoder.icc_profile().ok().flatten();
    let icc = icc.filter(|icc| !color::is_srgb(icc));
    // The profile has to describe the kind of pixels the file holds.
    let profile = icc
        .as_deref()
        .and_then(Profile::parse)
        .filter(|p| match p.space() {
            DataColorSpace::Cmyk => cmyk && format == SourceFormat::Jpeg,
            DataColorSpace::Gray => gray,
            _ => !gray && !cmyk,
        });
    if cmyk && profile.is_none() {
        report.approximated(
            "image.cmyk",
            at,
            tr("CMYK colors were converted to RGB without a color profile."),
        );
    }
    if icc.is_some() && profile.is_none() {
        report.approximated(
            "image.color-profile",
            at,
            tr("The embedded color profile was not applied, so colors may shift slightly."),
        );
    }
    let orientation = decoder.orientation().ok();
    // The decoder turns CMYK into RGB by itself, so the inks are read again.
    let inks = match &profile {
        Some(p) if p.space() == DataColorSpace::Cmyk => Some(cmyk_jpeg(data, w, h, p)?),
        _ => None,
    };
    let mut img = match inks {
        Some(rgba) => DynamicImage::ImageRgba8(rgba),
        None => DynamicImage::from_decoder(decoder).map_err(malformed)?,
    };
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }

    if is_animated(data, format) {
        report.dropped(
            "image.animation",
            at,
            tr("Only the first frame of the animation was imported."),
        );
    }

    let mut rgba = img.into_rgba8();
    if let Some(p) = &profile {
        p.apply(&mut rgba);
    }
    Ok(Raster {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

fn malformed(e: image::ImageError) -> ImportError {
    match e {
        image::ImageError::Limits(l) => ImportError::TooLarge(l.to_string()),
        image::ImageError::Unsupported(u) => ImportError::Unsupported(u.to_string()),
        other => ImportError::Malformed(other.to_string()),
    }
}

fn is_cmyk_jpeg(data: &[u8]) -> bool {
    let mut decoder = JpegDecoder::new(ZCursor::new(data));
    decoder.decode_headers().is_ok()
        && matches!(
            decoder.input_colorspace(),
            Some(ColorSpace::CMYK | ColorSpace::YCCK)
        )
}

/// A CMYK JPEG converted through its own profile.
fn cmyk_jpeg(data: &[u8], w: u32, h: u32, profile: &Profile) -> Result<RgbaImage> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::CMYK);
    let mut ink = JpegDecoder::new_with_options(ZCursor::new(data), options)
        .decode()
        .map_err(|e| ImportError::Malformed(e.to_string()))?;
    if ink.len() != w as usize * h as usize * 4 {
        return Err(ImportError::Malformed(tr("short CMYK image").into()));
    }
    // Adobe programs, which write these files, store no ink as 255.
    for v in &mut ink {
        *v = 255 - *v;
    }
    let mut out = RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255]));
    profile.inks(&ink, &mut out);
    Ok(out)
}

fn is_animated(data: &[u8], format: SourceFormat) -> bool {
    match format {
        SourceFormat::Png => png_chunks(data).any(|(kind, _)| kind == b"acTL"),
        SourceFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(data))
            .map(|d| d.has_animation())
            .unwrap_or(false),
        SourceFormat::Gif => {
            use image::AnimationDecoder;
            image::codecs::gif::GifDecoder::new(Cursor::new(data))
                .map(|d| d.into_frames().take(2).count() > 1)
                .unwrap_or(false)
        }
        _ => false,
    }
}

/// Chunks of a PNG as (type, contents).
fn png_chunks(data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut rest = data.get(8..).unwrap_or_default();
    std::iter::from_fn(move || {
        let len = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let kind = rest.get(4..8)?;
        let body = rest.get(8..8usize.checked_add(len)?)?;
        rest = rest.get(12 + len..).unwrap_or_default();
        Some((kind, body))
    })
}

/// Resolution stored in a PNG or JPEG header.
fn dpi(data: &[u8], format: SourceFormat) -> Option<f64> {
    let dpi = match format {
        SourceFormat::Png => {
            let (_, body) = png_chunks(data).find(|(k, _)| *k == b"pHYs")?;
            // Unit 1 is pixels per metre; 0 only gives an aspect ratio.
            (*body.get(8)? == 1).then_some(())?;
            f64::from(u32::from_be_bytes(body.get(..4)?.try_into().ok()?)) * 0.0254
        }
        SourceFormat::Jpeg => {
            // JFIF APP0 segment, directly after the start-of-image marker.
            let s = data.get(2..18)?;
            (s.get(..2)? == [0xFF, 0xE0] && s.get(4..9)? == b"JFIF\0").then_some(())?;
            let density = f64::from(u16::from_be_bytes([s[12], s[13]]));
            match s[11] {
                1 => density,
                2 => density * 2.54,
                _ => return None,
            }
        }
        _ => return None,
    };
    (dpi > 0.0).then(|| (dpi * 100.0).round() / 100.0)
}

/// Whether a JPEG stops before its picture does. Decoders fill in the rest with
/// grey and say nothing about it.
pub fn is_cut_off_jpeg(data: &[u8]) -> bool {
    if !data.starts_with(&[0xFF, 0xD8]) {
        return false;
    }
    // Step over the parts before the picture: a thumbnail among them has an end
    // of its own.
    let mut at = 2;
    loop {
        match data.get(at..at + 4) {
            Some([0xFF, 0xFF, ..]) => at += 1,
            Some(&[0xFF, marker, high, low]) => {
                at += 2 + usize::from(u16::from_be_bytes([high, low]));
                if marker == 0xDA {
                    break;
                }
            }
            // Not laid out as expected: the decoder judges it.
            Some(_) => return false,
            None => return true,
        }
    }
    let picture = data.get(at..).unwrap_or_default();
    !picture.windows(2).any(|w| w == [0xFF, 0xD9])
}

pub(crate) fn import(
    data: &[u8],
    format: SourceFormat,
    name: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedDocument> {
    let mut report = Report::default();
    let name = name.unwrap_or(tr("Image")).to_string();
    let at = crate::report::At { id: 1, path: &name };
    let max = options.max_pixels.min(options.max_total_pixels);
    let raster = decode(data, format, max, &mut report, Some(at))?;
    if format == SourceFormat::Jpeg && is_cut_off_jpeg(data) {
        report.dropped(
            "image.cut",
            Some(at),
            tr("The file is cut off: part of the picture is missing."),
        );
    }
    let (width, height) = (f64::from(raster.width), f64::from(raster.height));
    let layer = Layer {
        id: 1,
        name,
        visible: true,
        opacity: 1.0,
        blend_mode: BlendMode::Normal,
        locked: false,
        clipped: false,
        transform: Transform::IDENTITY,
        bounds: Some(Rect::new(0.0, 0.0, width, height)),
        mask: None,
        soft_mask: None,
        blur: 0.0,
        clip: None,
        preview: None,
        style: None,
        kind: LayerKind::Image(raster),
    };
    Ok(ImportedDocument {
        format,
        width,
        height,
        dpi: dpi(data, format),
        layers: vec![layer],
        composite: None,
        guides: Vec::new(),
        warnings: report.finish(),
    })
}

#[cfg(test)]
mod cut_tests {
    use super::*;

    #[test]
    fn a_jpeg_that_stops_early_is_told_apart() {
        let mut data = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_fn(64, 64, |x, y| image::Rgb([x as u8, y as u8, 7]))
            .write_to(&mut data, ImageFormat::Jpeg)
            .unwrap();
        let whole = data.into_inner();
        assert!(!is_cut_off_jpeg(&whole));
        // Phones add things after the end; that is still a whole picture.
        assert!(!is_cut_off_jpeg(&[&whole[..], b"extra"].concat()));
        for length in [3, 40, whole.len() / 2, whole.len() - 2] {
            assert!(is_cut_off_jpeg(&whole[..length]), "{length}");
        }
    }
}
