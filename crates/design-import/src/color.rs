//! Converts colors to sRGB, the only space the rest of the crate speaks, using
//! the ICC profile a file carries.

use moxcms::{
    ColorProfile, DataColorSpace, Layout, RenderingIntent, Transform8BitExecutor, TransformOptions,
};
use std::sync::Arc;

use crate::types::*;

/// Pixels converted at a time.
const CHUNK: usize = 4096;

pub(crate) struct Profile {
    space: DataColorSpace,
    to_srgb: Arc<Transform8BitExecutor>,
}

/// The description tag of every common sRGB profile contains "sRGB", either
/// as ASCII or as UTF-16BE.
pub(crate) fn is_srgb(icc: &[u8]) -> bool {
    let wide = b"\0s\0R\0G\0B";
    icc.windows(4).any(|w| w == b"sRGB") || icc.windows(wide.len()).any(|w| w == wide)
}

impl Profile {
    /// `None` for a profile that cannot be applied.
    pub fn parse(icc: &[u8]) -> Option<Profile> {
        let source = ColorProfile::new_from_slice(icc).ok()?;
        let space = source.color_space;
        let (from, to) = match space {
            DataColorSpace::Rgb => (Layout::Rgb, Layout::Rgb),
            DataColorSpace::Gray => (Layout::Gray, Layout::Rgb),
            // Four inks, as the four channels of this layout.
            DataColorSpace::Cmyk => (Layout::Rgba, Layout::Rgb),
            _ => return None,
        };
        let options = TransformOptions {
            rendering_intent: RenderingIntent::RelativeColorimetric,
            ..TransformOptions::default()
        };
        let to_srgb = source
            .create_transform_8bit(from, &ColorProfile::new_srgb(), to, options)
            .ok()?;
        Some(Profile { space, to_srgb })
    }

    pub fn space(&self) -> DataColorSpace {
        self.space
    }

    fn channels(&self) -> usize {
        match self.space {
            DataColorSpace::Gray => 1,
            DataColorSpace::Cmyk => 4,
            _ => 3,
        }
    }

    /// Converts packed samples of the profile's space to packed RGB.
    fn convert(&self, src: &[u8], rgb: &mut [u8]) {
        // The sizes always match, so this cannot fail.
        let _ = self.to_srgb.transform(src, rgb);
    }

    /// Converts the color of RGBA pixels in place. A gray profile reads the
    /// first channel. Not for CMYK.
    pub fn apply(&self, rgba: &mut [u8]) {
        let n = self.channels();
        if n == 4 {
            return;
        }
        let mut src = vec![0; CHUNK * n];
        let mut rgb = vec![0; CHUNK * 3];
        for chunk in rgba.chunks_mut(CHUNK * 4) {
            let pixels = chunk.len() / 4;
            for (s, p) in src.chunks_exact_mut(n).zip(chunk.chunks_exact(4)) {
                s.copy_from_slice(&p[..n]);
            }
            self.convert(&src[..pixels * n], &mut rgb[..pixels * 3]);
            for (p, c) in chunk.chunks_exact_mut(4).zip(rgb.chunks_exact(3)) {
                p[..3].copy_from_slice(c);
            }
        }
    }

    /// Writes CMYK ink amounts (0 none, 255 full) into RGBA pixels, keeping
    /// their alpha. Only for CMYK profiles.
    pub fn inks(&self, ink: &[u8], rgba: &mut [u8]) {
        let mut rgb = vec![0; CHUNK * 3];
        for (ink, out) in ink.chunks(CHUNK * 4).zip(rgba.chunks_mut(CHUNK * 4)) {
            let pixels = (ink.len() / 4).min(out.len() / 4);
            self.convert(&ink[..pixels * 4], &mut rgb[..pixels * 3]);
            for (p, c) in out.chunks_exact_mut(4).zip(rgb.chunks_exact(3)) {
                p[..3].copy_from_slice(c);
            }
        }
    }

    /// One CMYK color, with inks from 0 to 1. Only for CMYK profiles.
    pub fn ink(&self, cmyk: [f32; 4]) -> [u8; 3] {
        let ink = cmyk.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        let mut rgb = [0; 3];
        self.convert(&ink, &mut rgb);
        rgb
    }

    fn color(&self, color: &mut Color) {
        let mut rgba = [color.r, color.g, color.b, color.a];
        self.apply(&mut rgba);
        [color.r, color.g, color.b] = [rgba[0], rgba[1], rgba[2]];
    }

    /// Converts every color and pixel of an imported document whose numbers
    /// are all in this profile's space.
    pub fn apply_to(&self, layers: &mut [Layer], composite: Option<&mut Raster>) {
        if let Some(raster) = composite {
            self.apply(&mut raster.rgba);
        }
        for layer in layers {
            if let Some(preview) = &mut layer.preview {
                self.apply(&mut preview.image.rgba);
            }
            for effect in layer.style.iter_mut().flat_map(|s| &mut s.effects) {
                self.effect(effect);
            }
            match &mut layer.kind {
                // Only read from RGB files, and its numbers are settings.
                LayerKind::Adjustment(_) => {}
                LayerKind::Image(raster) => self.apply(&mut raster.rgba),
                LayerKind::Group(group) => {
                    if let Some(color) = group.artboard.as_mut().and_then(|a| a.background.as_mut())
                    {
                        self.color(color);
                    }
                    self.apply_to(&mut group.children, None);
                }
                LayerKind::Shape(shape) => {
                    if let Some(fill) = &mut shape.fill {
                        self.paint(fill);
                    }
                    if let Some(stroke) = &mut shape.stroke {
                        self.paint(&mut stroke.paint);
                    }
                }
                LayerKind::Text(text) => {
                    for run in &mut text.runs {
                        if let Some(color) = &mut run.style.color {
                            self.color(color);
                        }
                        if let Some(stroke) = &mut run.style.stroke {
                            self.color(&mut stroke.color);
                        }
                    }
                }
            }
        }
    }

    fn effect(&self, effect: &mut Effect) {
        match effect {
            Effect::DropShadow(s) | Effect::InnerShadow(s) => self.color(&mut s.color),
            Effect::OuterGlow(g) | Effect::InnerGlow(g) => self.color(&mut g.color),
            Effect::Stroke(s) => self.color(&mut s.color),
            Effect::ColorOverlay(o) => self.color(&mut o.color),
            Effect::GradientOverlay(g) => {
                for stop in &mut g.stops {
                    self.color(&mut stop.color);
                }
            }
            Effect::Bevel(b) => {
                self.color(&mut b.highlight);
                self.color(&mut b.shadow);
            }
        }
    }

    fn paint(&self, paint: &mut Paint) {
        match paint {
            Paint::Solid(color) => self.color(color),
            Paint::LinearGradient { stops, .. } | Paint::RadialGradient { stops, .. } => {
                for stop in stops {
                    self.color(&mut stop.color);
                }
            }
            // Only SVG files have them, and those carry no profile.
            Paint::Pattern { .. } => {}
        }
    }
}
