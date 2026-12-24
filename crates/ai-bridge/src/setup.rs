//! Getting connected without editing files by hand: adding the app to Claude
//! Desktop, and tidying a pasted API key.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::service::Connection;

const CONFIG: &str = "claude_desktop_config.json";
/// Claude Desktop's own settings as they were before the app was first added.
const BACKUP: &str = "claude_desktop_config.before-tandem.json";

/// The settings folders of the Claude Desktop installs on this computer.
pub fn claude_desktop_folders() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    if cfg!(target_os = "macos") {
        let support = var("HOME").map(|h| h.join("Library/Application Support/Claude"));
        support.into_iter().filter(|f| f.is_dir()).collect()
    } else if cfg!(windows) {
        windows_folders(var("APPDATA").as_deref(), var("LOCALAPPDATA").as_deref())
    } else {
        Vec::new()
    }
}

fn windows_folders(roaming: Option<&Path>, local: Option<&Path>) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = roaming
        .map(|r| r.join("Claude"))
        .filter(|f| f.is_dir())
        .into_iter()
        .collect();
    // The packaged (MSIX) install reads a private copy of the roaming folder.
    let packages = local.map(|l| l.join("Packages"));
    let entries = packages.and_then(|p| std::fs::read_dir(p).ok());
    for package in entries.into_iter().flatten().flatten() {
        if package.file_name().to_string_lossy().starts_with("Claude_") {
            found.push(package.path().join("LocalCache/Roaming/Claude"));
        }
    }
    found
}

/// Adds this app to every Claude Desktop found, keeping everything else in its
/// settings. The person has to restart Claude Desktop afterwards.
pub fn add_to_claude_desktop(connection: &Connection) -> Result<(), String> {
    let settings: Value = serde_json::from_str(&connection.claude_desktop)
        .map_err(|_| "The connection settings could not be read.".to_string())?;
    let entry = &settings["mcpServers"]["tandem"];
    let program = entry["command"].as_str().unwrap_or_default();
    // macOS runs a freshly downloaded app from a temporary place.
    if program.contains("/AppTranslocation/") || program.starts_with("/Volumes/") {
        return Err(
            "Move Tandem to the Applications folder, open it from there and try \
                    again."
                .into(),
        );
    }
    let folders = claude_desktop_folders();
    if folders.is_empty() {
        return Err(
            "Claude Desktop was not found on this computer. Install it, open it \
                    once and try again."
                .into(),
        );
    }
    folders.iter().try_for_each(|folder| add(folder, entry))
}

fn add(folder: &Path, entry: &Value) -> Result<(), String> {
    let path = folder.join(CONFIG);
    let failed =
        |what: &str, e: std::io::Error| format!("Could not {what} {}: {e}", path.display());
    std::fs::create_dir_all(folder).map_err(|e| failed("create the folder of", e))?;
    let old = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(failed("read", e)),
    };
    let broken = || {
        format!(
            "Claude Desktop's settings file has a mistake in it, so nothing was changed: {}",
            path.display()
        )
    };
    let text = old.as_deref().unwrap_or("").trim_start_matches('\u{feff}');
    let mut settings: Map<String, Value> = if text.trim().is_empty() {
        Map::new()
    } else {
        serde_json::from_str(text).map_err(|_| broken())?
    };
    settings
        .entry("mcpServers")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(broken)?
        .insert("tandem".into(), entry.clone());

    let backup = folder.join(BACKUP);
    if old.is_some() && !backup.exists() {
        std::fs::copy(&path, &backup).map_err(|e| failed("back up", e))?;
    }
    let new = serde_json::to_string_pretty(&settings).map_err(|_| broken())?;
    // Written beside the file and moved over it, so it is never left half written.
    let partial = folder.join(format!("{CONFIG}.tandem-new"));
    std::fs::write(&partial, new).map_err(|e| failed("write", e))?;
    std::fs::rename(&partial, &path).map_err(|e| failed("replace", e))
}

/// The key in what the person pasted, which may carry quotes or the line it was
/// copied from.
pub fn clean_api_key(pasted: &str) -> Result<String, String> {
    let text = pasted.trim();
    let text = text.strip_prefix("export ").unwrap_or(text);
    let text = text.strip_prefix("ANTHROPIC_API_KEY=").unwrap_or(text);
    let key = text.trim_matches(|c: char| c.is_whitespace() || c == '"' || c == '\'');
    if key.starts_with("sk-ant-") && !key.contains(char::is_whitespace) {
        Ok(key.to_string())
    } else {
        Err("That is not an Anthropic API key. A key starts with sk-ant-.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("tandem-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn read(path: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn what_claude_desktop_already_has_is_kept() {
        let folder = folder("keep");
        let before = r#"{"theme":"dark","mcpServers":{"other":{"command":"x"}}}"#;
        std::fs::write(folder.join(CONFIG), format!("\u{feff}{before}")).unwrap();
        add(&folder, &json!({"command": "tandem"})).unwrap();
        add(&folder, &json!({"command": "tandem2"})).unwrap();
        let now = read(&folder.join(CONFIG));
        assert_eq!(now["theme"], "dark");
        assert_eq!(now["mcpServers"]["other"]["command"], "x");
        assert_eq!(now["mcpServers"]["tandem"]["command"], "tandem2");
        // The backup is of the settings from before Tandem, not from the second time.
        let backup = std::fs::read_to_string(folder.join(BACKUP)).unwrap();
        assert_eq!(backup, format!("\u{feff}{before}"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_missing_file_is_made_and_a_broken_one_is_left_alone() {
        let folder = folder("broken");
        add(&folder, &json!({"command": "tandem"})).unwrap();
        assert_eq!(
            read(&folder.join(CONFIG))["mcpServers"]["tandem"]["command"],
            "tandem"
        );
        assert!(!folder.join(BACKUP).exists());
        for broken in ["{ not json", r#"{"mcpServers": []}"#] {
            std::fs::write(folder.join(CONFIG), broken).unwrap();
            assert!(add(&folder, &json!({})).is_err());
            assert_eq!(
                std::fs::read_to_string(folder.join(CONFIG)).unwrap(),
                broken
            );
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn both_kinds_of_windows_install_are_found() {
        let root = folder("windows");
        let (roaming, local) = (root.join("Roaming"), root.join("Local"));
        assert!(windows_folders(Some(&roaming), Some(&local)).is_empty());
        std::fs::create_dir_all(roaming.join("Claude")).unwrap();
        std::fs::create_dir_all(local.join("Packages/Claude_abc123")).unwrap();
        std::fs::create_dir_all(local.join("Packages/Other_abc123")).unwrap();
        let found = windows_folders(Some(&roaming), Some(&local));
        assert_eq!(
            found,
            [
                roaming.join("Claude"),
                local.join("Packages/Claude_abc123/LocalCache/Roaming/Claude")
            ]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_pasted_key_is_tidied_and_other_text_refused() {
        for pasted in [
            "  sk-ant-abc123 \n",
            "\"sk-ant-abc123\"",
            "export ANTHROPIC_API_KEY='sk-ant-abc123'",
        ] {
            assert_eq!(clean_api_key(pasted).unwrap(), "sk-ant-abc123");
        }
        for wrong in ["", "my password", "sk-ant-abc 123", "sk-proj-abc"] {
            assert!(clean_api_key(wrong).is_err(), "{wrong:?}");
        }
    }
}
