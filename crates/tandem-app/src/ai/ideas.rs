//! Ready-made requests for common jobs, to start from and change.

use eframe::egui;

pub struct Idea {
    pub label: &'static str,
    pub prompt: String,
}

/// The requests worth offering while `format` is the one being worked on.
pub fn ideas(format: &str) -> Vec<Idea> {
    let idea = |label, prompt: &str| Idea {
        label,
        prompt: prompt.to_string(),
    };
    vec![
        idea(
            "Fix what doesn't fit",
            "Check every format and fix anything that does not fit: text that runs off, \
             overlaps or is covered by the platform's buttons. Keep the design the same \
             otherwise.",
        ),
        idea(
            "Rearrange this format",
            &format!(
                "Rearrange the {format} version so it suits its shape, and leave the other \
                 formats as they are."
            ),
        ),
        idea(
            "Stronger headline",
            "Make the headline stand out more in every format.",
        ),
        idea(
            "New colours",
            "Apply a different colour scheme that keeps the text easy to read.",
        ),
        idea(
            "Add a square format",
            "Add a 1080 × 1080 square format and arrange the design to suit it.",
        ),
        idea(
            "Improve the photos",
            "Improve the exposure, contrast and colour of the photos without making them \
             look edited.",
        ),
        // Left unfinished for the person to complete.
        idea("Translate", "Translate all the text into "),
    ]
}

/// Draws one button per idea and returns the request of the one clicked.
pub fn buttons(ui: &mut egui::Ui, format: &str) -> Option<String> {
    let mut picked = None;
    for idea in ideas(format) {
        if ui.button(idea.label).on_hover_text(&idea.prompt).clicked() {
            picked = Some(idea.prompt);
        }
    }
    picked
}
