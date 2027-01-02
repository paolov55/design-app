//! Converts a picture that carries an ICC profile, such as a phone's Display P3
//! or a camera's Adobe RGB, to sRGB, the space everything is drawn in.

use std::sync::Arc;

use moxcms::{
    ColorProfile, DataColorSpace, Layout, RenderingIntent, Transform8BitExecutor, TransformOptions,
};

/// Pixels converted at a time.
const CHUNK: usize = 4096;

pub(crate) struct ToSrgb {
    channels: usize,
    transform: Arc<Transform8BitExecutor>,
}

impl ToSrgb {
    /// `None` for a profile that says sRGB, cannot be applied, or is not of the
    /// kind of pixels the picture has (`gray` or colour).
    pub fn from_icc(icc: &[u8], gray: bool) -> Option<ToSrgb> {
        // The description of every common sRGB profile says so, as ASCII or
        // as UTF-16.
        let wide = b"\0s\0R\0G\0B";
        if icc.windows(4).any(|w| w == b"sRGB") || icc.windows(wide.len()).any(|w| w == wide) {
            return None;
        }
        let source = ColorProfile::new_from_slice(icc).ok()?;
        let (layout, channels) = match source.color_space {
            DataColorSpace::Rgb if !gray => (Layout::Rgb, 3),
            DataColorSpace::Gray if gray => (Layout::Gray, 1),
            _ => return None,
        };
        let options = TransformOptions {
            rendering_intent: RenderingIntent::RelativeColorimetric,
            ..TransformOptions::default()
        };
        let transform = source
            .create_transform_8bit(layout, &ColorProfile::new_srgb(), Layout::Rgb, options)
            .ok()?;
        Some(ToSrgb {
            channels,
            transform,
        })
    }

    /// Converts the colour of straight-alpha RGBA pixels in place.
    pub fn apply(&self, rgba: &mut [u8]) {
        let n = self.channels;
        let mut from = vec![0; CHUNK * n];
        let mut to = vec![0; CHUNK * 3];
        for chunk in rgba.chunks_mut(CHUNK * 4) {
            let pixels = chunk.len() / 4;
            for (f, p) in from.chunks_exact_mut(n).zip(chunk.chunks_exact(4)) {
                f.copy_from_slice(&p[..n]);
            }
            // The sizes always match, so this cannot fail.
            let _ = self
                .transform
                .transform(&from[..pixels * n], &mut to[..pixels * 3]);
            for (p, t) in chunk.chunks_exact_mut(4).zip(to.chunks_exact(3)) {
                p[..3].copy_from_slice(t);
            }
        }
    }
}

/// The conversion for a picture about to be read, if its file asks for one.
pub(crate) fn of(decoder: &mut impl image::ImageDecoder) -> Option<ToSrgb> {
    use image::ColorType::{L8, L16, La8, La16};
    // CMYK is turned into RGB by the decoder, so its profile no longer applies.
    let gray = matches!(decoder.color_type(), L8 | La8 | L16 | La16);
    let icc = decoder.icc_profile().ok().flatten()?;
    ToSrgb::from_icc(&icc, gray)
}

#[cfg(test)]
mod tests {
    use crate::asset::Asset;

    /// A green square saved with the profile phone cameras use.
    fn wide_gamut() -> Vec<u8> {
        let icc = moxcms::ColorProfile::new_display_p3().encode().unwrap();
        let picture = image::RgbImage::from_pixel(8, 8, image::Rgb([100, 200, 100]));
        let mut out = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut out);
        image::ImageEncoder::set_icc_profile(&mut encoder, icc).unwrap();
        picture.write_with_encoder(encoder).unwrap();
        out
    }

    #[test]
    fn a_picture_with_a_colour_profile_is_converted_and_not_embedded_as_it_is() {
        let asset = Asset::decode("phone.png", wide_gamut()).unwrap();
        let p = asset.full().pixel(3, 3).unwrap();
        // The same green takes less red and blue to say in sRGB.
        assert!(p.red() < 75 && p.green() > 198 && p.blue() < 95, "{p:?}");
        assert!(!asset.original_is_faithful());
    }
}
