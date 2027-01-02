//! File > Export from spreadsheet: every row of a CSV or Excel file fills the design,
//! and each filled design is exported in every format.

use super::dialog;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;

use design_export::{Control, Outcome};
use eframe::egui::{self, RichText};
use tandem_core::merge::{self, Problem, Table};
use tandem_core::render::render_format;
use tandem_core::{Asset, Document, LayerKind, TextEngine};
use tandem_i18n::{noop, tr, trf};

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
        let data =
            std::fs::read(&path).map_err(|e| trf!("{cell} could not be read: {e}", cell, e))?;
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

fn words(problem: Problem) -> String {
    match problem {
        Problem::Picture { layer, why } => format!("\"{layer}\": {why}"),
        Problem::Colour { layer, cell } => trf!(
            "\"{layer}\": {cell} is not a colour like #1A7F4B",
            layer,
            cell
        ),
        Problem::Code { layer } => trf!("\"{layer}\": the words do not fit a QR code", layer),
        Problem::Crowded { layer, formats } => trf!(
            "\"{layer}\" still takes more room than in the design: {formats}",
            layer,
            formats
        ),
    }
}

/// What a run needs besides the design and the table.
pub(crate) struct Settings {
    pub options: ExportOptions,
    pub stem: String,
    pub folder: PathBuf,
    /// Make texts that outgrow their space smaller.
    pub shrink: bool,
}

/// Exports the design once for each row. `before_row` is told which row comes
/// next and stops the run by answering no, and `pictures` reads what a cell of
/// a picture layer names.
pub(crate) fn export_rows(
    doc: &Document,
    table: &Table,
    settings: &Settings,
    mut before_row: impl FnMut(usize) -> bool,
    pictures: &mut dyn FnMut(&str) -> Result<Arc<Asset>, String>,
) -> Result<Versions, String> {
    let mut engine = TextEngine::new();
    let mut versions = Versions::default();
    for (at, row) in table.rows.iter().enumerate() {
        if !before_row(at) {
            break;
        }
        let (mut filled, mut found) = merge::fill(doc, table, row, pictures);
        if settings.shrink {
            found.extend(merge::shrink(doc, &mut filled, &mut engine));
        }
        let mut problems: Vec<String> = found.into_iter().map(words).collect();
        let name = row_name(&settings.stem, at, table.rows.len(), row);
        let request = settings.options.request(&name);
        if request.outputs.is_empty() {
            return Err(tr("No file type and size is chosen.").into());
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
        versions.problems.extend(
            problems
                .into_iter()
                .map(|problem| trf!("Row {line}: {problem}", line, problem)),
        );
    }
    Ok(versions)
}

fn read_table(path: &Path) -> Result<Table, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Table::parse(&bytes).map_err(|e| tr(&e).to_string())
}

/// `kinwell-design --export FOLDER design --data rows.csv`.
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
        return Err(tr(NOTHING_TO_FILL).into());
    }
    let options = match preset {
        Some(preset) => super::export_cli::preset_options(preset)?,
        None => ExportOptions::default(),
    };
    let mut pictures = Pictures::new(data.parent().unwrap_or(Path::new("")));
    let settings = Settings {
        options,
        stem: stem.into(),
        folder: folder.to_path_buf(),
        shrink: true,
    };
    let mut versions = export_rows(&doc, &table, &settings, |_| true, &mut |cell| {
        pictures.open(cell)
    })?;
    if !plan.missing.is_empty() {
        let list = some(&plan.missing);
        versions.problems.push(trf!("No column for: {list}", list));
    }
    Ok(versions)
}

/// The rows an assistant sent. It names no files: `pictures` finds the ones it
/// may use.
pub(crate) fn versions_for_ai(
    doc: &Document,
    table: &Table,
    options: ExportOptions,
    stem: &str,
    folder: &Path,
    shrink: bool,
    pictures: &mut dyn FnMut(&str) -> Result<Arc<Asset>, String>,
) -> Result<Versions, String> {
    super::check_ai_settings(&options)?;
    let settings = Settings {
        options,
        stem: stem.into(),
        folder: folder.to_path_buf(),
        shrink,
    };
    export_rows(doc, table, &settings, |_| true, pictures)
}

/// The file endings of a spreadsheet that can be dropped on the window or
/// opened with the app. Text files are only taken from the picker.
pub(super) const SPREADSHEETS: [&str; 3] = ["xlsx", "csv", "tsv"];

/// About how tall the window is with previews, in points, to place it near the
/// middle of the screen.
const TALL: f32 = 600.0;

/// The most room a preview of one format takes, in points.
const PREVIEW: egui::Vec2 = egui::Vec2::new(200.0, 140.0);

