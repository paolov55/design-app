//! Renaming several layers at once.

use eframe::egui::{self, RichText};
use tandem_core::{Command, LayerId, find};
use tandem_i18n::{tr, trf};

use super::TandemApp;
use super::default_button::entered;
use crate::editor::Editor;
use crate::{panels, theme};

/// How many of the new names are shown before saying how many more there are.
const PREVIEWED: usize = 6;

/// What was typed in the window.
pub(super) struct Rename {
    pub(super) open: bool,
    find: String,
    to: String,
    start: u32,
}

impl Default for Rename {
    fn default() -> Self {
        Rename {
            open: false,
            find: String::new(),
            to: String::new(),
            start: 1,
        }
    }
}

/// The selected layers and their names, from the top of the list down.
fn selected(editor: &Editor) -> Vec<(LayerId, String)> {
    let ids = editor.in_stack_order(&editor.selection);
    ids.into_iter()
        .rev()
        .filter_map(|id| Some((id, editor.doc.layer(id)?.name.clone())))
        .collect()
}

/// What each layer would be called, in the order given.
///
/// In `to`, `{name}` stands for the name a layer has now, `{n}` for its number
/// and `{nn}` for the number in two digits. With nothing to `find`, `to` is
/// the whole new name; otherwise it takes the place of what is found.
fn new_names(names: &[String], find: &str, to: &str, start: u32) -> Vec<String> {
    let numbered = names.iter().zip(start..);
    numbered
        .map(|(name, n)| {
            // The name goes in last, so that braces in it are left alone.
            let with = to
                .replace("{nn}", &format!("{n:02}"))
                .replace("{n}", &n.to_string())
                .replace("{name}", name);
            let new = if find.is_empty() {
                with
            } else {
                find::swap(name, find, &with)
            };
            // A layer is not left without a name.
            if new.trim().is_empty() {
                name.clone()
            } else {
                new
            }
        })
        .collect()
}

impl TandemApp {
    pub(super) fn rename_dialog(&mut self, ctx: &egui::Context) {
        if !self.rename.open {
            return;
        }
        let layers = selected(&self.editor);
        if layers.is_empty() {
            self.rename.open = false;
            return;
        }
        let form = &mut self.rename;
        let id = egui::Id::unique("rename-layers");
        let opened = !panels::was_shown(ctx, id.with("field"));
        let enter = entered(ctx, "rename-layers");
        let (mut go, mut close) = (false, false);
        let modal = egui::Modal::new(id).show(ctx, |ui| {
            ui.set_width(360.0);
            let title = RichText::new(tr("Rename layers")).font(theme::semibold(14.0));
            ui.label(title);
            ui.add_space(8.0);
            let label = ui.label(tr("New name"));
            let field = ui
                .add(egui::TextEdit::singleline(&mut form.to).desired_width(f32::INFINITY))
                .labelled_by(label.id);
            if opened {
                field.request_focus();
            }
            let help = tr("{name} is the current name and {n} a number, from the top of the list.");
            ui.label(RichText::new(help).small().color(theme::DIM));
            ui.add_space(6.0);
            let label = ui.label(tr("Change only this part of the name (optional)"));
            ui.add(egui::TextEdit::singleline(&mut form.find).desired_width(f32::INFINITY))
                .labelled_by(label.id);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let label = ui.label(tr("Numbers start at"));
                let number = egui::DragValue::new(&mut form.start).range(0..=9999);
                ui.add(number).labelled_by(label.id);
            });
            ui.add_space(8.0);
            let names: Vec<String> = layers.iter().map(|(_, name)| name.clone()).collect();
            let new = new_names(&names, &form.find, &form.to, form.start);
            for (old, new) in names.iter().zip(&new).take(PREVIEWED) {
                let color = if old == new { theme::DIM } else { theme::TEXT };
                let line = [old.as_str(), new.as_str()].join("  →  ");
                ui.add(egui::Label::new(RichText::new(line).color(color)).truncate());
            }
            if let Some(more) = names.len().checked_sub(PREVIEWED).filter(|more| *more > 0) {
                let line = trf!("and {more} more", more);
                ui.label(RichText::new(line).color(theme::DIM));
            }
            ui.add_space(8.0);
            let changes = new != names;
            ui.horizontal(|ui| {
                let button = egui::Button::new(tr("Rename"));
                go = ui.add_enabled(changes, button).clicked() || changes && enter;
                close = ui.button(tr("Cancel")).clicked();
            });
        });
        if go {
            let names: Vec<String> = layers.iter().map(|(_, name)| name.clone()).collect();
            let new = new_names(&names, &form.find, &form.to, form.start);
            let commands = layers
                .into_iter()
                .zip(new)
                .filter(|((_, old), new)| old != new)
                .map(|((id, _), name)| Command::Rename { id, name });
            self.editor.run_step(commands);
        }
        if go || close || modal.should_close() {
            self.rename.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(of: &[&str]) -> Vec<String> {
        of.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn numbers_and_keeps_names_in_a_pattern() {
        let old = names(&["Cup", "Lid {n}"]);
        let new = new_names(&old, "", "{nn} {name} ({n})", 9);
        assert_eq!(new, ["09 Cup (9)", "10 Lid {n} (10)"]);
    }

    #[test]
    fn changes_only_the_part_that_is_found() {
        let old = names(&["Steam left", "Steam right", "Cup"]);
        let new = new_names(&old, "steam", "Smoke", 1);
        assert_eq!(new, ["Smoke left", "Smoke right", "Cup"]);
    }

    #[test]
    fn leaves_no_layer_without_a_name() {
        let old = names(&["Cup", "Cup rim"]);
        assert_eq!(new_names(&old, "", "", 1), old);
        assert_eq!(new_names(&old, "cup", "", 1), ["Cup", " rim"]);
    }
}
