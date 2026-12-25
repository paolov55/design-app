//! The brands the person designs for: what each one asks every request to keep
//! to, such as colours, fonts and tone. The design file names its brand; the notes
//! stay on this computer, in one file for the whole app.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use tandem_i18n::{tr, trf};

use serde::{Deserialize, Serialize};

/// Long enough for a brand's rules, short enough to send with every request.
pub const MAX_CHARS: usize = 2000;
pub const MAX_NAME_CHARS: usize = 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Brand {
    pub name: String,
    #[serde(default)]
    pub notes: String,
}

/// "acme" is Acme.
fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

#[derive(Default)]
pub struct Brands {
    list: Vec<Brand>,
    /// Missing if this system has no folder for the app's files.
    path: Option<PathBuf>,
    /// Why the last read or write failed, in words for the person.
    pub problem: Option<String>,
}

impl Brands {
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut brands = Brands {
            path,
            ..Brands::default()
        };
        brands.reload();
        brands
    }

    /// Next to the app's other files.
    pub fn default_path() -> Option<PathBuf> {
        let recovery = crate::app::recovery_folder()?;
        Some(recovery.parent()?.join("brands.json"))
    }

    pub fn reload(&mut self) -> bool {
        let Some(path) = &self.path else {
            return true;
        };
        let read = match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| e.to_string()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.to_string()),
        };
        match read {
            Ok(list) => {
                self.list = list;
                self.problem = None;
                true
            }
            Err(e) => {
                self.problem = Some(trf!("Your brands could not be read: {e}", e));
                false
            }
        }
    }

    /// Changes the list as it is on disk now, so that another open window's brands
    /// are kept. A file that cannot be read is left as it is.
    fn change(&mut self, edit: impl FnOnce(&mut Vec<Brand>)) {
        if !self.reload() {
            return;
        }
        edit(&mut self.list);
        let Some(path) = &self.path else {
            self.problem = Some(tr("Brands will be forgotten when Kinwell Design closes.").into());
            return;
        };
        let write = || {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)?;
            }
            // Written in full beside the file first, so a crash cannot cut it short.
            let new = path.with_extension("json.new");
            fs::write(&new, serde_json::to_vec_pretty(&self.list)?)?;
            fs::rename(new, path)
        };
        self.problem = write()
            .err()
            .map(|e: std::io::Error| trf!("Your brands could not be saved: {e}", e));
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.list.iter().map(|b| b.name.as_str())
    }

    pub fn get(&self, name: &str) -> Option<&Brand> {
        self.list.iter().find(|b| same(&b.name, name))
    }

    /// Adds a brand, unless there is one of that name, and returns the name to
    /// choose.
    pub fn add(&mut self, name: &str) -> Option<String> {
        let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
        let name = name.trim_end().to_string();
        if name.is_empty() {
            return None;
        }
        if let Some(there) = self.get(&name) {
            return Some(there.name.clone());
        }
        self.change(|list| {
            if !list.iter().any(|b| same(&b.name, &name)) {
                list.push(Brand {
                    name: name.clone(),
                    notes: String::new(),
                });
            }
        });
        self.get(&name).map(|b| b.name.clone())
    }

    pub fn set_notes(&mut self, name: &str, notes: &str) {
        self.change(|list| {
            if let Some(brand) = list.iter_mut().find(|b| same(&b.name, name)) {
                brand.notes = notes.chars().take(MAX_CHARS).collect();
            }
        });
    }

    pub fn remove(&mut self, name: &str) {
        self.change(|list| list.retain(|b| !same(&b.name, name)));
    }

    /// What to tell the assistant about the design's brand. Nothing if the design
    /// names none, or one this computer does not have: never another brand's.
    pub fn for_ai(&self, name: Option<&str>) -> Option<String> {
        let brand = self.get(name?)?;
        let notes = brand.notes.trim();
        (!notes.is_empty()).then(|| format!("Brand: {}\n{notes}", brand.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tandem-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn each_brand_keeps_its_own_notes_and_only_the_named_one_is_sent() {
        let folder = folder("brands");
        let path = Some(folder.join("app").join("brands.json"));
        let mut brands = Brands::load(path.clone());
        assert_eq!(brands.add("  "), None);
        assert_eq!(brands.add(" Acme ").as_deref(), Some("Acme"));
        assert_eq!(brands.add("acme").as_deref(), Some("Acme"));
        assert_eq!(brands.for_ai(Some("Acme")), None);
        brands.set_notes("Acme", "Green is #173C36.\n");

        // A second window adds a brand; neither loses the other's.
        let mut other = Brands::load(path.clone());
        other.add("Borealis");
        other.set_notes("Borealis", "Write in Portuguese.");
        brands.set_notes("Acme", "Green is #173C36.");

        let kept = Brands::load(path.clone());
        assert_eq!(kept.names().collect::<Vec<_>>(), ["Acme", "Borealis"]);
        assert_eq!(
            kept.for_ai(Some("Acme")).as_deref(),
            Some("Brand: Acme\nGreen is #173C36.")
        );
        assert_eq!(kept.for_ai(Some("ACME")), kept.for_ai(Some("Acme")));
        assert_eq!(kept.for_ai(Some("Someone else")), None);
        assert_eq!(kept.for_ai(None), None);

        brands.remove("Acme");
        assert_eq!(Brands::load(path).names().collect::<Vec<_>>(), ["Borealis"]);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_written_over() {
        let folder = folder("brands-broken");
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("brands.json");
        fs::write(&path, "not json").unwrap();
        let mut brands = Brands::load(Some(path.clone()));
        assert!(brands.problem.is_some());
        assert_eq!(brands.add("Acme"), None);
        assert_eq!(fs::read_to_string(&path).unwrap(), "not json");
        let _ = fs::remove_dir_all(&folder);
    }
}
