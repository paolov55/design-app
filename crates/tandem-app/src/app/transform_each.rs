//! Illustrator's Transform Each: scales, turns and moves every selected object
//! about its own centre, previewed on the canvas as the numbers change. A
//! group counts as one object.

use super::dialog;
use eframe::egui::{self, Color32};
use tandem_core::{Command, LayerId, LayerKind, turn, wrap_degrees};
use tandem_i18n::tr;

use crate::editor::Editor;

use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Each {
    /// Percent of the width and of the height.
    pub width: f32,
    pub height: f32,
    /// Pixels of the active format.
    pub right: f32,
    pub down: f32,
    pub degrees: f32,
}

impl Default for Each {
    fn default() -> Self {
        Each {
            width: 100.0,
            height: 100.0,
            right: 0.0,
            down: 0.0,
            degrees: 0.0,
        }
    }
}

/// The open dialog.
pub(crate) struct TransformEachDialog {
    settings: Each,
    /// Each object's layers, as selected when the dialog opened.
    objects: Vec<Vec<LayerId>>,
    /// The editor's revision after the last preview, to notice other changes.
    revision: u64,
}

impl Editor {
    /// The unlocked selection as whole objects: outermost groups and layers on
    /// their own.
    pub(crate) fn selected_objects(&self) -> Vec<Vec<LayerId>> {
        let mut objects: Vec<Vec<LayerId>> = Vec::new();
        for &id in &self.selection {
            if objects.iter().any(|o| o.contains(&id)) {
                continue;
            }
            let members = match self.doc.group_path(id).first() {
                Some(&group) => self.doc.group_members(group),
                None => vec![id],
            };
            let free: Vec<_> = members
                .into_iter()
                .filter(|id| {
                    let layer = self.doc.layer(*id);
                    layer.is_some_and(|l| !l.locked && l.kind != LayerKind::Adjustment)
                })
                .collect();
            if !free.is_empty() {
                objects.push(free);
            }
        }
        objects
    }

    /// Transforms each object without finishing the undo step, replacing the
    /// preview before it. `commit` keeps the result and `cancel` drops it.
    pub(crate) fn preview_transform_each(&mut self, objects: &[Vec<LayerId>], each: Each) {
        self.cancel();
        let format = self.active;
        for members in objects {
            let Some(around) = members
                .iter()
                .filter_map(|&id| self.bounds(id, format))
                .reduce(|a, b| a.union(&b))
            else {
                continue;
            };
            let center = around.center();
            if (each.width, each.height) != (100.0, 100.0) {
                self.run(Command::Scale {
                    ids: members.clone(),
                    anchor: (0.5, 0.5),
                    factor: (each.width / 100.0, each.height / 100.0),
                });
            }
            for &id in members {
                let (mut dx, mut dy) = (each.right, each.down);
                if each.degrees != 0.0 {
                    // The members of a group also go round its centre.
                    if members.len() > 1
                        && let Some(rect) = self.rect(id, format)
                    {
                        let at = rect.center();
                        let to = turn(at, center, each.degrees);
                        dx += to.0 - at.0;
                        dy += to.1 - at.1;
                    }
                    let degrees = wrap_degrees(self.rotation(id, format) + each.degrees);
                    self.run(Command::SetRotation { id, degrees });
                }
                if (dx, dy) != (0.0, 0.0) {
                    self.run(Command::Translate { id, dx, dy });
                }
            }
        }
    }
}

impl TandemApp {
    pub(super) fn open_transform_each(&mut self) {
        let objects = self.editor.selected_objects();
        if objects.is_empty() {
            self.editor.say("Select something to transform first.");
            return;
        }
        self.editor.commit();
        let revision = self.editor.revision;
        self.transform_each = Some(TransformEachDialog {
            settings: Each::default(),
            objects,
            revision,
        });
    }

