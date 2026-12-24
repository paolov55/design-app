//! PNG, JPEG, GIF, WebP, TIFF and BMP.

use crate::ImportOptions;
use crate::error::{ImportError, Result};
use crate::report::Report;
use crate::types::*;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::io::Cursor;

fn image_format(format: SourceFormat) -> Option<ImageFormat> {
    Some(match format {
        SourceFormat::Png => ImageFormat::Png,
        SourceFormat::Jpeg => ImageFormat::Jpeg,
        SourceFormat::Gif => ImageFormat::Gif,
        SourceFormat::WebP => ImageFormat::WebP,
        SourceFormat::Tiff => ImageFormat::Tiff,
        SourceFormat::Bmp => ImageFormat::Bmp,
        SourceFormat::Svg | SourceFormat::Psd | SourceFormat::Pdf | SourceFormat::Ai => {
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
        return Err(ImportError::TooLarge(format!("{w} × {h} pixels")));
    }

    let original = decoder.original_color_type();
    if original.bits_per_pixel() / u16::from(original.channel_count().max(1)) > 8 {
        report.approximated(
            "image.bit-depth",
            at,
            "The image has more than 8 bits per channel; it was reduced to 8.",
        );
    }
    if matches!(original, image::ExtendedColorType::Cmyk8) {
        report.approximated(
            "image.cmyk",
            at,
            "CMYK colors were converted to RGB without a color profile.",
        );
    }
    if let Ok(Some(profile)) = decoder.icc_profile()
        && !is_srgb_profile(&profile)
    {
        report.approximated(
            "image.color-profile",
            at,
            "The embedded color profile was not applied, so colors may shift slightly.",
        );
    }
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).map_err(malformed)?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }

    if is_animated(data, format) {
        report.dropped(
            "image.animation",
            at,
            "Only the first frame of the animation was imported.",
        );
    }

    let rgba = img.into_rgba8();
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

pub(crate) fn is_srgb_profile(profile: &[u8]) -> bool {
    // The description tag of every common sRGB profile contains "sRGB",
    // either as ASCII or as UTF-16BE.
    let wide = b"\0s\0R\0G\0B";
    profile.windows(4).any(|w| w == b"sRGB") || profile.windows(wide.len()).any(|w| w == wide)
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

pub(crate) fn import(
    data: &[u8],
    format: SourceFormat,
    name: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedDocument> {
    let mut report = Report::default();
    let name = name.unwrap_or("Image").to_string();
    let at = crate::report::At { id: 1, path: &name };
    let max = options.max_pixels.min(options.max_total_pixels);
    let raster = decode(data, format, max, &mut report, Some(at))?;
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
        clip: None,
        preview: None,
        kind: LayerKind::Image(raster),
    };
    Ok(ImportedDocument {
        format,
        width,
        height,
        dpi: dpi(data, format),
        layers: vec![layer],
        composite: None,
        warnings: report.finish(),
    })
}
