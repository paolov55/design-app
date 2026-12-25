//! File > Export from spreadsheet: every row of a CSV file fills the design,
//! and each filled design is exported in every format.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;

use design_export::{Control, Outcome};
use eframe::egui::{self, RichText};
use tandem_core::merge::{self, Table};
use tandem_core::{Asset, Document, LayerKind, TextEngine};

use crate::theme;

use super::export_window::run_export;
use super::*;

/// What a run over a whole table made.
#[derive(Debug, Default)]
pub(crate) struct Versions {
    pub files: Vec<PathBuf>,
    /// What could not be done, row by row.
    pub problems: Vec<String>,
}

/// The picture a cell names, next to the spreadsheet unless it is a whole path.
struct Pictures<'a> {
    beside: &'a Path,
    read: HashMap<PathBuf, Arc<Asset>>,
}

impl<'a> Pictures<'a> {
    /// Rows often repeat a picture, but hundreds of different ones are not all
    /// kept in memory.
    const KEPT: usize = 16;

    fn new(beside: &'a Path) -> Self {
        Pictures {
            beside,
            read: HashMap::new(),
        }
    }

    fn open(&mut self, cell: &str) -> Result<Arc<Asset>, String> {
        let path = self.beside.join(cell);
        if let Some(picture) = self.read.get(&path) {
            return Ok(picture.clone());
        }
        let data = std::fs::read(&path).map_err(|e| format!("{cell} could not be read: {e}"))?;
        let picture = Arc::new(Asset::decode(cell, data)?);
        if self.read.len() >= Self::KEPT {
            self.read.clear();
        }
        self.read.insert(path, picture.clone());
        Ok(picture)
    }
}

/// The name a row's files start with: the design, the row and its first cell.
fn row_name(stem: &str, at: usize, rows: usize, row: &[String]) -> String {
    let width = rows.to_string().len().max(2);
    let mut name = format!("{stem}-{:0width$}", at + 1);
    let first = row.first().map_or("", |c| c.trim());
    let words: Vec<&str> = first
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let label: String = words.join("-").chars().take(40).collect();
    if !label.is_empty() {
        name = format!("{name}-{}", label.trim_end_matches('-'));
    }
    name
}

/// What a run needs besides the design and the table.
pub(crate) struct Settings {
    /// The folder the spreadsheet is in.
    pub beside: PathBuf,
    pub options: ExportOptions,
    pub stem: String,
    pub folder: PathBuf,
    /// Make texts that outgrow their space smaller.
    pub shrink: bool,
}

/// Exports the design once for each row. `before_row` is told which row comes
/// next and stops the run by answering no.
pub(crate) fn export_rows(
    doc: &Document,
    table: &Table,
    settings: &Settings,
    mut before_row: impl FnMut(usize) -> bool,
) -> Result<Versions, String> {
    let mut pictures = Pictures::new(&settings.beside);
    let mut engine = TextEngine::new();
    let mut versions = Versions::default();
    for (at, row) in table.rows.iter().enumerate() {
        if !before_row(at) {
            break;
        }
        let (mut filled, mut problems) =
            merge::fill(doc, table, row, &mut |cell| pictures.open(cell));
        if settings.shrink {
            problems.extend(merge::shrink(doc, &mut filled, &mut engine));
        }
        let name = row_name(&settings.stem, at, table.rows.len(), row);
        let request = settings.options.request(&name);
        if request.outputs.is_empty() {
            return Err("No file type and size is chosen.".into());
        }
        let finished = run_export(filled, request, settings.folder.clone(), Control::default())?;
        for file in &finished.report.files {
            match &file.outcome {
                Outcome::Written { .. } => versions.files.push(file.location.clone()),
                Outcome::Failed(why) => problems.push(format!("{}: {why}", file.file.path)),
                Outcome::Skipped | Outcome::Cancelled => {}
            }
        }
        // As a spreadsheet numbers them, with the column names on line 1.
        let line = at + 2;
        versions
            .problems
            .extend(problems.into_iter().map(|p| format!("Row {line}: {p}")));
    }
    Ok(versions)
}

fn read_table(path: &Path) -> Result<Table, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Table::parse(&bytes)
}

/// `tandem --export FOLDER design --data rows.csv`.
pub(crate) fn export_from_file(
    preset: Option<&str>,
    doc: Document,
    data: &Path,
    stem: &str,
    folder: &Path,
) -> Result<Versions, String> {
    let table = read_table(data)?;
    let plan = merge::plan(&doc, &table);
    if plan.used.is_empty() {
        return Err(NOTHING_TO_FILL.into());
    }
    let options = match preset {
        Some(preset) => super::export_cli::preset_options(preset)?,
        None => ExportOptions::default(),
    };
    let settings = Settings {
        beside: data.parent().unwrap_or(Path::new("")).to_path_buf(),
        options,
        stem: stem.into(),
        folder: folder.to_path_buf(),
        shrink: true,
    };
    let mut versions = export_rows(&doc, &table, &settings, |_| true)?;
    for name in &plan.missing {
        versions.problems.push(format!(
            "No column is called {name}, so {{{{{name}}}}} stays."
        ));
    }
    Ok(versions)
}

