//! Fetching, checking and deleting a model that is too large to ship with the app.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

/// A file the app may fetch, and how to know it is the right one.
#[derive(Debug, Clone, Copy)]
pub struct Wanted {
    pub url: &'static str,
    pub file: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// The object-removal network.
pub const REMOVAL: Wanted = Wanted {
    url: inpaint_model::URL,
    file: inpaint_model::FILE,
    bytes: inpaint_model::BYTES,
    sha256: inpaint_model::SHA256,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    /// The file could not be fetched.
    Network,
    /// What arrived, or what is on disk, is not the file asked for.
    Wrong,
    /// It could not be written or read.
    Disk,
}

/// Where downloaded models are kept: next to the app's other files.
pub fn folder() -> Option<PathBuf> {
    let recovery = crate::app::recovery_folder()?;
    Some(recovery.parent()?.join("models"))
}

pub fn path(wanted: &Wanted) -> Option<PathBuf> {
    Some(folder()?.join(wanted.file))
}

/// Whether the file is there and of the right length; [`read`] checks the rest.
pub fn has(wanted: &Wanted, path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == wanted.bytes)
}

/// The content of a downloaded file, only if it is exactly the one wanted.
pub fn read(wanted: &Wanted, path: &Path) -> Result<Vec<u8>, Failure> {
    let data = std::fs::read(path).map_err(|_| Failure::Disk)?;
    if data.len() as u64 != wanted.bytes || hex(&Sha256::digest(&data)) != wanted.sha256 {
        return Err(Failure::Wrong);
    }
    Ok(data)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Writes what `from` gives to `to`, and keeps it only if it is the file wanted. `done`
/// counts the bytes as they arrive; setting `cancel` stops between two pieces.
pub fn keep(
    wanted: &Wanted,
    mut from: impl Read,
    to: &Path,
    done: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<(), Failure> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let folder = to.parent().ok_or(Failure::Disk)?;
    std::fs::create_dir_all(folder).map_err(|_| Failure::Disk)?;
    // A name of its own, so a cancelled download cannot write into the next one.
    let part = to.with_extension(format!(
        "{}-{}.part",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let mut file = std::fs::File::create(&part).map_err(|_| Failure::Disk)?;
        let mut hash = Sha256::new();
        let mut piece = vec![0; 1 << 16];
        let mut length = 0;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Failure::Cancelled);
            }
            let n = match from.read(&mut piece) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(Failure::Network),
            };
            length += n as u64;
            if length > wanted.bytes {
                return Err(Failure::Wrong);
            }
            hash.update(&piece[..n]);
            file.write_all(&piece[..n]).map_err(|_| Failure::Disk)?;
            done.store(length, Ordering::Relaxed);
        }
        if length < wanted.bytes {
            return Err(Failure::Network);
        }
        if hex(&hash.finalize()) != wanted.sha256 {
            return Err(Failure::Wrong);
        }
        file.sync_all().map_err(|_| Failure::Disk)?;
        drop(file);
        std::fs::rename(&part, to).map_err(|_| Failure::Disk)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written
}

/// Fetches the file over the network. Call it away from the window.
pub fn fetch(
    wanted: &Wanted,
    to: &Path,
    done: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<(), Failure> {
    let answer = reqwest::blocking::Client::builder()
        .user_agent("kinwell-design")
        .connect_timeout(Duration::from_secs(20))
        // The whole file, on a slow line; the default would give up after 30 seconds.
        .timeout(Duration::from_secs(60 * 60))
        .build()
        .and_then(|client| client.get(wanted.url).send())
        .and_then(|answer| answer.error_for_status())
        .map_err(|_| Failure::Network)?;
    keep(wanted, answer, to, done, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELLO: Wanted = Wanted {
        url: "",
        file: "hello.onnx",
        bytes: 5,
        sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
    };

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kinwell-models-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn files(dir: &Path) -> usize {
        std::fs::read_dir(dir).map_or(0, |d| d.count())
    }

    #[test]
    fn only_the_file_asked_for_is_kept() {
        let dir = scratch("keep");
        let to = dir.join(HELLO.file);
        let (done, go) = (AtomicU64::new(0), AtomicBool::new(false));
        for (sent, failure) in [
            (&b"hellp"[..], Failure::Wrong),
            (b"hell", Failure::Network),
            (b"hello!", Failure::Wrong),
        ] {
            assert_eq!(keep(&HELLO, sent, &to, &done, &go), Err(failure));
            assert_eq!(files(&dir), 0, "nothing is left behind");
        }
        let stop = AtomicBool::new(true);
        assert_eq!(
            keep(&HELLO, &b"hello"[..], &to, &done, &stop),
            Err(Failure::Cancelled)
        );
        assert_eq!(files(&dir), 0);
        assert_eq!(keep(&HELLO, &b"hello"[..], &to, &done, &go), Ok(()));
        assert!(has(&HELLO, &to));
        assert_eq!(done.load(Ordering::Relaxed), 5);
        assert_eq!(read(&HELLO, &to), Ok(b"hello".to_vec()));
        // Changed on disk since: not used.
        std::fs::write(&to, b"jello").unwrap();
        assert_eq!(read(&HELLO, &to), Err(Failure::Wrong));
        let _ = std::fs::remove_dir_all(dir);
    }
}
