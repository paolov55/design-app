//! A picture placed from a file stays linked to it. When the file changes on
//! disk, the app offers to bring the new version into every format.
//!
//! The links are kept on this computer and not in the design: a path means
//! nothing on another one, and a shared design should not carry its author's
//! folders.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};
use std::time::UNIX_EPOCH;

use eframe::egui;
use serde::{Deserialize, Serialize};
use tandem_core::command::Command;
use tandem_core::{Asset, Document, TextEngine};
use tandem_i18n::{tr, trf};

use super::default_button::entered;
use super::{IMAGE_TYPES, dialog, files, import};
use crate::editor::Editor;
use crate::heic;

/// The oldest links are forgotten beyond this many.
const KEPT: usize = 1000;

/// What a file looked like on disk.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Stamp {
    len: u64,
    /// Milliseconds since 1970.
    modified: u64,
}

impl Stamp {
    fn of(file: &Path) -> Option<Stamp> {
        let about = std::fs::metadata(file).ok().filter(|m| m.is_file())?;
        let modified = about.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Stamp {
            len: about.len(),
            modified: modified.as_millis() as u64,
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Link {
    /// Tells the picture apart, whichever design it is in; see `key`.
    picture: u64,
    file: PathBuf,
    stamp: Stamp,
}

pub(super) fn key(data: &[u8]) -> u64 {
    (data.len() as u64) << 32 | u64::from(crc32fast::hash(data))
}

/// A file that no longer matches the picture it gave.
struct Found {
    file: PathBuf,
    stamp: Stamp,
    old: Arc<Asset>,
    /// The picture the file gives now, or none when it is still the same one.
    new: Option<Vec<u8>>,
}

#[derive(Default)]
pub(super) struct Links {
    /// Where the links are written. Without it they last until the app closes.
    path: Option<PathBuf>,
    known: Vec<Link>,
    /// Offers already answered since the app was opened, so that Undo does not
    /// ask again.
    answered: Vec<(Weak<Asset>, Stamp)>,
    /// The pictures last looked at, to look again when they are not the same.
    seen: Vec<usize>,
    focused: bool,
    due: bool,
    looking: Option<Receiver<Vec<Found>>>,
    offered: Vec<Found>,
}

impl Links {
    /// A file that is missing or cannot be read gives no links.
    pub(super) fn load(path: Option<PathBuf>) -> Self {
        let known = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Links {
            path,
            known,
            ..Links::default()
        }
    }

    /// Next to the app's other files.
    pub(super) fn default_path() -> Option<PathBuf> {
        let recovery = super::recovery_folder()?;
        Some(recovery.parent()?.join("linked-files.json"))
    }

    /// Notes that the picture with this `key` came from this file.
    pub(super) fn add(&mut self, picture: u64, file: &Path) {
        let Some(stamp) = Stamp::of(file) else {
            return;
        };
        let file = std::path::absolute(file).unwrap_or_else(|_| file.to_owned());
        self.known.retain(|l| l.picture != picture);
        self.known.push(Link {
            picture,
            file,
            stamp,
        });
        let over = self.known.len().saturating_sub(KEPT);
        self.known.drain(..over);
        self.write();
    }

    fn write(&self) {
        let Some(path) = &self.path else {
            return;
        };
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        // Losing a link costs an offer to update, not the design.
        if let Ok(bytes) = serde_json::to_vec(&self.known) {
            let _ = std::fs::write(path, bytes);
        }
    }

    /// Looks at the linked files when the window is come back to, and when the
    /// design's pictures change, as on opening one.
    pub(super) fn watch(&mut self, ctx: &egui::Context, doc: &Document) {
        let focused = ctx.input(|i| i.focused);
        self.due |= focused && !self.focused;
        self.focused = focused;
        let pictures = || doc.assets.iter().map(|a| Arc::as_ptr(&a.0) as usize);
        if !pictures().eq(self.seen.iter().copied()) {
            self.seen = pictures().collect();
            self.due = true;
        }

        if let Some(looking) = &self.looking {
            match looking.try_recv() {
                Ok(found) => {
                    self.looking = None;
                    self.take(found);
                }
                Err(TryRecvError::Disconnected) => self.looking = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.due && self.looking.is_none() {
            self.due = false;
            if self.known.is_empty() {
                return;
            }
            let known = self.known.clone();
            let pictures: Vec<_> = doc.assets.iter().map(|a| a.0.clone()).collect();
            let answered: Vec<_> = (self.answered.iter())
                .map(|(a, stamp)| (a.as_ptr() as usize, *stamp))
                .collect();
            // Off the window's thread: a file can be large, or on a slow drive.
            let (send, receive) = channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = send.send(look(&known, pictures, &answered));
                ctx.request_repaint();
            });
            self.looking = Some(receive);
        }
    }

    fn take(&mut self, found: Vec<Found>) {
        let mut saved_again = false;
        self.offered.clear();
        for found in found {
            if found.new.is_some() {
                self.offered.push(found);
            } else if let Some(link) = (self.known.iter_mut())
                .find(|l| l.file == found.file && l.picture == key(&found.old.data))
            {
                link.stamp = found.stamp;
                saved_again = true;
            }
        }
        if saved_again {
            self.write();
        }
    }

    /// The changed file to ask about in this design, if any.
    fn changed(&self, doc: &Document) -> Option<&Path> {
        let here = |f: &&Found| doc.assets.iter().any(|a| Arc::ptr_eq(&a.0, &f.old));
        self.offered.iter().find(here).map(|f| f.file.as_path())
    }

    pub(super) fn asking(&self, doc: &Document) -> bool {
        self.changed(doc).is_some()
    }

    pub(super) fn dialog(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        let Some(file) = self.changed(&editor.doc).map(Path::to_owned) else {
            return;
        };
        let name = files::file_name(&file);
        let enter = entered(ctx, "linked-file");
        let modal = dialog::modal("linked-file").show(ctx, |ui| {
            ui.set_width(380.0);
            dialog::title(ui, trf!("{name} has changed", name));
            ui.label(tr(
                "The file was saved again after you placed it. Update it in every format?",
            ));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let update = ui.add(dialog::primary(tr("Update"))).clicked();
                let keep = ui.add(dialog::secondary(tr("Not now"))).clicked();
                (update || keep).then_some(update)
            })
            .inner
        });
        let answer = modal.inner.or(modal.should_close().then_some(false));
        if let Some(update) = answer.or(enter.then_some(true)) {
            self.answer(editor, &file, update);
        }
    }

    fn answer(&mut self, editor: &mut Editor, file: &Path, update: bool) {
        let (answered, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.offered)
            .into_iter()
            .partition(|f| f.file == file);
        self.offered = others;
        let mut commands = Vec::new();
        let mut stamp = None;
        for found in answered {
            self.answered
                .push((Arc::downgrade(&found.old), found.stamp));
            let here = editor
                .doc
                .assets
                .iter()
                .any(|a| Arc::ptr_eq(&a.0, &found.old));
            let Some(data) = found.new.filter(|_| update && here) else {
                continue;
            };
            let picture = key(&data);
            match Asset::decode(&found.old.name, data) {
                Ok(asset) => {
                    commands.push(Command::UpdatePicture {
                        old: found.old.id,
                        asset: Arc::new(asset),
                    });
                    stamp = Some(picture);
                }
                Err(error) => editor.say(error),
            }
        }
        if !commands.is_empty() {
            editor.run_step(commands);
        }
        if let Some(picture) = stamp {
            self.add(picture, file);
        }
    }
}

/// The picture a file gives when placed.
fn read(file: &Path) -> Result<Vec<u8>, String> {
    if IMAGE_TYPES.contains(&import::extension(file).as_str()) {
        heic::read_picture(file)
    } else {
        tandem_import::flatten(file, &mut TextEngine::new()).map(|f| f.png)
    }
}

fn look(known: &[Link], pictures: Vec<Arc<Asset>>, answered: &[(usize, Stamp)]) -> Vec<Found> {
    // A file placed twice is read once.
    let mut given: Vec<(PathBuf, Option<Vec<u8>>)> = Vec::new();
    let mut found = Vec::new();
    for old in pictures {
        let picture = key(&old.data);
        let Some(link) = known.iter().find(|l| l.picture == picture) else {
            continue;
        };
        // A file that is gone, or that is being written, is left for later.
        let Some(stamp) = Stamp::of(&link.file) else {
            continue;
        };
        if stamp == link.stamp || answered.contains(&(Arc::as_ptr(&old) as usize, stamp)) {
            continue;
        }
        let at = given.iter().position(|(file, _)| *file == link.file);
        let at = at.unwrap_or_else(|| {
            let data = read(&link.file).ok();
            let settled = Stamp::of(&link.file) == Some(stamp);
            given.push((link.file.clone(), data.filter(|_| settled)));
            given.len() - 1
        });
        let Some(data) = &given[at].1 else {
            continue;
        };
        found.push(Found {
            file: link.file.clone(),
            stamp,
            new: (*data != old.data).then(|| data.clone()),
            old,
        });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{Color, Pixmap};

    fn png(width: u32, height: u32, shade: u8) -> Vec<u8> {
        let mut picture = Pixmap::new(width, height).unwrap();
        picture.fill(Color::from_rgba8(shade, 0, 0, 255));
        picture.encode_png().unwrap()
    }

    /// Writes the file with a time of its own, so that it always counts as saved.
    fn save(file: &Path, data: &[u8], seconds: u64) {
        std::fs::write(file, data).unwrap();
        let time = UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000 + seconds);
        let written = std::fs::File::options().write(true).open(file).unwrap();
        written.set_modified(time).unwrap();
    }

    fn pictures(editor: &Editor) -> Vec<Arc<Asset>> {
        editor.doc.assets.iter().map(|a| a.0.clone()).collect()
    }

    fn shown(editor: &Editor) -> Vec<Vec<u8>> {
        let layer = editor.doc.layers.last().unwrap();
        (editor.doc.formats.iter())
            .filter_map(|f| editor.doc.asset(layer.props(f.id).asset?))
            .map(|a| a.data.clone())
            .collect()
    }

    fn check(links: &mut Links, editor: &Editor) {
        let answered: Vec<_> = (links.answered.iter())
            .map(|(a, stamp)| (a.as_ptr() as usize, *stamp))
            .collect();
        let found = look(&links.known, pictures(editor), &answered);
        links.take(found);
    }

    #[test]
    fn a_changed_file_is_offered_once_and_updates_every_format() {
        let folder = std::env::temp_dir().join(format!("kinwell-linked-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("logo.png");
        let kept = folder.join("linked-files.json");
        let (first, second) = (png(40, 40, 10), png(40, 40, 200));
        save(&file, &first, 0);
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        editor.add_image("logo.png", first.clone(), None).unwrap();
        Links::load(Some(kept.clone())).add(key(&first), &file);

        // Read back as on the next run.
        let mut links = Links::load(Some(kept));
        check(&mut links, &editor);
        assert!(!links.asking(&editor.doc));
        // Saved again without a change to the picture: nothing to ask.
        save(&file, &first, 1);
        check(&mut links, &editor);
        assert!(!links.asking(&editor.doc));

        save(&file, &second, 2);
        check(&mut links, &editor);
        assert!(links.asking(&editor.doc));
        links.answer(&mut editor, &file, true);
        assert!(!links.asking(&editor.doc));
        let formats = editor.doc.formats.len();
        assert_eq!(shown(&editor), vec![second.clone(); formats]);
        check(&mut links, &editor);
        assert!(!links.asking(&editor.doc));

        // Undone, the old picture is back and is not asked about again.
        editor.undo();
        assert_eq!(shown(&editor), vec![first.clone(); formats]);
        check(&mut links, &editor);
        assert!(!links.asking(&editor.doc));

        // The next save is a new question, and "Not now" settles it.
        save(&file, &second, 3);
        check(&mut links, &editor);
        links.answer(&mut editor, &file, false);
        check(&mut links, &editor);
        assert!(!links.asking(&editor.doc));
        assert_eq!(shown(&editor), vec![first; formats]);

        std::fs::remove_dir_all(folder).unwrap();
    }
}
