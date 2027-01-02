//! Several designs open at once, one to a tab. The one being worked on lives in
//! the app's editor and canvas; the others wait here.

use std::path::Path;

use eframe::egui::{self, RichText, Vec2};
use tandem_i18n::tr;

use super::recovery::Recovery;
use super::*;
use crate::editor::Shelf;
use crate::mirror;
use crate::theme;

/// The keys that step through the designs, as menus and the list of keys show
/// them. Control on a Mac too: Cmd+Tab changes apps there.
pub(crate) const NEXT_KEYS: &str = if cfg!(target_os = "macos") {
    "Control+Tab"
} else {
    "Ctrl+Tab"
};
pub(crate) const PREVIOUS_KEYS: &str = if cfg!(target_os = "macos") {
    "Control+Shift+Tab"
} else {
    "Ctrl+Shift+Tab"
};
pub(crate) const STEP_KEYS: &str = if cfg!(target_os = "macos") {
    "Control+Tab, Control+Shift+Tab"
} else {
    "Ctrl+Tab, Ctrl+Shift+Tab"
};

pub(super) struct Tabs {
    /// In the order they are shown. The one at `at` is empty: it is being
    /// worked on.
    parked: Vec<Option<Box<Parked>>>,
    at: usize,
}

impl Default for Tabs {
    fn default() -> Self {
        Tabs {
            parked: vec![None],
            at: 0,
        }
    }
}

struct Parked {
    shelf: Shelf,
    /// How the canvas was looking at it; none before it was ever shown.
    view: Option<(f32, Vec2)>,
    recovery: Option<Recovery>,
}

impl Tabs {
    /// A design waiting with unsaved work.
    pub(super) fn unsaved(&self) -> Option<usize> {
        let dirty = |p: &Option<Box<Parked>>| p.as_ref().is_some_and(|p| p.shelf.dirty());
        self.parked.iter().position(dirty)
    }

    /// The tab that already shows the file, if one does.
    pub(super) fn showing(&self, file: &Path) -> Option<usize> {
        let same = |p: &Option<Box<Parked>>| {
            p.as_ref()
                .is_some_and(|p| p.shelf.path().is_some_and(|path| same_file(path, file)))
        };
        self.parked.iter().position(same)
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    let whole = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    whole(a) == whole(b)
}

impl TandemApp {
    /// Shows the design in another tab.
    pub(super) fn switch_tab(&mut self, to: usize) {
        if to == self.tabs.at || to >= self.tabs.parked.len() {
            return;
        }
        self.canvas.finish_text_editing(&mut self.editor);
        self.editor.commit();
        let Some(mut other) = self.tabs.parked[to].take() else {
            return;
        };
        let view = self.canvas.view();
        // Photos out of sight need not stay in memory at full size.
        for asset in &self.editor.doc.assets {
            asset.0.release();
        }
        self.autosave
            .put_away(&mut self.editor, &mut other.recovery);
        self.editor.swap_shelf(&mut other.shelf);
        self.autosave.resume(&self.editor);
        match std::mem::replace(&mut other.view, view) {
            Some(view) => self.canvas.show_again(view),
            None => self.canvas.reset(),
        }
        self.panels.forget_design();
        self.tabs.parked[self.tabs.at] = Some(other);
        self.tabs.at = to;
    }

    /// As `switch_tab`, asked for by the person: not while the assistant is at
    /// work, whose next step is meant for the design it was asked about.
    fn choose_tab(&mut self, to: usize) {
        if to == self.tabs.at {
            return;
        }
        if self.ai.busy() {
            self.editor.say(tr(
                "The assistant is still working. Wait for it, or stop it, first.",
            ));
        } else {
            self.switch_tab(to);
        }
    }

    /// Makes a tab for a design about to be opened, unless the one showing is
    /// new and untouched. Returns whether it made one.
    pub(super) fn make_room(&mut self) -> bool {
        // The first screen gives way to what is being opened.
        self.start = None;
        self.canvas.finish_text_editing(&mut self.editor);
        if self.editor.untouched() {
            return false;
        }
        let parked = Parked {
            shelf: Shelf::blank(),
            view: None,
            recovery: self.autosave.another(),
        };
        let to = self.tabs.at + 1;
        self.tabs.parked.insert(to, Some(Box::new(parked)));
        self.switch_tab(to);
        true
    }

