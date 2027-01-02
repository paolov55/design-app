//! Reads design files made in other software into plain, UI-independent types.
//!
//! ```no_run
//! let doc = design_import::import_path("card.psd", &Default::default())?;
//! for w in &doc.warnings {
//!     eprintln!("{:?}: {}", w.severity, w.message);
//! }
//! # Ok::<(), design_import::ImportError>(())
//! ```
//!
//! Supported: SVG (and `.svgz`), PSD and PSB, PowerPoint (`.pptx`), PNG, JPEG, GIF, WebP, TIFF, BMP.
//! Nothing is dropped silently: whatever cannot be carried over exactly is
//! listed in [`ImportedDocument::warnings`].

mod bidi;
mod color;
mod error;
mod fonts;
mod palette;
mod pdf;
mod pptx;
mod psd;
mod raster;
mod report;
mod svg;
mod types;

use std::path::{Path, PathBuf};
use tandem_i18n::{tr, trf};

pub use error::{ImportError, Result};
pub use palette::{PALETTE_EXTENSIONS, PaletteColor, read_palette};
pub use raster::is_cut_off_jpeg;
pub use raster_tools::Adjustment;
pub use types::*;

/// Limits and settings. The defaults suit files from real design work while
/// keeping a hostile file from exhausting memory.
#[derive(Debug, Clone)]
pub struct ImportOptions {
    /// Largest file that is read, in bytes (also after decompression).
    pub max_file_bytes: u64,
    /// Largest canvas or single image, in pixels.
    pub max_pixels: u64,
    /// Largest total of decoded pixels kept for one document.
    pub max_total_pixels: u64,
    /// Largest number of layers.
    pub max_layers: usize,
    /// Folder from which an SVG may load linked images. Only files inside it
    /// are read. [`import_path`] uses the SVG's own folder when this is `None`;
    /// [`import_bytes`] then loads no linked files at all.
    pub linked_files_dir: Option<PathBuf>,
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions {
            max_file_bytes: 1 << 30,
            max_pixels: 120_000_000,
            max_total_pixels: 500_000_000,
            max_layers: 20_000,
            linked_files_dir: None,
        }
    }
}

/// File extensions worth offering in an "open" or "import" dialog.
pub const EXTENSIONS: &[&str] = &[
    "svg", "svgz", "psd", "psb", "pdf", "ai", "png", "jpg", "jpeg", "gif", "webp", "tif", "tiff",
    "bmp", "pptx",
];

/// Recognises the format from the file's contents.
pub fn detect_format(data: &[u8]) -> Option<SourceFormat> {
    match data {
        [b'8', b'B', b'P', b'S', ..] => Some(SourceFormat::Psd),
        [b'%', b'P', b'D', b'F', b'-', ..] => Some(SourceFormat::Pdf),
        [0x89, b'P', b'N', b'G', ..] => Some(SourceFormat::Png),
        [0xFF, 0xD8, 0xFF, ..] => Some(SourceFormat::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(SourceFormat::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(SourceFormat::WebP),
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => Some(SourceFormat::Tiff),
        [b'B', b'M', ..] => Some(SourceFormat::Bmp),
        [b'P', b'K', 3, 4, ..] => pptx::looks_like_pptx(data).then_some(SourceFormat::Pptx),
        // gzip: the only compressed format accepted is SVGZ.
        [0x1F, 0x8B, ..] => Some(SourceFormat::Svg),
        _ => svg::looks_like_svg(data).then_some(SourceFormat::Svg),
    }
}

/// Imports a file from disk.
pub fn import_path(path: impl AsRef<Path>, options: &ImportOptions) -> Result<ImportedDocument> {
    let path = path.as_ref();
    let size = std::fs::metadata(path)?.len();
    if size > options.max_file_bytes {
        return Err(ImportError::TooLarge(trf!("{size} bytes", size)));
    }
    let data = std::fs::read(path)?;
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    let mut options = options.clone();
    if options.linked_files_dir.is_none() {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        options.linked_files_dir = Some(parent.unwrap_or(Path::new(".")).to_path_buf());
    }
    import_bytes(&data, name.as_deref(), &options)
}

/// Imports a file already in memory. `name` is used to name the layer of a
/// single-image file.
pub fn import_bytes(
    data: &[u8],
    name: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedDocument> {
    if data.len() as u64 > options.max_file_bytes {
        return Err(ImportError::TooLarge(trf!(
            "{size} bytes",
            size = data.len()
        )));
    }
    if data.starts_with(b"%!PS") {
        return Err(ImportError::Unsupported(
            tr(
                "this is a PostScript file, such as EPS or a very old Illustrator file. Save it \
                 as a current Illustrator file or as PDF and open that",
            )
            .into(),
        ));
    }
    let unknown = || {
        // A PowerPoint file is only known by what it holds, which a cut off one
        // no longer shows.
        let zip = data.starts_with(b"PK\x03\x04");
        if zip && zip::ZipArchive::new(std::io::Cursor::new(data)).is_err() {
            ImportError::Malformed(tr("part of it is missing").into())
        } else {
            ImportError::UnsupportedFormat
        }
    };
    match detect_format(data).ok_or_else(unknown)? {
        SourceFormat::Svg => svg::import(data, options),
        SourceFormat::Psd => psd::import(data, options),
        SourceFormat::Pdf | SourceFormat::Ai => pdf::import(data, options),
        SourceFormat::Pptx => pptx::import(data, options),
        format => raster::import(data, format, name, options),
    }
}
