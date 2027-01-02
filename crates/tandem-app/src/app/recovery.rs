//! Autosave: a copy of unsaved work, offered again after a crash.
//!
//! Each running app owns `<session>.tandem` (the copy), `<session>.path` (the
//! file it belongs to) and `<session>.lock`, which it keeps locked. A copy
//! whose lock is free was left behind by an app that did not close properly.
//! The user's own file is never written here.

use super::dialog;
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use tandem_i18n::{tr, trf};

use eframe::egui;
use tandem_core::{Document, LayerKind, io};

use crate::editor::Editor;

use super::TandemApp;

/// The longest a change stays only in memory.
const DELAY: Duration = Duration::from_secs(10);

/// A copy left behind by an app that stopped without closing.
pub struct Orphan {
    copy: PathBuf,
    /// The design it was made from, if that had been saved.
    pub source: Option<PathBuf>,
    /// What a design without a file was called, such as the picture it was
    /// made from.
    title: Option<String>,
    /// The headline of a design without a file, which tells one such design
    /// from another.
    words: Option<String>,
    pub saved: SystemTime,
    /// Held so that no other window offers the same copy.
    _lock: File,
}

impl Orphan {
    pub fn name(&self) -> String {
        let file = self.source.as_deref().and_then(Path::file_name);
        if let Some(file) = file {
            return file.to_string_lossy().into_owned();
        }
        let title = self.title.clone();
        let title = title.unwrap_or_else(|| tr("Untitled").into());
        match &self.words {
            Some(words) => format!("{title} \u{201c}{words}\u{201d}"),
            None => title,
        }
    }

    pub fn open(&self) -> Result<Document, String> {
        io::open(&self.copy)
    }

    /// The file that Save may write to: the original, unless something else
    /// changed it after this copy was made.
    pub fn save_target(&self) -> Option<PathBuf> {
        let source = self.source.clone()?;
        match fs::metadata(&source).and_then(|m| m.modified()) {
            Ok(changed) if changed > self.saved => None,
            _ => Some(source),
        }
    }

    pub fn delete(self) {
        remove_files(&self.copy);
    }
}

enum Job {
    /// The design, its file and the name it goes by without one.
    Write(Box<Document>, Option<PathBuf>, Option<String>),
    Remove,
    /// Drops a recovered copy, once this session's own is on disk.
    Retire(Orphan),
}

pub struct Recovery {
    copy: PathBuf,
    lock: Option<File>,
    jobs: Option<Sender<Job>>,
    errors: Receiver<String>,
    writer: Option<JoinHandle<()>>,
    /// The revision in the copy on disk, if there is one.
    written: Option<u64>,
    /// When the oldest change that is not on disk yet was made.
    since: Option<Instant>,
}

impl Recovery {
    /// Starts a session in `folder` and collects what earlier ones left behind.
    pub fn start(folder: &Path) -> Result<(Recovery, Vec<Orphan>), String> {
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        let orphans = scan(folder);
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let copy = folder.join(format!("{stamp}-{}.{}", std::process::id(), io::EXTENSION));
        let lock = File::create(copy.with_extension("lock")).map_err(|e| e.to_string())?;
        lock.try_lock().map_err(|e| e.to_string())?;

        let (jobs, inbox) = mpsc::channel::<Job>();
        let (report, errors) = mpsc::channel();
        let target = copy.clone();
        // Images make large files, so writing happens off the UI thread.
        let writer = std::thread::spawn(move || {
            let mut safe = false;
            for job in inbox {
                match job {
                    Job::Write(doc, source, title) => {
                        let written = write(&target, &doc, source.as_deref(), title.as_deref());
                        safe = written.is_ok();
                        if let Err(error) = written {
                            let _ = report.send(error);
                        }
                    }
                    Job::Remove => {
                        let _ = fs::remove_file(&target);
                        let _ = fs::remove_file(target.with_extension("path"));
                        let _ = fs::remove_file(target.with_extension("name"));
                        let _ = fs::remove_file(target.with_extension("words"));
                    }
                    // Without a copy of our own it stays, to be offered again.
                    Job::Retire(old) => {
                        if safe {
                            old.delete();
                        }
                    }
                }
            }
        });
        let recovery = Recovery {
            copy,
            lock: Some(lock),
            jobs: Some(jobs),
            errors,
            writer: Some(writer),
            written: None,
            since: None,
        };
        Ok((recovery, orphans))
    }