    /// Goes to the tab showing the file. False if none does.
    pub(super) fn show_open_file(&mut self, file: &Path) -> bool {
        if self
            .editor
            .path
            .as_deref()
            .is_some_and(|p| same_file(p, file))
        {
            return true;
        }
        let Some(tab) = self.tabs.showing(file) else {
            return false;
        };
        self.switch_tab(tab);
        true
    }

    /// Closes the design showing, giving up whatever was not saved. The last
    /// one leaves a new design behind.
    pub(super) fn close_tab(&mut self) {
        let closing = self.tabs.at;
        if self.tabs.parked.len() == 1 {
            self.editor
                .replace_document(crate::editor::new_design(), None);
            self.editor.blank = true;
            self.canvas.reset();
            self.panels.forget_design();
            return;
        }
        let next = if closing + 1 < self.tabs.parked.len() {
            closing + 1
        } else {
            closing - 1
        };
        self.switch_tab(next);
        if let Some(Some(closed)) =
            (self.tabs.at != closing).then(|| self.tabs.parked.remove(closing))
        {
            if let Some(mut recovery) = closed.recovery {
                recovery.close(false);
            }
            if self.tabs.at > closing {
                self.tabs.at -= 1;
            }
        }
    }

    /// Ends the other designs' autosave as the app closes.
    pub(super) fn close_parked(&mut self, discarded: bool) {
        for parked in self.tabs.parked.iter_mut().flatten() {
            if let Some(recovery) = &mut parked.recovery {
                // It was brought up to date when the design was put away.
                recovery.close(parked.shelf.dirty() && !discarded);
            }
        }
    }

    /// Ctrl+Tab and Ctrl+Shift+Tab.
    pub(super) fn step_tab(&mut self, forward: bool) {
        let tabs = self.tabs.parked.len();
        let step = if forward { 1 } else { tabs - 1 };
        self.choose_tab((self.tabs.at + step) % tabs);
    }

    /// The row of names over the canvas, once there is more than one design.
    pub(super) fn tab_strip(&mut self, root: &mut egui::Ui, actions: &mut Vec<panels::Action>) {
        if self.tabs.parked.len() < 2 {
            return;
        }
        let mut chosen = None;
        let mut closed = None;
        let frame = egui::Frame::new()
            .fill(theme::PANEL)
            .inner_margin(egui::Margin::symmetric(6, 3));
        egui::Panel::top("designs").frame(frame).show(root, |ui| {
            mirror::scrolling_row(ui, |ui| {
                ui.horizontal(|ui| {
                    for (at, parked) in self.tabs.parked.iter().enumerate() {
                        let (title, dirty) = match parked {
                            Some(p) => (p.shelf.title(), p.shelf.dirty()),
                            None => (self.editor.title(), self.editor.dirty),
                        };
                        let current = at == self.tabs.at;
                        let mark = if dirty { " •" } else { "" };
                        let ink = if current { theme::TEXT } else { theme::DIM };
                        // The one showing runs into the canvas below it.
                        let fill = if current { theme::CANVAS } else { theme::PANEL };
                        let name = RichText::new(format!("{title}{mark}")).color(ink);
                        let tab = ui.add(egui::Button::new(name).fill(fill));
                        if tab.clicked() {
                            chosen = Some(at);
                        }
                        let cross = RichText::new("×").color(theme::DIM);
                        let close = ui
                            .add(egui::Button::new(cross).frame(false))
                            .on_hover_text(tr("Close (Ctrl+W)"));
                        if close.clicked() || tab.middle_clicked() {
                            closed = Some(at);
                        }
                        ui.add_space(10.0);
                    }
                });
            });
        });
        if let Some(tab) = closed {
            self.choose_tab(tab);
            // Unless the assistant held on to the design that was showing.
            if self.tabs.at == tab {
                actions.push(panels::Action::CloseTab);
            }
        } else if let Some(tab) = chosen {
            self.choose_tab(tab);
        }
    }
}
