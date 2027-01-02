//! What is kept with a design for whoever reviews it: comments pinned to a point
//! of a format, and named versions to go back to. Neither is ever drawn into an
//! export.

use std::sync::Arc;
use tandem_i18n::{tr, trf};

use serde::{Deserialize, Serialize};

use crate::model::{Document, FormatId};

/// The most versions a design keeps: each makes the file, and every recovery
/// copy of it, longer.
pub const MAX_VERSIONS: usize = 30;
/// The longest a comment can be, in characters.
pub const MAX_COMMENT: usize = 4_000;

/// A remark pinned to a point of one format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Comment {
    pub id: u64,
    pub format: FormatId,
    pub x: f32,
    pub y: f32,
    pub text: String,
    /// Dealt with. It stays, faded, until it is deleted.
    #[serde(default)]
    pub done: bool,
}

/// The design as it stood when a name was given to it.
#[derive(Clone, Debug)]
pub struct SavedVersion {
    pub name: String,
    /// Seconds since 1970.
    pub saved_at: u64,
    /// With the pictures it shows, and no versions of its own.
    pub document: Arc<Document>,
}

/// A saved design is never changed, so the same one is the equal one.
impl PartialEq for SavedVersion {
    fn eq(&self, other: &Self) -> bool {
        (&self.name, self.saved_at) == (&other.name, other.saved_at)
            && Arc::ptr_eq(&self.document, &other.document)
    }
}

/// Text that is not only spaces, cut to what a comment can hold.
fn words(text: &str) -> Result<String, String> {
    let text: String = text.trim().chars().take(MAX_COMMENT).collect();
    if text.is_empty() {
        Err(tr("A comment needs some text.").into())
    } else {
        Ok(text)
    }
}

impl Document {
    pub fn comment(&self, id: u64) -> Option<&Comment> {
        self.comments.iter().find(|c| c.id == id)
    }

    fn comment_mut(&mut self, id: u64) -> Result<&mut Comment, String> {
        (self.comments.iter_mut())
            .find(|c| c.id == id)
            .ok_or(trf!("There is no comment {id}.", id))
    }

    /// The number shown on a comment's pin: its place among them all.
    pub fn comment_number(&self, id: u64) -> usize {
        (self.comments.iter().position(|c| c.id == id)).map_or(0, |i| i + 1)
    }

    /// A point inside the format, for a pin that must stay in reach.
    fn inside(&self, format: FormatId, x: f32, y: f32) -> Result<(f32, f32), String> {
        let format = (self.format(format)).ok_or(trf!("There is no format {id}.", id = format))?;
        let (width, height) = format.size();
        let hold = |v: f32, most: f32| {
            if v.is_finite() {
                v.clamp(0.0, most)
            } else {
                0.0
            }
        };
        Ok((hold(x, width), hold(y, height)))
    }

    pub fn add_comment(
        &mut self,
        format: FormatId,
        x: f32,
        y: f32,
        text: &str,
    ) -> Result<u64, String> {
        let (x, y) = self.inside(format, x, y)?;
        let text = words(text)?;
        let id = self.take_id();
        self.comments.push(Comment {
            id,
            format,
            x,
            y,
            text,
            done: false,
        });
        Ok(id)
    }

    pub fn edit_comment(&mut self, id: u64, text: &str) -> Result<(), String> {
        let text = words(text)?;
        self.comment_mut(id)?.text = text;
        Ok(())
    }

    pub fn move_comment(&mut self, id: u64, x: f32, y: f32) -> Result<(), String> {
        let format = self.comment_mut(id)?.format;
        let (x, y) = self.inside(format, x, y)?;
        let comment = self.comment_mut(id)?;
        (comment.x, comment.y) = (x, y);
        Ok(())
    }

    pub fn resolve_comment(&mut self, id: u64, done: bool) -> Result<(), String> {
        self.comment_mut(id)?.done = done;
        Ok(())
    }

