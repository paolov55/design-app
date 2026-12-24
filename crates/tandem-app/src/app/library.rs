//! Logos and other elements saved to use in any design. Each one is a file on
//! this computer, so that saving one never rewrites the others.
//!
//! An element saved from a design that has a brand belongs to that brand and is
//! offered only to its designs, so one client's logo never turns up in another's.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tandem_core::Clip;

const ENDING: &str = ".element.json";
const MAX_NAME_CHARS: usize = 60;

#[derive(Serialize, Deserialize)]
struct Stored<C> {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    brand: Option<String>,
    clip: C,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub file: PathBuf,
    pub name: String,
    pub brand: Option<String>,
}

impl Element {
    /// Whether a design of `brand` is offered this element.
    pub fn suits(&self, brand: Option<&str>) -> bool {
        match (&self.brand, brand) {
            (None, _) => true,
            (Some(own), Some(design)) => own.to_lowercase() == design.to_lowercase(),
            (Some(_), None) => false,
        }
    }
}

#[derive(Default)]
pub struct Library {
    /// Missing if this system has no folder for the app's files.
    folder: Option<PathBuf>,
    elements: Vec<Element>,
    /// Why the last read or write failed, in words for the person.
    pub problem: Option<String>,
}

fn cleaned(name: &str) -> String {
    let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
    name.trim_end().to_string()
}

impl Library {
    pub fn load(folder: Option<PathBuf>) -> Self {
        let mut library = Library {
            folder,
            ..Library::default()
        };
        library.reload();
        library
    }

    /// Next to the app's other files.
    pub fn default_folder() -> Option<PathBuf> {
        let recovery = crate::app::recovery_folder()?;
        Some(recovery.parent()?.join("library"))
    }

    /// In the order of their names.
    pub fn elements(&self) -> &[Element] {
        &self.elements
    }

    pub fn reload(&mut self) {
        self.elements.clear();
        let Some(folder) = &self.folder else {
            return;
        };
        let Ok(files) = fs::read_dir(folder) else {
            return;
        };
        for file in files.filter_map(Result::ok).map(|f| f.path()) {
            if !file.to_string_lossy().ends_with(ENDING) {
                continue;
            }
            // The name and brand only: the pictures are decoded when used.
            let header = fs::read(&file).ok().and_then(|bytes| {
                serde_json::from_slice::<Stored<serde::de::IgnoredAny>>(&bytes).ok()
            });
            match header {
                Some(h) => self.elements.push(Element {
                    file,
                    name: h.name,
                    brand: h.brand,
                }),
                None => self.problem = Some("Some saved elements could not be read.".into()),
            }
        }
        self.elements
            .sort_by_key(|e| (e.name.to_lowercase(), e.file.clone()));
    }

    /// Writes in full beside the file first, so a crash cannot cut it short.
    fn write(&mut self, file: PathBuf, stored: &Stored<&Clip>) {
        let write = || {
            if let Some(folder) = file.parent() {
                fs::create_dir_all(folder)?;
            }
            let new = file.with_extension("new");
            fs::write(&new, serde_json::to_vec(stored)?)?;
            fs::rename(new, &file)
        };
        self.problem = write()
            .err()
            .map(|e: std::io::Error| format!("The element could not be saved: {e}"));
    }

    /// Saves layers under a name, for the designs of `brand` or for all of them.
    pub fn add(&mut self, name: &str, brand: Option<&str>, clip: &Clip) {
        let Some(folder) = &self.folder else {
            self.problem = Some("This computer has no folder to save the element in.".into());
            return;
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let stamp = now.map_or(0, |t| t.as_nanos());
        let file = folder.join(format!("{stamp}{ENDING}"));
        let name = cleaned(name);
        let stored = Stored {
            name: if name.is_empty() {
                "Element".to_string()
            } else {
                name
            },
            brand: brand.map(str::to_owned),
            clip,
        };
        self.write(file, &stored);
        let problem = self.problem.take();
        self.reload();
        self.problem = problem.or(self.problem.take());
    }

    /// The layers of an element, ready to paste.
    pub fn open(&mut self, element: &Element) -> Option<Clip> {
        let read = fs::read(&element.file)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                serde_json::from_slice::<Stored<Clip>>(&bytes).map_err(|e| e.to_string())
            });
        match read {
            Ok(stored) => {
                self.problem = None;
                Some(stored.clip)
            }
            Err(e) => {
                self.problem = Some(format!("{} could not be read: {e}", element.name));
                None
            }
        }
    }

    pub fn rename(&mut self, element: &Element, name: &str) {
        let name = cleaned(name);
        if name.is_empty() {
            return;
        }
        let Some(clip) = self.open(element) else {
            return;
        };
        let stored = Stored {
            name,
            brand: element.brand.clone(),
            clip: &clip,
        };
        self.write(element.file.clone(), &stored);
        let problem = self.problem.take();
        self.reload();
        self.problem = problem.or(self.problem.take());
    }

    pub fn remove(&mut self, element: &Element) {
        self.problem = fs::remove_file(&element.file)
            .err()
            .map(|e| format!("{} could not be deleted: {e}", element.name));
        let problem = self.problem.take();
        self.reload();
        self.problem = problem.or(self.problem.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Asset, Document, LayerKind, Props, Rect};

    #[test]
    fn an_element_comes_back_in_another_design_of_its_brand() {
        let folder = std::env::temp_dir().join(format!("tandem-library-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let mut data = Vec::new();
        {
            let mut png = png::Encoder::new(&mut data, 4, 4);
            png.set_color(png::ColorType::Rgb);
            let mut png = png.write_header().unwrap();
            png.write_image_data(&[200; 48]).unwrap();
        }
        let asset = doc.add_asset(Asset::decode("logo", data).unwrap());
        let logo = doc.add_layer(
            LayerKind::Image,
            feed,
            Rect::new(40.0, 40.0, 200.0, 200.0),
            Props {
                asset: Some(asset),
                ..Props::default()
            },
        );

        let mut library = Library::load(Some(folder.clone()));
        library.add(" Logo ", Some("Acme"), &doc.copy(&[logo]));
        library.add("Badge", None, &doc.copy(&[logo]));
        assert_eq!(library.problem, None);

        let mut library = Library::load(Some(folder.clone()));
        let names: Vec<_> = library.elements().iter().map(|e| e.name.clone()).collect();
        assert_eq!(names, ["Badge", "Logo"]);
        let logo = library.elements()[1].clone();
        assert!(logo.suits(Some("acme")));
        assert!(!logo.suits(Some("Borealis")));
        assert!(!logo.suits(None));
        assert!(library.elements()[0].suits(Some("Borealis")));

        let clip = library.open(&logo).expect("readable");
        let mut other = Document::new_social();
        let there = other.paste(&clip, 0.0)[0];
        let props = other.layer(there).unwrap().props(other.formats[1].id);
        let asset = other.asset(props.asset.unwrap()).unwrap();
        assert_eq!((asset.width(), asset.height()), (4, 4));

        library.rename(&logo, "Mark");
        library.remove(&library.elements()[0].clone());
        let names: Vec<_> = library.elements().iter().map(|e| e.name.clone()).collect();
        assert_eq!(names, ["Mark"]);
        let _ = fs::remove_dir_all(&folder);
    }
}
