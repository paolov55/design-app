//! Brings files from other design software into Tandem documents, with no user
//! interface.
//!
//! [`open`] makes an editable document, with one format per artboard. [`flatten`]
//! makes a single picture, for placing a file inside a design.

mod adjust;
mod build;
mod convert;
mod paint;
mod shapes;
mod styles;
mod text;

use std::path::Path;

use design_import::{ImportOptions, ImportedDocument, import_bytes, import_path};
use tandem_core::{Document, TextEngine};

/// File extensions that can be opened or placed.
pub use design_import::EXTENSIONS;

/// Something that did not come across exactly, and the layers it affects.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub message: String,
    pub layers: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Notes(Vec<Note>);

impl Notes {
    fn add(&mut self, message: &str, layer: &str) {
        let at = self
            .0
            .iter()
            .position(|n| n.message == message)
            .unwrap_or_else(|| {
                self.0.push(Note {
                    message: message.to_string(),
                    layers: Vec::new(),
                });
                self.0.len() - 1
            });
        let layers = &mut self.0[at].layers;
        if !layer.is_empty() && !layers.iter().any(|l| l == layer) {
            layers.push(layer.to_string());
        }
    }

    fn from_import(doc: &ImportedDocument) -> Notes {
        let mut notes = Notes::default();
        for warning in &doc.warnings {
            let layer = warning.layer_path.as_deref().unwrap_or_default();
            let layer = layer.rsplit('/').next().unwrap_or_default();
            notes.add(&warning.message, layer);
        }
        notes
    }
}

pub struct Opened {
    pub document: Document,
    pub notes: Vec<Note>,
}

pub struct Flattened {
    /// The file's name without its extension.
    pub name: String,
    pub png: Vec<u8>,
    /// How large the picture is in the file's own units. A small drawing is
    /// painted with more pixels than this, so it stays sharp when enlarged.
    pub size: (f32, f32),
    pub notes: Vec<Note>,
}

fn read(path: &Path) -> Result<(ImportedDocument, String), String> {
    let doc = import_path(path, &ImportOptions::default()).map_err(|e| e.to_string())?;
    let name = path
        .file_stem()
        .map_or_else(|| "Design".into(), |n| n.to_string_lossy().into_owned());
    Ok((doc, name))
}

/// Reads a file into a new document.
pub fn open(path: &Path, text: &mut TextEngine) -> Result<Opened, String> {
    let (doc, name) = read(path)?;
    convert_document(&doc, &name, text)
}

/// Reads a file already in memory, such as markup pasted from the clipboard.
pub fn open_bytes(data: &[u8], name: &str, text: &mut TextEngine) -> Result<Opened, String> {
    let doc =
        import_bytes(data, Some(name), &ImportOptions::default()).map_err(|e| e.to_string())?;
    convert_document(&doc, name, text)
}

/// Turns an already imported file into a document.
pub fn convert_document(
    doc: &ImportedDocument,
    name: &str,
    text: &mut TextEngine,
) -> Result<Opened, String> {
    let mut read = |keep_clips| {
        let mut notes = Notes::from_import(doc);
        let mut converter = convert::Converter {
            background: Vec::new(),
            text: &mut *text,
            notes: &mut notes,
            keep_clips,
        };
        (convert::boards(doc, name, &mut converter), notes)
    };
    let (mut boards, mut notes) = read(true);
    // Artboards that stack their clipping masks differently cannot share them.
    if !build::clips_hold(&boards) {
        (boards, notes) = read(false);
    }
    Ok(Opened {
        document: build::document(boards)?,
        notes: notes.0,
    })
}

/// Reads a file into one picture.
pub fn flatten(path: &Path, text: &mut TextEngine) -> Result<Flattened, String> {
    let (doc, name) = read(path)?;
    flatten_document(&doc, name, text)
}

/// Turns an already imported file into one picture.
pub fn flatten_document(
    doc: &ImportedDocument,
    name: String,
    text: &mut TextEngine,
) -> Result<Flattened, String> {
    /// Larger canvases are scaled down.
    const MAX_SIDE: f64 = 8192.0;
    /// Small ones are painted a whole number of times larger, up to this side.
    const SHARP_SIDE: f64 = 2048.0;
    // A flattened copy saved by the source program is exact, so nothing is lost.
    if let Some(composite) = &doc.composite
        && let Some(pixmap) = paint::pixmap_of(composite)
        && let Some((png, area)) = convert::trim(&pixmap, (0.0, 0.0))
    {
        return Ok(Flattened {
            name,
            png,
            size: (area.width as f32, area.height as f32),
            notes: Vec::new(),
        });
    }
    let longest = doc.width.max(doc.height).max(1.0);
    let scale = (SHARP_SIDE / longest)
        .floor()
        .max(1.0)
        .min(MAX_SIDE / longest);
    let size = |length: f64| (length * scale).ceil().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(size(doc.width), size(doc.height))
        .ok_or("The file is too large to place.")?;
    let view = paint::View {
        x: 0.0,
        y: 0.0,
        scale,
    };
    paint::Painter { text }.layers(&doc.layers, &mut pixmap, view);
    let (png, area) = convert::trim(&pixmap, (0.0, 0.0)).ok_or("There is nothing to see in it.")?;
    Ok(Flattened {
        name,
        png,
        size: ((area.width / scale) as f32, (area.height / scale) as f32),
        notes: Notes::from_import(doc).0,
    })
}