const NOTHING_TO_FILL: &str = "Nothing in this design takes these columns. Write {{column}} in a \
                               text, or give a layer the column's name.";

struct Job {
    done: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<Result<Versions, String>>,
}

enum Stage {
    Choosing,
    Running(Job),
    Done(Result<Versions, String>),
}

/// The window that shows what a spreadsheet fills, and runs the export.
pub(super) struct DataMerge {
    file: String,
    beside: PathBuf,
    table: Table,
    plan: merge::Plan,
    /// Picture files the rows name that are not there.
    lost: Vec<String>,
    /// A preset to export with, or the export window's settings.
    preset: Option<String>,
    shrink: bool,
    folder: Option<PathBuf>,
    stage: Stage,
}

fn lost_pictures(doc: &Document, table: &Table, beside: &Path) -> Vec<String> {
    let images = (doc.layers.iter()).filter(|l| l.kind == LayerKind::Image);
    let mut lost = Vec::new();
    for layer in images {
        let name = layer.name.trim().to_lowercase();
        let Some(column) = (table.columns.iter()).position(|c| c.to_lowercase() == name) else {
            continue;
        };
        for row in &table.rows {
            let cell = row[column].trim();
            if !cell.is_empty() && !beside.join(cell).is_file() && !lost.iter().any(|l| l == cell) {
                lost.push(cell.to_string());
            }
        }
    }
    lost
}