    /// Writes or removes the copy as the document calls for. Returns how long
    /// until it wants to be called again, when a write is waiting.
    pub fn tick(&mut self, editor: &mut Editor, now: Instant) -> Option<Duration> {
        if let Ok(error) = self.errors.try_recv() {
            editor.say(trf!("Autosave failed: {error}", error));
            // Try again with the next change or after the delay.
            self.written = None;
        }
        if !editor.dirty {
            self.since = None;
            if self.written.take().is_some() {
                self.send(Job::Remove);
            }
            return None;
        }
        if self.written == Some(editor.revision) {
            self.since = None;
            return None;
        }
        let since = *self.since.get_or_insert(now);
        let waited = now.duration_since(since);
        if waited < DELAY {
            return Some(DELAY - waited);
        }
        self.write_now(editor);
        None
    }

    /// Brings the copy up to date before its design is put away.
    pub fn flush(&mut self, editor: &mut Editor) {
        self.tick(editor, Instant::now());
        if editor.dirty && self.written != Some(editor.revision) {
            self.write_now(editor);
        }
    }

    /// The design is back under a new revision, unchanged since `flush`.
    pub fn resume(&mut self, editor: &Editor) {
        if self.written.is_some() {
            self.written = Some(editor.revision);
        }
    }

    pub fn write_now(&mut self, editor: &Editor) {
        self.written = Some(editor.revision);
        self.since = None;
        self.send(Job::Write(
            Box::new(editor.doc.clone()),
            editor.path.clone(),
            editor.name.clone(),
        ));
    }

    fn send(&self, job: Job) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
        }
    }

    /// Ends the session. `keep` leaves the copy to be offered next time.
    pub fn close(&mut self, keep: bool) {
        // Dropping the sender lets the writer finish what it has and stop.
        self.jobs = None;
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        self.lock = None;
        if keep {
            return;
        }
        remove_files(&self.copy);
    }
}

fn write(
    copy: &Path,
    doc: &Document,
    source: Option<&Path>,
    title: Option<&str>,
) -> Result<(), String> {
    io::save(doc, copy)?;
    note(&copy.with_extension("path"), source.and_then(Path::to_str))?;
    // A file is called by its own name.
    let title = title.filter(|_| source.is_none());
    note(&copy.with_extension("name"), title)?;
    let words = source.is_none().then(|| headline(doc)).flatten();
    note(&copy.with_extension("words"), words.as_deref())
}

