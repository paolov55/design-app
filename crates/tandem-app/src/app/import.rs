//! Opening and placing files made in other design software. They are read in the
//! background, because a large one takes a while.

use super::dialog;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use tandem_i18n::{tr, trf};

use eframe::egui::{self};
use tandem_core::asset::Reading;
use tandem_core::{Document, FormatId, TextEngine, io};
use tandem_import::{Flattened, Note, Opened};

use crate::editor::Tool;
use crate::theme;

use super::*;

/// Lower case extension, or nothing.
pub(super) fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub(super) fn can_import(path: &Path) -> bool {
    tandem_import::EXTENSIONS.contains(&extension(path).as_str())
}

pub(super) enum Imported {
    /// A design of our own, large enough to be read out of the way.
    Saved(Box<Document>, PathBuf),
    Design(Opened),
    /// Several files that became the formats of one design.
    Together(Opened, usize),
    /// A file placed as one picture, and where it is.
    Picture(Flattened, PathBuf),
    /// Layers to add to the design that is open.
    Pasted(Opened),
}

pub(super) struct Importing {
    file: String,
    /// Where a placed picture goes.
    at: Option<(FormatId, f32, f32)>,
    result: Receiver<Result<Imported, String>>,
    /// How far a design has got with its pictures.
    reading: Option<Arc<Reading>>,
}

/// What did not come across exactly, shown once the file is in.
pub(super) struct ImportNotes {
    file: String,
    notes: Vec<Note>,
}

impl TandemApp {
    /// Opens a file from other software as a new design.
    pub(super) fn import_design(&mut self, ctx: &egui::Context, path: PathBuf) {
        // It becomes a new design, so the design's own path never names it.
        self.recent.add(&path);
        self.start_import(ctx, path, None, |path, text| {
            tandem_import::open(path, text).map(Imported::Design)
        });
    }

    /// Opens files as one new design with a format for each.
    pub(super) fn import_together(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        for path in &paths {
            self.recent.add(path);
        }
        if self.importing.is_some() {
            self.waiting.push_back(paths);
            return;
        }
        let count = paths.len();
        let file = trf!("{count} files", count);
        self.read_in_background(ctx, file, None, move |text| {
            tandem_import::open_together(&paths, text)
                .map(|opened| Imported::Together(opened, count))
        });
    }

    /// Adds a file from other software to the current design as one picture.
    pub(super) fn import_picture(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        at: Option<(FormatId, f32, f32)>,
    ) {
        self.start_import(ctx, path, at, |path, text| {
            tandem_import::flatten(path, text).map(|p| Imported::Picture(p, path.into()))
        });
    }

    /// Adds SVG markup from the clipboard, as design tools copy it, to the
    /// active format as editable layers.
    pub(super) fn paste_svg(&mut self, ctx: &egui::Context, markup: String) {
        self.read_in_background(ctx, tr("Pasted SVG").into(), None, move |text| {
            tandem_import::open_bytes(markup.as_bytes(), tr("Pasted SVG"), text)
                .map(Imported::Pasted)
        });
    }

    /// Reads a large design without holding up the window.
    pub(super) fn read_design(&mut self, ctx: &egui::Context, path: PathBuf) {
        let reading = Arc::new(Reading::default());
        let watched = reading.clone();
        let file = files::file_name(&path);
        self.read_in_background(ctx, file, None, move |_| {
            let doc = io::open_watched(&path, &watched)?;
            Ok(Imported::Saved(Box::new(doc), path))
        });
        if let Some(importing) = &mut self.importing {
            importing.reading = Some(reading);
        }
    }

    fn start_import(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        at: Option<(FormatId, f32, f32)>,
        read: fn(&Path, &mut TextEngine) -> Result<Imported, String>,
    ) {
        let file = files::file_name(&path);
        self.read_in_background(ctx, file, at, move |text| read(&path, text));
    }

