//! Undo and redo by snapshots. Images are shared, so snapshots stay small.

use crate::model::Document;

const LIMIT: usize = 200;

#[derive(Default)]
pub struct History {
    undo: Vec<Document>,
    redo: Vec<Document>,
    version: u64,
}

impl History {
    /// Call with the state before a change.
    pub fn push(&mut self, before: Document) {
        self.undo.push(before);
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.version += 1;
    }

    pub fn undo(&mut self, current: &mut Document) -> bool {
        match self.undo.pop() {
            Some(mut previous) => {
                // Saved versions are not part of what undo goes back over.
                previous.versions = std::mem::take(&mut current.versions);
                self.redo.push(std::mem::replace(current, previous));
                self.version += 1;
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, current: &mut Document) -> bool {
        match self.redo.pop() {
            Some(mut next) => {
                next.versions = std::mem::take(&mut current.versions);
                self.undo.push(std::mem::replace(current, next));
                self.version += 1;
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Every state that can be reached, oldest first, `current` among them.
    pub fn states<'a>(&'a self, current: &'a Document) -> impl Iterator<Item = &'a Document> {
        let after = self.redo.iter().rev();
        self.undo.iter().chain([current]).chain(after)
    }

    /// Where `current` stands among `states`.
    pub fn position(&self) -> usize {
        self.undo.len()
    }

    /// Goes to one of `states` by undoing or redoing. False if there is no
    /// such state.
    pub fn go_to(&mut self, current: &mut Document, position: usize) -> bool {
        if position > self.undo.len() + self.redo.len() {
            return false;
        }
        while self.undo.len() > position && self.undo(current) {}
        while self.undo.len() < position && self.redo(current) {}
        true
    }

    /// Changes whenever the list of states does.
    pub fn version(&self) -> u64 {
        self.version
    }
}
