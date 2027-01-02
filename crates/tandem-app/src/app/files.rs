//! New, open, save, images and drag and drop.

use std::path::Path;
use tandem_i18n::{tr, trf};

use eframe::egui::{self};
use tandem_core::{Document, io};

use crate::editor::Tool;
use crate::sample;

use super::data_merge::SPREADSHEETS;
use super::import::{can_import, extension};
use super::*;
use crate::heic;
use crate::palette;

/// Whether a design is big enough for reading it to be noticed, so that it is
/// read in the background with its progress shown.
pub(super) fn is_large(path: &Path) -> bool {
    const LARGE: u64 = 4 << 20;
    std::fs::metadata(path).is_ok_and(|file| file.len() > LARGE)
}

pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".into())
}

impl TandemApp {
    pub(super) fn file_dialog(&self) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new().add_filter(tr("Kinwell design"), &[io::EXTENSION]);
        match self.editor.path.as_ref().and_then(|p| p.parent()) {
            Some(folder) => dialog.set_directory(folder),
            None => dialog,
        }
    }

    /// Returns false when the user cancels or saving fails.
    pub(super) fn save(&mut self, choose: bool) -> bool {
        if !choose && self.editor.changed_outside() {
            self.changed_on_disk = Some(None);
            return false;
        }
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
        // That tab would later save its own design over this one.
        if self.tabs.showing(&path).is_some() {
            self.editor
                .say("That file is open in another tab. Close that tab, or use another name.");
            return false;
        }
        match self.editor.save_to(&path) {
            Ok(()) => {
                self.editor.say("Saved.");
                true
            }
            Err(error) => {
                // A line in the status bar is easily missed, and the design
                // would be taken for saved.
                self.save_failed = Some((error, None));
                false
            }
        }
    }

    /// The dialog for File > Open, which also reads other programs' files.
    fn open_dialog(&self) -> rfd::FileDialog {
        let mut all = io::EXTENSIONS.to_vec();
        all.extend(tandem_import::EXTENSIONS);
        let dialog = rfd::FileDialog::new()
            .add_filter(tr("All designs and images"), &all)
            .add_filter(tr("Kinwell design"), &io::EXTENSIONS)
            .add_filter(tr("Photoshop"), &["psd", "psb"])
            .add_filter(tr("PDF and Illustrator"), &["pdf", "ai"])
            .add_filter("PowerPoint", &["pptx"])
            .add_filter("SVG", &["svg", "svgz"]);
        match self.editor.path.as_ref().and_then(|p| p.parent()) {
            Some(folder) => dialog.set_directory(folder),
            None => dialog,
        }
    }

    /// File > Place: any image or design file, added to the current design.
    pub(super) fn pick_and_place(&mut self, ctx: &egui::Context) {
        let picked = rfd::FileDialog::new()
            .add_filter(
                tr("Images and designs"),
                &[tandem_import::EXTENSIONS, &IMAGE_TYPES].concat(),
            )
            .pick_file();
        let Some(path) = picked else {
            return;
        };
        if IMAGE_TYPES.contains(&extension(&path).as_str()) {
            let data = heic::read_picture(&path);
            self.place_image_or_fill(&path, data, None);
        } else {
            self.import_picture(ctx, path, None);
        }
    }

    /// Designs each open in their own tab. Several files of other kinds
    /// become one design with a format for each.
    pub(super) fn open_paths(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        let (one_by_one, mut others) = opening_order(paths);
        for path in one_by_one {
            self.open_path(ctx, &path);
        }
        if others.len() > 1 {
            self.import_together(ctx, others);
        } else if let Some(path) = others.pop() {
            self.open_path(ctx, &path);
        }
    }

    pub(super) fn open_recent(&mut self, ctx: &egui::Context, at: usize) {
        let Some(path) = self.recent.files().get(at).cloned() else {
            return;
        };
        if path.exists() {
            self.request_leave(ctx, Leaving::OpenPath(path));
        } else {
            self.recent.remove(&path);
            self.editor
                .say(trf!("{path} is no longer there.", path = file_name(&path)));
        }
    }

    /// What was asked for while another file was being read.
    pub(super) fn open_waiting(&mut self, ctx: &egui::Context) {
        while self.importing.is_none() {
            let Some(mut paths) = self.waiting.pop_front() else {
                return;
            };
            if paths.len() > 1 {
                self.import_together(ctx, paths);
            } else if let Some(path) = paths.pop() {
                self.open_path(ctx, &path);
            }
        }
    }

    pub(super) fn open_path(&mut self, ctx: &egui::Context, path: &Path) {
        // One file is read at a time, and this one may depend on that one.
        if self.importing.is_some() {
            self.waiting.push_back(vec![path.to_path_buf()]);
            return;
        }
        if palette::is_palette(path) {
            palette::open(&mut self.editor, path);
            return;
        }
        if extension(path) == brand_file::EXTENSION {
            self.open_brand(path);
            return;
        }
        if SPREADSHEETS.contains(&extension(path).as_str()) {
            self.open_spreadsheet(path);
            return;
        }
        if can_import(path) {
            self.import_design(ctx, path.to_path_buf());
            return;
        }
        if self.show_open_file(path) {
            return;
        }
        if is_large(path) {
            self.read_design(ctx, path.to_path_buf());
            return;
        }
        match io::open(path) {
            Ok(doc) => self.show_design(doc, path),
            Err(error) => self.editor.say(trf!("Could not open: {error}", error)),
        }
    }

    /// Puts a design that was read from `path` in a tab of its own.
    pub(super) fn show_design(&mut self, doc: Document, path: &Path) {
        self.make_room();
        self.editor.replace_document(doc, Some(path.to_path_buf()));
        self.canvas.reset();
        self.check_fonts();
    }

    pub(super) fn leave(&mut self, ctx: &egui::Context, leaving: Leaving) {
        match leaving {
            // The design stays until another is made or opened.
            Leaving::New => self.start = Some(Default::default()),
            Leaving::Sample => {
                self.make_room();
                self.editor.replace_document(sample::document(), None);
                self.canvas.reset();
            }
            Leaving::Template => {
                if let Some(document) = self.chosen_template.take() {
                    self.make_room();
                    self.editor.replace_document(document, None);
                    self.canvas.reset();
                }
            }
            Leaving::Open => {
                if let Some(paths) = self.open_dialog().pick_files() {
                    self.open_paths(ctx, paths);
                }
            }
            Leaving::OpenPath(path) => self.open_path(ctx, &path),
            Leaving::OpenTogether(paths) => self.import_together(ctx, paths),
            Leaving::CloseTab => self.close_tab(),
            Leaving::Quit => {
                // Every design with unsaved work is asked about in turn.
                if self.tabs.unsaved().is_some() {
                    // What is still unsaved here was just given up.
                    if self.editor.dirty {
                        self.close_tab();
                    }
                    if let Some(tab) = self.tabs.unsaved() {
                        self.switch_tab(tab);
                    }
                    if self.editor.dirty {
                        self.leaving = Some(Leaving::Quit);
                        return;
                    }
                }
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Asks first if unsaved work would be lost. Opening another design keeps
    /// this one in its tab, so only closing and quitting can lose any.
    pub(super) fn request_leave(&mut self, ctx: &egui::Context, leaving: Leaving) {
        self.canvas.finish_text_editing(&mut self.editor);
        let closing = matches!(leaving, Leaving::CloseTab | Leaving::Quit);
        if closing && self.editor.dirty {
            self.leaving = Some(leaving);
        } else {
            self.leave(ctx, leaving);
        }
    }

    pub(super) fn pick_image(&self) -> Option<(PathBuf, Result<Vec<u8>, String>)> {
        let path = rfd::FileDialog::new()
            .add_filter(tr("Images"), &IMAGE_TYPES)
            .pick_file()?;
        let data = heic::read_picture(&path);
        Some((path, data))
    }

    pub(super) fn place_image(
        &mut self,
        name: &str,
        data: Result<Vec<u8>, String>,
        at: Option<(f32, f32)>,
    ) {
        let result = data.and_then(|data| self.editor.add_image(name, data, at));
        self.placed(name, result);
    }

    /// Places an image file inside the selected shape when there is one for it,
    /// and on its own otherwise.
    pub(super) fn place_image_or_fill(
        &mut self,
        path: &Path,
        data: Result<Vec<u8>, String>,
        at: Option<(f32, f32)>,
    ) {
        let name = &file_name(path);
        let frame = self.editor.frame_for(at);
        let cut = data.as_deref().is_ok_and(tandem_import::is_cut_off_jpeg);
        let mut smaller = false;
        let data = data.map(|data| match tandem_core::asset::shrunk(&data) {
            Some(shrunk) => {
                smaller = true;
                shrunk
            }
            None => data,
        });
        let picture = data.as_deref().ok().map(linked::key);
        let result = data.and_then(|data| match frame {
            Some(frame) => self.editor.fill_frame(frame, name, data),
            None => self.editor.add_image(name, data, at),
        });
        if result.is_ok() {
            if let Some(picture) = picture {
                self.links.add(picture, path);
            }
            if cut || smaller {
                self.tell_changed(name.to_owned(), cut, smaller);
            }
        }
        self.placed(name, result);
    }

    fn placed(&mut self, name: &str, result: Result<tandem_core::LayerId, String>) {
        if let Err(error) = result {
            self.editor
                .say(trf!("Could not place {name}: {error}", name, error));
        }
        self.editor.tool = Tool::Move;
    }

    pub(super) fn replace_image(&mut self) {
        let Some((path, data)) = self.pick_image() else {
            return;
        };
        let cut = data.as_deref().is_ok_and(tandem_import::is_cut_off_jpeg);
        let mut smaller = false;
        let data = data.map(|data| match tandem_core::asset::shrunk(&data) {
            Some(shrunk) => {
                smaller = true;
                shrunk
            }
            None => data,
        });
        let name = file_name(&path);
        match data.and_then(|d| tandem_core::Asset::decode(&name, d)) {
            Ok(asset) => {
                self.links.add(linked::key(&asset.data), &path);
                if cut || smaller {
                    self.tell_changed(name, cut, smaller);
                }
                self.editor.replace_selected_image(asset);
            }
            Err(error) => self.editor.say(error),
        }
    }

    /// Designs the system asks us to open, such as a double-click in Finder.
    pub(super) fn system_opened_files(&mut self, ctx: &egui::Context) {
        let mut paths = tandem_macos_open::take_opened_files();
        if paths.len() > 1 && paths.iter().all(|p| can_import(p)) {
            self.request_leave(ctx, Leaving::OpenTogether(paths));
            return;
        }
        // One design is open at a time, so the last of several wins.
        let Some(path) = paths.pop() else {
            return;
        };
        // A path typed on the command line can arrive both ways.
        let same = |open: &Path| matches!((open.canonicalize(), path.canonicalize()), (Ok(a), Ok(b)) if a == b);
        if !self.editor.path.as_deref().is_some_and(same) {
            self.request_leave(ctx, Leaving::OpenPath(path));
        }
    }

    pub(super) fn dropped_files(&mut self, ctx: &egui::Context, pointer: Option<egui::Pos2>) {
        let files = ctx.input(|i| i.raw.dropped_files.clone());
        let at = pointer.and_then(|p| self.canvas.drop_target(&self.editor.doc, p));
        // Several designs dropped at once become the formats of one.
        let paths: Vec<PathBuf> = files.iter().map(|f| f.path().to_path_buf()).collect();
        let opens = |path: &PathBuf| {
            let extension = extension(path);
            matches!(extension.as_str(), "psd" | "psb" | "pptx")
                || (at.is_none() && can_import(path) && !IMAGE_TYPES.contains(&extension.as_str()))
        };
        if paths.len() > 1 && paths.iter().all(opens) {
            self.request_leave(ctx, Leaving::OpenTogether(paths));
            return;
        }
        for file in files {
            let path = file.path().to_path_buf();
            let extension = extension(&path);
            let at = pointer.and_then(|p| self.canvas.drop_target(&self.editor.doc, p));
            let layered = matches!(extension.as_str(), "psd" | "psb" | "pptx");
            if palette::is_palette(&path) {
                palette::open(&mut self.editor, &path);
            } else if extension == brand_file::EXTENSION {
                self.open_brand(&path);
            } else if SPREADSHEETS.contains(&extension.as_str()) {
                self.open_spreadsheet(&path);
            } else if io::EXTENSIONS.contains(&extension.as_str()) || layered {
                self.request_leave(ctx, Leaving::OpenPath(path));
            } else if IMAGE_TYPES.contains(&extension.as_str()) {
                if let Some((format, ..)) = at {
                    self.editor.active = format;
                }
                let data = if heic::needs_system_codec(&path) {
                    heic::read_picture(&path)
                } else {
                    file.bytes()
                };
                self.place_image_or_fill(&path, data, at.map(|a| (a.1, a.2)));
            } else if can_import(&path) {
                // Onto an artboard places the file; anywhere else opens it.
                match at {
                    Some(_) => self.import_picture(ctx, path, at),
                    None => self.request_leave(ctx, Leaving::OpenPath(path)),
                }
            } else {
                self.editor
                    .say("Drop a Kinwell, Photoshop, PDF, Illustrator or SVG design, or an image.");
            }
        }
    }
}

/// Where files being dragged in, or just dropped, are. The system is asked,
/// because the window hears of no pointer movement during such a drag.
pub(super) fn file_drag_position(
    ctx: &egui::Context,
    window: &eframe::Frame,
) -> Option<egui::Pos2> {
    let (dragging, scale, last) = ctx.input(|i| {
        (
            !i.raw.dropped_files.is_empty() || !i.raw.hovered_files.is_empty(),
            i.viewport().native_pixels_per_point.unwrap_or(1.0),
            i.pointer.latest_pos(),
        )
    });
    if !dragging {
        return None;
    }
    // Keep following it while it hovers.
    ctx.request_repaint();
    tandem_cursor::position(window, scale)
        .map(|(x, y)| egui::pos2(x, y) / ctx.zoom_factor())
        .or(last)
}

/// Whether anything being dragged in would be placed into a format, and not
/// opened as a design of its own.
pub(super) fn placeable_hovering(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        i.raw.hovered_files.iter().any(|f| {
            f.path.as_deref().is_some_and(|path| {
                let extension = extension(path);
                !matches!(extension.as_str(), "psd" | "psb" | "pptx")
                    && (IMAGE_TYPES.contains(&extension.as_str()) || can_import(path))
            })
        })
    })
}

/// The files opened one at a time, in order, and the ones from other software.
/// Palettes, brand files and spreadsheets go into a design, so they follow the
/// designs.
fn opening_order(paths: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let goes_into = |p: &PathBuf| {
        let extension = extension(p);
        let extension = extension.as_str();
        palette::is_palette(p)
            || extension == brand_file::EXTENSION
            || SPREADSHEETS.contains(&extension)
    };
    let (mut with, rest): (Vec<_>, Vec<_>) = paths.into_iter().partition(goes_into);
    let (others, mut designs): (Vec<_>, Vec<_>) = rest.into_iter().partition(|p| can_import(p));
    designs.append(&mut with);
    (designs, others)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn designs_open_first_and_other_files_stay_together() {
        let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        let (one_by_one, others) = opening_order(paths(&[
            "prices.csv",
            "feed.kinwell",
            "more.XLSX",
            "art.svg",
            "old.tandem",
            "photo.png",
        ]));
        assert_eq!(
            one_by_one,
            paths(&["feed.kinwell", "old.tandem", "prices.csv", "more.XLSX"])
        );
        assert_eq!(others, paths(&["art.svg", "photo.png"]));
    }
}
