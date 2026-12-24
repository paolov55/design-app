//! The files last opened or saved, for File > Open recent.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const LIMIT: usize = 10;

#[derive(Default)]
pub(crate) struct Recent {
    /// Newest first.
    files: Vec<PathBuf>,
    /// Where the list is kept. Missing if this system has no folder for it.
    store: Option<PathBuf>,
    /// The design's own file as last noticed.
    open: Option<PathBuf>,
}

impl Recent {
    pub(crate) fn load(store: Option<PathBuf>) -> Recent {
        let mut recent = Recent {
            store,
            ..Recent::default()
        };
        recent.reload();
        recent
    }

    /// Next to the app's other files.
    pub(crate) fn default_store() -> Option<PathBuf> {
        let recovery = super::recovery_folder()?;
        Some(recovery.parent()?.join("recent-files.json"))
    }

    pub(crate) fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// Call with the design's file whenever it may have changed: opening and
    /// saving under a new name both put the file at the top.
    pub(crate) fn follow(&mut self, open: Option<&Path>) {
        if self.open.as_deref() != open {
            self.open = open.map(Path::to_path_buf);
            if let Some(path) = open {
                self.add(path);
            }
        }
    }

    pub(crate) fn add(&mut self, path: &Path) {
        // A relative path from the command line would mean another file later.
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.change(|files| {
            files.retain(|f| *f != path);
            files.insert(0, path);
            files.truncate(LIMIT);
        });
    }

    pub(crate) fn remove(&mut self, path: &Path) {
        self.change(|files| files.retain(|f| f != path));
    }

    pub(crate) fn clear(&mut self) {
        self.change(Vec::clear);
    }

    fn reload(&mut self) {
        let Some(store) = &self.store else {
            return;
        };
        match fs::read(store) {
            // A damaged list is not worth a message: it fills up again.
            Ok(bytes) => self.files = serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(e) if e.kind() == ErrorKind::NotFound => self.files.clear(),
            Err(_) => {}
        }
    }

    /// Changes the list as it is on disk now, so that what another open window
    /// added is kept.
    fn change(&mut self, edit: impl FnOnce(&mut Vec<PathBuf>)) {
        self.reload();
        edit(&mut self.files);
        let Some(store) = &self.store else {
            return;
        };
        let Ok(bytes) = serde_json::to_vec(&self.files) else {
            return;
        };
        if let Some(folder) = store.parent() {
            let _ = fs::create_dir_all(folder);
        }
        // Losing the list is harmless, so a failed write is left at that.
        let _ = fs::write(store, bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_comes_first_and_is_remembered() {
        let folder = std::env::temp_dir().join(format!("tandem-recent-{}", std::process::id()));
        let store = folder.join("recent-files.json");
        let file = |n: usize| folder.join(format!("{n}.tandem"));
        let mut recent = Recent::load(Some(store.clone()));
        assert!(recent.files().is_empty());
        for n in 0..LIMIT + 3 {
            recent.follow(Some(&file(n)));
        }
        assert_eq!(recent.files().len(), LIMIT);
        assert_eq!(recent.files()[0], file(LIMIT + 2));

        // Opening one again moves it up without listing it twice.
        recent.add(&file(5));
        assert_eq!(recent.files()[0], file(5));
        assert_eq!(recent.files().iter().filter(|f| **f == file(5)).count(), 1);

        // Another window sees the list, and adds to it without losing any.
        let mut other = Recent::load(Some(store.clone()));
        assert_eq!(other.files(), recent.files());
        other.add(&file(100));
        recent.remove(&file(5));
        assert_eq!(recent.files()[0], file(100));
        assert!(!recent.files().contains(&file(5)));

        recent.clear();
        assert!(Recent::load(Some(store)).files().is_empty());
        let _ = fs::remove_dir_all(folder);
    }
}