/// The first line of the text set largest, cut short. Numbers alone, such as
/// those of a list of steps, tell little.
fn headline(doc: &Document) -> Option<String> {
    const LONGEST: usize = 24;
    let (_, text) = doc
        .layers
        .iter()
        .filter(|layer| layer.kind == LayerKind::Text)
        .filter_map(|layer| {
            let props = layer.props(layer.home);
            let scale = layer.placements.get(&layer.home)?.scale;
            let line = (props.text.lines()).find(|line| line.chars().any(char::is_alphabetic))?;
            let words: Vec<&str> = line.split_whitespace().collect();
            Some((props.font_size * scale, words.join(" ")))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    Some(match text.char_indices().nth(LONGEST) {
        Some((cut, _)) => format!("{}…", text[..cut].trim_end()),
        None => text,
    })
}

/// Writes `text` beside a copy, or clears what an earlier write left there.
fn note(path: &Path, text: Option<&str>) -> Result<(), String> {
    match text {
        Some(text) => fs::write(path, text).map_err(|e| e.to_string()),
        None => {
            let _ = fs::remove_file(path);
            Ok(())
        }
    }
}

fn remove_files(copy: &Path) {
    // The last one is a copy that was still being written.
    let all = [
        io::EXTENSION,
        io::OLD_EXTENSION,
        "path",
        "name",
        "words",
        "lock",
        "kinwell.tmp",
    ];
    for extension in all {
        let _ = fs::remove_file(copy.with_extension(extension));
    }
}

/// Copies whose owner is gone, newest first. Clears away empty sessions.
fn scan(folder: &Path) -> Vec<Orphan> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<Orphan> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            if path.extension()? != "lock" {
                return None;
            }
            let lock = File::options().read(true).write(true).open(&path).ok()?;
            match lock.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock | TryLockError::Error(_)) => return None,
            }
            // A session of the app under its old name left the old extension.
            let copy = io::EXTENSIONS
                .map(|extension| path.with_extension(extension))
                .into_iter()
                .find(|copy| copy.exists())
                .unwrap_or_else(|| path.with_extension(io::EXTENSION));
            let Ok(saved) = fs::metadata(&copy).and_then(|m| m.modified()) else {
                drop(lock);
                remove_files(&copy);
                return None;
            };
            let source = fs::read_to_string(copy.with_extension("path"))
                .ok()
                .map(PathBuf::from);
            let title = fs::read_to_string(copy.with_extension("name")).ok();
            let words = fs::read_to_string(copy.with_extension("words")).ok();
            Some(Orphan {
                copy,
                source,
                title,
                words,
                saved,
                _lock: lock,
            })
        })
        .collect();
    found.sort_by_key(|o| std::cmp::Reverse(o.saved));
    found
}

/// The folder names of the app's own files: today's, and the one from when
/// it was called Tandem.
const HOME_NAMES: [&str; 2] = if cfg!(any(windows, target_os = "macos")) {
    ["Kinwell Design", "Tandem"]
} else {
    ["kinwell-design", "tandem"]
};

/// The folder that holds every folder like the app's own.
fn homes() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        Some(var("HOME")?.join("Library/Application Support"))
    } else {
        var("XDG_STATE_HOME").or_else(|| Some(var("HOME")?.join(".local/state")))
    }
}

/// Where recovery copies live on this system.
pub fn default_folder() -> Option<PathBuf> {
    let name = if cfg!(any(windows, target_os = "macos")) {
        "Recovery"
    } else {
        "recovery"
    };
    Some(homes()?.join(HOME_NAMES[0]).join(name))
}

/// Brings what was kept under the app's old name, such as brands, the library,
/// settings and recovery copies, to where it is now looked for.
pub fn bring_old_files() {
    if let Some(homes) = homes() {
        let [new, old] = HOME_NAMES.map(|name| homes.join(name));
        move_missing(&old, &new);
    }
}

/// Moves what is in `old` and not yet in `new`, folder by folder, and removes
/// what is left empty. Anything that cannot be moved stays where it was, to be
/// tried again at the next start.
fn move_missing(old: &Path, new: &Path) {
    if !new.exists() && fs::rename(old, new).is_ok() {
        return;
    }
    if !old.is_dir() || !new.is_dir() {
        return;
    }
    for entry in fs::read_dir(old).into_iter().flatten().flatten() {
        move_missing(&entry.path(), &new.join(entry.file_name()));
    }
    // Fails while something is still in it, which is what is wanted.
    let _ = fs::remove_dir(old);
}

pub(super) fn age(saved: SystemTime) -> String {
    let minutes = saved.elapsed().map_or(0, |d| d.as_secs() / 60);
    match minutes {
        0 => tr("moments ago").into(),
        1 => tr("1 minute ago").into(),
        2..60 => trf!("{n} minutes ago", n = minutes),
        60..120 => tr("1 hour ago").into(),
        120..1440 => trf!("{n} hours ago", n = minutes / 60),
        1440..2880 => tr("1 day ago").into(),
        _ => trf!("{n} days ago", n = minutes / 1440),
    }
}

/// The app's side of autosave.
#[derive(Default)]
pub struct Autosave {
    /// The copy of the design being worked on.
    recovery: Option<Recovery>,
    folder: Option<PathBuf>,
    /// Waiting for the user to decide.
    orphans: Vec<Orphan>,
}

