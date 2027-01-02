//! Find and replace text, in every format or in the one being edited.

use super::dialog;
use eframe::egui::{self, Color32, RichText};
use tandem_core::{Command, Scope, find};

use tandem_i18n::{tr, trf};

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
            Scope::All => tr("In every format").to_string(),
            Scope::Format => {
                let name = self.editor.format_name(self.editor.active);
                trf!("Only in {name}", name)
            }
        };
        let mut go = false;
        let mut close = false;
        // Off to the side and without dimming, so the words stay in view.
        let area = dialog::beside(id);
        let modal = egui::Modal::new(id)
            .area(area)
            .backdrop_color(Color32::TRANSPARENT)
            .show(ctx, |ui| {
                ui.set_width(260.0);
                dialog::title(ui, tr("Find and replace text"));
                ui.add_space(8.0);
                let before = (dialog.find.clone(), dialog.match_case, dialog.whole_words);
                let find = ui.add(
                    egui::TextEdit::singleline(&mut dialog.find)
                        .id(field)
                        .hint_text(tr("Find")),
                );
                crate::panels::field_name(ui, &find, tr("Find"));
                if opened {
                    find.request_focus();
                }
                let replace = ui.add(
                    egui::TextEdit::singleline(&mut dialog.replace).hint_text(tr("Replace with")),
                );
                crate::panels::field_name(ui, &replace, tr("Replace with"));
                crate::mirror::checkbox(ui, &mut dialog.match_case, tr("Match case"));
                crate::mirror::checkbox(ui, &mut dialog.whole_words, tr("Whole words only"));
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
                    Some(done) => trf!("Replaced {done}.", done),
                    None if dialog.find.is_empty() => place.clone(),
                    None if matches == 0 => trf!("{place}: no matches.", place),
                    None => {
                        let found = match matches {
                            1 => tr("1 match").to_string(),
                            _ => trf!("{matches} matches", matches),
                        };
                        let inside = match layers {
                            1 => tr("1 layer").to_string(),
                            count => trf!("{count} layers", count),
                        };
                        trf!("{place}: {found} in {inside}.", place, found, inside)
                    }
                };
                ui.label(RichText::new(status).color(theme::DIM));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let button = dialog::primary(tr("Replace all"));
                    go = ui.add_enabled(matches > 0, button).clicked() || (enter && matches > 0);
                    close = ui.add(dialog::secondary(tr("Close"))).clicked();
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
