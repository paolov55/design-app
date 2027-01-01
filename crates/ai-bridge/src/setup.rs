//! Getting connected without editing files by hand: adding the app to Claude
//! Desktop, and tidying a pasted API key.

use std::path::{Path, PathBuf};
use tandem_i18n::{fill, noop, tr, trf};

use serde_json::{Map, Value, json};

use crate::service::Connection;

const CONFIG: &str = "claude_desktop_config.json";
/// Claude Desktop's own settings as they were before the app was first added.
const BACKUP: &str = "claude_desktop_config.before-kinwell.json";
/// The name this app has in Claude Desktop, and the one it had as Tandem.
const NAME: &str = "kinwell-design";
const OLD_NAME: &str = "tandem";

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

/// How the Claude Desktop on this computer is set up for this app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desktop {
    /// Claude Desktop was not found.
    Missing,
    NotAdded,
    /// It has an entry that starts another copy of the app, or uses another port.
    Outdated,
    Added,
    /// Its settings file cannot be read.
    Broken,
}

/// Reads Claude Desktop's settings. Cheap enough to ask every second or so.
pub fn claude_desktop_state(connection: &Connection) -> Desktop {
    state_in(&claude_desktop_folders(), connection)
}

fn state_in(folders: &[PathBuf], connection: &Connection) -> Desktop {
    let wanted: Value = serde_json::from_str(&connection.claude_desktop).unwrap_or_default();
    let wanted = &wanted["mcpServers"][NAME];
    let entry = |folder: &PathBuf| match std::fs::read_to_string(folder.join(CONFIG)) {
        Ok(text) if !text.trim().is_empty() => {
            serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
                .map(|mut settings| Some(settings["mcpServers"][NAME].take()))
                .map_err(drop)
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(()),
        _ => Ok(None),
    };
    let Ok(entries) = folders.iter().map(entry).collect::<Result<Vec<_>, ()>>() else {
        return Desktop::Broken;
    };
    let present = |e: &Option<Value>| e.as_ref().is_some_and(|e| !e.is_null());
    if folders.is_empty() {
        Desktop::Missing
    } else if entries.iter().all(|e| e.as_ref() == Some(wanted)) {
        Desktop::Added
    } else if entries.iter().any(present) {
        Desktop::Outdated
    } else {
        Desktop::NotAdded
    }
}

/// macOS runs a freshly downloaded app from a temporary place, which an assistant set up
/// with it would not find again.
fn is_temporary(program: &str) -> bool {
    program.contains("/AppTranslocation/") || program.starts_with("/Volumes/")
}

fn move_the_app() -> &'static str {
    tr("Move Kinwell Design to the Applications folder, open it from there and try again.")
}

/// What to do first, if the app is where an assistant would lose it.
pub fn setup_blocker(connection: &Connection) -> Option<&'static str> {
    let settings: Value = serde_json::from_str(&connection.claude_desktop).ok()?;
    let program = settings["mcpServers"][NAME]["command"].as_str()?;
    is_temporary(program).then(move_the_app)
}

/// Adds this app to every Claude Desktop found, keeping everything else in its
/// settings. The person has to restart Claude Desktop afterwards.
pub fn add_to_claude_desktop(connection: &Connection) -> Result<(), String> {
    let settings: Value = serde_json::from_str(&connection.claude_desktop)
        .map_err(|_| tr("The connection settings could not be read.").to_string())?;
    let entry = &settings["mcpServers"][NAME];
    let program = entry["command"].as_str().unwrap_or_default();
    if is_temporary(program) {
        return Err(move_the_app().into());
    }
    let folders = claude_desktop_folders();
    if folders.is_empty() {
        return Err(tr(
            "Claude Desktop was not found on this computer. Install it, open it \
             once and try again.",
        )
        .into());
    }
    folders.iter().try_for_each(|folder| add(folder, entry))
}

fn add(folder: &Path, entry: &Value) -> Result<(), String> {
    let path = folder.join(CONFIG);
    // Each a whole sentence, with `{path}` and `{error}`.
    let failed = |text: &str, e: std::io::Error| {
        let values = [
            ("path", path.display().to_string()),
            ("error", e.to_string()),
        ];
        fill(tr(text), &values)
    };
    std::fs::create_dir_all(folder)
        .map_err(|e| failed(noop("Could not create the folder of {path}: {error}"), e))?;
    let old = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(failed(noop("Could not read {path}: {error}"), e)),
    };
    let broken = || {
        trf!(
            "Claude Desktop's settings file has a mistake in it, so nothing was changed: {path}",
            path = path.display()
        )
    };
    let text = old.as_deref().unwrap_or("").trim_start_matches('\u{feff}');
    let mut settings: Map<String, Value> = if text.trim().is_empty() {
        Map::new()
    } else {
        serde_json::from_str(text).map_err(|_| broken())?
    };
    let servers = settings
        .entry("mcpServers")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(broken)?;
    // An entry this app made under its old name would point at a program that
    // is gone. One someone else gave the same name is left alone.
    let ours = |server: &Value| server["args"][0] == "mcp-stdio";
    if servers.get(OLD_NAME).is_some_and(ours) {
        servers.remove(OLD_NAME);
    }
    servers.insert(NAME.into(), entry.clone());

    let backup = folder.join(BACKUP);
    if old.is_some() && !backup.exists() {
        std::fs::copy(&path, &backup)
            .map_err(|e| failed(noop("Could not back up {path}: {error}"), e))?;
    }
    let new = serde_json::to_string_pretty(&settings).map_err(|_| broken())?;
    // Written beside the file and moved over it, so it is never left half written.
    let partial = folder.join(format!("{CONFIG}.kinwell-new"));
    std::fs::write(&partial, new)
        .map_err(|e| failed(noop("Could not write {path}: {error}"), e))?;
    std::fs::rename(&partial, &path)
        .map_err(|e| failed(noop("Could not replace {path}: {error}"), e))
}

