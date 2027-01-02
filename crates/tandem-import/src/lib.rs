//! Brings files from other design software into Tandem documents, with no user
//! interface.
//!
//! [`open`] makes an editable document, with one format per artboard. [`flatten`]
//! makes a single picture, for placing a file inside a design.

mod adjust;
mod build;
mod convert;
mod fit;
mod outlines;
mod paint;
mod shapes;
mod soft;
mod styles;
mod text;
mod tiles;

use std::path::{Path, PathBuf};
use tandem_i18n::{tr, trf};

use design_import::{ImportOptions, ImportedDocument, import_bytes, import_path};
use tandem_core::{Document, TextEngine};

/// File extensions that can be opened or placed.
pub use design_import::{
    EXTENSIONS, PALETTE_EXTENSIONS, PaletteColor, is_cut_off_jpeg, read_palette,
};

/// Something that did not come across exactly, and the layers it affects.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub message: String,
    pub layers: Vec<String>,
    /// A font is not installed. The app asks about these on their own.
    pub missing_font: bool,
}

#[derive(Default)]
pub(crate) struct Notes(Vec<Note>);

impl Notes {
    fn add(&mut self, message: &str, layer: &str) -> &mut Note {
        let at = self
            .0
            .iter()
            .position(|n| n.message == message)
            .unwrap_or_else(|| {
                self.0.push(Note {
                    message: message.to_string(),
                    layers: Vec::new(),
                    missing_font: false,
                });
                self.0.len() - 1
            });
        let note = &mut self.0[at];
        if !layer.is_empty() && !note.layers.iter().any(|l| l == layer) {
            note.layers.push(layer.to_string());
        }
        note
    }

    fn from_import(doc: &ImportedDocument) -> Notes {
        let mut notes = Notes::default();
        notes.add_warnings(doc);
        notes
    }

    fn add_warnings(&mut self, doc: &ImportedDocument) {
        for warning in &doc.warnings {
            let layer = warning.layer_path.as_deref().unwrap_or_default();
            let layer = layer.rsplit('/').next().unwrap_or_default();
            self.add(&warning.message, layer);
        }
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
        .map_or_else(|| tr("Design").into(), |n| n.to_string_lossy().into_owned());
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

/// Reads several files into one document with a format for each, such as the
/// feed and story versions of a card saved on their own. Layers they have in
/// common are shared, as between artboards. Formats follow the file names.
pub fn open_together(paths: &[PathBuf], text: &mut TextEngine) -> Result<Opened, String> {
    let mut paths: Vec<&PathBuf> = paths.iter().collect();
    paths.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    let files = paths
        .into_iter()
        .map(|path| read(path).map_err(|error| format!("{}: {error}", path.display())))
        .collect::<Result<Vec<_>, _>>()?;
    let files: Vec<_> = files.iter().map(|(doc, name)| (doc, &**name)).collect();
    convert_documents(&files, text)
}

/// Turns an already imported file into a document.
pub fn convert_document(
    doc: &ImportedDocument,
    name: &str,
    text: &mut TextEngine,
) -> Result<Opened, String> {
    convert_documents(&[(doc, name)], text)
}

/// Turns already imported files, each with its name, into one document.
pub fn convert_documents(
    files: &[(&ImportedDocument, &str)],
    text: &mut TextEngine,
) -> Result<Opened, String> {
    let files: Vec<_> = files
        .iter()
        .map(|(doc, name)| (fit::pdf_text(soft::resolve(doc, text), text), *name))
        .collect();
    // Photoshop's folders are the designer's own; other formats wrap things in
    // groups for reasons of their own.
    let folders = files
        .iter()
        .all(|(doc, _)| doc.format == design_import::SourceFormat::Psd);
    let mut read = |keep_clips| {
        let mut notes = Notes::default();
        let mut boards: Vec<convert::Board> = Vec::new();
        for (doc, name) in &files {
            notes.add_warnings(doc);
            let mut converter = convert::Converter {
                background: Vec::new(),
                text: &mut *text,
                notes: &mut notes,
                keep_clips,
                roomy: matches!(
                    doc.format,
                    design_import::SourceFormat::Pdf | design_import::SourceFormat::Ai
                ),
                folders,
                office: doc.format == design_import::SourceFormat::Pptx,
            };
            for mut board in convert::boards(doc, name, &mut converter) {
                // Two files of one size would otherwise look the same.
                if files.len() > 1 {
                    board.name = unused_name(&boards, board.name, name);
                }
                boards.push(board);
            }
        }
        (boards, notes)
    };
    let (mut boards, mut notes) = read(true);
    // Artboards that stack their clipping masks differently cannot share them.
    if !build::clips_hold(&boards) {
        (boards, notes) = read(false);
    }
    Ok(Opened {
        document: build::document(boards, folders)?,
        notes: notes.0,
    })
}

/// `wanted` if no board has it yet, otherwise the file's name, numbered if that
/// is taken too.
fn unused_name(boards: &[convert::Board], wanted: String, file: &str) -> String {
    let free = |name: &str| !boards.iter().any(|b| b.name.eq_ignore_ascii_case(name));
    if free(&wanted) {
        return wanted;
    }
    std::iter::once(file.to_string())
        .chain((2..).map(|i| format!("{file} {i}")))
        .find(|name| free(name))
        .unwrap_or(wanted)
}

/// Reads a file into one picture.
pub fn flatten(path: &Path, text: &mut TextEngine) -> Result<Flattened, String> {
    let (doc, name) = read(path)?;
    flatten_document(&doc, name, text)
}

/// Says which fonts a painted picture could not be set in.
fn missing_fonts(layers: &[design_import::Layer], engine: &TextEngine, notes: &mut Notes) {
    for layer in layers.iter().filter(|l| l.visible) {
        match &layer.kind {
            design_import::LayerKind::Group(group) => {
                missing_fonts(&group.children, engine, notes);
            }
            design_import::LayerKind::Text(words) => {
                for run in &words.runs {
                    let font = text::family(engine, &run.style.font_family);
                    if !text::has_family(engine, &font) {
                        let message = trf!(
                            "The font \"{font}\" is not installed, so another one is used",
                            font
                        );
                        notes.add(&message, &layer.name).missing_font = true;
                    }
                }
            }
            _ => {}
        }
    }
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
    let doc = &*fit::pdf_text(soft::resolve(doc, text), text);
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
    // Each effect is worked over the whole picture, so a file with very many
    // layers is not painted larger than it is.
    let mut layers = 0usize;
    doc.walk(&mut |_, _| layers += 1);
    let sharp = if layers > 300 { longest } else { SHARP_SIDE };
    let scale = (sharp / longest).floor().max(1.0).min(MAX_SIDE / longest);
    let size = |length: f64| (length * scale).ceil().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(size(doc.width), size(doc.height))
        .ok_or(tr("The file is too large to place."))?;
    let view = paint::View {
        x: 0.0,
        y: 0.0,
        scale,
    };
    paint::Painter { text }.layers(&doc.layers, &mut pixmap, view);
    let (png, area) =
        convert::trim(&pixmap, (0.0, 0.0)).ok_or(tr("There is nothing to see in it."))?;
    let mut notes = Notes::from_import(doc);
    missing_fonts(&doc.layers, text, &mut notes);
    Ok(Flattened {
        name,
        png,
        size: ((area.width / scale) as f32, (area.height / scale) as f32),
        notes: notes.0,
    })
}
