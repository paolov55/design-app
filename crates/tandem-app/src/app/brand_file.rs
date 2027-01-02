//! A brand in one file, so that a team can share it: its colours, text styles,
//! saved elements and notes for the assistant. File > Save brand and Open brand.
//!
//! A file holds one brand's own things, or, from a design with no brand, what is
//! for every design. Opening it adds them to this computer under the same brand,
//! so one client's brand never reaches another's designs.

use super::dialog;
use std::fs;
use std::path::{Path, PathBuf};
use tandem_i18n::{tr, trf};

use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use tandem_core::{Clip, Command, Document, Swatch, TextStyle};

use crate::theme;

use super::library::{Element, Library, cleaned, same_name};
use super::*;

/// What a brand file's name ends with.
pub(super) const EXTENSION: &str = "kinwellbrand";
const VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Shared {
    name: String,
    clip: Clip,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct BrandFile {
    /// Tells a brand file from any other, and which version wrote it.
    kinwell_brand: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    brand: Option<String>,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    swatches: Vec<Swatch>,
    #[serde(default)]
    text_styles: Vec<TextStyle>,
    #[serde(default)]
    elements: Vec<Shared>,
}

/// The window that lists what a brand file holds, before it is saved or added.
pub(super) enum Sharing {
    Save(BrandFile),
    Open {
        file: BrandFile,
        /// The names of what is here already and would be replaced.
        replaced: Vec<String>,
        /// Give the open design this brand too.
        use_it: bool,
    },
}

fn value(clip: &Clip) -> serde_json::Value {
    serde_json::to_value(clip).unwrap_or_default()
}

/// Everything about a style but the number it has in one design.
fn look(style: &TextStyle) -> TextStyle {
    TextStyle {
        id: 0,
        ..style.clone()
    }
}

impl BrandFile {
    /// What the open design and the library have for the design's brand. The
    /// design's saved colours and styles come before the kept ones.
    fn gather(library: &mut Library, doc: &Document, notes: String) -> Result<Self, String> {
        library.reload();
        if let Some(problem) = library.problem.clone() {
            return Err(problem);
        }
        let brand = doc.brand.clone();
        let kept = library.own_kit(brand.as_deref());
        let mut swatches = doc.swatches.clone();
        for new in kept.swatches {
            let there = |s: &Swatch| s.color == new.color || same_name(&s.name, &new.name);
            if !swatches.iter().any(there) {
                swatches.push(new);
            }
        }
        let mut text_styles = doc.text_styles.clone();
        for new in kept.text_styles {
            if !text_styles.iter().any(|s| same_name(&s.name, &new.name)) {
                text_styles.push(new);
            }
        }
        let mut elements = Vec::new();
        for element in library.own_elements(brand.as_deref()) {
            let clip = library.open(&element).ok_or_else(|| {
                (library.problem.clone()).unwrap_or_else(|| tr("An element is unreadable.").into())
            })?;
            elements.push(Shared {
                name: element.name,
                clip,
            });
        }
        Ok(BrandFile {
            kinwell_brand: VERSION,
            brand,
            notes,
            swatches,
            text_styles,
            elements,
        })
    }

    fn is_empty(&self) -> bool {
        self.notes.trim().is_empty()
            && self.swatches.is_empty()
            && self.text_styles.is_empty()
            && self.elements.is_empty()
    }

    fn read(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        #[derive(Deserialize)]
        struct Header {
            kinwell_brand: u32,
        }
        let header: Header =
            serde_json::from_slice(&bytes).map_err(|_| tr("it is not a brand file").to_string())?;
        if header.kinwell_brand > VERSION {
            return Err(tr("a newer version of the app saved it").into());
        }
        let mut file: BrandFile = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        file.brand = file.brand.map(|b| cleaned(&b)).filter(|b| !b.is_empty());
        for element in &mut file.elements {
            element.name = cleaned(&element.name);
            if element.name.is_empty() {
                element.name = tr("Element").into();
            }
        }
        Ok(file)
    }

    fn write(&self, path: &Path) -> Result<(), String> {
        // Written in full beside the file first, so that a failure cannot spoil
        // the one already there.
        let mut new = path.as_os_str().to_owned();
        new.push(".new");
        let new = PathBuf::from(new);
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        fs::write(&new, bytes)
            .and_then(|()| fs::rename(&new, path))
            .map_err(|e| {
                let _ = fs::remove_file(&new);
                e.to_string()
            })
    }

    /// The elements here that the file has a different one of the same name for.
    fn replaced_elements(&self, library: &mut Library) -> Vec<Element> {
        let here = library.own_elements(self.brand.as_deref());
        here.into_iter()
            .filter(|element| {
                let coming: Vec<_> = (self.elements.iter())
                    .filter(|s| same_name(&s.name, &element.name))
                    .collect();
                !coming.is_empty()
                    && library.open(element).is_some_and(|clip| {
                        let clip = value(&clip);
                        !coming.iter().any(|s| value(&s.clip) == clip)
                    })
            })
            .collect()
    }

    /// The names of what opening the file would replace on this computer.
    fn replaced(&self, library: &mut Library, notes_here: &str) -> Vec<String> {
        library.reload();
        let kept = library.own_kit(self.brand.as_deref());
        let mut names = Vec::new();
        for old in &kept.swatches {
            let clash = |s: &&Swatch| s.color == old.color || same_name(&s.name, &old.name);
            let mut coming = self.swatches.iter().filter(clash).peekable();
            let same = |s: &Swatch| s.color == old.color && s.name == old.name;
            if coming.peek().is_some() && !coming.any(same) {
                names.push(trf!("colour {name}", name = old.name));
            }
        }
        for old in &kept.text_styles {
            let coming = (self.text_styles.iter()).find(|s| same_name(&s.name, &old.name));
            if coming.is_some_and(|s| look(s) != look(old)) {
                names.push(trf!("text style {name}", name = old.name));
            }
        }
        for old in self.replaced_elements(library) {
            names.push(trf!("element {name}", name = old.name));
        }
        let (here, coming) = (notes_here.trim(), self.notes.trim());
        if !here.is_empty() && !coming.is_empty() && here != coming {
            names.push(tr("the notes for the assistant").into());
        }
        names
    }

    /// Adds the colours, styles and elements to the library under `brand`. An
    /// element of the same name takes the place of the one here, which is only
    /// removed once the new one is saved.
    fn install(&self, library: &mut Library, brand: Option<&str>) -> Result<(), String> {
        library.problem = None;
        library.reload();
        let problem = |library: &Library| library.problem.clone().map_or(Ok(()), Err);
        problem(library)?;
        library.keep(brand, &self.swatches, &self.text_styles);
        problem(library)?;

        let here = library.own_elements(brand);
        let mut unchanged = Vec::new();
        let mut old = Vec::new();
        for element in here {
            if !(self.elements.iter()).any(|s| same_name(&s.name, &element.name)) {
                continue;
            }
            let clip = library.open(&element).map(|c| value(&c));
            let same = (self.elements.iter().enumerate()).find(|(at, s)| {
                !unchanged.contains(at)
                    && same_name(&s.name, &element.name)
                    && clip.as_ref() == Some(&value(&s.clip))
            });
            match same {
                Some((at, _)) => unchanged.push(at),
                None => old.push(element),
            }
        }
        for (at, shared) in self.elements.iter().enumerate() {
            if !unchanged.contains(&at) {
                library.add(&shared.name, brand, &shared.clip);
                problem(library)?;
            }
        }
        for element in old {
            library.remove(&element);
            problem(library)?;
        }
        Ok(())
    }

    /// One line for each kind of thing the file holds.
    fn contents(&self) -> Vec<String> {
        const SHOWN: usize = 8;
        let line = |what: &str, names: Vec<&str>| {
            (!names.is_empty()).then(|| {
                let more = names.len().saturating_sub(SHOWN);
                let mut list = tandem_i18n::join(&names[..names.len() - more]);
                if more > 0 {
                    list = trf!("{list} and {more} more", list, more);
                }
                trf!("{what} ({names}): {list}", what, names = names.len(), list)
            })
        };
        let mut lines: Vec<String> = [
            line(
                tr("Colours"),
                self.swatches.iter().map(|s| &*s.name).collect(),
            ),
            line(
                tr("Text styles"),
                self.text_styles.iter().map(|s| &*s.name).collect(),
            ),
            line(
                tr("Elements"),
                self.elements.iter().map(|s| &*s.name).collect(),
            ),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !self.notes.trim().is_empty() {
            lines.push(tr("Notes for the assistant").into());
        }
        lines
    }
}

impl TandemApp {
    /// File > Save brand: shows what the file will hold.
    pub(super) fn save_brand(&mut self) {
        self.canvas.finish_text_editing(&mut self.editor);
        let notes = match &self.editor.doc.brand {
            Some(name) => self.ai.notes_of(name),
            None => String::new(),
        };
        match BrandFile::gather(self.panels.library.library(), &self.editor.doc, notes) {
            Ok(file) if file.is_empty() => self.editor.say(
                "There is nothing to share yet. Save a colour, a text style or an element to the \
                 library first.",
            ),
            Ok(file) => self.sharing = Some(Sharing::Save(file)),
            Err(e) => self
                .editor
                .say(trf!("The brand could not be saved: {e}", e)),
        }
    }

    /// File > Open brand.
    pub(super) fn pick_brand_file(&mut self) {
        let picked = rfd::FileDialog::new()
            .add_filter(tr("Brand"), &[EXTENSION])
            .pick_file();
        if let Some(path) = picked {
            self.open_brand(&path);
        }
    }

    /// Reads a brand file and shows what it would add.
    pub(super) fn open_brand(&mut self, path: &Path) {
        let file = match BrandFile::read(path) {
            Ok(file) => file,
            Err(e) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                self.editor.say(trf!(
                    "Could not open {to_string_lossy}: {e}.",
                    to_string_lossy = name.to_string_lossy(),
                    e
                ));
                return;
            }
        };
        let notes = match &file.brand {
            Some(name) => self.ai.notes_of(name),
            None => String::new(),
        };
        let replaced = file.replaced(self.panels.library.library(), &notes);
        // A design of another brand keeps it unless asked.
        let use_it = self.editor.doc.brand.is_none();
        self.sharing = Some(Sharing::Open {
            file,
            replaced,
            use_it,
        });
    }

    fn write_brand(&mut self, file: &BrandFile) {
        let name = file.brand.as_deref().unwrap_or(tr("Shared brand"));
        // Characters that a file name cannot hold on every system.
        let name = name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "-");
        let picked = rfd::FileDialog::new()
            .add_filter(tr("Brand"), &[EXTENSION])
            .set_file_name(format!("{name}.{EXTENSION}"))
            .save_file();
        let Some(path) = picked else {
            return;
        };
        match file.write(&path) {
            Ok(()) => self.editor.say(trf!(
                "Saved. On another computer, use File > Open brand on {name}.{extension}.",
                name,
                extension = EXTENSION
            )),
            Err(e) => self
                .editor
                .say(trf!("The brand could not be saved: {e}", e)),
        }
    }

    fn add_brand(&mut self, file: &BrandFile, use_it: bool) {
        let brand = match &file.brand {
            Some(name) => match self.ai.take_brand(name, &file.notes) {
                Ok(name) => Some(name),
                Err(e) => return self.editor.say(e),
            },
            None => None,
        };
        if let Err(e) = file.install(self.panels.library.library(), brand.as_deref()) {
            self.editor.say(e);
            return;
        }
        if use_it && brand.is_some() && !self.ai.is_busy() && brand != self.editor.doc.brand {
            self.editor.run_step([Command::SetBrand {
                brand: brand.clone(),
            }]);
        }
        self.editor.say(match brand {
            Some(name) => trf!("{name} is now on this computer.", name),
            None => tr("The colours, styles and elements are now on this computer.").into(),
        });
    }

    pub(super) fn brand_dialog(&mut self, ctx: &egui::Context) {
        let Some(sharing) = &mut self.sharing else {
            return;
        };
        let busy = self.ai.is_busy();
        let design_brand = self.editor.doc.brand.clone();
        let mut choice = None;
        let modal = dialog::modal("brand-file").show(ctx, |ui| {
            ui.set_width(380.0);
            let heading = |ui: &mut egui::Ui, text: String| {
                dialog::title(ui, text);
                ui.add_space(6.0);
            };
            let lines = |ui: &mut egui::Ui, file: &BrandFile| {
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for line in file.contents() {
                            ui.label(line);
                        }
                    });
            };
            let go = match sharing {
                Sharing::Save(file) => {
                    match &file.brand {
                        Some(name) => heading(ui, trf!("Share the brand {name}", name)),
                        None => heading(ui, tr("Share colours, styles and elements").into()),
                    }
                    lines(ui, file);
                    if file.brand.is_none() {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(tr(
                                "This design has no brand, so the file holds what is for every \
                                 design.",
                            ))
                            .color(theme::DIM),
                        );
                    }
                    tr("Save…")
                }
                Sharing::Open {
                    file,
                    replaced,
                    use_it,
                } => {
                    match &file.brand {
                        Some(name) => heading(ui, trf!("Add the brand {name}", name)),
                        None => heading(ui, tr("Add shared colours, styles and elements").into()),
                    }
                    lines(ui, file);
                    if !replaced.is_empty() {
                        ui.add_space(6.0);
                        let names = tandem_i18n::join(replaced);
                        ui.label(
                            RichText::new(trf!("Replaces yours: {names}.", names))
                                .color(theme::LOCAL),
                        );
                    }
                    if let Some(name) = &file.brand
                        && !design_brand.as_ref().is_some_and(|d| same_name(d, name))
                    {
                        ui.add_space(6.0);
                        ui.add_enabled(
                            !busy,
                            egui::Checkbox::new(use_it, tr("Use it in this design")),
                        );
                    }
                    tr("Add to this computer")
                }
            };
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(dialog::primary(go)).clicked() {
                    choice = Some(true);
                }
                if ui.add(dialog::secondary(tr("Cancel"))).clicked() {
                    choice = Some(false);
                }
            });
        });
        if choice.is_none() && modal.should_close() {
            choice = Some(false);
        }
        let Some(go) = choice else {
            return;
        };
        match self.sharing.take() {
            Some(Sharing::Save(file)) if go => self.write_brand(&file),
            Some(Sharing::Open { file, use_it, .. }) if go => self.add_brand(&file, use_it),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Asset, LayerKind, Props, Rect};

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tandem-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A design of `brand` with a saved colour, and a picture ready to save.
    fn design(brand: Option<&str>) -> (Document, Clip) {
        let mut doc = Document::new_social();
        doc.brand = brand.map(str::to_owned);
        doc.add_swatch("Green", [23, 60, 54, 255]);
        let mut data = Vec::new();
        {
            let mut png = png::Encoder::new(&mut data, 4, 4);
            png.set_color(png::ColorType::Rgb);
            let mut png = png.write_header().unwrap();
            png.write_image_data(&[200; 48]).unwrap();
        }
        let asset = doc.add_asset(Asset::decode("logo", data).unwrap());
        let feed = doc.formats[0].id;
        let id = doc.add_layer(
            LayerKind::Image,
            feed,
            Rect::new(10.0, 10.0, 40.0, 40.0),
            Props {
                asset: Some(asset),
                ..Props::default()
            },
        );
        let clip = doc.copy(&[id]);
        (doc, clip)
    }

    #[test]
    fn a_brand_goes_to_another_computer_and_only_that_brand() {
        let (here, there) = (folder("brand-here"), folder("brand-there"));
        let (doc, clip) = design(Some("Acme"));
        let mut mine = Library::load(Some(here.clone()));
        mine.add("Logo", Some("Acme"), &clip);
        mine.add("Theirs", Some("Borealis"), &clip);
        mine.add("Everyone's", None, &clip);
        let kept = Swatch {
            id: 90,
            name: "Sand".into(),
            color: [200, 180, 150, 255],
        };
        mine.keep(Some("acme"), std::slice::from_ref(&kept), &[]);

        let file = BrandFile::gather(&mut mine, &doc, "Be brief.".into()).unwrap();
        assert_eq!(
            file.contents(),
            [
                "Colours (2): Green, Sand",
                "Elements (1): Logo",
                "Notes for the assistant"
            ]
        );
        let path = here.join(format!("Acme.{EXTENSION}"));
        file.write(&path).unwrap();
        let read = BrandFile::read(&path).unwrap();

        let mut other = Library::load(Some(there.clone()));
        assert_eq!(read.replaced(&mut other, ""), Vec::<String>::new());
        read.install(&mut other, Some("Acme")).unwrap();
        // Opening the same file again changes nothing.
        assert_eq!(read.replaced(&mut other, "Be brief."), Vec::<String>::new());
        let first = other.own_elements(Some("Acme"));
        read.install(&mut other, Some("Acme")).unwrap();
        assert_eq!(other.own_elements(Some("Acme")), first);
        assert_eq!(first.len(), 1);
        assert_eq!(other.kit(Some("Acme")).swatches.len(), 2);
        assert!(other.kit(Some("Borealis")).swatches.is_empty());
        assert!(other.elements().iter().all(|e| !e.suits(Some("Borealis"))));
        let opened = other.open(&first[0]).unwrap();
        assert_eq!(opened.assets.len(), 1);
        let _ = fs::remove_dir_all(&here);
        let _ = fs::remove_dir_all(&there);
    }

    #[test]
    fn a_newer_brand_file_replaces_what_has_the_same_name_and_says_so() {
        let folder = folder("brand-newer");
        let (doc, clip) = design(Some("Acme"));
        let mut library = Library::load(Some(folder.clone()));
        let mut moved = clip.clone();
        moved.layers[0].name = "Old".into();
        library.add("logo", Some("Acme"), &moved);
        library.add("Stamp", Some("Acme"), &clip);
        library.keep(
            Some("Acme"),
            &[Swatch {
                id: 1,
                name: "Green".into(),
                color: [0, 200, 0, 255],
            }],
            &[],
        );
        let file = BrandFile {
            kinwell_brand: VERSION,
            brand: Some("Acme".into()),
            notes: "New notes".into(),
            swatches: doc.swatches.clone(),
            elements: vec![Shared {
                name: "Logo".into(),
                clip,
            }],
            ..BrandFile::default()
        };
        assert_eq!(
            file.replaced(&mut library, "Old notes"),
            [
                "colour Green",
                "element logo",
                "the notes for the assistant"
            ]
        );
        file.install(&mut library, Some("Acme")).unwrap();
        let names: Vec<_> = library.elements().iter().map(|e| e.name.clone()).collect();
        assert_eq!(names, ["Logo", "Stamp"]);
        let colours = library.own_kit(Some("Acme")).swatches;
        assert_eq!(colours.len(), 1);
        assert_eq!(colours[0].color, [23, 60, 54, 255]);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_design_with_no_brand_shares_only_what_is_for_every_design() {
        let folder = folder("brand-none");
        let (doc, clip) = design(None);
        let mut library = Library::load(Some(folder.clone()));
        library.add("Arrow", None, &clip);
        library.add("Logo", Some("Acme"), &clip);
        let file = BrandFile::gather(&mut library, &doc, String::new()).unwrap();
        assert_eq!(
            file.contents(),
            ["Colours (1): Green", "Elements (1): Arrow"]
        );

        let path = folder.join("other.json");
        fs::write(&path, "{\"formats\":[]}").unwrap();
        assert_eq!(
            BrandFile::read(&path).unwrap_err(),
            "it is not a brand file"
        );
        fs::write(&path, "{\"kinwell_brand\":2}").unwrap();
        assert!(BrandFile::read(&path).unwrap_err().contains("newer"));
        let _ = fs::remove_dir_all(&folder);
    }
}