/// How every format looks with one row filled in, and what did not work out in
/// it. `detail` is the pixels drawn for each point shown.
fn filled_row(
    doc: &Document,
    table: &Table,
    beside: &Path,
    row: usize,
    shrink: bool,
    engine: &mut TextEngine,
    detail: f32,
) -> (Vec<(String, egui::ColorImage)>, Vec<String>) {
    let mut pictures = Pictures::new(beside);
    let cells = &table.rows[row];
    let (mut filled, mut found) = merge::fill(doc, table, cells, &mut |cell| pictures.open(cell));
    if shrink {
        found.extend(merge::shrink(doc, &mut filled, engine));
    }
    let drawn = filled.formats.iter().filter_map(|format| {
        let (width, height) = format.size();
        let fit = (PREVIEW.x / width).min(PREVIEW.y / height);
        let pixels = render_format(&filled, format.id, engine, fit * detail)?;
        let size = [pixels.width() as usize, pixels.height() as usize];
        let image = egui::ColorImage::from_rgba_premultiplied(size, pixels.data());
        Some((format.name.clone(), image))
    });
    (drawn.collect(), found.into_iter().map(words).collect())
}

/// The pictures of one row, and what they were drawn from.
struct Preview {
    row: usize,
    shrink: bool,
    revision: u64,
    formats: Vec<(String, egui::TextureHandle)>,
    problems: Vec<String>,
}

const NOTHING_TO_FILL: &str = noop(
    "Nothing in this design takes these columns. Write {{column}} in a text, or give a layer the \
     column's name.",
);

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
    /// The row to look at before exporting, counted from 0.
    row: usize,
    preview: Option<Preview>,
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
    let shown = tandem_i18n::join(&list[..list.len() - more]);
    match more {
        0 => shown,
        more => trf!("{shown} and {more} more", shown, more),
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
            row: 0,
            preview: None,
            stage: Stage::Choosing,
        })
    }
}