    fn read_in_background(
        &mut self,
        ctx: &egui::Context,
        file: String,
        at: Option<(FormatId, f32, f32)>,
        read: impl FnOnce(&mut TextEngine) -> Result<Imported, String> + Send + 'static,
    ) {
        let (send, result) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let outcome = read(&mut TextEngine::new());
            // Nobody is listening if the user cancelled.
            let _ = send.send(outcome);
            ctx.request_repaint();
        });
        self.importing = Some(Importing {
            file,
            at,
            result,
            reading: None,
        });
    }

    pub(super) fn poll_import(&mut self) {
        let Some(importing) = &self.importing else {
            return;
        };
        let outcome = match importing.result.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(tr("the file could not be read").into()),
        };
        let Some(Importing {
            file, at, reading, ..
        }) = self.importing.take()
        else {
            return;
        };
        let notes = match outcome {
            Ok(Imported::Saved(document, path)) => {
                self.show_design(*document, &path);
                return;
            }
            Ok(Imported::Design(opened)) => {
                self.make_room();
                self.editor.replace_document(opened.document, None);
                self.editor.name = Path::new(&file)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned());
                self.canvas.reset();
                self.check_fonts();
                without_font_notes(opened.notes)
            }
            Ok(Imported::Together(opened, count)) => {
                self.make_room();
                self.editor.replace_document(opened.document, None);
                self.canvas.reset();
                self.check_fonts();
                self.editor.say(trf!(
                    "Opened {count} files as one design. Layers they share change together.",
                    count
                ));
                without_font_notes(opened.notes)
            }
            Ok(Imported::Pasted(opened)) => {
                self.canvas.finish_text_editing(&mut self.editor);
                self.editor.paste_design(&opened.document);
                self.editor.tool = Tool::Move;
                self.check_fonts();
                without_font_notes(opened.notes)
            }
            Ok(Imported::Picture(picture, path)) => {
                if let Some((format, ..)) = at
                    && self.editor.doc.format(format).is_some()
                {
                    self.editor.active = format;
                }
                let at = at.map(|(_, x, y)| (x, y));
                let linked = super::linked::key(&picture.png);
                let placed = match self.editor.frame_for(at) {
                    Some(frame) => self.editor.fill_frame(frame, &picture.name, picture.png),
                    None => {
                        let size = Some(picture.size);
                        self.editor
                            .add_image_sized(&picture.name, picture.png, at, size)
                    }
                };
                if let Err(error) = placed {
                    self.editor
                        .say(trf!("Could not place {file}: {error}", file, error));
                    return;
                }
                self.links.add(linked, &path);
                self.editor.tool = Tool::Move;
                picture.notes
            }
            Err(error) if reading.is_some() => {
                self.editor.say(trf!("Could not open: {error}", error));
                return;
            }
            Err(error) => {
                self.editor
                    .say(trf!("Could not read {file}: {error}", file, error));
                return;
            }
        };
        if !notes.is_empty() {
            self.import_notes = Some(ImportNotes { file, notes });
        }
    }

    /// Says what is not as the file had it in a picture just placed.
    pub(super) fn tell_changed(&mut self, file: String, cut: bool, smaller: bool) {
        let note = |message: String| Note {
            message,
            layers: Vec::new(),
            missing_font: false,
        };
        let mut notes = Vec::new();
        if cut {
            let message = tr("The file is cut off: part of the picture is missing.");
            notes.push(note(message.into()));
        }
        if smaller {
            let pixels = tandem_core::asset::MAX_SIDE;
            notes.push(note(trf!(
                "The picture was over {pixels} pixels wide or tall, so it was made smaller.",
                pixels
            )));
        }
        self.import_notes = Some(ImportNotes { file, notes });
    }

    pub(super) fn import_dialogs(&mut self, ctx: &egui::Context) {
        if self.importing.is_none() && self.import_notes.is_none() {
            self.links.dialog(ctx, &mut self.editor);
        }
        if let Some(importing) = &self.importing {
            let modal = dialog::modal("importing").show(ctx, |ui| {
                ui.set_width(300.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(trf!("Reading {file}…", file = importing.file));
                });
                if let Some((done, total)) = importing.reading.as_ref().map(|r| r.counts())
                    && total > 0
                {
                    ui.add_space(6.0);
                    ui.add(egui::ProgressBar::new(done as f32 / total as f32));
                }
                ui.add_space(8.0);
                dialog::alone(ui, dialog::secondary(tr("Cancel"))).clicked()
            });
            if modal.inner || modal.should_close() {
                if let Some(reading) = &importing.reading {
                    reading.stop();
                }
                self.importing = None;
                // The files still waiting their turn are given up with it.
                self.waiting.clear();
            }
            return;
        }
        let Some(report) = &self.import_notes else {
            return;
        };
        let enter = super::default_button::entered(ctx, "import-notes");
        let modal = dialog::modal("import-notes").show(ctx, |ui| {
            ui.set_width(440.0);
            let file = &report.file;
            dialog::title(
                ui,
                trf!("{file} came in with some differences", file = file),
            );
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for note in &report.notes {
                        ui.label(&note.message);
                        if !note.layers.is_empty() {
                            ui.label(
                                egui::RichText::new(layer_list(&note.layers)).color(theme::DIM),
                            );
                        }
                        ui.add_space(6.0);
                    }
                });
            ui.add_space(8.0);
            dialog::alone(ui, dialog::primary("OK")).clicked()
        });
        if modal.inner || enter || modal.should_close() {
            self.import_notes = None;
        }
    }
}

/// Missing fonts get a dialog of their own, where they can be replaced.
fn without_font_notes(mut notes: Vec<Note>) -> Vec<Note> {
    notes.retain(|n| !n.missing_font);
    notes
}

/// The first few names, and how many more there are.
fn layer_list(layers: &[String]) -> String {
    const SHOWN: usize = 4;
    let names = tandem_i18n::join(&layers[..layers.len().min(SHOWN)]);
    match layers.len().saturating_sub(SHOWN) {
        0 => names,
        more => trf!("{names} and {more} more", names, more),
    }
}
