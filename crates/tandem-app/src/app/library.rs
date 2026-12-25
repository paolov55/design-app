//! Logos and other elements saved to use in any design, and the colours and
//! text styles kept with them. Each element is a file on this computer, so that
//! saving one never rewrites the others; colours and styles share one.
//!
//! An element saved from a design that has a brand belongs to that brand and is
//! offered only to its designs, so one client's logo never turns up in another's.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use tandem_i18n::{tr, trf};

use serde::{Deserialize, Serialize};
use tandem_core::{Clip, Swatch, TextStyle};

const ENDING: &str = ".element.json";
const KITS: &str = "colours-and-styles.json";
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
        offered(self.brand.as_deref(), brand)
    }
}

/// The colours and text styles kept for the designs of one brand, or for all.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand: Option<String>,
    #[serde(default)]
    pub swatches: Vec<Swatch>,
    #[serde(default)]
    pub text_styles: Vec<TextStyle>,
}

/// Whether what was saved for `own` is offered to a design of `brand`.
fn offered(own: Option<&str>, design: Option<&str>) -> bool {
    match (own, design) {
        (None, _) => true,
        (Some(own), Some(design)) => own.to_lowercase() == design.to_lowercase(),
        (Some(_), None) => false,
    }
}

pub(crate) fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Whether two things belong to the same brand, or both to none.
fn owned_by(own: Option<&str>, brand: Option<&str>) -> bool {
    match (own, brand) {
        (None, None) => true,
        (Some(a), Some(b)) => same_name(a, b),
        _ => false,
    }
}

#[derive(Default)]
pub struct Library {
    /// Missing if this system has no folder for the app's files.
    folder: Option<PathBuf>,
    elements: Vec<Element>,
    kits: Vec<Kit>,
    /// Why the last read or write failed, in words for the person.
    pub problem: Option<String>,
}

