//! Export settings saved under a name, to run again in one step, and those of
//! the last export, kept for the next time Tandem is opened.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use tandem_i18n::{noop, tr, trf};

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

impl Preset {
    fn new(name: String, options: &ExportOptions) -> Self {
        Preset {
            name,
            options: options.clone(),
            color: options.color.clone(),
            pattern: options.pattern.clone(),
            on_existing: options.on_existing,
            folder: options.folder.clone(),
        }
    }

    fn restored(&self) -> ExportOptions {
        let mut options = self.options.clone();
        options.color = self.color.clone();
        options.pattern = self.pattern.clone();
        options.on_existing = self.on_existing;
        options.folder = self.folder.clone();
        options
    }
}

/// Where the choices of the last export are kept.
pub(super) fn last_path() -> Option<PathBuf> {
    Some(Presets::default_path()?.with_file_name("export-last.json"))
}

/// Keeps `options` for next time. Not worth troubling anyone if it fails.
pub(super) fn remember(path: &Path, options: &ExportOptions) {
    let write = || {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let last = Preset::new(String::new(), options);
        fs::write(path, serde_json::to_vec(&last)?)
    };
    let _: std::io::Result<()> = write();
}

/// The choices of the last export, and the folder it went to if that is still
/// there. The folder is given apart, as a design's own comes first. Replacing
/// files is not carried over, so nothing is written over without being asked.
pub(super) fn recall(path: &Path) -> Option<(ExportOptions, Option<PathBuf>)> {
    let last: Preset = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let mut options = last.restored();
    let folder = options.folder.take().filter(|f| f.is_dir());
    if options.on_existing == OnExisting::Replace {
        options.on_existing = OnExisting::default();
    }
    Some((options, folder))
}

/// Sets the file types and sizes of a starter.
type Choose = fn(&mut ExportOptions);

/// Presets that come with Tandem, so that there is something to pick before any
/// is saved. Each says which files are written.
const STARTERS: [(&str, Choose); 5] = [
    (noop("Social media (PNG)"), |_| {}),
    (noop("Web (small WebP)"), |o| {
        (o.png, o.webp, o.quality) = (false, true, 80);
    }),
    (noop("Ads (JPG under 150 KB)"), |o| {
        (o.png, o.jpg, o.limit_size, o.limit_kb) = (false, true, true, 150);
    }),
    (noop("Print (PDF with bleed and crop marks)"), |o| {
        (o.png, o.pdf, o.pdf_bleed_mm, o.pdf_crop_marks) = (false, true, 3.0, true);
    }),
    (noop("Hand-off (PSD and SVG)"), |o| {
        (o.png, o.psd, o.svg) = (false, true, true);
    }),
];

/// A starter's choice of files. Where they go, their names and colors, and how
/// this design is cut and printed stay as they are in `current`.
fn starter(current: &ExportOptions, set: Choose) -> ExportOptions {
    let mut options = ExportOptions {
        folder: current.folder.clone(),
        color: current.color.clone(),
        pattern: current.pattern.clone(),
        on_existing: current.on_existing,
        slides: current.slides,
        slide_width: current.slide_width,
        pdf_dpi: current.pdf_dpi,
        ..ExportOptions::default()
    };
    set(&mut options);
    options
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
                self.problem = Some(trf!("Your export presets could not be read: {e}", e));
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
            self.problem = Some(tr("Presets will be forgotten when Kinwell Design closes.").into());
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
            .map(|e: std::io::Error| trf!("Your export presets could not be saved: {e}", e));
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.list.iter().map(|p| p.name.as_str())
    }

    /// Every preset to pick from: the saved ones, then the starters that none
    /// of them has taken the name of.
    pub fn offered(&self) -> impl Iterator<Item = &str> {
        let starters = STARTERS.iter().map(|(name, _)| *name);
        self.names().chain(starters.filter(|name| !self.has(name)))
    }

    /// Whether a preset of this name has been saved.
    pub fn has(&self, name: &str) -> bool {
        self.names().any(|n| same(n, name))
    }

    /// Saves `options` as `name`, replacing a preset of that name.
    pub fn save(&mut self, name: &str, options: &ExportOptions) {
        let name = clean(name);
        if name.is_empty() {
            return;
        }
        let preset = Preset::new(name, options);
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

    /// The settings of the preset `name`, saved or a starter. A starter changes
    /// only some of `current`.
    pub fn options(&self, name: &str, current: &ExportOptions) -> Option<ExportOptions> {
        if let Some(preset) = self.list.iter().find(|p| same(&p.name, name)) {
            return Some(preset.restored());
        }
        let (_, set) = STARTERS.iter().find(|(n, _)| same(n, name))?;
        Some(starter(current, *set))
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
        let back = read
            .options("Client posts", &ExportOptions::default())
            .unwrap();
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

    #[test]
    fn starters_choose_the_files_and_keep_the_rest() {
        let current = ExportOptions {
            jpg: true,
            svg: true,
            pattern: "{format}".into(),
            color: ColorProfile::DisplayP3,
            folder: Some("out".into()),
            ..ExportOptions::default()
        };
        let mut presets = Presets::load(None);
        let names: Vec<String> = presets.offered().map(String::from).collect();
        assert_eq!(names.len(), STARTERS.len());
        for name in &names {
            let options = presets.options(name, &current).unwrap();
            assert!(!options.request("A").outputs.is_empty(), "{name}");
            assert_eq!(options.pattern, "{format}");
            assert_eq!(options.color, ColorProfile::DisplayP3);
            assert_eq!(options.folder, current.folder);
        }
        let ads = presets.options(&names[2], &current).unwrap();
        assert!(ads.jpg && !ads.png && !ads.svg && ads.limit_kb == 150);

        // Saving under a starter's name puts one's own in its place.
        presets.save("social media (png)", &current);
        assert_eq!(presets.offered().count(), STARTERS.len());
        assert_eq!(presets.offered().next(), Some("social media (png)"));
        let own = presets.options("Social media (PNG)", &ExportOptions::default());
        assert!(own.unwrap().jpg);
        presets.remove("Social media (PNG)");
        assert!(presets.offered().any(|n| n == "Social media (PNG)"));
    }

    #[test]
    fn the_last_choices_come_back_without_the_power_to_replace() {
        let folder = std::env::temp_dir().join(format!("tandem-last-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let path = folder.join("export-last.json");
        assert!(recall(&path).is_none());

        let out = folder.join("out");
        fs::create_dir_all(&out).unwrap();
        let options = ExportOptions {
            png: false,
            pdf: true,
            color: ColorProfile::DisplayP3,
            pattern: "{format}".into(),
            on_existing: OnExisting::Replace,
            folder: Some(out.clone()),
            ..ExportOptions::default()
        };
        remember(&path, &options);
        let (back, last) = recall(&path).unwrap();
        assert!(!back.png && back.pdf && back.pattern == "{format}");
        assert_eq!(back.color, ColorProfile::DisplayP3);
        assert_eq!(back.on_existing, OnExisting::KeepBoth);
        assert_eq!((back.folder, last), (None, Some(out.clone())));

        // A folder that has gone is not offered, and a damaged file is ignored.
        fs::remove_dir_all(&out).unwrap();
        assert_eq!(recall(&path).unwrap().1, None);
        fs::write(&path, "not json").unwrap();
        assert!(recall(&path).is_none());
        let _ = fs::remove_dir_all(folder);
    }
}
