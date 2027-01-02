//! Which panels show and how wide they are: kept between runs, and saved under
//! a name to come back to.

use super::dialog;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use serde::{Deserialize, Serialize};
use tandem_i18n::tr;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Layout {
    pub tools: bool,
    /// The panel on the left: formats, layers and history.
    pub layers: bool,
    pub properties: bool,
    pub history: bool,
    /// None: the width that suits the window.
    pub layers_width: Option<f32>,
    pub properties_width: Option<f32>,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            tools: true,
            layers: true,
            properties: true,
            history: true,
            layers_width: None,
            properties_width: None,
        }
    }
}

/// A part of the window that can be put away on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Tools,
    Layers,
    Properties,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Saved {
    name: String,
    #[serde(flatten)]
    layout: Layout,
}

/// What the file holds.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    current: Layout,
    saved: Vec<Saved>,
}

/// What the View menu says about it.
#[derive(Default)]
pub(crate) struct Shown {
    pub tools: bool,
    pub layers: bool,
    pub properties: bool,
    /// The names, in the order [`Workspaces::choose`] counts them.
    pub saved: Vec<String>,
    /// The layout on screen is the shipped one.
    pub usual: bool,
    /// The saved one it matches.
    pub chosen: Option<usize>,
}

fn id() -> egui::Id {
    egui::Id::unique("workspace")
}

pub(crate) fn shown(ctx: &egui::Context) -> Arc<Shown> {
    ctx.data(|d| d.get_temp(id())).unwrap_or_default()
}

pub(super) struct Workspaces {
    kept: Kept,
    written: Kept,
    path: Option<PathBuf>,
    /// Panels whose width is still to be set from the layout.
    set_layers: bool,
    set_properties: bool,
    /// For each side panel, how wide it was and how wide it usually would be
    /// when last drawn.
    seen: [Option<(f32, f32)>; 2],
    /// The name being typed for a new one.
    naming: Option<String>,
}

fn default_path() -> Option<PathBuf> {
    let recovery = super::recovery_folder()?;
    Some(recovery.parent()?.join("workspaces.json"))
}

impl Workspaces {
    pub(super) fn start() -> Workspaces {
        Workspaces::load(default_path())
    }

