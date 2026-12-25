//! Says when a newer version has been published.
//!
//! As the window opens, the app asks GitHub once for the project's latest
//! release. The request carries nothing about the person or their work, only
//! the app's name, which GitHub asks for. Nothing is downloaded or installed:
//! the person is offered the download page. It can be turned off in Help, and
//! until a release is published the answer is "not found" and nothing shows.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use eframe::egui::{self, RichText};
use tandem_i18n::{tr, trf};

use crate::theme;

const LATEST: &str = "https://api.github.com/repos/paolov55/design-app/releases/latest";
/// Always this address, whatever the answer says.
const DOWNLOAD_PAGE: &str = "https://github.com/paolov55/design-app/releases/latest";

static NEWER: OnceLock<String> = OnceLock::new();
static ON: OnceLock<AtomicBool> = OnceLock::new();

/// Where the choice is kept, next to the app's other files.
fn default_path() -> Option<PathBuf> {
    let recovery = crate::app::recovery_folder()?;
    Some(recovery.parent()?.join("update-check"))
}

/// On unless the file says otherwise.
fn read(path: &Path) -> bool {
    !fs::read_to_string(path).is_ok_and(|text| text.trim() == "off")
}

/// If the file cannot be written, the choice lasts until the app closes.
fn write(path: &Path, on: bool) {
    if on {
        let _ = fs::remove_file(path);
    } else {
        if let Some(folder) = path.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let _ = fs::write(path, "off");
    }
}

/// The choice, read from disk once: menus ask for it on every frame.
fn choice() -> &'static AtomicBool {
    ON.get_or_init(|| AtomicBool::new(default_path().is_none_or(|path| read(&path))))
}

pub fn enabled() -> bool {
    choice().load(Ordering::Relaxed)
}

pub fn set_enabled(on: bool) {
    choice().store(on, Ordering::Relaxed);
    if let Some(path) = default_path() {
        write(&path, on);
    }
}

/// Asks in the background, so that a slow network delays nothing. Only the
/// window calls this: command line runs and tests stay off the network.
pub fn start(repaint: impl Fn() + Send + 'static) {
    if !enabled() {
        return;
    }
    std::thread::spawn(move || {
        let newer = latest_tag().and_then(|tag| newer_than(&tag, env!("CARGO_PKG_VERSION")));
        if let Some(version) = newer {
            let _ = NEWER.set(version);
            repaint();
        }
    });
}

fn latest_tag() -> Option<String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent("kinwell-design")
        .timeout(Duration::from_secs(10))
        .build()
        .ok()?;
    let answer = client
        .get(LATEST)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .ok()?
        .error_for_status()
        .ok()?
        .bytes()
        .ok()?;
    let release: serde_json::Value = serde_json::from_slice(&answer).ok()?;
    Some(release.get("tag_name")?.as_str()?.to_owned())
}

/// `1.2.3` or `v1.2.3`. Anything else, such as a trial `-beta`, is not offered.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.');
    let numbers = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    parts.next().is_none().then_some(numbers)
}

/// The version a tag names, if it is later than the one running.
fn newer_than(tag: &str, running: &str) -> Option<String> {
    let found = numbers(tag)?;
    (found > numbers(running)?).then(|| found.map(|n| n.to_string()).join("."))
}

/// A link to the download page, drawn only when there is something newer.
pub fn notice(ui: &mut egui::Ui) {
    let Some(version) = NEWER.get().filter(|_| enabled()) else {
        return;
    };
    let text = RichText::new(tr("Update available"))
        .color(theme::SHARED)
        .font(theme::semibold(12.0));
    let hint = trf!(
        "Version {version} is available. Opens the download page.",
        version
    );
    if ui.link(text).on_hover_text(hint).clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(DOWNLOAD_PAGE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_later_version_is_offered() {
        assert_eq!(newer_than("v0.2.0", "0.1.0"), Some("0.2.0".into()));
        assert_eq!(newer_than("0.10.0", "0.9.3"), Some("0.10.0".into()));
        assert_eq!(newer_than("v0.1.0", "0.1.0"), None);
        assert_eq!(newer_than("v0.0.9", "0.1.0"), None);
        assert_eq!(newer_than("v1.0.0-beta", "0.1.0"), None);
        assert_eq!(newer_than("nightly", "0.1.0"), None);
    }

    #[test]
    fn it_stays_off_once_turned_off() {
        let folder = std::env::temp_dir().join(format!("kinwell-updates-{}", std::process::id()));
        let path = folder.join("update-check");
        assert!(read(&path));
        write(&path, false);
        assert!(!read(&path));
        write(&path, true);
        assert!(read(&path));
        let _ = fs::remove_dir_all(folder);
    }
}