pub(crate) fn cleaned(name: &str) -> String {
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

    fn reload_kits(&mut self) -> bool {
        let Some(folder) = &self.folder else {
            return true;
        };
        let read = match fs::read(folder.join(KITS)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.to_string()),
        };
        match read {
            Ok(kits) => {
                self.kits = kits;
                true
            }
            Err(e) => {
                self.problem = Some(trf!(
                    "Your kept colours and styles could not be read: {e}",
                    e
                ));
                false
            }
        }
    }

    /// What is kept that a design of `brand` is offered: its brand's first, then
    /// what is for every design.
    pub fn kit(&self, brand: Option<&str>) -> Kit {
        let mut offer: Vec<&Kit> = (self.kits.iter())
            .filter(|k| offered(k.brand.as_deref(), brand))
            .collect();
        offer.sort_by_key(|k| k.brand.is_none());
        let mut all = Kit::default();
        for kit in offer {
            for s in &kit.swatches {
                if !all.swatches.iter().any(|a| a.color == s.color) {
                    all.swatches.push(s.clone());
                }
            }
            for s in &kit.text_styles {
                if !all.text_styles.iter().any(|a| same_name(&a.name, &s.name)) {
                    all.text_styles.push(s.clone());
                }
            }
        }
        all
    }

    /// What is kept for this brand alone, without what is for every design.
    pub fn own_kit(&self, brand: Option<&str>) -> Kit {
        (self.kits.iter())
            .find(|k| owned_by(k.brand.as_deref(), brand))
            .cloned()
            .unwrap_or_default()
    }

    /// The elements of this brand alone.
    pub fn own_elements(&self, brand: Option<&str>) -> Vec<Element> {
        (self.elements.iter())
            .filter(|e| owned_by(e.brand.as_deref(), brand))
            .cloned()
            .collect()
    }

    /// Changes the kits as they are on disk now, so that another open window's
    /// are kept. A file that cannot be read is left as it is.
    fn change_kits(&mut self, edit: impl FnOnce(&mut Vec<Kit>)) {
        self.problem = None;
        if !self.reload_kits() {
            return;
        }
        edit(&mut self.kits);
        let Some(folder) = &self.folder else {
            self.problem = Some(tr("This computer has no folder to keep them in.").into());
            return;
        };
        let file = folder.join(KITS);
        let write = || {
            fs::create_dir_all(folder)?;
            let new = file.with_extension("new");
            fs::write(&new, serde_json::to_vec_pretty(&self.kits)?)?;
            fs::rename(new, &file)
        };
        self.problem = write()
            .err()
            .map(|e: std::io::Error| trf!("They could not be kept: {e}", e));
    }

    /// Keeps a design's colours and styles for the other designs of its brand.
    /// One with the name of a kept one takes its place.
    pub fn keep(&mut self, brand: Option<&str>, swatches: &[Swatch], styles: &[TextStyle]) {
        self.change_kits(|kits| {
            let owns = |k: &Kit| owned_by(k.brand.as_deref(), brand);
            let at = kits.iter().position(owns).unwrap_or_else(|| {
                kits.push(Kit {
                    brand: brand.map(str::to_owned),
                    ..Kit::default()
                });
                kits.len() - 1
            });
            let kit = &mut kits[at];
            for new in swatches {
                kit.swatches
                    .retain(|s| s.color != new.color && !same_name(&s.name, &new.name));
                kit.swatches.push(new.clone());
            }
            for new in styles {
                kit.text_styles.retain(|s| !same_name(&s.name, &new.name));
                kit.text_styles.push(new.clone());
            }
        });
    }

    /// Stops keeping a colour, wherever a design of `brand` would find it.
    pub fn forget_swatch(&mut self, brand: Option<&str>, swatch: &Swatch) {
        self.change_kits(|kits| {
            for kit in kits {
                if offered(kit.brand.as_deref(), brand) {
                    kit.swatches.retain(|s| s.color != swatch.color);
                }
            }
        });
    }

    pub fn forget_style(&mut self, brand: Option<&str>, style: &TextStyle) {
        self.change_kits(|kits| {
            for kit in kits {
                if offered(kit.brand.as_deref(), brand) {
                    kit.text_styles.retain(|s| !same_name(&s.name, &style.name));
                }
            }
        });
    }

    pub fn reload(&mut self) {
        self.reload_kits();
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
                None => self.problem = Some(tr("Some saved elements could not be read.").into()),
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
            .map(|e: std::io::Error| trf!("The element could not be saved: {e}", e));
    }

    /// Saves layers under a name, for the designs of `brand` or for all of them.
    pub fn add(&mut self, name: &str, brand: Option<&str>, clip: &Clip) {
        let Some(folder) = &self.folder else {
            self.problem = Some(tr("This computer has no folder to save the element in.").into());
            return;
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let mut stamp = now.map_or(0, |t| t.as_nanos());
        let mut file = folder.join(format!("{stamp}{ENDING}"));
        // Two saved within one tick of the clock are still two files.
        while file.exists() {
            stamp += 1;
            file = folder.join(format!("{stamp}{ENDING}"));
        }
        let name = cleaned(name);
        let stored = Stored {
            name: if name.is_empty() {
                tr("Element").to_string()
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
                self.problem = Some(trf!(
                    "{name} could not be read: {e}",
                    name = element.name,
                    e
                ));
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
            .map(|e| trf!("{name} could not be deleted: {e}", name = element.name, e));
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

        let green = Swatch {
            id: 1,
            name: "Green".into(),
            color: [23, 60, 54, 255],
        };
        library.keep(Some("Acme"), std::slice::from_ref(&green), &[]);
        let blue = Swatch {
            name: "Blue".into(),
            color: [0, 0, 255, 255],
            ..green.clone()
        };
        library.keep(None, std::slice::from_ref(&blue), &[]);
        let kept = Library::load(Some(folder.clone()));
        assert_eq!(
            kept.kit(Some("ACME")).swatches,
            [green.clone(), blue.clone()]
        );
        assert_eq!(
            kept.kit(Some("Borealis")).swatches,
            std::slice::from_ref(&blue)
        );
        assert_eq!(kept.kit(None).swatches, std::slice::from_ref(&blue));
        library.forget_swatch(Some("Acme"), &green);
        assert_eq!(library.kit(Some("Acme")).swatches, [blue]);
        let names: Vec<_> = library.elements().iter().map(|e| e.name.clone()).collect();
        assert_eq!(names, ["Mark"]);
        let _ = fs::remove_dir_all(&folder);
    }
}
