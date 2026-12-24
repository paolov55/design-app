//! Export settings saved under a name, to run again in one step.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use design_export::{ColorProfile, OnExisting};
use serde::{Deserialize, Serialize};

use super::ExportOptions;

const MAX_NAME_CHARS: usize = 60;

/// Everything the export window remembers, including what it keeps from AI
/// clients: color profile, file names and folder. Which formats are ticked is
/// not saved, as formats differ from design to design.
#[derive(Clone, Serialize, Deserialize)]
struct Preset {
    name: String,
    options: ExportOptions,
    #[serde(default)]
    color: ColorProfile,
    pattern: String,
    #[serde(default)]
    on_existing: OnExisting,
    #[serde(default)]
    folder: Option<PathBuf>,
}

#[derive(Default)]
pub(crate) struct Presets {
    list: Vec<Preset>,
    /// Missing if this system has no folder for the app's files.
    path: Option<PathBuf>,
    /// Why the last read or write failed, in words for the person.
    pub problem: Option<String>,
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A name as it is saved, or nothing for a blank one.
pub(super) fn clean(name: &str) -> String {
    let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
    name.trim_end().to_string()
}

impl Presets {
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut presets = Presets {
            path,
            ..Presets::default()
        };
        presets.reload();
        presets
    }

    /// Next to the app's other files.
    pub fn default_path() -> Option<PathBuf> {
        let recovery = super::recovery_folder()?;
        Some(recovery.parent()?.join("export-presets.json"))
    }

    fn reload(&mut self) -> bool {
        let Some(path) = &self.path else {
            return true;
        };
        let read = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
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
                self.problem = Some(format!("Your export presets could not be read: {e}"));
                false
            }
        }
    }

    /// Changes the list as it is on disk now, so that another open window's
    /// presets are kept. A file that cannot be read is left as it is.
    fn change(&mut self, edit: impl FnOnce(&mut Vec<Preset>)) {
        if !self.reload() {
            return;
        }
        edit(&mut self.list);
        let Some(path) = &self.path else {
            self.problem = Some("Presets will be forgotten when Tandem closes.".into());
            return;
        };
        let write = || {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)?;
            }
            // Written in full beside the file first, so a crash cannot cut it short.
            let new = path.with_extension("json.new");
            fs::write(&new, serde_json::to_vec(&self.list)?)?;
            fs::rename(new, path)
        };
        self.problem = write()
            .err()
            .map(|e: std::io::Error| format!("Your export presets could not be saved: {e}"));
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.list.iter().map(|p| p.name.as_str())
    }

    pub fn has(&self, name: &str) -> bool {
        self.names().any(|n| same(n, name))
    }

    /// Saves `options` as `name`, replacing a preset of that name.
    pub fn save(&mut self, name: &str, options: &ExportOptions) {
        let name = clean(name);
        if name.is_empty() {
            return;
        }
        let preset = Preset {
            name,
            options: options.clone(),
            color: options.color.clone(),
            pattern: options.pattern.clone(),
            on_existing: options.on_existing,
            folder: options.folder.clone(),
        };
        self.change(
            |list| match list.iter_mut().find(|p| same(&p.name, &preset.name)) {
                Some(there) => *there = preset,
                None => list.push(preset),
            },
        );
    }

    pub fn remove(&mut self, name: &str) {
        self.change(|list| list.retain(|p| !same(&p.name, name)));
    }

    /// The settings saved as `name`.
    pub fn options(&self, name: &str) -> Option<ExportOptions> {
        let preset = self.list.iter().find(|p| same(&p.name, name))?;
        let mut options = preset.options.clone();
        options.color = preset.color.clone();
        options.pattern = preset.pattern.clone();
        options.on_existing = preset.on_existing;
        options.folder = preset.folder.clone();
        Some(options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preset_comes_back_as_it_was_saved() {
        let folder = std::env::temp_dir().join(format!("tandem-presets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let path = folder.join("export-presets.json");
        let options = ExportOptions {
            jpg: true,
            quality: 72,
            color: ColorProfile::DisplayP3,
            pattern: "{format}".into(),
            on_existing: OnExisting::Replace,
            folder: Some(folder.join("out")),
            ..ExportOptions::default()
        };
        let mut presets = Presets::load(Some(path.clone()));
        presets.save("  Client posts  ", &options);
        presets.save("Print", &ExportOptions::default());
        // The same name, however it is typed, replaces.
        presets.save("client posts", &options);
        assert!(presets.problem.is_none());

        let mut read = Presets::load(Some(path.clone()));
        assert_eq!(read.names().collect::<Vec<_>>(), ["client posts", "Print"]);
        let back = read.options("Client posts").unwrap();
        assert!(back.jpg && back.quality == 72);
        assert_eq!(back.color, ColorProfile::DisplayP3);
        assert_eq!(back.pattern, "{format}");
        assert_eq!(back.on_existing, OnExisting::Replace);
        assert_eq!(back.folder, options.folder);

        read.remove("PRINT");
        assert_eq!(Presets::load(Some(path.clone())).names().count(), 1);

        // A file that cannot be read is not written over.
        fs::write(&path, "not json").unwrap();
        let mut broken = Presets::load(Some(path.clone()));
        broken.save("New", &options);
        assert!(broken.problem.is_some());
        assert_eq!(fs::read_to_string(&path).unwrap(), "not json");
        let _ = fs::remove_dir_all(folder);
    }
}
