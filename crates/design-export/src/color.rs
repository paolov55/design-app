//! Color profiles. Designs are assumed to be sRGB.

use moxcms::{ColorProfile as Icc, DataColorSpace, Layout, RenderingIntent, TransformOptions};
use tandem_i18n::{tr, trf};

use crate::error::ExportError;
use crate::raster::Raster;

/// Color profile of the written image.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ColorProfile {
    /// sRGB, tagged. Right for screens and social networks.
    #[default]
    Srgb,
    /// sRGB values with no profile in the file.
    Untagged,
    DisplayP3,
    AdobeRgb,
    /// An ICC profile supplied by the user, RGB or CMYK (CMYK: JPG and PDF only).
    Custom {
        name: String,
        icc: Vec<u8>,
    },
}

pub(crate) enum Model {
    Rgb,
    Cmyk,
}

/// A profile ready to convert with.
pub(crate) struct Target {
    pub model: Model,
    /// Bytes to embed; `None` for untagged output.
    pub icc: Option<Vec<u8>>,
    pub name: String,
    /// `None` when the pixels stay as they are.
    profile: Option<Icc>,
}

fn icc_error(e: impl std::fmt::Display) -> ExportError {
    ExportError::Invalid(trf!("color profile: {error}", error = e))
}

pub(crate) fn srgb_icc() -> Result<Vec<u8>, ExportError> {
    Icc::new_srgb().encode().map_err(icc_error)
}

impl ColorProfile {
    pub(crate) fn target(&self) -> Result<Target, ExportError> {
        let rgb = |profile: Icc, name: &str| -> Result<Target, ExportError> {
            Ok(Target {
                model: Model::Rgb,
                icc: Some(profile.encode().map_err(icc_error)?),
                name: name.into(),
                profile: Some(profile),
            })
        };
        match self {
            Self::Srgb => Ok(Target {
                model: Model::Rgb,
                icc: Some(srgb_icc()?),
                name: "sRGB".into(),
                profile: None,
            }),
            Self::Untagged => Ok(Target {
                model: Model::Rgb,
                icc: None,
                name: "untagged".into(),
                profile: None,
            }),
            Self::DisplayP3 => rgb(Icc::new_display_p3(), "Display P3"),
            Self::AdobeRgb => rgb(Icc::new_adobe_rgb(), "Adobe RGB (1998)"),
            Self::Custom { name, icc } => {
                let profile = Icc::new_from_slice(icc).map_err(icc_error)?;
                let model = match profile.color_space {
                    DataColorSpace::Rgb => Model::Rgb,
                    DataColorSpace::Cmyk => Model::Cmyk,
                    other => {
                        return Err(ExportError::Invalid(trf!(
                            "color profile \"{name}\" is {space}; only RGB and CMYK profiles are supported",
                            name,
                            space = format!("{other:?}")
                        )));
                    }
                };
                Ok(Target {
                    model,
                    icc: Some(icc.clone()),
                    name: name.clone(),
                    profile: Some(profile),
                })
            }
        }
    }
}

impl Target {
    fn options() -> TransformOptions {
        TransformOptions {
            rendering_intent: RenderingIntent::RelativeColorimetric,
            ..Default::default()
        }
    }

    /// RGBA in sRGB to RGBA in an RGB target. Alpha is untouched.
    pub fn convert_rgba(&self, raster: Raster) -> Result<Raster, ExportError> {
        let (Some(profile), Model::Rgb) = (&self.profile, &self.model) else {
            return Ok(raster);
        };
        let transform = Icc::new_srgb()
            .create_transform_8bit(Layout::Rgba, profile, Layout::Rgba, Self::options())
            .map_err(icc_error)?;
        let mut out = vec![0u8; raster.data().len()];
        transform
            .transform(raster.data(), &mut out)
            .map_err(icc_error)?;
        for (o, i) in out.chunks_exact_mut(4).zip(raster.data().chunks_exact(4)) {
            o[3] = i[3];
        }
        Raster::from_rgba8(raster.width(), raster.height(), out)
    }

    /// A converter from sRGB to CMYK ink amounts (0 = no ink).
    pub fn cmyk_converter(&self) -> Result<CmykConverter, ExportError> {
        let (Some(profile), Model::Cmyk) = (&self.profile, &self.model) else {
            return Err(ExportError::Invalid(tr("a CMYK profile is needed").into()));
        };
        // moxcms uses the RGBA layout for four-channel CMYK data.
        let transform = Icc::new_srgb()
            .create_transform_8bit(Layout::Rgb, profile, Layout::Rgba, Self::options())
            .map_err(icc_error)?;
        Ok(CmykConverter(transform))
    }
}

pub(crate) struct CmykConverter(std::sync::Arc<moxcms::Transform8BitExecutor>);

impl CmykConverter {
    /// Opaque sRGB triples to CMYK quadruples.
    pub fn convert(&self, rgb: &[u8]) -> Result<Vec<u8>, ExportError> {
        let mut out = vec![0u8; rgb.len() / 3 * 4];
        self.0.transform(rgb, &mut out).map_err(icc_error)?;
        Ok(out)
    }
}
