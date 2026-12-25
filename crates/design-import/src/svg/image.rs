//! `<image>` elements and image pattern fills.

use super::{Ctx, Importer, href};
use crate::error::{ImportError, Result};
use crate::report::At;
use crate::types::*;
use base64::Engine as _;
use std::path::{Component, Path};
use tandem_i18n::{fill, noop, tr, trf};

impl<'a> Importer<'a> {
    /// Decodes the pixels an `<image>` refers to. `Ok(None)` means it could
    /// not be loaded, and a warning says why.
    pub(super) fn load_image(
        &mut self,
        node: roxmltree::Node<'a, 'a>,
        at: At<'_>,
    ) -> Result<Option<Raster>> {
        let Some(link) = href(node) else {
            return Ok(None);
        };
        let link = link.trim();
        let bytes = if let Some(data) = link.strip_prefix("data:") {
            match decode_data_uri(data) {
                Some(bytes) => bytes,
                None => {
                    self.report.dropped(
                        "svg.image-data",
                        Some(at),
                        tr("The embedded image data is damaged."),
                    );
                    return Ok(None);
                }
            }
        } else {
            match self.read_linked(link) {
                Ok(bytes) => bytes,
                Err(why) => {
                    let shown: String = link.chars().take(200).collect();
                    self.report.dropped(
                        "svg.linked-image",
                        Some(at),
                        fill(tr(why), &[("name", shown)]),
                    );
                    return Ok(None);
                }
            }
        };
        let format = match crate::detect_format(&bytes) {
            Some(SourceFormat::Svg) => {
                self.report.dropped(
                    "svg.nested-svg",
                    Some(at),
                    tr("An SVG placed inside the SVG was not imported."),
                );
                return Ok(None);
            }
            Some(SourceFormat::Psd | SourceFormat::Pptx) | None => {
                self.report.dropped(
                    "svg.image-format",
                    Some(at),
                    tr("The image is in a format that is not supported."),
                );
                return Ok(None);
            }
            Some(format) => format,
        };
        let budget = self.options.max_total_pixels.saturating_sub(self.pixels);
        if budget == 0 {
            return Err(ImportError::TooLarge(
                tr("too many image pixels in one file").into(),
            ));
        }
        let max = self.options.max_pixels.min(budget);
        match crate::raster::decode(&bytes, format, max, &mut self.report, Some(at)) {
            Ok(raster) => {
                self.pixels += u64::from(raster.width) * u64::from(raster.height);
                Ok(Some(raster))
            }
            Err(e @ ImportError::TooLarge(_)) => Err(e),
            Err(e) => {
                self.report.dropped(
                    "svg.image-data",
                    Some(at),
                    trf!("An image could not be read: {error}.", error = e),
                );
                Ok(None)
            }
        }
    }

    /// Reads a file next to the SVG. Anything outside that folder is refused,
    /// so an SVG cannot make the app read arbitrary files. The error is the
    /// whole warning, with `{name}` for the link, to be translated.
    fn read_linked(&self, link: &str) -> std::result::Result<Vec<u8>, &'static str> {
        let dir = self.options.linked_files_dir.as_deref().ok_or(noop(
            "The linked image \"{name}\" was not imported: linked files are not available.",
        ))?;
        if link.contains("://") {
            return Err(noop(
                "The linked image \"{name}\" was not imported: web and absolute links are not followed.",
            ));
        }
        let decoded = percent_decode(link);
        let relative = Path::new(&decoded);
        if !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(noop(
                "The linked image \"{name}\" was not imported: it is outside the file's folder.",
            ));
        }
        let dir = dir.canonicalize().map_err(|_| {
            noop("The linked image \"{name}\" was not imported: the folder is not readable.")
        })?;
        let full = dir.join(relative).canonicalize().map_err(|_| {
            noop("The linked image \"{name}\" was not imported: the file was not found.")
        })?;
        if !full.starts_with(&dir) {
            return Err(noop(
                "The linked image \"{name}\" was not imported: it is outside the file's folder.",
            ));
        }
        let meta = full.metadata().map_err(|_| {
            noop("The linked image \"{name}\" was not imported: the file is not readable.")
        })?;
        if !meta.is_file() || meta.len() > self.options.max_file_bytes {
            return Err(noop(
                "The linked image \"{name}\" was not imported: it is not a readable image file.",
            ));
        }
        std::fs::read(full).map_err(|_| {
            noop("The linked image \"{name}\" was not imported: the file is not readable.")
        })
    }

    /// An `<image>` element as a layer.
    pub(super) fn image_layer(
        &mut self,
        node: roxmltree::Node<'a, 'a>,
        ctx: &Ctx,
        mut layer: Layer,
        at_path: &str,
    ) -> Result<Option<Layer>> {
        let at = At {
            id: layer.id,
            path: at_path,
        };
        let Some(raster) = self.load_image(node, at)? else {
            return Ok(None);
        };
        let (pw, ph) = (f64::from(raster.width), f64::from(raster.height));
        let x = self
            .attr_len(node, "x", super::units::Axis::X, ctx)
            .unwrap_or(0.0);
        let y = self
            .attr_len(node, "y", super::units::Axis::Y, ctx)
            .unwrap_or(0.0);
        let w = self.attr_len(node, "width", super::units::Axis::X, ctx);
        let h = self.attr_len(node, "height", super::units::Axis::Y, ctx);
        let (w, h) = match (w, h) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * ph / pw),
            (None, Some(h)) => (h * pw / ph, h),
            (None, None) => (pw, ph),
        };
        if w <= 0.0 || h <= 0.0 || pw <= 0.0 || ph <= 0.0 {
            return Ok(None);
        }
        let aspect = node.attribute("preserveAspectRatio");
        let place =
            super::viewbox_transform(Rect::new(0.0, 0.0, pw, ph), aspect, Rect::new(x, y, w, h));
        layer.transform = ctx.transform.then_inner(&place);
        let full = Rect::new(0.0, 0.0, pw, ph).transformed(&layer.transform);
        layer.bounds = Some(full);
        // "slice" covers the box and cuts off what sticks out.
        if aspect.is_some_and(|a| a.trim().ends_with("slice")) {
            let rect = Rect::new(x, y, w, h);
            layer.clip = Some(Clip {
                shapes: vec![ClipShape {
                    geometry: Geometry::Rect {
                        rect,
                        rx: 0.0,
                        ry: 0.0,
                    },
                    transform: ctx.transform,
                    fill_rule: FillRule::NonZero,
                }],
            });
            layer.bounds = Some(rect.transformed(&ctx.transform));
        }
        layer.kind = LayerKind::Image(raster);
        Ok(Some(layer))
    }
}

fn decode_data_uri(data: &str) -> Option<Vec<u8>> {
    let (meta, payload) = data.split_once(',')?;
    if meta.ends_with(";base64") {
        // Editors wrap long base64 text over many lines.
        let clean: Vec<u8> = payload
            .bytes()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        let engine = base64::engine::GeneralPurpose::new(
            &base64::alphabet::STANDARD,
            base64::engine::GeneralPurposeConfig::new()
                .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent)
                .with_decode_allow_trailing_bits(true),
        );
        engine.decode(clean).ok()
    } else {
        Some(percent_decode(payload).into_bytes())
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(hex) = b
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
            && let Ok(v) = u8::from_str_radix(hex, 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
