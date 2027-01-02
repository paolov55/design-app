//! `tandem --export` with a preset: the export window's work, without a window.

use std::path::{Path, PathBuf};

use design_export::{Control, ExportRequest, OnExisting, Outcome};
use tandem_core::{Document, TextEngine, io};

use super::ExportOptions;
use super::export_presets::Presets;
use super::export_window::run_export;

/// The preset `typed` stands for: its name in any case, or the start of just
/// one name.
fn find<'a>(presets: &'a Presets, typed: &str) -> Result<&'a str, String> {
    let typed = typed.trim().to_lowercase();
    let starts: Vec<&str> = presets
        .offered()
        .filter(|name| !typed.is_empty() && name.to_lowercase().starts_with(&typed))
        .collect();
    let exact = starts.iter().find(|name| name.to_lowercase() == typed);
    match (exact, &starts[..]) {
        (Some(name), _) | (None, [name]) => Ok(name),
        _ => {
            let all: Vec<&str> = presets.offered().collect();
            let problem = match starts.len() {
                0 => "No export preset is called that",
                _ => "More than one export preset starts like that",
            };
            Err(format!(
                "{problem}. The presets are:\n  {}",
                all.join("\n  ")
            ))
        }
    }
}

/// Writes `doc` into `folder` as the preset `typed` says, and gives the paths
/// of the files. The folder a preset remembers is not used.
fn export(
    presets: &Presets,
    typed: &str,
    doc: Document,
    stem: &str,
    folder: &Path,
) -> Result<Vec<PathBuf>, String> {
    let name = find(presets, typed)?;
    let mut current = ExportOptions::default();
    current.cut_carousels(&doc);
    let options = presets
        .options(name, &current)
        .ok_or("That preset has gone.")?;
    let request = options.request(stem);
    if request.outputs.is_empty() {
        return Err(format!(
            "The preset \"{name}\" has no file type or size chosen."
        ));
    }
    write(doc, request, folder)
}

/// The pictures `--export` writes without a preset: a PNG for each format, and
/// for a carousel one for each slide, as the export window starts out.
pub(crate) fn export_pictures(
    doc: Document,
    stem: &str,
    folder: &Path,
) -> Result<Vec<PathBuf>, String> {
    let mut options = ExportOptions::default();
    options.cut_carousels(&doc);
    if options.cut_width().is_none() {
        return io::export_png(&doc, &mut TextEngine::new(), folder, stem, 1.0);
    }
    // A run replaces what the last one wrote, as it does without a carousel.
    options.on_existing = OnExisting::Replace;
    write(doc, options.request(stem), folder)
}

fn write(doc: Document, request: ExportRequest, folder: &Path) -> Result<Vec<PathBuf>, String> {
    let finished = run_export(doc, request, folder.to_path_buf(), Control::default())?;
    let mut written = Vec::new();
    let mut failed = Vec::new();
    for file in &finished.report.files {
        match &file.outcome {
            Outcome::Written { .. } => written.push(file.location.clone()),
            Outcome::Failed(why) => failed.push(format!("{}: {why}", file.file.path)),
            Outcome::Skipped | Outcome::Cancelled => {}
        }
    }
    if failed.is_empty() {
        Ok(written)
    } else {
        Err(failed.join("\n"))
    }
}

/// What the preset `typed` stands for says to write.
pub(super) fn preset_options(typed: &str) -> Result<ExportOptions, String> {
    let presets = Presets::load(Presets::default_path());
    let name = find(&presets, typed)?;
    (presets.options(name, &ExportOptions::default())).ok_or("That preset has gone.".into())
}

/// [`export`] with the presets saved in the app, and the ready-made ones.
pub(crate) fn export_with_preset(
    preset: &str,
    doc: Document,
    stem: &str,
    folder: &Path,
) -> Result<Vec<PathBuf>, String> {
    let presets = Presets::load(Presets::default_path());
    // Said, as a saved preset may be the one asked for.
    if let Some(problem) = &presets.problem {
        eprintln!("{problem}");
    }
    export(&presets, preset, doc, stem, folder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    #[test]
    fn a_preset_is_named_in_full_or_by_its_start() {
        let mut presets = Presets::load(None);
        assert_eq!(
            find(&presets, "print").unwrap(),
            "Print (PDF with bleed and crop marks)"
        );
        assert_eq!(
            find(&presets, "WEB (small webp)").unwrap(),
            "Web (small WebP)"
        );
        let unknown = find(&presets, "posters").unwrap_err();
        assert!(unknown.contains("Social media (PNG)"), "{unknown}");
        assert!(find(&presets, "").is_err());

        presets.save("Print", &ExportOptions::default());
        // A whole name wins over the longer ones that start with it.
        assert_eq!(find(&presets, "print").unwrap(), "Print");
        assert!(
            find(&presets, "prin")
                .unwrap_err()
                .starts_with("More than one")
        );
    }

    #[test]
    fn a_carousel_comes_out_slide_by_slide_without_a_preset() {
        let folder =
            std::env::temp_dir().join(format!("kinwell-cli-slides-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        doc.add_slide(feed, tandem_core::Scope::All, None).unwrap();
        let files = export_pictures(doc.clone(), "Post", &folder).unwrap();
        // Two slides each for the feed and the story.
        assert_eq!(files.len(), 4, "{files:?}");
        assert!(files.iter().all(|f| f.is_file()));
        // Run again, the same files are written over.
        assert_eq!(export_pictures(doc, "Post", &folder).unwrap(), files);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 4);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_preset_says_which_files_are_written() {
        let folder = std::env::temp_dir().join(format!("tandem-export-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let doc = sample::document();
        let formats = doc.formats.len();
        let presets = Presets::load(None);
        let files = export(&presets, "web", doc, "Sample", &folder).unwrap();
        assert_eq!(files.len(), formats);
        for file in files {
            assert!(file.starts_with(&folder) && file.is_file(), "{file:?}");
            assert_eq!(file.extension().unwrap(), "webp");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