    pub(super) fn transform_each_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.transform_each.take() else {
            return;
        };
        // Something else changed the design and kept the preview with it.
        if self.editor.revision != dialog.revision {
            return;
        }
        let before = dialog.settings;
        let mut choice = None;
        let id = egui::Id::unique("transform-each");
        let enter = super::default_button::entered(ctx, "transform-each");
        // Off to the side and without dimming, so the objects stay in view.
        let area = dialog::beside(id);
        let modal = egui::Modal::new(id)
            .area(area)
            .backdrop_color(Color32::TRANSPARENT)
            .show(ctx, |ui| {
                ui.set_width(240.0);
                dialog::title(ui, tr("Transform each"));
                ui.add_space(8.0);
                settings(ui, &mut dialog.settings);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(dialog::primary("OK")).clicked() {
                        choice = Some(true);
                    }
                    if ui.add(dialog::secondary(tr("Cancel"))).clicked() {
                        choice = Some(false);
                    }
                });
            });
        if choice.is_none() && modal.should_close() {
            choice = Some(false);
        } else if choice.is_none() && enter {
            choice = Some(true);
        }
        if dialog.settings != before {
            self.editor
                .preview_transform_each(&dialog.objects, dialog.settings);
            dialog.revision = self.editor.revision;
        }
        match choice {
            Some(true) => self.editor.commit(),
            Some(false) => self.editor.cancel(),
            None => self.transform_each = Some(dialog),
        }
    }
}

fn settings(ui: &mut egui::Ui, each: &mut Each) {
    let grid = |ui: &mut egui::Ui| {
        egui::Grid::new("transform-each-fields")
            .num_columns(2)
            .show(ui, |ui| {
                let field = |ui: &mut egui::Ui, label: &str, value: &mut f32, unit: &str| {
                    let range = if unit == "%" {
                        1.0..=1000.0
                    } else {
                        -10_000.0..=10_000.0
                    };
                    let drag = crate::sums::drag(value).range(range).suffix(unit);
                    let (mut name, mut number) = (None, None);
                    crate::mirror::two(
                        ui,
                        |ui| name = Some(ui.label(tr(label)).id),
                        |ui| number = Some(ui.add(drag)),
                    );
                    if let (Some(name), Some(number)) = (name, number) {
                        number.labelled_by(name);
                    }
                    ui.end_row();
                };
                field(ui, "Width", &mut each.width, "%");
                field(ui, "Height", &mut each.height, "%");
                field(ui, "Move right", &mut each.right, " px");
                field(ui, "Move down", &mut each.down, " px");
                field(ui, "Rotate", &mut each.degrees, "°");
            });
    };
    crate::mirror::table(ui, grid);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Document, Props, Rect, TextEngine};

    #[test]
    fn each_object_turns_and_scales_about_its_own_centre() {
        let mut e = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let add = |e: &mut Editor, x: f32| {
            let rect = Rect::new(x, 100.0, 100.0, 100.0);
            e.add_layer(LayerKind::Rect, rect, Props::default())
                .unwrap()
        };
        let [a, b] = [100.0, 600.0].map(|x| add(&mut e, x));
        e.commit();
        e.selection = vec![a, b];
        let objects = e.selected_objects();
        assert_eq!(objects.len(), 2);
        let half = Each {
            width: 50.0,
            height: 50.0,
            down: 10.0,
            degrees: 30.0,
            ..Each::default()
        };
        let format = e.active;
        // A second preview replaces the first rather than adding to it.
        e.preview_transform_each(&objects, half);
        e.preview_transform_each(&objects, half);
        for (id, x) in [(a, 125.0), (b, 625.0)] {
            assert_eq!(e.rect(id, format).unwrap(), Rect::new(x, 135.0, 50.0, 50.0));
            assert_eq!(e.rotation(id, format), 30.0);
        }
        e.commit();
        e.undo();
        assert_eq!(e.rotation(a, format), 0.0);
        assert_eq!(e.rect(b, format).unwrap().x, 600.0);
    }

    #[test]
    fn a_group_turns_as_one_object() {
        let mut e = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let ids = [100.0, 300.0].map(|x| {
            let rect = Rect::new(x, 100.0, 100.0, 100.0);
            e.add_layer(LayerKind::Rect, rect, Props::default())
                .unwrap()
        });
        e.selection = ids.to_vec();
        e.run_step([Command::Group { ids: ids.to_vec() }]);
        let objects = e.selected_objects();
        assert_eq!(objects.len(), 1);
        let quarter = Each {
            degrees: 90.0,
            ..Each::default()
        };
        e.preview_transform_each(&objects, quarter);
        let format = e.active;
        // The pair stood side by side; now one is above the other.
        let centers = ids.map(|id| e.rect(id, format).unwrap().center());
        for (got, want) in centers.iter().zip([(250.0, 50.0), (250.0, 250.0)]) {
            assert!(
                (got.0 - want.0).abs() < 0.5 && (got.1 - want.1).abs() < 0.5,
                "{centers:?}"
            );
        }
    }
}
