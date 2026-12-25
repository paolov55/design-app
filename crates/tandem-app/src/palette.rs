//! Adobe palette files (`.ase`, `.aco`) added to the design's saved colours.

use std::path::Path;

use tandem_core::Command;
use tandem_import::{PALETTE_EXTENSIONS, read_palette};

use crate::editor::Editor;
use tandem_i18n::{tr, trf};

pub fn is_palette(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| PALETTE_EXTENSIONS.iter().any(|p| e.eq_ignore_ascii_case(p)))
}

/// Asks for a palette file and adds its colours.
pub fn pick(editor: &mut Editor) {
    let picked = rfd::FileDialog::new()
        .add_filter(tr("Colour palette"), &PALETTE_EXTENSIONS)
        .pick_file();
    if let Some(path) = picked {
        open(editor, &path);
    }
}

pub fn open(editor: &mut Editor, path: &Path) {
    let file = path.file_name().unwrap_or(path.as_os_str());
    let file = file.to_string_lossy();
    match std::fs::read(path) {
        Ok(data) => add(editor, &file, &data),
        Err(e) => editor.say(trf!("Could not read {file}: {e}.", file, e)),
    }
}

/// Saves the colours of a palette in the design, as one undo step.
fn add(editor: &mut Editor, file: &str, data: &[u8]) {
    let colors = match read_palette(data) {
        Ok(colors) => colors,
        Err(e) => return editor.say(trf!("Could not read {file}: {e}.", file, e)),
    };
    let before = editor.doc.swatches.len();
    editor.run_step(colors.into_iter().map(|c| Command::AddSwatch {
        name: c.name,
        color: [c.color.r, c.color.g, c.color.b, 255],
    }));
    match editor.doc.swatches.len() - before {
        0 => editor.say(trf!("The colours in {file} are already saved.", file)),
        1 => editor.say(trf!("Saved 1 colour from {file}.", file)),
        n => editor.say(trf!("Saved {n} colours from {file}.", n, file)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Document, TextEngine};

    #[test]
    fn a_palette_is_saved_in_one_step() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        // Two colours, red and blue, without names.
        let mut file = vec![0, 1, 0, 2];
        file.extend([0, 0, 255, 255, 0, 0, 0, 0, 0, 0]);
        file.extend([0, 0, 0, 0, 0, 0, 255, 255, 0, 0]);
        add(&mut editor, "brand.aco", &file);
        let names: Vec<_> = editor
            .doc
            .swatches
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(names, ["#FF0000", "#0000FF"]);
        editor.undo();
        assert!(editor.doc.swatches.is_empty());
        assert!(is_palette(Path::new("a/Brand.ASE")));
    }
}