impl Autosave {
    /// Whether there is work from an earlier run waiting to be recovered.
    pub(super) fn has_orphans(&self) -> bool {
        !self.orphans.is_empty()
    }

    pub fn start(editor: &mut Editor) -> Self {
        let Some(folder) = default_folder() else {
            return Autosave::default();
        };
        match Recovery::start(&folder) {
            Ok((recovery, orphans)) => Autosave {
                recovery: Some(recovery),
                folder: Some(folder),
                orphans,
            },
            Err(error) => {
                editor.say(trf!("Autosave is off: {error}", error));
                Autosave::default()
            }
        }
    }

    pub fn update(&mut self, ctx: &egui::Context, editor: &mut Editor, dragging: bool) {
        // Half a drag is not worth keeping.
        if dragging {
            return;
        }
        if let Some(recovery) = &mut self.recovery
            && let Some(wait) = recovery.tick(editor, Instant::now())
        {
            // Nothing else may wake the app before the write is due.
            ctx.request_repaint_after(wait);
        }
    }

    /// Called as the app closes. Work that the user did not save or give up
    /// stays behind for the next start.
    pub fn close(&mut self, editor: &Editor, discarded: bool) {
        if let Some(recovery) = &mut self.recovery {
            let keep = editor.dirty && !discarded;
            if keep {
                recovery.write_now(editor);
            }
            recovery.close(keep);
        }
    }

    /// A copy for one more open design.
    pub fn another(&self) -> Option<Recovery> {
        let folder = self.folder.as_deref()?;
        // What earlier runs left behind was collected when this one started.
        Recovery::start(folder).ok().map(|(recovery, _)| recovery)
    }

    /// Swaps the copy being kept for that of the design being switched to.
    /// `editor` still holds the one being left.
    pub fn put_away(&mut self, editor: &mut Editor, other: &mut Option<Recovery>) {
        if let Some(recovery) = &mut self.recovery {
            recovery.flush(editor);
        }
        std::mem::swap(&mut self.recovery, other);
    }

    pub fn resume(&mut self, editor: &Editor) {
        if let Some(recovery) = &mut self.recovery {
            recovery.resume(editor);
        }
    }

    fn recover(&mut self, index: usize, editor: &mut Editor) -> bool {
        match self.orphans[index].open() {
            Ok(doc) => {
                let orphan = self.orphans.remove(index);
                editor.replace_document(doc, orphan.save_target());
                editor.name = orphan.title.clone();
                editor.dirty = true;
                if let Some(recovery) = &mut self.recovery {
                    // The old copy goes only after ours is written: the app
                    // may stop again before then.
                    recovery.write_now(editor);
                    recovery.send(Job::Retire(orphan));
                }
                editor.say("Recovered. Save to keep it.");
                true
            }
            Err(error) => {
                editor.say(trf!("Could not recover: {error}", error));
                false
            }
        }
    }
}

