//! New, open, save, images, export and drag and drop.

use std::path::Path;

use eframe::egui::{self};
use tandem_core::{Document, FormatId, io};

use crate::editor::Tool;
use crate::sample;

use super::import::{can_import, extension};
use super::*;

pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".into())
}

impl TandemApp {
    pub(super) fn file_dialog(&self) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new().add_filter("Tandem design", &[io::EXTENSION]);
        match self.editor.path.as_ref().and_then(|p| p.parent()) {
            Some(folder) => dialog.set_directory(folder),
            None => dialog,
        }
    }

    /// Returns false when the user cancels or saving fails.
    pub(super) fn save(&mut self, choose: bool) -> bool {
        let path = match &self.editor.path {
            Some(path) if !choose => Some(path.clone()),
            _ => self
                .file_dialog()
                .set_file_name(format!("{}.{}", self.editor.stem(), io::EXTENSION))
                .save_file(),
        };
        let Some(path) = path else {
            return false;
        };
        match self.editor.save_to(&path) {
            Ok(()) => {
                self.editor.say("Saved.");
                true
            }
            Err(error) => {
                self.editor.say(format!("Could not save: {error}"));
                false
            }
        }
    }

    /// The dialog for File > Open, which also reads other programs' files.
    fn open_dialog(&self) -> rfd::FileDialog {
        let mut all = vec![io::EXTENSION];
        all.extend(tandem_import::EXTENSIONS);
        let dialog = rfd::FileDialog::new()
            .add_filter("All designs and images", &all)
            .add_filter("Tandem design", &[io::EXTENSION])
            .add_filter("Photoshop", &["psd", "psb"])
            .add_filter("SVG", &["svg", "svgz"]);
        match self.editor.path.as_ref().and_then(|p| p.parent()) {
            Some(folder) => dialog.set_directory(folder),
            None => dialog,
        }
    }

    /// File > Place: any image or design file, added to the current design.
    pub(super) fn pick_and_place(&mut self, ctx: &egui::Context) {
        let picked = rfd::FileDialog::new()
            .add_filter("Images and designs", tandem_import::EXTENSIONS)
            .pick_file();
        let Some(path) = picked else {
            return;
        };
        if IMAGE_TYPES.contains(&extension(&path).as_str()) {
            let data = std::fs::read(&path).map_err(|e| e.to_string());
            self.place_image(&file_name(&path), data, None);
        } else {
            self.import_picture(ctx, path, None);
        }
    }

    pub(super) fn open_path(&mut self, ctx: &egui::Context, path: &Path) {
        if can_import(path) {
            self.import_design(ctx, path.to_path_buf());
            return;
        }
        match self.editor.open(path) {
            Ok(()) => self.canvas.reset(),
            Err(error) => self.editor.say(format!("Could not open: {error}")),
        }
    }

    pub(super) fn leave(&mut self, ctx: &egui::Context, leaving: Leaving) {
        match leaving {
            Leaving::New => {
                self.editor.replace_document(Document::new_social(), None);
                self.canvas.reset();
            }
            Leaving::Sample => {
                self.editor.replace_document(sample::document(), None);
                self.canvas.reset();
            }
            Leaving::Template => {
                if let Some(document) = self.chosen_template.take() {
                    self.editor.replace_document(document, None);
                    self.canvas.reset();
                }
            }
            Leaving::Open => {
                if let Some(path) = self.open_dialog().pick_file() {
                    self.open_path(ctx, &path);
                }
            }
            Leaving::OpenPath(path) => self.open_path(ctx, &path),
            Leaving::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Asks first if there is unsaved work.
    pub(super) fn request_leave(&mut self, ctx: &egui::Context, leaving: Leaving) {
        self.canvas.finish_text_editing(&mut self.editor);
        if self.editor.dirty {
            self.leaving = Some(leaving);
        } else {
            self.leave(ctx, leaving);
        }
    }

    pub(super) fn pick_image(&self) -> Option<(String, Result<Vec<u8>, String>)> {
        let path = rfd::FileDialog::new()
            .add_filter("Images", &IMAGE_TYPES)
            .pick_file()?;
        let name = file_name(&path);
        Some((name, std::fs::read(&path).map_err(|e| e.to_string())))
    }

    pub(super) fn place_image(
        &mut self,
        name: &str,
        data: Result<Vec<u8>, String>,
        at: Option<(f32, f32)>,
    ) {
        let result = data.and_then(|data| self.editor.add_image(name, data, at));
        if let Err(error) = result {
            self.editor.say(format!("Could not place {name}: {error}"));
        }
        self.editor.tool = Tool::Move;
    }

    pub(super) fn replace_image(&mut self) {
        let Some((name, data)) = self.pick_image() else {
            return;
        };
        match data.and_then(|d| tandem_core::Asset::decode(&name, d)) {
            Ok(asset) => {
                self.editor.replace_selected_image(asset);
            }
            Err(error) => self.editor.say(error),
        }
    }

    pub(super) fn export(&mut self, only: Option<FormatId>) {
        let Some(folder) = rfd::FileDialog::new()
            .set_title("Choose a folder for the PNG files")
            .pick_folder()
        else {
            return;
        };
        let mut doc = self.editor.doc.clone();
        if let Some(only) = only {
            doc.formats.retain(|f| f.id == only);
        }
        let stem = self.editor.stem();
        match io::export_png(&doc, &mut self.editor.text, &folder, &stem, 1.0) {
            Ok(files) => self.editor.say(format!(
                "Exported {} PNG file{} to {}",
                files.len(),
                if files.len() == 1 { "" } else { "s" },
                folder.display()
            )),
            Err(error) => self.editor.say(format!("Export failed: {error}")),
        }
    }

    /// Designs the system asks us to open, such as a double-click in Finder.
    pub(super) fn system_opened_files(&mut self, ctx: &egui::Context) {
        // One design is open at a time, so the last of several wins.
        let Some(path) = tandem_macos_open::take_opened_files().pop() else {
            return;
        };
        // A path typed on the command line can arrive both ways.
        let same = |open: &Path| matches!((open.canonicalize(), path.canonicalize()), (Ok(a), Ok(b)) if a == b);
        if !self.editor.path.as_deref().is_some_and(same) {
            self.request_leave(ctx, Leaving::OpenPath(path));
        }
    }

    pub(super) fn dropped_files(&mut self, ctx: &egui::Context) {
        let (files, pointer) = ctx.input(|i| (i.raw.dropped_files.clone(), i.pointer.latest_pos()));
        for file in files {
            let path = file.path().to_path_buf();
            let extension = extension(&path);
            let at = pointer.and_then(|p| self.canvas.drop_target(&self.editor.doc, p));
            let layered = matches!(extension.as_str(), "psd" | "psb");
            if extension == io::EXTENSION || layered {
                self.request_leave(ctx, Leaving::OpenPath(path));
            } else if IMAGE_TYPES.contains(&extension.as_str()) {
                if let Some((format, ..)) = at {
                    self.editor.active = format;
                }
                self.place_image(&file_name(&path), file.bytes(), at.map(|a| (a.1, a.2)));
            } else if can_import(&path) {
                // Onto an artboard places the file; anywhere else opens it.
                match at {
                    Some(_) => self.import_picture(ctx, path, at),
                    None => self.request_leave(ctx, Leaving::OpenPath(path)),
                }
            } else {
                self.editor
                    .say("Drop a Tandem, Photoshop or SVG design, or an image.");
            }
        }
    }
}
