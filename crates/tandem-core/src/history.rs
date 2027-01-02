//! Undo and redo by snapshots. Images are shared, so snapshots stay small.

use crate::model::Document;

const LIMIT: usize = 200;

#[derive(Default)]
pub struct History {
    /// Each state with the name of the step that leaves it, for the steps that
    /// comparing the two states would not tell.
    undo: Vec<(Document, Option<String>)>,
    redo: Vec<(Document, Option<String>)>,
    version: u64,
}

impl History {
    /// Call with the state before a change.
    pub fn push(&mut self, before: Document) {
        self.add(before, None);
    }

    /// `push`, for a step that is better named by what was done than by what
    /// it changed.
    pub fn push_named(&mut self, before: Document, name: String) {
        self.add(before, Some(name));
    }

    fn add(&mut self, before: Document, name: Option<String>) {
        self.undo.push((before, name));
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.version += 1;
    }

    pub fn undo(&mut self, current: &mut Document) -> bool {
        match self.undo.pop() {
            Some((mut previous, name)) => {
                // Saved versions are not part of what undo goes back over.
                previous.versions = std::mem::take(&mut current.versions);
                self.redo.push((std::mem::replace(current, previous), name));
                self.version += 1;
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, current: &mut Document) -> bool {
        match self.redo.pop() {
            Some((mut next, name)) => {
                next.versions = std::mem::take(&mut current.versions);
                self.undo.push((std::mem::replace(current, next), name));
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
        let before = self.undo.iter().map(|(state, _)| state);
        let after = self.redo.iter().rev().map(|(state, _)| state);
        before.chain([current]).chain(after)
    }

    /// The name given to each step between one of `states` and the next.
    pub fn names(&self) -> impl Iterator<Item = Option<&str>> {
        let after = self.redo.iter().rev();
        (self.undo.iter().chain(after)).map(|(_, name)| name.as_deref())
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