/// The key in what the person pasted, which may carry quotes or the line it was
/// copied from.
pub fn clean_api_key(pasted: &str) -> Result<String, String> {
    let text = pasted.trim();
    let text = text.strip_prefix("export ").unwrap_or(text);
    let text = text.strip_prefix("ANTHROPIC_API_KEY=").unwrap_or(text);
    let key = text.trim_matches(|c: char| c.is_whitespace() || c == '"' || c == '\'');
    // Anything else could not be sent, and the failure would show what was typed.
    if key.starts_with("sk-ant-") && key.chars().all(|c| c.is_ascii_graphic()) {
        Ok(key.to_string())
    } else {
        Err(tr("That is not an Anthropic API key. A key starts with sk-ant-.").into())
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
    fn a_key_that_could_not_be_sent_is_not_taken() {
        assert!(clean_api_key("sk-ant-abc123_-x").is_ok());
        for bad in ["sk-ant-ção", "sk-ant-a\u{200b}b", "sk-ant-a\tb"] {
            assert!(clean_api_key(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn what_claude_desktop_already_has_is_kept() {
        let folder = folder("keep");
        let before = r#"{"theme":"dark","mcpServers":{"other":{"command":"x"}}}"#;
        std::fs::write(folder.join(CONFIG), format!("\u{feff}{before}")).unwrap();
        add(&folder, &json!({"command": "kinwell-design"})).unwrap();
        add(&folder, &json!({"command": "kinwell-design2"})).unwrap();
        let now = read(&folder.join(CONFIG));
        assert_eq!(now["theme"], "dark");
        assert_eq!(now["mcpServers"]["other"]["command"], "x");
        assert_eq!(
            now["mcpServers"]["kinwell-design"]["command"],
            "kinwell-design2"
        );
        // The backup is of the settings from before Kinwell Design, not from the second time.
        let backup = std::fs::read_to_string(folder.join(BACKUP)).unwrap();
        assert_eq!(backup, format!("\u{feff}{before}"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_entry_from_the_old_name_is_taken_out() {
        let folder = folder("renamed");
        let before = r#"{"mcpServers":{"tandem":{"command":"tandem","args":["mcp-stdio"]}}}"#;
        std::fs::write(folder.join(CONFIG), before).unwrap();
        add(&folder, &json!({"command": "kinwell-design"})).unwrap();
        assert!(read(&folder.join(CONFIG))["mcpServers"]["tandem"].is_null());
        // Another program that happens to use the name stays.
        let other = r#"{"mcpServers":{"tandem":{"command":"bikes","args":[]}}}"#;
        std::fs::write(folder.join(CONFIG), other).unwrap();
        add(&folder, &json!({"command": "kinwell-design"})).unwrap();
        assert_eq!(
            read(&folder.join(CONFIG))["mcpServers"]["tandem"]["command"],
            "bikes"
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_missing_file_is_made_and_a_broken_one_is_left_alone() {
        let folder = folder("broken");
        add(&folder, &json!({"command": "kinwell-design"})).unwrap();
        assert_eq!(
            read(&folder.join(CONFIG))["mcpServers"]["kinwell-design"]["command"],
            "kinwell-design"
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
    fn whether_claude_desktop_has_this_app_is_told() {
        let folder = folder("state");
        let connection = Connection {
            url: String::new(),
            token: String::new(),
            claude_code: String::new(),
            claude_desktop: r#"{"mcpServers":{"kinwell-design":{"command":"here","args":["mcp-stdio","--port","1"]}}}"#
                .into(),
        };
        let folders = [folder.clone()];
        let state = || state_in(&folders, &connection);
        assert_eq!(state_in(&[], &connection), Desktop::Missing);
        assert_eq!(state(), Desktop::NotAdded);
        std::fs::write(folder.join(CONFIG), r#"{"mcpServers":{"other":{}}}"#).unwrap();
        assert_eq!(state(), Desktop::NotAdded);
        std::fs::write(folder.join(CONFIG), &connection.claude_desktop).unwrap();
        assert_eq!(state(), Desktop::Added);
        let moved = connection.claude_desktop.replace("here", "there");
        std::fs::write(folder.join(CONFIG), moved).unwrap();
        assert_eq!(state(), Desktop::Outdated);
        std::fs::write(folder.join(CONFIG), "{ not json").unwrap();
        assert_eq!(state(), Desktop::Broken);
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
