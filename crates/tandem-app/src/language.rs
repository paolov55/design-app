//! Which language the app speaks: the computer's, unless one was chosen.

use std::fs;
use std::path::{Path, PathBuf};

use tandem_i18n::{Lang, noop};

/// Where the choice is kept, next to the app's other files.
fn default_path() -> Option<PathBuf> {
    let recovery = crate::app::recovery_folder()?;
    Some(recovery.parent()?.join("language"))
}

/// The language written in the file, if it names one the app speaks.
fn read(path: &Path) -> Option<Lang> {
    let code = fs::read_to_string(path).ok()?;
    Lang::ALL.into_iter().find(|l| l.code() == code.trim())
}

/// `None` follows the computer again. If the file cannot be written, the choice
/// lasts until the app closes.
fn write(path: &Path, choice: Option<Lang>) {
    match choice {
        Some(lang) => {
            if let Some(folder) = path.parent() {
                let _ = fs::create_dir_all(folder);
            }
            let _ = fs::write(path, lang.code());
        }
        None => {
            let _ = fs::remove_file(path);
        }
    }
}

/// The language the person chose, if any.
pub fn chosen() -> Option<Lang> {
    default_path().and_then(|path| read(&path))
}

/// Sets the language when the window opens.
pub fn start() {
    tandem_i18n::set(chosen().unwrap_or_else(Lang::of_computer));
}

pub fn choose(choice: Option<Lang>) {
    if let Some(path) = default_path() {
        write(&path, choice);
    }
    tandem_i18n::set(choice.unwrap_or_else(Lang::of_computer));
}

/// The entries of the Language menu. A language is named in itself, so that a
/// person can find theirs whatever the app is speaking.
pub fn choices() -> impl Iterator<Item = (Option<Lang>, &'static str)> {
    let follow = (None, noop("Same as the computer"));
    std::iter::once(follow).chain(Lang::ALL.into_iter().map(|l| (Some(l), l.name())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_kept_until_the_computer_is_followed_again() {
        let folder = std::env::temp_dir().join(format!("kinwell-lang-{}", std::process::id()));
        let path = folder.join("language");
        assert_eq!(read(&path), None);
        write(&path, Some(Lang::Portuguese));
        assert_eq!(read(&path), Some(Lang::Portuguese));
        write(&path, None);
        assert_eq!(read(&path), None);
        let _ = fs::remove_dir_all(folder);
    }
}
