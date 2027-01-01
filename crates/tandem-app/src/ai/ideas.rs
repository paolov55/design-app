//! Ready-made requests for common jobs, to start from and change.

use eframe::egui;
use tandem_i18n::{tr, trf};

pub struct Idea {
    pub label: &'static str,
    pub prompt: String,
}

/// Asks for the notes pinned on the design to be acted on.
pub fn comments_request() -> &'static str {
    tr(
        "Work through the open comments pinned on this design: make each change, then mark that \
         comment done. If one is unclear, leave it open and tell me why.",
    )
}

/// The requests worth offering while `format` is the one being worked on.
/// `comments` is whether any are open.
pub fn ideas(format: &str, comments: bool) -> Vec<Idea> {
    let idea = |label, prompt: &str| Idea {
        label,
        prompt: prompt.to_string(),
    };
    let pinned = comments.then(|| idea(tr("Handle the comments"), comments_request()));
    let usual = [
        idea(
            tr("Fix what doesn't fit"),
            tr(
                "Check every format and fix anything that does not fit: text that runs off, \
             overlaps or is covered by the platform's buttons. Keep the design the same \
             otherwise.",
            ),
        ),
        idea(
            tr("Rearrange this format"),
            &trf!(
                "Rearrange the {format} version so it suits its shape, and leave the other \
                 formats as they are.",
                format
            ),
        ),
        idea(
            tr("Stronger headline"),
            tr("Make the headline stand out more in every format."),
        ),
        idea(
            tr("New colours"),
            tr("Apply a different colour scheme that keeps the text easy to read."),
        ),
        idea(
            tr("Add a square format"),
            tr("Add a 1080 × 1080 square format and arrange the design to suit it."),
        ),
        idea(
            tr("Improve the photos"),
            tr(
                "Improve the exposure, contrast and colour of the photos without making them \
             look edited.",
            ),
        ),
        // Left unfinished for the person to complete.
        idea(tr("Translate"), tr("Translate all the text into ")),
    ];
    pinned.into_iter().chain(usual).collect()
}

/// Draws one button per idea and returns the request of the one clicked.
pub fn buttons(ui: &mut egui::Ui, format: &str, comments: bool) -> Option<String> {
    let mut picked = None;
    for idea in ideas(format, comments) {
        if ui.button(idea.label).on_hover_text(&idea.prompt).clicked() {
            picked = Some(idea.prompt);
        }
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_comments_are_offered_only_when_some_are_open() {
        let without = ideas("Feed", false);
        let with = ideas("Feed", true);
        assert_eq!(with.len(), without.len() + 1);
        assert_eq!(with[0].prompt, comments_request());
        assert!(without.iter().all(|i| i.prompt != comments_request()));
    }
}