impl TandemApp {
    /// File > Export from spreadsheet.
    pub(super) fn pick_spreadsheet(&mut self) {
        self.canvas.finish_text_editing(&mut self.editor);
        let picked = rfd::FileDialog::new()
            .add_filter(
                tr("Spreadsheet (Excel or CSV)"),
                &["xlsx", "csv", "tsv", "txt"],
            )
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
                .say(trf!("Could not read the spreadsheet: {e}", e)),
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
            window.stage = Stage::Done(Err(tr("That preset has gone.").into()));
            return;
        };
        let beside = window.beside.clone();
        let settings = Settings {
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
                let mut pictures = Pictures::new(&beside);
                let row = |at| {
                    done.store(at, Ordering::Relaxed);
                    ctx.request_repaint();
                    !cancel.load(Ordering::Relaxed)
                };
                let open = &mut |cell: &str| pictures.open(cell);
                let versions = export_rows(&doc, &table, &settings, row, open);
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
            Err(e) => Stage::Done(Err(trf!("Could not start the export: {e}", e))),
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
            window.stage = Stage::Done(
                result.unwrap_or_else(|_| Err(tr("The export stopped working.").into())),
            );
        }
        let revision = self.editor.revision;
        let wanted = (window.row, window.shrink, revision);
        let drawn = (window.preview.as_ref()).map(|p| (p.row, p.shrink, p.revision));
        // Not while its number is being dragged, which would draw every row passed.
        if matches!(window.stage, Stage::Choosing)
            && !window.plan.used.is_empty()
            && drawn != Some(wanted)
            && (drawn.is_none() || !ctx.input(|i| i.pointer.is_decidedly_dragging()))
        {
            let (formats, problems) = filled_row(
                &self.editor.doc,
                &window.table,
                &window.beside,
                window.row,
                window.shrink,
                &mut self.editor.text,
                ctx.pixels_per_point(),
            );
            let formats = (formats.into_iter())
                .map(|(name, image)| {
                    let id = format!("merge-{name}");
                    let texture = ctx.load_texture(id, image, egui::TextureOptions::LINEAR);
                    (name, texture)
                })
                .collect();
            window.preview = Some(Preview {
                row: window.row,
                shrink: window.shrink,
                revision,
                formats,
                problems,
            });
        }
        let presets: Vec<String> = self.export_presets.offered().map(str::to_owned).collect();
        let formats = self.editor.doc.formats.len();
        let (mut start, mut close) = (false, false);
        // Held by its top edge: a row with a warning makes it taller, and one
        // that stayed centred would move the arrows from under the pointer.
        let id = egui::Id::unique("data-merge");
        let top = (ctx.content_rect().height() - TALL).max(0.0) / 2.0;
        let area = dialog::area(id).anchor(egui::Align2::CENTER_TOP, [0.0, top]);
        let modal = dialog::modal("data-merge").area(area).show(ctx, |ui| {
            ui.set_width(420.0);
            let title = trf!("Export from {file}", file = window.file);
            dialog::title(ui, title);
            let rows = window.table.rows.len();
            match &window.stage {
                Stage::Choosing if window.plan.used.is_empty() => {
                    ui.label(tr(NOTHING_TO_FILL));
                    ui.add_space(8.0);
                    close = dialog::alone(ui, dialog::primary(tr("Close"))).clicked();
                }
                Stage::Choosing => {
                    ui.label(trf!(
                        "Versions: {rows}. Formats in each: {formats}.",
                        rows,
                        formats
                    ));
                    let list = some(&window.plan.used);
                    ui.label(trf!("Fills: {list}", list));
                    let dim = |ui: &mut egui::Ui, text: String| {
                        ui.label(RichText::new(text).color(theme::DIM));
                    };
                    if !window.plan.unused.is_empty() {
                        let list = some(&window.plan.unused);
                        dim(ui, trf!("Not used: {list}", list));
                    }
                    let mut warn = |text: String| {
                        ui.label(RichText::new(text).color(theme::LOCAL));
                    };
                    if !window.plan.missing.is_empty() {
                        let list = some(&window.plan.missing);
                        warn(trf!("No column for: {list}", list));
                    }
                    if !window.lost.is_empty() {
                        let list = some(&window.lost);
                        warn(trf!("Pictures not found: {list}", list));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(tr("Preview row"));
                        if ui
                            .add_enabled(window.row > 0, egui::Button::new("<"))
                            .clicked()
                        {
                            window.row -= 1;
                        }
                        let mut number = window.row + 1;
                        ui.add(crate::sums::drag(&mut number).range(1..=rows));
                        window.row = number.clamp(1, rows) - 1;
                        let more = window.row + 1 < rows;
                        if ui.add_enabled(more, egui::Button::new(">")).clicked() {
                            window.row += 1;
                        }
                        ui.label(trf!("of {rows}", rows));
                    });
                    if let Some(preview) = &window.preview {
                        egui::ScrollArea::vertical()
                            .id_salt("merge-preview")
                            .max_height(2.0 * PREVIEW.y + 40.0)
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (name, texture) in &preview.formats {
                                        let size =
                                            texture.resolution_vec2() / ui.pixels_per_point();
                                        ui.add(egui::Image::new((texture.id(), size)))
                                            .on_hover_text(name);
                                    }
                                });
                                for problem in &preview.problems {
                                    ui.label(RichText::new(problem).color(theme::LOCAL));
                                }
                            });
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(tr("Settings"));
                        let as_export = tr("As in Export");
                        let shown = window.preset.as_deref().map_or(as_export, tr);
                        egui::ComboBox::from_id_salt("merge-preset")
                            .width(280.0)
                            .selected_text(shown)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut window.preset, None, as_export);
                                for name in &presets {
                                    let value = Some(name.clone());
                                    ui.selectable_value(&mut window.preset, value, tr(name));
                                }
                            });
                    });
                    crate::mirror::checkbox(ui, &mut window.shrink, tr("Shrink long text to fit"));
                    ui.horizontal(|ui| {
                        if ui.button(tr("Folder…")).clicked()
                            && let Some(folder) = rfd::FileDialog::new().pick_folder()
                        {
                            window.folder = Some(folder);
                        }
                        match &window.folder {
                            Some(folder) => dim(ui, folder.display().to_string()),
                            None => dim(ui, tr("Choose where the files go").into()),
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let ready = window.folder.is_some();
                        start = ui
                            .add_enabled(ready, dialog::primary(tr("Export")))
                            .clicked();
                        close = ui.add(dialog::secondary(tr("Cancel"))).clicked();
                    });
                }
                Stage::Running(job) => {
                    let done = job.done.load(Ordering::Relaxed);
                    let line = (done + 1).min(rows);
                    ui.label(trf!("Row {line} of {rows}", line, rows));
                    ui.add(egui::ProgressBar::new(done as f32 / rows as f32));
                    ui.add_space(8.0);
                    if dialog::alone(ui, dialog::secondary(tr("Stop"))).clicked() {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                }
                Stage::Done(result) => {
                    match result {
                        Ok(versions) => {
                            let files = versions.files.len();
                            ui.label(trf!("Files written: {files}", files));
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
                    close = dialog::alone(ui, dialog::primary(tr("Close"))).clicked();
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

    #[test]
    fn a_row_can_be_looked_at_in_every_format_before_exporting() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let text = Props {
            text: "Hi {{name}}".into(),
            fill: [0, 0, 0, 255],
            font_size: 200.0,
            ..Props::default()
        };
        let rect = Rect::new(80.0, 80.0, 900.0, 300.0);
        doc.add_layer(LayerKind::Text, feed, rect, text);
        let table = Table::parse(b"name\nAna\nBartholomew\n").unwrap();
        let mut engine = TextEngine::bundled_only();
        let mut look = |row| filled_row(&doc, &table, Path::new(""), row, true, &mut engine, 1.0);
        let (first, problems) = look(0);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(first.len(), doc.formats.len());
        for (_, image) in &first {
            let [width, height] = image.resolution();
            assert!(width <= 200 && height <= 140, "{width} x {height}");
        }
        let (second, _) = look(1);
        assert!(first[0].1.as_raw() != second[0].1.as_raw());
    }
}
