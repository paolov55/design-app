//! The assistant settings the person chose, kept for the next run.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub model: Option<String>,
    /// Allow AI connections as soon as Tandem starts. Only the person turns it on.
    pub keep_connections: bool,
}

#[derive(Default)]
pub struct Prefs {
    pub saved: Saved,
    /// Missing if this system has no folder for the app's files.
    path: Option<PathBuf>,
}

impl Prefs {
    /// A file that is missing or cannot be read gives the usual settings.
    pub fn load(path: Option<PathBuf>) -> Self {
        let saved = path
            .as_ref()
            .and_then(|p| fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Prefs { saved, path }
    }

    /// Next to the app's other files.
    pub fn default_path() -> Option<PathBuf> {
        let recovery = crate::app::recovery_folder()?;
        Some(recovery.parent()?.join("assistant.json"))
    }

    /// If it cannot be written, the choice lasts until Tandem closes.
    pub fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        if let Some(folder) = path.parent() {
            let _ = fs::create_dir_all(folder);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.saved) {
            let _ = fs::write(path, bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_kept_for_the_next_run_and_nothing_is_on_by_default() {
        let folder = std::env::temp_dir().join(format!("tandem-prefs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let path = Some(folder.join("app").join("assistant.json"));
        let mut prefs = Prefs::load(path.clone());
        assert_eq!(prefs.saved, Saved::default());
        assert!(!prefs.saved.keep_connections);
        prefs.saved.model = Some("claude-haiku-5-5".into());
        prefs.saved.keep_connections = true;
        prefs.save();
        assert_eq!(Prefs::load(path.clone()).saved, prefs.saved);
        fs::write(path.as_ref().unwrap(), "not json").unwrap();
        assert_eq!(Prefs::load(path).saved, Saved::default());
        let _ = fs::remove_dir_all(&folder);
    }
}
