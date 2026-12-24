//! How big each file in the export window will be, found by making the files
//! in the background and throwing them away.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use design_export::{Control, ExportRequest, NoteKind, Outcome, Severity};
use eframe::egui;
use tandem_core::{Document, FormatId};

use super::ExportOptions;
use super::export_window::run_export;

/// How long the settings have to stay put before files are made.
const SETTLE: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct FileSize {
    pub bytes: u64,
    /// Set for lossy pictures.
    pub quality: Option<u8>,
    /// The size limit could not be met.
    pub over_limit: bool,
}

/// What the sizes were worked out for.
#[derive(PartialEq)]
pub(super) struct Wanted {
    pub options: ExportOptions,
    pub skipped: Vec<FormatId>,
    /// The document's revision.
    pub revision: u64,
}

struct Job {
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<HashMap<String, FileSize>>,
}

#[derive(Default)]
pub(super) struct Sizes {
    wanted: Option<Wanted>,
    since: Option<Instant>,
    job: Option<Job>,
    /// By path inside the folder; `None` until they are known.
    found: Option<HashMap<String, FileSize>>,
}

impl Sizes {
    /// Call every frame while the window is open. `make` gives what to export.
    pub fn update(
        &mut self,
        ctx: &egui::Context,
        wanted: Wanted,
        make: impl FnOnce() -> (Document, ExportRequest),
    ) {
        if self.wanted.as_ref() != Some(&wanted) {
            self.wanted = Some(wanted);
            self.since = Some(Instant::now());
            self.found = None;
            if let Some(job) = &self.job {
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
        if self.job.as_ref().is_some_and(|j| j.thread.is_finished())
            && let Some(job) = self.job.take()
            && !job.cancel.load(Ordering::Relaxed)
        {
            self.found = Some(job.thread.join().unwrap_or_default());
        }
        // One at a time: a cancelled job finishes its current files first.
        if self.job.is_none()
            && self.found.is_none()
            && let Some(since) = self.since
        {
            let waited = since.elapsed();
            if waited < SETTLE {
                ctx.request_repaint_after(SETTLE - waited);
                return;
            }
            let (doc, request) = make();
            self.job = start(ctx, doc, request);
            if self.job.is_none() {
                self.found = Some(HashMap::new());
            }
        }
        if self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
    }

    pub fn working(&self) -> bool {
        self.found.is_none()
    }

    pub fn of(&self, path: &str) -> Option<FileSize> {
        self.found.as_ref()?.get(path).copied()
    }

    /// All the files together, once every one of `count` is known.
    pub fn total(&self, count: usize) -> Option<u64> {
        let found = self.found.as_ref()?;
        (found.len() == count).then(|| found.values().map(|f| f.bytes).sum())
    }
}

impl Drop for Sizes {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// A folder of this run's own, which must not exist yet.
fn scratch_folder() -> Option<PathBuf> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let folder = std::env::temp_dir().join(format!(
        "tandem-sizes-{}-{}-{stamp}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&folder).ok()?;
    Some(folder)
}

fn start(ctx: &egui::Context, doc: Document, request: ExportRequest) -> Option<Job> {
    let cancel = Arc::new(AtomicBool::new(false));
    let thread = std::thread::Builder::new()
        .name("export-sizes".into())
        .spawn({
            let (ctx, cancel) = (ctx.clone(), cancel.clone());
            move || {
                let found = measure(doc, request, &cancel);
                ctx.request_repaint();
                found
            }
        })
        .ok()?;
    Some(Job { cancel, thread })
}

fn measure(
    doc: Document,
    request: ExportRequest,
    cancel: &AtomicBool,
) -> HashMap<String, FileSize> {
    let Some(folder) = scratch_folder() else {
        return HashMap::new();
    };
    let control = Control {
        cancel: Some(cancel),
        progress: None,
    };
    let finished = run_export(doc, request, folder.clone(), control);
    let _ = std::fs::remove_dir_all(folder);
    let Ok(finished) = finished else {
        return HashMap::new();
    };
    finished
        .report
        .files
        .into_iter()
        .filter_map(|file| {
            let Outcome::Written { bytes, quality } = file.outcome else {
                return None;
            };
            let over_limit = file
                .notes
                .iter()
                .any(|n| n.kind == NoteKind::SizeTarget && n.severity == Severity::Lost);
            let size = FileSize {
                bytes,
                quality,
                over_limit,
            };
            Some((file.file.path, size))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    #[test]
    fn sizes_match_the_files_and_nothing_is_left_behind() {
        let doc = sample::document();
        let options = ExportOptions {
            jpg: true,
            limit_size: true,
            limit_kb: 10,
            ..ExportOptions::default()
        };
        let request = options.request("Sample");
        let cancel = AtomicBool::new(false);
        let found = measure(doc.clone(), request.clone(), &cancel);
        assert_eq!(found.len(), doc.formats.len() * 2);
        let jpg = &found["Sample-Feed.jpg"];
        assert!(jpg.quality.is_some_and(|q| q < 90));
        assert_eq!(jpg.over_limit, jpg.bytes > 10_000);

        let folder = scratch_folder().unwrap();
        run_export(doc, request, folder.clone(), Control::default()).unwrap();
        for (path, size) in &found {
            let written = std::fs::metadata(folder.join(path)).unwrap().len();
            assert_eq!(written, size.bytes, "{path}");
        }
        std::fs::remove_dir_all(folder).unwrap();

        cancel.store(true, Ordering::Relaxed);
        let doc = sample::document();
        assert!(measure(doc, options.request("Sample"), &cancel).is_empty());
    }
}
