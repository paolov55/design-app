//! What a file type could not keep, said in words a designer understands.

/// How much a note matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Severity {
    /// Worth knowing; the file looks like the design.
    Info,
    /// It is in the file, but looks or edits differently.
    Changed,
    /// Something in the design is not in the file, or a request was not met.
    Lost,
}

/// Subject of a note, for icons and filtering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum NoteKind {
    Transparency,
    Layers,
    Editability,
    Effect,
    BlendMode,
    Font,
    Glyphs,
    Resolution,
    SizeTarget,
    Color,
    Dpi,
    Naming,
    Image,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Note {
    pub severity: Severity,
    pub kind: NoteKind,
    /// Layer the note is about, when it is about one.
    pub layer: Option<String>,
    pub message: String,
}

/// Collects notes and drops exact repeats.
#[derive(Debug, Default)]
pub(crate) struct Notes(pub Vec<Note>);

impl Notes {
    pub fn add(
        &mut self,
        severity: Severity,
        kind: NoteKind,
        layer: Option<&str>,
        message: impl Into<String>,
    ) {
        let note = Note {
            severity,
            kind,
            layer: layer.map(str::to_owned),
            message: message.into(),
        };
        if !self.0.contains(&note) {
            self.0.push(note);
        }
    }

    pub fn info(&mut self, kind: NoteKind, layer: Option<&str>, message: impl Into<String>) {
        self.add(Severity::Info, kind, layer, message);
    }

    pub fn changed(&mut self, kind: NoteKind, layer: Option<&str>, message: impl Into<String>) {
        self.add(Severity::Changed, kind, layer, message);
    }

    pub fn lost(&mut self, kind: NoteKind, layer: Option<&str>, message: impl Into<String>) {
        self.add(Severity::Lost, kind, layer, message);
    }
}
