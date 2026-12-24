//! Files that the operating system asks a running (or starting) app to open.
//!
//! On macOS a double-clicked document does not arrive in `argv`. AppKit sends
//! `application:openURLs:` to the application delegate, and winit 0.30 does not
//! implement it. This crate adds that method to winit's delegate.
//!
//! On other systems [`install`] does nothing, so callers need no `cfg`.
//!
//! ```no_run
//! tandem_macos_open::install(); // on the main thread, before the event loop runs
//! // In the app creator: wake the UI when a file arrives.
//! tandem_macos_open::set_waker(|| { /* ctx.request_repaint() */ });
//! // Each frame:
//! for path in tandem_macos_open::take_opened_files() {
//!     println!("open {}", path.display());
//! }
//! ```

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

#[cfg(target_os = "macos")]
mod macos;

type Waker = Arc<dyn Fn() + Send + Sync>;

struct Inbox {
    paths: Vec<PathBuf>,
    waker: Option<Waker>,
}

static INBOX: Mutex<Inbox> = Mutex::new(Inbox {
    paths: Vec::new(),
    waker: None,
});

fn inbox() -> MutexGuard<'static, Inbox> {
    INBOX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Start listening. Call once on the main thread before the event loop runs
/// (before `eframe::run_native`).
pub fn install() {
    #[cfg(target_os = "macos")]
    macos::install();
}

/// Set the function that wakes the UI when files arrive. It runs right away if
/// files are already waiting.
pub fn set_waker(waker: impl Fn() + Send + Sync + 'static) {
    let waker: Waker = Arc::new(waker);
    let pending = {
        let mut inbox = inbox();
        inbox.waker = Some(waker.clone());
        !inbox.paths.is_empty()
    };
    if pending {
        waker();
    }
}

/// Take the files received since the last call, oldest first.
pub fn take_opened_files() -> Vec<PathBuf> {
    std::mem::take(&mut inbox().paths)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn deliver(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let waker = {
        let mut inbox = inbox();
        inbox.paths.extend(paths);
        inbox.waker.clone()
    };
    // Called outside the lock so the waker may call back into this crate.
    if let Some(waker) = waker {
        waker();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn delivers_in_order_and_wakes() {
        static WOKEN: AtomicUsize = AtomicUsize::new(0);

        deliver(vec![PathBuf::from("a.tandem")]);
        set_waker(|| {
            WOKEN.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(
            WOKEN.load(Ordering::SeqCst),
            1,
            "pending file wakes at once"
        );

        deliver(vec![PathBuf::from("b.tandem")]);
        assert_eq!(WOKEN.load(Ordering::SeqCst), 2);
        deliver(Vec::new());
        assert_eq!(WOKEN.load(Ordering::SeqCst), 2);

        assert_eq!(
            take_opened_files(),
            [PathBuf::from("a.tandem"), PathBuf::from("b.tandem")]
        );
        assert!(take_opened_files().is_empty());
    }
}