/// The first few, and how many more there are.
fn some(list: &[String]) -> String {
    const SHOWN: usize = 4;
    let more = list.len().saturating_sub(SHOWN);
    let shown = list[..list.len() - more].join(", ");
    match more {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

impl DataMerge {
    fn new(doc: &Document, path: &Path) -> Result<Self, String> {
        let table = read_table(path)?;
        let beside = path.parent().unwrap_or(Path::new("")).to_path_buf();
        let file = path.file_name().unwrap_or(path.as_os_str());
        Ok(DataMerge {
            file: file.to_string_lossy().into_owned(),
            plan: merge::plan(doc, &table),
            lost: lost_pictures(doc, &table, &beside),
            beside,
            table,
            preset: None,
            shrink: true,
            folder: None,
            stage: Stage::Choosing,
        })
    }
}

impl TandemApp {
    /// File > Export from spreadsheet.
    pub(super) fn pick_spreadsheet(&mut self) {
        self.canvas.finish_text_editing(&mut self.editor);
        let picked = rfd::FileDialog::new()
            .add_filter("Spreadsheet (CSV)", &["csv", "tsv", "txt"])
            .pick_file();
        if let Some(path) = picked {
            self.open_spreadsheet(&path);
        }
    }

    /// Shows what a spreadsheet would fill.
    pub(super) fn open_spreadsheet(&mut self, path: &Path) {
        match DataMerge::new(&self.editor.doc, path) {
            Ok(mut window) => {
                // Where the last export went is the likely place again.
                window.folder = (self.export_options.folder.clone())
                    .or_else(|| self.export_folder_before.clone());
                self.data_merge = Some(window);
            }
            Err(e) => self
                .editor
                .say(format!("Could not read the spreadsheet: {e}")),
        }
    }

    fn start_versions(&mut self, ctx: &egui::Context) {
        let Some(window) = &mut self.data_merge else {
            return;
        };
        let Some(folder) = window.folder.clone() else {
            return;
        };
        let options = match &window.preset {
            Some(name) => self.export_presets.options(name, &self.export_options),
            None => Some(self.export_options.clone()),
        };
        let Some(options) = options else {
            window.stage = Stage::Done(Err("That preset has gone.".into()));
            return;
        };
        let settings = Settings {
            beside: window.beside.clone(),
            options,
            stem: (self.editor.path.as_deref().and_then(Path::file_stem))
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.editor.title()),
            folder,
            shrink: window.shrink,
        };
        let (doc, table) = (self.editor.doc.clone(), window.table.clone());
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new().name("versions".into()).spawn({
            let (ctx, done, cancel) = (ctx.clone(), done.clone(), cancel.clone());
            move || {
                let versions = export_rows(&doc, &table, &settings, |at| {
                    done.store(at, Ordering::Relaxed);
                    ctx.request_repaint();
                    !cancel.load(Ordering::Relaxed)
                });
                ctx.request_repaint();
                versions
            }
        });
        window.stage = match thread {
            Ok(thread) => Stage::Running(Job {
                done,
                cancel,
                thread,
            }),
            Err(e) => Stage::Done(Err(format!("Could not start the export: {e}"))),
        };
    }

    pub(super) fn data_merge_dialog(&mut self, ctx: &egui::Context) {
        let Some(window) = &mut self.data_merge else {
            return;
        };
        if let Stage::Running(job) = &window.stage
            && job.thread.is_finished()
            && let Stage::Running(job) = std::mem::replace(&mut window.stage, Stage::Choosing)
        {
            let result = job.thread.join();
            window.stage =
                Stage::Done(result.unwrap_or_else(|_| Err("The export stopped working.".into())));
        }
        let presets: Vec<String> = self.export_presets.offered().map(str::to_owned).collect();
        let formats = self.editor.doc.formats.len();
        let (mut start, mut close) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("data-merge")).show(ctx, |ui| {
            ui.set_width(420.0);
            let title = format!("Export from {}", window.file);
            ui.label(RichText::new(title).font(theme::semibold(14.0)));
            ui.add_space(6.0);
            let rows = window.table.rows.len();
            match &window.stage {
                Stage::Choosing if window.plan.used.is_empty() => {
                    ui.label(NOTHING_TO_FILL);
                    ui.add_space(8.0);
                    close = ui.button("Close").clicked();
                }
                Stage::Choosing => {
                    let versions = if rows == 1 { "version" } else { "versions" };
                    let each = if formats == 1 { "format" } else { "formats" };
                    ui.label(format!("{rows} {versions}, each in {formats} {each}."));
                    ui.label(format!("Fills: {}", some(&window.plan.used)));
                    let dim = |ui: &mut egui::Ui, text: String| {
                        ui.label(RichText::new(text).color(theme::DIM));
                    };
                    if !window.plan.unused.is_empty() {
                        dim(ui, format!("Not used: {}", some(&window.plan.unused)));
                    }
                    let mut warn = |text: String| {
                        ui.label(RichText::new(text).color(theme::LOCAL));
                    };
                    if !window.plan.missing.is_empty() {
                        warn(format!("No column for: {}", some(&window.plan.missing)));
                    }
                    if !window.lost.is_empty() {
                        warn(format!("Pictures not found: {}", some(&window.lost)));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label("Settings");
                        let shown = window.preset.as_deref().unwrap_or("As in Export");
                        egui::ComboBox::from_id_salt("merge-preset")
                            .width(280.0)
                            .selected_text(shown)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut window.preset, None, "As in Export");
                                for name in &presets {
                                    let value = Some(name.clone());
                                    ui.selectable_value(&mut window.preset, value, name);
                                }
                            });
                    });
                    ui.checkbox(&mut window.shrink, "Shrink long text to fit");
                    ui.horizontal(|ui| {
                        if ui.button("Folder…").clicked()
                            && let Some(folder) = rfd::FileDialog::new().pick_folder()
                        {
                            window.folder = Some(folder);
                        }
                        match &window.folder {
                            Some(folder) => dim(ui, folder.display().to_string()),
                            None => dim(ui, "Choose where the files go".into()),
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let ready = window.folder.is_some();
                        start = ui.add_enabled(ready, egui::Button::new("Export")).clicked();
                        close = ui.button("Cancel").clicked();
                    });
                }
                Stage::Running(job) => {
                    let done = job.done.load(Ordering::Relaxed);
                    ui.label(format!("Row {} of {rows}", (done + 1).min(rows)));
                    ui.add(egui::ProgressBar::new(done as f32 / rows as f32));
                    ui.add_space(8.0);
                    if ui.button("Stop").clicked() {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                }
                Stage::Done(result) => {
                    match result {
                        Ok(versions) => {
                            let files = versions.files.len();
                            ui.label(format!("Wrote {files} files."));
                            egui::ScrollArea::vertical()
                                .max_height(200.0)
                                .show(ui, |ui| {
                                    for problem in &versions.problems {
                                        ui.label(RichText::new(problem).color(theme::LOCAL));
                                    }
                                });
                        }
                        Err(e) => {
                            ui.label(e);
                        }
                    }
                    ui.add_space(8.0);
                    close = ui.button("Close").clicked();
                }
            }
        });
        // A running export is stopped with its button, not by clicking away.
        let running = matches!(window.stage, Stage::Running(_));
        if start {
            self.start_versions(ctx);
        } else if close || (!running && modal.should_close()) {
            self.data_merge = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tandem_core::{LayerKind, Props, Rect};

    #[test]
    fn every_row_is_exported_in_every_format() {
        let dir = std::env::temp_dir().join(format!("tandem-merge-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let text = Props {
            text: "Hi {{name}}".into(),
            ..Props::default()
        };
        let rect = Rect::new(80.0, 80.0, 600.0, 200.0);
        doc.add_layer(LayerKind::Text, feed, rect, text);
        let photo = doc.add_layer(LayerKind::Image, feed, rect, Props::default());
        doc.layer_mut(photo).unwrap().name = "photo".into();
        let data = dir.join("people.csv");
        fs::write(&data, "name;photo;city\nAna María!;gone.png;Rio\nBo;;\n").unwrap();

        let out = dir.join("out");
        let versions = export_from_file(None, doc, &data, "card", &out).unwrap();
        let names: Vec<_> = (versions.files.iter())
            .map(|f| f.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "card-01-Ana-María-Feed.png",
                "card-01-Ana-María-Story.png",
                "card-02-Bo-Feed.png",
                "card-02-Bo-Story.png",
            ]
        );
        assert_eq!(versions.problems.len(), 1, "{:?}", versions.problems);
        assert!(versions.problems[0].starts_with("Row 2: \"photo\": gone.png"));
        let _ = fs::remove_dir_all(&dir);
    }
}
