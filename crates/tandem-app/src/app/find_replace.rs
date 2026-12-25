//! Find and replace text, in every format or in the one being edited.

use eframe::egui::{self, Align2, Color32, RichText, vec2};
use tandem_core::{Command, Scope, find};

use super::default_button::entered;
use super::*;
use crate::{panels, theme};

#[derive(Default)]
pub(super) struct FindReplace {
    pub(super) open: bool,
    find: String,
    replace: String,
    match_case: bool,
    whole_words: bool,
    /// What the last press of the button did.
    done: Option<usize>,
}

impl TandemApp {
    pub(super) fn find_replace_dialog(&mut self, ctx: &egui::Context) {
        let dialog = &mut self.find_replace;
        if !dialog.open {
            dialog.done = None;
            return;
        }
        let id = egui::Id::unique("find-replace");
        let field = id.with("find");
        let opened = !panels::was_shown(ctx, field);
        let enter = entered(ctx, "find-replace");
        let scope = self.editor.scope;
        let place = match scope {
            Scope::All => "In every format".to_string(),
            Scope::Format => format!("Only in {}", self.editor.format_name(self.editor.active)),
        };
        let mut go = false;
        let mut close = false;
        // Off to the side and without dimming, so the words stay in view.
        let area = egui::Modal::default_area(id).anchor(Align2::RIGHT_TOP, vec2(-16.0, 96.0));
        let modal = egui::Modal::new(id)
            .area(area)
            .backdrop_color(Color32::TRANSPARENT)
            .show(ctx, |ui| {
                ui.set_width(260.0);
                let title = RichText::new("Find and replace text").font(theme::semibold(14.0));
                ui.label(title);
                ui.add_space(8.0);
                let before = (dialog.find.clone(), dialog.match_case, dialog.whole_words);
                let find = ui.add(
                    egui::TextEdit::singleline(&mut dialog.find)
                        .id(field)
                        .hint_text("Find"),
                );
                if opened {
                    find.request_focus();
                }
                ui.add(egui::TextEdit::singleline(&mut dialog.replace).hint_text("Replace with"));
                ui.checkbox(&mut dialog.match_case, "Match case");
                ui.checkbox(&mut dialog.whole_words, "Whole words only");
                if before != (dialog.find.clone(), dialog.match_case, dialog.whole_words) {
                    dialog.done = None;
                }
                let search = find::Search {
                    what: &dialog.find,
                    match_case: dialog.match_case,
                    whole_words: dialog.whole_words,
                };
                let (matches, layers) =
                    find::count(&self.editor.doc, search, self.editor.active, scope);
                let status = match dialog.done {
                    Some(done) => format!("Replaced {done}."),
                    None if dialog.find.is_empty() => place.clone(),
                    None if matches == 0 => format!("{place}: no matches."),
                    None => {
                        let s = if matches == 1 { "" } else { "es" };
                        let l = if layers == 1 { "" } else { "s" };
                        format!("{place}: {matches} match{s} in {layers} layer{l}.")
                    }
                };
                ui.label(RichText::new(status).color(theme::DIM));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let button = egui::Button::new("Replace all");
                    go = ui.add_enabled(matches > 0, button).clicked() || (enter && matches > 0);
                    close = ui.button("Close").clicked();
                });
                if go {
                    dialog.done = Some(matches);
                }
            });
        if go {
            self.editor.run_step([Command::ReplaceText {
                find: dialog.find.clone(),
                replace: dialog.replace.clone(),
                match_case: dialog.match_case,
                whole_words: dialog.whole_words,
            }]);
        }
        if close || modal.should_close() {
            dialog.open = false;
        }
    }
}
