//! Saving, opening and exporting.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::Document;
use crate::render::render_format;
use crate::text::TextEngine;

pub const EXTENSION: &str = "tandem";
// 2 added image edits, which older builds would silently drop.
const VERSION: u32 = 2;

#[derive(Serialize, Deserialize)]
struct File<D> {
    version: u32,
    document: D,
}

pub fn to_json(doc: &Document) -> Result<String, String> {
    serde_json::to_string(&File {
        version: VERSION,
        document: doc,
    })
    .map_err(|e| e.to_string())
}

pub fn from_json(json: &str) -> Result<Document, String> {
    // The version first, without building the rest: a design with photos is
    // large, and a second copy of it in memory is worth avoiding.
    let file: File<serde::de::IgnoredAny> =
        serde_json::from_str(json).map_err(|e| format!("Not a Tandem file: {e}"))?;
    if file.version > VERSION {
        return Err("This file was made with a newer version of Tandem.".into());
    }
    let doc = serde_json::from_str::<File<Document>>(json)
        .map_err(|e| format!("The file is damaged: {e}"))?
        .document;
    if doc.formats.is_empty() {
        return Err("The file has no formats.".into());
    }
    Ok(doc)
}

/// Writes next to the target first, so a failed save keeps the old file.
pub fn save(doc: &Document, path: &Path) -> Result<(), String> {
    let temp = path.with_extension("tandem.tmp");
    fs::write(&temp, to_json(doc)?).map_err(|e| e.to_string())?;
    fs::rename(&temp, path).map_err(|e| e.to_string())
}

pub fn open(path: &Path) -> Result<Document, String> {
    from_json(&fs::read_to_string(path).map_err(|e| e.to_string())?)
}

/// Makes a format name usable as part of a file name on Windows and macOS.
fn slug(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let joined = cleaned
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if joined.is_empty() {
        "format".into()
    } else {
        joined.to_lowercase()
    }
}

/// Writes one PNG per format into `folder` and returns the paths.
pub fn export_png(
    doc: &Document,
    text: &mut TextEngine,
    folder: &Path,
    name: &str,
    factor: f32,
) -> Result<Vec<PathBuf>, String> {
    let mut written: Vec<PathBuf> = Vec::new();
    for format in &doc.formats {
        let pixmap = render_format(doc, format.id, text, factor)
            .ok_or_else(|| format!("{} is too large to export", format.name))?;
        let base = format!("{name}-{}", slug(&format.name));
        let mut path = folder.join(format!("{base}.png"));
        let mut n = 2;
        // Two formats may share a name.
        while written.contains(&path) {
            path = folder.join(format!("{base}-{n}.png"));
            n += 1;
        }
        pixmap.save_png(&path).map_err(|e| e.to_string())?;
        written.push(path);
    }
    Ok(written)
}