impl TandemApp {
    pub(super) fn recovery_dialog(&mut self, ctx: &egui::Context) {
        if self.autosave.orphans.is_empty() {
            return;
        }
        let mut recover = None;
        let mut delete = None;
        let mut later = false;
        let modal = dialog::modal("recovery").show(ctx, |ui| {
            ui.set_width(380.0);
            dialog::title(ui, tr("Recover unsaved work"));
            ui.label(tr("Kinwell Design closed before these changes were saved."));
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    for (i, orphan) in self.autosave.orphans.iter().enumerate() {
                        // Buttons of its own, so that the keyboard does not
                        // stay on "Recover" or "Delete" of the next one once
                        // this one has gone.
                        ui.push_id(&orphan.copy, |ui| {
                            let rtl = crate::mirror::rtl();
                            ui.horizontal(|ui| {
                                // The buttons take their room first, and the
                                // name wraps in what is left.
                                ui.with_layout(crate::mirror::far(rtl), |ui| {
                                    if ui.button(tr("Delete")).clicked() {
                                        delete = Some(i);
                                    }
                                    if ui.button(tr("Recover")).clicked() {
                                        recover = Some(i);
                                    }
                                    ui.with_layout(crate::mirror::near(rtl), |ui| {
                                        let row =
                                            format!("{}, {}", orphan.name(), age(orphan.saved));
                                        ui.add(egui::Label::new(row).wrap());
                                    });
                                });
                            });
                        });
                    }
                });
            ui.add_space(8.0);
            later = dialog::alone(ui, dialog::secondary(tr("Ask me next time"))).clicked();
        });
        if let Some(i) = delete {
            self.autosave.orphans.remove(i).delete();
        } else if let Some(i) = recover {
            // Each comes back in a tab of its own, or in place of its file
            // where that is open and unchanged: with two tabs on one file,
            // saving the older one would undo what was just recovered.
            let file = self.autosave.orphans[i].save_target();
            let open = file.is_some_and(|f| self.show_open_file(&f));
            let made = (!open || self.editor.dirty) && self.make_room();
            if self.autosave.recover(i, &mut self.editor) {
                self.canvas.reset();
            } else if made {
                self.close_tab();
            }
        } else if later || modal.should_close() {
            self.autosave.orphans.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{LayerKind, Props, Rect, TextEngine};

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tandem-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn edited() -> Editor {
        let mut e = Editor::new(Document::new_social(), TextEngine::bundled_only());
        e.add_layer(
            LayerKind::Rect,
            Rect::new(10.0, 10.0, 100.0, 100.0),
            Props::default(),
        );
        e.commit();
        e
    }

    /// Stops the writer without cleaning up, as a crash would.
    fn crash(mut recovery: Recovery) {
        recovery.close(true);
    }

    #[test]
    fn designs_without_a_file_are_told_apart_by_their_headline() {
        let dir = folder("headline");
        let mut editor = edited();
        for (text, size) in [
            ("3", 300.0),
            ("Small print", 20.0),
            ("Summer sale starts on Friday\nmore", 90.0),
        ] {
            let props = Props {
                text: text.into(),
                font_size: size,
                ..Props::default()
            };
            let area = Rect::new(10.0, 10.0, 900.0, 200.0);
            editor.add_layer(LayerKind::Text, area, props);
        }
        editor.commit();
        let (mut first, _) = Recovery::start(&dir).unwrap();
        first.write_now(&editor);
        crash(first);
        let (mut next, mut orphans) = Recovery::start(&dir).unwrap();
        assert_eq!(
            orphans[0].name(),
            "Untitled \u{201c}Summer sale starts on Fr…\u{201d}"
        );
        orphans.remove(0).delete();
        next.close(false);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_design_put_away_is_copied_at_once() {
        let dir = folder("put-away");
        let mut editor = edited();
        let (mut first, _) = Recovery::start(&dir).unwrap();
        // Well before the delay is up.
        first.flush(&mut editor);
        crash(first);
        let (second, orphans) = Recovery::start(&dir).unwrap();
        assert_eq!(orphans.len(), 1);
        assert_eq!(
            orphans[0].open().unwrap().layers.len(),
            editor.doc.layers.len()
        );
        drop(second);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_copy_is_written_after_the_delay_and_offered_after_a_crash() {
        let dir = folder("crash");
        let mut editor = edited();
        let (mut first, orphans) = Recovery::start(&dir).unwrap();
        assert!(orphans.is_empty());
        let start = Instant::now();
        assert_eq!(first.tick(&mut editor, start), Some(DELAY));
        assert_eq!(first.tick(&mut editor, start + DELAY), None);
        // While the first app is alive, a second one leaves its copy alone.
        let (second, orphans) = Recovery::start(&dir).unwrap();
        assert!(orphans.is_empty());
        crash(first);
        crash(second);

        let (mut third, mut orphans) = Recovery::start(&dir).unwrap();
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].name(), "Untitled");
        assert_eq!(orphans[0].open().unwrap().layers, editor.doc.layers);
        orphans.remove(0).delete();
        third.close(false);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_design_without_a_file_keeps_its_name() {
        let dir = folder("name");
        let mut editor = edited();
        editor.name = Some("red-panda".into());
        let (mut first, _) = Recovery::start(&dir).unwrap();
        first.write_now(&editor);
        crash(first);
        let (recovery, orphans) = Recovery::start(&dir).unwrap();
        assert_eq!(orphans[0].name(), "red-panda");

        let mut autosave = Autosave {
            recovery: Some(recovery),
            orphans,
            ..Autosave::default()
        };
        let mut next = Editor::new(Document::new_social(), TextEngine::bundled_only());
        assert!(autosave.recover(0, &mut next));
        assert_eq!(next.title(), "red-panda");
        // Recovered and lost once more, it is still called that.
        autosave.close(&next, false);
        let (mut last, mut orphans) = Recovery::start(&dir).unwrap();
        assert_eq!(orphans[0].name(), "red-panda");
        orphans.remove(0).delete();
        last.close(false);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_recovered_copy_stays_until_another_is_written() {
        let dir = folder("retire");
        let editor = edited();
        let (mut first, _) = Recovery::start(&dir).unwrap();
        first.write_now(&editor);
        crash(first);
        let (recovery, orphans) = Recovery::start(&dir).unwrap();
        // The new copy cannot be written: a folder is in its way.
        fs::create_dir_all(recovery.copy.join("in the way")).unwrap();
        let mut autosave = Autosave {
            recovery: Some(recovery),
            orphans,
            ..Autosave::default()
        };
        let mut next = Editor::new(Document::new_social(), TextEngine::bundled_only());
        assert!(autosave.recover(0, &mut next));
        autosave.close(&next, true);
        let (_last, orphans) = Recovery::start(&dir).unwrap();
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].open().unwrap().layers, editor.doc.layers);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saving_and_closing_leave_nothing_behind() {
        let dir = folder("clean");
        let mut editor = edited();
        let file = dir.join("saved").join("post.tandem");
        let (mut recovery, _) = Recovery::start(&dir).unwrap();
        recovery.write_now(&editor);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        editor.save_to(&file).unwrap();
        recovery.tick(&mut editor, Instant::now());
        recovery.close(false);
        let (_next, orphans) = Recovery::start(&dir).unwrap();
        assert!(orphans.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_goes_to_the_original_only_if_it_has_not_changed_since() {
        let dir = folder("target");
        let mut editor = edited();
        let file = dir.join("post.tandem");
        fs::create_dir_all(&dir).unwrap();
        editor.save_to(&file).unwrap();
        editor.nudge(1.0, 0.0);
        let (mut recovery, _) = Recovery::start(&dir.join("recovery")).unwrap();
        recovery.write_now(&editor);
        crash(recovery);
        let (_next, orphans) = Recovery::start(&dir.join("recovery")).unwrap();
        assert_eq!(orphans[0].name(), "post.tandem");
        assert_eq!(orphans[0].save_target(), Some(file.clone()));
        let later = orphans[0].saved + Duration::from_secs(5);
        File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(orphans[0].save_target(), None);
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod old_name_tests {
    use super::*;

    #[test]
    fn files_kept_under_the_old_name_are_brought_along() {
        let root = std::env::temp_dir().join(format!("kinwell-moved-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join("tandem"), root.join("kinwell-design"));
        fs::create_dir_all(old.join("library")).unwrap();
        fs::write(old.join("brands.json"), "mine").unwrap();
        fs::write(old.join("library/logo"), "drawn").unwrap();
        // Made by the new app before the old files were reached.
        fs::create_dir_all(new.join("library")).unwrap();
        fs::write(new.join("recent.json"), "newer").unwrap();
        fs::write(old.join("recent.json"), "older").unwrap();
        move_missing(&old, &new);
        let read = |name: &str| fs::read_to_string(new.join(name)).unwrap();
        assert_eq!(read("brands.json"), "mine");
        assert_eq!(read("library/logo"), "drawn");
        assert_eq!(read("recent.json"), "newer");
        assert!(old.join("recent.json").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
