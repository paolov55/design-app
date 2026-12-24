//! The last export, kept so that it can be run again without the window.

use std::path::{Path, PathBuf};

use tandem_core::{Document, FormatId};

use super::ExportOptions;

/// What was last exported, and how.
pub(super) struct LastExport {
    pub options: ExportOptions,
    /// The design it was, if it has a file.
    design: Option<PathBuf>,
    /// The formats that were left out, by id and name.
    skipped: Vec<(FormatId, String)>,
}

impl LastExport {
    pub fn new(
        options: &ExportOptions,
        doc: &Document,
        design: Option<&Path>,
        skipped: &[FormatId],
    ) -> Self {
        let skipped = doc
            .formats
            .iter()
            .filter(|f| skipped.contains(&f.id))
            .map(|f| (f.id, f.name.clone()))
            .collect();
        LastExport {
            options: options.clone(),
            design: design.map(Path::to_path_buf),
            skipped,
        }
    }

    /// The choices of an export made before Tandem was opened.
    pub fn remembered(options: ExportOptions) -> Self {
        LastExport {
            options,
            design: None,
            skipped: Vec::new(),
        }
    }

    /// The formats of `doc` to leave out again. Only the design that left them
    /// out does so: in another one, the same ids are other formats.
    pub fn skipped_in(&self, doc: &Document, design: Option<&Path>) -> Vec<FormatId> {
        if self.design.as_deref() != design {
            return Vec::new();
        }
        doc.formats
            .iter()
            .filter(|f| {
                let same = |(id, name): &(FormatId, String)| *id == f.id && *name == f.name;
                self.skipped.iter().any(same)
            })
            .map(|f| f.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    #[test]
    fn only_the_same_design_leaves_the_same_formats_out() {
        let mut doc = sample::document();
        let story = doc.formats[1].id;
        let path = Path::new("coffee.tandem");
        let last = LastExport::new(&ExportOptions::default(), &doc, Some(path), &[story]);
        assert_eq!(last.skipped_in(&doc, Some(path)), [story]);
        assert!(
            last.skipped_in(&doc, Some(Path::new("tea.tandem")))
                .is_empty()
        );
        assert!(last.skipped_in(&doc, None).is_empty());
        // Made into something else, the format is no longer the one left out.
        doc.formats[1].name = "Poster".into();
        assert!(last.skipped_in(&doc, Some(path)).is_empty());
    }
}