    pub fn delete_comment(&mut self, id: u64) -> Result<(), String> {
        self.comment_mut(id)?;
        self.comments.retain(|c| c.id != id);
        Ok(())
    }

    /// Keeps the design as it is now under `name`. The newest version is last.
    /// False when there are `MAX_VERSIONS` already.
    pub fn save_version(&mut self, name: &str, saved_at: u64) -> bool {
        if self.versions.len() >= MAX_VERSIONS {
            return false;
        }
        let mut now = self.clone();
        now.versions = Vec::new();
        self.versions.push(SavedVersion {
            name: name.trim().to_string(),
            saved_at,
            document: Arc::new(now),
        });
        true
    }

    /// Puts the design back as a version has it. The list of versions stays, and
    /// so do the comments, which are about the work and not part of it.
    pub fn restore_version(&mut self, index: usize) -> bool {
        let Some(version) = self.versions.get(index) else {
            return false;
        };
        let mut restored = (*version.document).clone();
        restored.versions = std::mem::take(&mut self.versions);
        restored.comments = std::mem::take(&mut self.comments);
        // What has been made since must not get an id again.
        restored.next_id = restored.next_id.max(self.next_id);
        *self = restored;
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::history::History;
    use crate::io::{from_json, to_json};
    use crate::model::Document;

    #[test]
    fn comments_stay_on_their_format_and_go_with_it() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let id = doc
            .add_comment(story, 90_000.0, f32::NAN, "  Bigger  ")
            .unwrap();
        let comment = doc.comment(id).unwrap();
        assert_eq!((comment.x, comment.y), (1080.0, 0.0));
        assert_eq!(comment.text, "Bigger");
        assert!(doc.add_comment(feed, 1.0, 1.0, "   ").is_err());
        assert!(doc.edit_comment(id + 1, "x").is_err());
        doc.remove_format(story);
        assert!(doc.comments.is_empty());
    }

    #[test]
    fn a_version_brings_the_design_back_and_keeps_later_comments() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        doc.background = [1, 2, 3, 255];
        doc.save_version("first", 10);
        doc.background = [9, 9, 9, 255];
        let note = doc.add_comment(feed, 1.0, 1.0, "why").unwrap();
        assert!(doc.restore_version(0));
        assert_eq!(doc.background, [1, 2, 3, 255]);
        assert!(doc.comment(note).is_some());
        assert_eq!(doc.versions.len(), 1);
        assert!(doc.add_comment(feed, 1.0, 1.0, "new").unwrap() > note);
        assert!(!doc.restore_version(3));
    }

    #[test]
    fn undo_does_not_lose_a_version() {
        let mut doc = Document::new_social();
        let mut history = History::default();
        history.push(doc.clone());
        doc.background = [1, 2, 3, 255];
        doc.save_version("kept", 10);
        assert!(history.undo(&mut doc));
        assert_eq!(doc.versions.len(), 1);
        assert!(history.redo(&mut doc));
        assert_eq!(doc.versions.len(), 1);
    }

    #[test]
    fn a_file_keeps_comments_and_versions() {
        let mut doc = Document::new_social();
        let plain = to_json(&doc).unwrap();
        assert!(plain.starts_with("{\"version\":2,"));
        assert!(!plain.contains("versions") && !plain.contains("comments"));

        doc.add_comment(doc.formats[0].id, 5.0, 6.0, "note")
            .unwrap();
        doc.save_version("first", 10);
        doc.background = [1, 2, 3, 255];
        let json = to_json(&doc).unwrap();
        assert!(json.starts_with("{\"version\":12,"));
        let back = from_json(&json).unwrap();
        assert_eq!(back.comments, doc.comments);
        assert_eq!(back.versions.len(), 1);
        assert_eq!(back.versions[0].name, "first");
        assert_eq!(back.versions[0].saved_at, 10);
        assert_eq!(back.versions[0].document.background, [255, 255, 255, 255]);
    }
}