    /// A file that is missing or cannot be read gives the shipped layout.
    fn load(path: Option<PathBuf>) -> Workspaces {
        let kept: Kept = path
            .as_ref()
            .and_then(|p| fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Workspaces {
            written: kept.clone(),
            kept,
            path,
            set_layers: true,
            set_properties: true,
            seen: [None; 2],
            naming: None,
        }
    }

    pub(super) fn layout(&self) -> Layout {
        self.kept.current
    }

    /// Takes a saved layout, or with None the shipped one.
    pub(super) fn choose(&mut self, which: Option<usize>) -> Layout {
        let layout = match which {
            Some(at) => match self.kept.saved.get(at) {
                Some(saved) => saved.layout,
                None => return self.kept.current,
            },
            None => Layout::default(),
        };
        self.kept.current = layout;
        self.set_layers = true;
        self.set_properties = true;
        layout
    }

    /// Puts a part away, or back. `visible` is false while Tab hides them all.
    pub(super) fn toggle(&mut self, part: Part, visible: bool) {
        let current = &mut self.kept.current;
        let on = match part {
            Part::Tools => &mut current.tools,
            Part::Layers => &mut current.layers,
            Part::Properties => &mut current.properties,
        };
        *on = !(visible && *on);
    }

    /// The width to give a side panel this once: after a layout was chosen,
    /// or when one left at its usual width has a new usual, as in a window
    /// made narrower.
    pub(super) fn width_to_set(&mut self, part: Part, usual: f32) -> Option<f32> {
        let current = &self.kept.current;
        let (at, pending, own) = match part {
            Part::Layers => (0, &mut self.set_layers, current.layers_width),
            Part::Properties => (1, &mut self.set_properties, current.properties_width),
            Part::Tools => return None,
        };
        if own.is_none() && self.seen[at].is_some_and(|(_, before)| before != usual) {
            *pending = true;
        }
        if !std::mem::take(pending) {
            return None;
        }
        // The change this makes is not the person's.
        self.seen[at] = None;
        Some(own.unwrap_or(usual))
    }

    /// Notes how wide a side panel came out. Only a change made `by_hand`, by
    /// dragging its edge, is kept: a panel also widens to hold what is in it.
    pub(super) fn saw_width(&mut self, part: Part, width: f32, usual: f32, by_hand: bool) {
        let (at, own) = match part {
            Part::Layers => (0, &mut self.kept.current.layers_width),
            Part::Properties => (1, &mut self.kept.current.properties_width),
            Part::Tools => return,
        };
        let moved = self.seen[at].is_some_and(|(before, _)| (before - width).abs() > 0.5);
        self.seen[at] = Some((width, usual));
        if moved && by_hand {
            *own = ((width - usual).abs() > 0.5).then(|| width.round());
        }
    }

    /// Saves the layout on screen. A name already there is replaced.
    fn save_as(&mut self, name: &str) {
        let name = name.trim().to_string();
        let layout = self.kept.current;
        match self.kept.saved.iter_mut().find(|s| s.name == name) {
            Some(saved) => saved.layout = layout,
            None => self.kept.saved.push(Saved { name, layout }),
        }
    }

    pub(super) fn delete(&mut self, at: usize) {
        if at < self.kept.saved.len() {
            self.kept.saved.remove(at);
        }
    }

    pub(super) fn start_naming(&mut self) {
        self.naming = Some(String::new());
    }

    /// Tells the View menu how things stand. `visible` is false while Tab
    /// hides the panels.
    pub(super) fn publish(&self, ctx: &egui::Context, visible: bool) {
        let current = self.kept.current;
        let saved = &self.kept.saved;
        let shown = Shown {
            tools: visible && current.tools,
            layers: visible && current.layers,
            properties: visible && current.properties,
            saved: saved.iter().map(|s| s.name.clone()).collect(),
            usual: visible && current == Layout::default(),
            chosen: saved.iter().position(|s| visible && s.layout == current),
        };
        ctx.data_mut(|d| d.insert_temp(id(), Arc::new(shown)));
    }

    /// Keeps what changed for the next run, once any drag is over.
    pub(super) fn keep(&mut self, ctx: &egui::Context, history: bool) {
        self.kept.current.history = history;
        if ctx.input(|i| i.pointer.any_down()) || self.kept == self.written {
            return;
        }
        self.write();
    }

    /// Not worth troubling anyone if it fails.
    fn write(&mut self) {
        self.written = self.kept.clone();
        let Some(path) = &self.path else {
            return;
        };
        if let Some(folder) = path.parent() {
            let _ = fs::create_dir_all(folder);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.kept) {
            let _ = fs::write(path, bytes);
        }
    }

    /// The window that asks for the name of a new one.
    pub(super) fn dialog(&mut self, ctx: &egui::Context) {
        let Some(name) = &mut self.naming else {
            return;
        };
        let enter = super::default_button::entered(ctx, "workspace");
        let id = egui::Id::unique("save-workspace");
        let opened = !crate::panels::was_shown(ctx, id);
        let (mut save, mut close) = (false, false);
        let modal = egui::Modal::new(id).frame(dialog::frame()).show(ctx, |ui| {
            ui.set_width(300.0);
            dialog::title(ui, tr("Save workspace"));
            ui.label(tr("Keeps which panels show and how wide they are."));
            let field = ui.add(
                egui::TextEdit::singleline(name)
                    .hint_text(tr("Name"))
                    .desired_width(f32::INFINITY),
            );
            crate::panels::field_name(ui, &field, tr("Name"));
            if opened {
                field.request_focus();
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let named = !name.trim().is_empty();
                let button = dialog::primary(tr("Save"));
                save = ui.add_enabled(named, button).clicked() || named && enter;
                close = ui.add(dialog::secondary(tr("Cancel"))).clicked();
            });
        });
        if save {
            let name = std::mem::take(name);
            self.save_as(&name);
        }
        if save || close || modal.should_close() {
            self.naming = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_layout_comes_back_after_a_restart() {
        let folder = std::env::temp_dir().join(format!("workspaces-{}", std::process::id()));
        let path = folder.join("workspaces.json");
        let mut first = Workspaces::load(Some(path.clone()));
        assert_eq!(first.layout(), Layout::default());
        first.toggle(Part::Properties, true);
        first.saw_width(Part::Layers, 264.0, 264.0, false);
        first.saw_width(Part::Layers, 320.2, 264.0, true);
        first.save_as("  Drawing ");
        let drawing = first.layout();
        assert_eq!(drawing.layers_width, Some(320.0));
        assert!(!drawing.properties);

        first.choose(None);
        assert_eq!(first.layout(), Layout::default());
        first.write();

        let mut next = Workspaces::load(Some(path));
        assert_eq!(next.layout(), Layout::default());
        assert_eq!(next.choose(Some(0)), drawing);
        assert_eq!(next.width_to_set(Part::Layers, 264.0), Some(320.0));
        assert_eq!(next.width_to_set(Part::Layers, 264.0), None);
        // The same name replaces it rather than adding a second.
        next.save_as("Drawing");
        assert_eq!(next.kept.saved.len(), 1);
        next.delete(0);
        assert!(next.kept.saved.is_empty());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_a_width_dragged_by_hand_is_kept() {
        let mut workspaces = Workspaces::load(None);
        assert_eq!(workspaces.width_to_set(Part::Layers, 264.0), Some(264.0));
        workspaces.saw_width(Part::Layers, 264.0, 264.0, false);
        // What it holds made it a little wider.
        workspaces.saw_width(Part::Layers, 265.0, 264.0, false);
        assert_eq!(workspaces.layout().layers_width, None);
        // The window was made narrow, so the panel follows.
        assert_eq!(workspaces.width_to_set(Part::Layers, 208.0), Some(208.0));
        workspaces.saw_width(Part::Layers, 208.0, 208.0, true);
        assert_eq!(workspaces.layout().layers_width, None);
        workspaces.saw_width(Part::Layers, 300.0, 208.0, true);
        assert_eq!(workspaces.layout().layers_width, Some(300.0));
        // A width of one's own stays when the usual one changes.
        assert_eq!(workspaces.width_to_set(Part::Layers, 264.0), None);
    }

    #[test]
    fn a_part_toggled_while_all_are_hidden_comes_back() {
        let mut workspaces = Workspaces::load(None);
        workspaces.toggle(Part::Tools, false);
        assert!(workspaces.layout().tools);
        workspaces.toggle(Part::Tools, true);
        assert!(!workspaces.layout().tools);
    }
}
