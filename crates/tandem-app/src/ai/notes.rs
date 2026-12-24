//! What the person wants every request to keep to, such as the brand's colours,
//! fonts and tone. One plain text file for the whole app.

use std::fs;
use std::path::PathBuf;

/// Long enough for a brand's rules, short enough to send with every request.
pub const MAX_CHARS: usize = 2000;

#[derive(Default)]
pub struct Notes {
    pub text: String,
    /// Missing if this system has no folder for the app's files.
    path: Option<PathBuf>,
}

impl Notes {
    pub fn load(path: Option<PathBuf>) -> Self {
        let text = path
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|t| t.chars().take(MAX_CHARS).collect())
            .unwrap_or_default();
        Notes { text, path }
    }

    /// Next to the app's other files.
    pub fn default_path() -> Option<PathBuf> {
        let recovery = crate::app::recovery_folder()?;
        Some(recovery.parent()?.join("brand-notes.txt"))
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Err("These notes will be forgotten when Tandem closes.".into());
        };
        let write = || {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)?;
            }
            fs::write(path, &self.text)
        };
        write().map_err(|e| format!("These notes could not be saved: {e}"))
    }

    /// What to tell the assistant, if anything.
    pub fn for_ai(&self) -> Option<&str> {
        Some(self.text.trim()).filter(|t| !t.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_kept_for_the_next_run_and_blank_ones_are_not_sent() {
        let folder = std::env::temp_dir().join(format!("tandem-notes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let path = Some(folder.join("app").join("brand-notes.txt"));

        let mut notes = Notes::load(path.clone());
        assert_eq!(notes.for_ai(), None);
        notes.text = "  Green is #173C36.\n".into();
        notes.save().unwrap();
        assert_eq!(
            Notes::load(path.clone()).for_ai(),
            Some("Green is #173C36.")
        );

        notes.text = "é".repeat(MAX_CHARS + 5);
        notes.save().unwrap();
        assert_eq!(Notes::load(path).text.chars().count(), MAX_CHARS);
        assert!(Notes::default().save().is_err());
        let _ = fs::remove_dir_all(&folder);
    }
}
