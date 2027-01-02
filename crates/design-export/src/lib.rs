//! Save every format of a design at once.
mod batch;
mod color;
mod encode;
mod error;
mod image_export;
mod metadata;
pub mod naming;
pub mod pdf;
pub mod pptx;
pub mod psd;
mod psd_adjustment;
mod psd_effects;
mod psd_shape;
mod psd_text;
mod raster;
mod report;
pub mod scene;
pub mod svg;
mod text;
mod vector;

pub use batch::{
    Artboard, Control, ExportReport, ExportRequest, FileResult, OnExisting, Outcome, Output,
    OutputSpec, PixelSource, PlannedFile, Progress, RenderSize, Scale, Slide, export, plan,
    plan_for, slide_count,
};
pub use color::ColorProfile;
pub use error::ExportError;
pub use image_export::{EncodedImage, ImageFormat, ImageSettings, encode_image, human_size};
pub use metadata::without_metadata;
pub use pdf::{Pdf, PdfSettings, to_pdf};
pub use pptx::{Pptx, to_pptx};
pub use psd::{LayeredImage, Psd, PsdBlend, PsdFolder, PsdLayer, PsdMask, PsdSettings, to_psd};
pub use psd_adjustment::psd_can_adjust;
pub use psd_effects::psd_can_style;
pub use psd_shape::{PsdLine, PsdLineAlign, PsdShape, PsdSubpath};
pub use psd_text::{PsdAlign, PsdSpan, PsdText};
pub use raster::{MAX_PIXELS, MAX_SIDE, Raster};
pub use raster_tools::{Adjustment, Effect as LayerEffect};
pub use report::{Note, NoteKind, Severity};
pub use svg::{Svg, SvgSettings, to_svg};
pub use vector::TextMode;
