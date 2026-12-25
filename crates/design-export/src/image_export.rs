//! PNG, JPG, WebP, TIFF, GIF and AVIF from finished pixels, with a file size
//! target.

use crate::color::{ColorProfile, Model, Target};
use crate::encode::{self, JpegOptions, JpegPixels, PngMeta, TiffPixels};
use crate::error::ExportError;
use crate::raster::Raster;
use crate::report::{Note, NoteKind, Notes};
use tandem_i18n::{tr, trf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ImageFormat {
    #[default]
    Png,
    Jpeg,
    WebP,
    Tiff,
    Gif,
    Avif,
}

impl ImageFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
            Self::Tiff => "tif",
            Self::Gif => "gif",
            Self::Avif => "avif",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct ImageSettings {
    pub format: ImageFormat,
    /// 1 to 100. JPG, AVIF and lossy WebP.
    pub quality: u8,
    /// WebP only: keep every pixel exactly.
    pub lossless: bool,
    pub color: ColorProfile,
    /// Color behind transparent areas in JPG.
    pub matte: [u8; 3],
    /// Keep the file at or under this many bytes.
    pub max_bytes: Option<u64>,
    /// Lowest quality the size target may go down to.
    pub min_quality: u8,
    /// PNG and GIF: allow fewer colors to meet the size target.
    pub allow_fewer_colors: bool,
    /// Allow smaller pixel dimensions to meet the size target.
    pub allow_downscale: bool,
    pub progressive_jpeg: bool,
    /// Print resolution written into PNG and JPG.
    pub dpi: Option<f32>,
}

impl Default for ImageSettings {
    fn default() -> Self {
        Self {
            format: ImageFormat::Png,
            quality: 90,
            lossless: false,
            color: ColorProfile::Srgb,
            matte: [255, 255, 255],
            max_bytes: None,
            min_quality: 40,
            allow_fewer_colors: true,
            allow_downscale: false,
            progressive_jpeg: false,
            dpi: None,
        }
    }
}

impl ImageSettings {
    pub fn png() -> Self {
        Self::default()
    }

    pub fn jpeg(quality: u8) -> Self {
        Self {
            format: ImageFormat::Jpeg,
            quality,
            ..Self::default()
        }
    }

    pub fn webp(quality: u8) -> Self {
        Self {
            format: ImageFormat::WebP,
            quality,
            ..Self::default()
        }
    }
}

#[derive(Debug)]
pub struct EncodedImage {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Quality actually used, for lossy files.
    pub quality: Option<u8>,
    /// Number of colors, when a PNG was reduced to fit the size target.
    pub reduced_colors: Option<u16>,
    /// False when a size target was set and could not be reached.
    pub met_target: bool,
    pub notes: Vec<Note>,
}

struct Attempt {
    bytes: Vec<u8>,
    quality: Option<u8>,
    reduced_colors: Option<u16>,
}

/// Encode finished sRGB pixels. Used by batch export and by size previews.
pub fn encode_image(
    raster: &Raster,
    settings: &ImageSettings,
) -> Result<EncodedImage, ExportError> {
    let mut notes = Notes::default();
    let mut target = settings.color.target()?;
    let cmyk_capable = matches!(settings.format, ImageFormat::Jpeg | ImageFormat::Tiff);
    if matches!(target.model, Model::Cmyk) && !cmyk_capable {
        return Err(ExportError::Invalid(trf!(
            "{format} can't store CMYK; use JPG, TIFF or PDF",
            format = settings.format.extension().to_uppercase()
        )));
    }

    // No color profile is written into GIF or AVIF, so their pixels stay sRGB.
    if matches!(settings.format, ImageFormat::Gif | ImageFormat::Avif)
        && !matches!(settings.color, ColorProfile::Srgb | ColorProfile::Untagged)
    {
        notes.changed(
            NoteKind::Color,
            None,
            trf!(
                "{format} was saved in sRGB instead of \"{profile}\"",
                format = settings.format.extension().to_uppercase(),
                profile = target.name
            ),
        );
        target = ColorProfile::Srgb.target()?;
    }
    if settings.format == ImageFormat::Gif
        && raster
            .data()
            .chunks_exact(4)
            .any(|p| (1..255).contains(&p[3]))
    {
        notes.lost(
            NoteKind::Transparency,
            None,
            tr("GIF has no partial transparency; soft edges and see-through areas became solid or empty"),
        );
    }

    let flattened;
    let mut source = raster;
    // CMYK has no place for transparency in the files written here.
    let flattens = settings.format == ImageFormat::Jpeg
        || (settings.format == ImageFormat::Tiff && matches!(target.model, Model::Cmyk));
    if flattens && raster.has_transparency() {
        let [r, g, b] = settings.matte;
        let color = format!("#{r:02X}{g:02X}{b:02X}");
        let message = if settings.format == ImageFormat::Jpeg {
            trf!(
                "JPG has no transparency; see-through areas were filled with {color}",
                color
            )
        } else {
            trf!(
                "CMYK TIFF is written without transparency; see-through areas were filled with {color}",
                color
            )
        };
        notes.lost(NoteKind::Transparency, None, message);
        flattened = raster.flattened(settings.matte);
        source = &flattened;
    }

    let mut current = source.clone();
    let mut attempt = fit(&current, settings, &target)?;
    let limit = settings.max_bytes.unwrap_or(u64::MAX);
    let too_big = |a: &Attempt| a.bytes.len() as u64 > limit;

    if too_big(&attempt) && settings.allow_downscale {
        let mut factor = 1.0f64;
        for _ in 0..8 {
            let ratio = limit as f64 / attempt.bytes.len() as f64;
            factor *= (ratio.sqrt() * 0.97).clamp(0.5, 0.95);
            let w = ((f64::from(source.width()) * factor).round() as u32).max(1);
            let h = ((f64::from(source.height()) * factor).round() as u32).max(1);
            current = source.resized(w, h)?;
            attempt = fit(&current, settings, &target)?;
            if !too_big(&attempt) || factor < 0.1 {
                break;
            }
        }
        if (current.width(), current.height()) != (source.width(), source.height()) {
            notes.changed(
                NoteKind::Resolution,
                None,
                trf!(
                    "made {width} x {height} px (from {from_width} x {from_height}) to meet the size limit",
                    width = current.width(),
                    height = current.height(),
                    from_width = source.width(),
                    from_height = source.height()
                ),
            );
        }
    }

    let met_target = !too_big(&attempt);
    if !met_target {
        notes.lost(
            NoteKind::SizeTarget,
            None,
            trf!(
                "the file is {size}, over the {limit} limit",
                size = human_size(attempt.bytes.len() as u64),
                limit = human_size(limit)
            ),
        );
    }
    if let Some(n) = attempt.reduced_colors {
        let why = if settings.format == ImageFormat::Gif && n == 256 {
            tr("GIF holds 256 colors; gradients and photos may look grainy").to_string()
        } else {
            trf!(
                "reduced to {n} colors to meet the size limit; gradients and photos may show bands",
                n
            )
        };
        notes.changed(NoteKind::Color, None, why);
    }
    if let Some(q) = attempt.quality
        && q < settings.quality
    {
        notes.info(
            NoteKind::SizeTarget,
            None,
            trf!(
                "quality lowered from {from} to {to} to meet the size limit",
                from = settings.quality,
                to = q
            ),
        );
    }
    let no_dpi = match settings.format {
        ImageFormat::WebP => Some("WebP"),
        ImageFormat::Gif => Some("GIF"),
        ImageFormat::Avif => Some("AVIF"),
        _ => None,
    };
    if let Some(name) = no_dpi
        && settings.dpi.is_some()
    {
        notes.lost(
            NoteKind::Dpi,
            None,
            trf!("{name} files don't carry a print resolution (DPI)", name),
        );
    }
    if cmyk_capable && matches!(target.model, Model::Cmyk) {
        notes.info(
            NoteKind::Color,
            None,
            trf!(
                "converted to CMYK with \"{profile}\"",
                profile = target.name
            ),
        );
    }

    Ok(EncodedImage {
        bytes: attempt.bytes,
        width: current.width(),
        height: current.height(),
        quality: attempt.quality,
        reduced_colors: attempt.reduced_colors,
        met_target,
        notes: notes.0,
    })
}

/// The best file at these pixel dimensions: the requested settings if they fit,
/// otherwise the least lossy variant that does, otherwise the smallest one.
fn fit(raster: &Raster, settings: &ImageSettings, target: &Target) -> Result<Attempt, ExportError> {
    let limit = settings.max_bytes.unwrap_or(u64::MAX);
    let fits = |bytes: &[u8]| bytes.len() as u64 <= limit;
    let quality = settings.quality.clamp(1, 100);
    let icc = target.icc.as_deref();

    match settings.format {
        ImageFormat::Png => {
            let converted = target.convert_rgba(raster.clone())?;
            let meta = PngMeta {
                icc,
                srgb_chunk: settings.color == ColorProfile::Srgb,
                dpi: settings.dpi,
            };
            let mut bytes = encode::png_truecolor(&converted, &meta)?;
            // Flat designs often fit a palette with no loss at all.
            if let Some(indexed) = encode::exact_palette(&converted) {
                let small =
                    encode::png_indexed(converted.width(), converted.height(), &indexed, &meta)?;
                if small.len() < bytes.len() {
                    bytes = small;
                }
            }
            let mut best = Attempt {
                bytes,
                quality: None,
                reduced_colors: None,
            };
            if !fits(&best.bytes) && settings.allow_fewer_colors {
                for colors in [256, 128, 64] {
                    let indexed = encode::quantized(&converted, colors);
                    let bytes = encode::png_indexed(
                        converted.width(),
                        converted.height(),
                        &indexed,
                        &meta,
                    )?;
                    if bytes.len() < best.bytes.len() {
                        best = Attempt {
                            bytes,
                            quality: None,
                            reduced_colors: Some(colors as u16),
                        };
                    }
                    if fits(&best.bytes) {
                        break;
                    }
                }
            }
            Ok(best)
        }
        ImageFormat::Jpeg => {
            let (pixels, cmyk) = match target.model {
                Model::Cmyk => (target.cmyk_converter()?.convert(&raster.rgb())?, true),
                Model::Rgb => (target.convert_rgba(raster.clone())?.rgb(), false),
            };
            search_quality(quality, settings.min_quality, fits, |q| {
                let data = if cmyk {
                    JpegPixels::Cmyk(&pixels)
                } else {
                    JpegPixels::Rgb(&pixels)
                };
                encode::jpeg(
                    raster.width(),
                    raster.height(),
                    data,
                    &JpegOptions {
                        quality: q,
                        full_chroma: cmyk || q >= 90,
                        progressive: settings.progressive_jpeg,
                        icc,
                        dpi: settings.dpi,
                    },
                )
            })
        }
        ImageFormat::Tiff => {
            let dpi = settings.dpi.unwrap_or(300.0);
            let (width, height) = (raster.width(), raster.height());
            let bytes = match target.model {
                Model::Cmyk => {
                    let ink = target.cmyk_converter()?.convert(&raster.rgb())?;
                    encode::tiff(width, height, TiffPixels::Cmyk(&ink), icc, dpi)?
                }
                Model::Rgb => {
                    let converted = target.convert_rgba(raster.clone())?;
                    if converted.has_transparency() {
                        let pixels = TiffPixels::Rgba(converted.data());
                        encode::tiff(width, height, pixels, icc, dpi)?
                    } else {
                        let rgb = converted.rgb();
                        encode::tiff(width, height, TiffPixels::Rgb(&rgb), icc, dpi)?
                    }
                }
            };
            Ok(Attempt {
                bytes,
                quality: None,
                reduced_colors: None,
            })
        }
        ImageFormat::Gif => {
            let attempt = |colors| {
                let (bytes, reduced_colors) = encode::gif(raster, colors)?;
                Ok::<_, ExportError>(Attempt {
                    bytes,
                    quality: None,
                    reduced_colors,
                })
            };
            let mut best = attempt(256)?;
            if !fits(&best.bytes) && settings.allow_fewer_colors {
                for colors in [128, 64] {
                    let next = attempt(colors)?;
                    if next.bytes.len() < best.bytes.len() {
                        best = next;
                    }
                    if fits(&best.bytes) {
                        break;
                    }
                }
            }
            Ok(best)
        }
        ImageFormat::Avif => search_quality(quality, settings.min_quality, fits, |q| {
            encode::avif(raster, q)
        }),
        ImageFormat::WebP => {
            let converted = target.convert_rgba(raster.clone())?;
            if settings.lossless {
                let bytes = encode::webp(&converted, quality, true, icc)?;
                if fits(&bytes) {
                    return Ok(Attempt {
                        bytes,
                        quality: None,
                        reduced_colors: None,
                    });
                }
                // Lossless can't be made smaller; a size limit means going lossy.
                let lossy = search_quality(quality, settings.min_quality, fits, |q| {
                    encode::webp(&converted, q, false, icc)
                })?;
                return Ok(if lossy.bytes.len() < bytes.len() {
                    lossy
                } else {
                    Attempt {
                        bytes,
                        quality: None,
                        reduced_colors: None,
                    }
                });
            }
            search_quality(quality, settings.min_quality, fits, |q| {
                encode::webp(&converted, q, false, icc)
            })
        }
    }
}

/// Highest quality in `min..=wanted` whose file fits, or the file at `min`.
fn search_quality(
    wanted: u8,
    min: u8,
    fits: impl Fn(&[u8]) -> bool,
    encode: impl Fn(u8) -> Result<Vec<u8>, ExportError>,
) -> Result<Attempt, ExportError> {
    let made = |bytes, q| Attempt {
        bytes,
        quality: Some(q),
        reduced_colors: None,
    };
    let first = encode(wanted)?;
    let min = min.clamp(1, wanted);
    if fits(&first) || min == wanted {
        return Ok(made(first, wanted));
    }
    let smallest = encode(min)?;
    if !fits(&smallest) {
        return Ok(made(smallest, min));
    }
    let mut best = (smallest, min);
    let (mut low, mut high) = (min + 1, wanted - 1);
    while low <= high {
        let mid = low + (high - low) / 2;
        let bytes = encode(mid)?;
        if fits(&bytes) {
            best = (bytes, mid);
            low = mid + 1;
        } else {
            high = mid - 1;
        }
    }
    Ok(made(best.0, best.1))
}

/// A file size in words, such as "412 KB".
pub fn human_size(bytes: u64) -> String {
    match bytes {
        0..=999 => format!("{bytes} B"),
        1000..=999_999 => format!("{:.0} KB", bytes as f64 / 1000.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_000_000.0),
    }
}
