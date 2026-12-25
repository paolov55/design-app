//! Shared by the PDF and SVG writers.

use crate::error::ExportError;
use crate::raster::Raster;
use crate::scene::{ImageData, Node, Scene};
use tandem_i18n::{tr, trf};

/// How text goes into PDF and SVG.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TextMode {
    /// Text stays text: selectable and editable.
    #[default]
    Editable,
    /// Text becomes shapes: looks the same everywhere, can't be retyped.
    Outlines,
}

/// Reject scenes that would make a broken file.
pub(crate) fn check_scene(scene: &Scene) -> Result<(), ExportError> {
    if !(scene.width.is_finite()
        && scene.height.is_finite()
        && scene.width >= 1.0
        && scene.height >= 1.0)
    {
        return Err(ExportError::Invalid(tr("the artboard has no size").into()));
    }
    fn nodes_ok(nodes: &[Node], fonts: usize, depth: usize) -> Result<(), ExportError> {
        if depth > 128 {
            return Err(ExportError::Invalid(
                tr("groups are nested too deeply").into(),
            ));
        }
        for node in nodes {
            if node.transform.0.iter().any(|v| !v.is_finite()) || !node.opacity.is_finite() {
                return Err(ExportError::Invalid(trf!(
                    "layer \"{name}\" has an invalid position",
                    name = node.name
                )));
            }
            match &node.content {
                crate::scene::Content::Group(children) => nodes_ok(children, fonts, depth + 1)?,
                crate::scene::Content::Text(t)
                    if t.runs
                        .iter()
                        .any(|r| r.font >= fonts || r.size.is_nan() || r.size <= 0.0) =>
                {
                    return Err(ExportError::Invalid(trf!(
                        "text layer \"{name}\" refers to a missing font or has no size",
                        name = node.name
                    )));
                }
                _ => {}
            }
        }
        Ok(())
    }
    nodes_ok(&scene.nodes, scene.fonts.len(), 0)
}

/// A dash pattern that both file types accept, or none for a solid line.
pub(crate) fn dashes(dash: &[f32]) -> Option<&[f32]> {
    let usable = dash.iter().all(|d| d.is_finite() && *d >= 0.0) && dash.iter().sum::<f32>() > 0.0;
    usable.then_some(dash)
}

fn bad_image(e: impl std::fmt::Display) -> ExportError {
    ExportError::Invalid(trf!("unreadable image: {error}", error = e))
}

/// Decode an embedded image to RGBA.
pub(crate) fn decode(data: &ImageData) -> Result<Raster, ExportError> {
    match data {
        ImageData::Pixels(r) => Ok(r.as_ref().clone()),
        ImageData::Png(bytes) => {
            let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes.as_slice()));
            decoder.set_transformations(
                png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
            );
            let mut reader = decoder.read_info().map_err(bad_image)?;
            let size = reader
                .output_buffer_size()
                .ok_or_else(|| bad_image(tr("too large")))?;
            let (w, h) = (reader.info().width, reader.info().height);
            crate::raster::check_size(w, h)?;
            let mut buffer = vec![0; size];
            let frame = reader.next_frame(&mut buffer).map_err(bad_image)?;
            buffer.truncate(frame.buffer_size());
            let rgba = match frame.color_type {
                png::ColorType::Rgba => buffer,
                png::ColorType::GrayscaleAlpha => buffer
                    .chunks_exact(2)
                    .flat_map(|p| [p[0], p[0], p[0], p[1]])
                    .collect(),
                other => {
                    return Err(bad_image(trf!(
                        "unexpected color type {kind}",
                        kind = format!("{other:?}")
                    )));
                }
            };
            Raster::from_rgba8(w, h, rgba)
        }
        ImageData::Jpeg(bytes) => {
            let options = zune_jpeg::zune_core::options::DecoderOptions::default()
                .jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::RGBA);
            let mut decoder = zune_jpeg::JpegDecoder::new_with_options(
                std::io::Cursor::new(bytes.as_slice()),
                options,
            );
            let pixels = decoder.decode().map_err(bad_image)?;
            let (w, h) = decoder
                .dimensions()
                .ok_or_else(|| bad_image(tr("no size")))?;
            Raster::from_rgba8(w as u32, h as u32, pixels)
        }
    }
}
