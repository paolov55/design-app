//! The layout grid dialog.

use super::dialog;
use eframe::egui::{self};
use tandem_core::guides::GRID_LIMIT;
use tandem_core::{Command, Grid};
use tandem_i18n::tr;

use super::*;

impl TandemApp {
    /// Shows the grid, giving the design one if it has none yet.
    pub(super) fn show_grid(&mut self) {
        self.canvas.show_grid = true;
        if self.editor.doc.grid.is_none() {
            self.editor.run_step([Command::SetGrid {
                grid: Some(Grid::default()),
            }]);
        }
    }

    pub(super) fn toggle_grid(&mut self) {
        if self.canvas.show_grid && self.editor.doc.grid.is_some() {
            self.canvas.show_grid = false;
        } else {
            self.show_grid();
        }
    }

    pub(super) fn grid_dialog(&mut self, ctx: &egui::Context) {
        if !self.grid_open {
            return;
        }
        let Some(mut grid) = self.editor.doc.grid else {
            self.grid_open = false;
            return;
        };
        let before = grid;
        let mut remove = false;
        let mut done = false;
        let enter = super::default_button::entered(ctx, "grid");
        let modal = dialog::modal("grid").show(ctx, |ui| {
            ui.set_width(260.0);
            dialog::title(ui, tr("Layout grid"));
            ui.label(tr("One grid for all formats, scaled to each."));
            ui.add_space(8.0);
            crate::mirror::table(ui, |ui| {
                egui::Grid::new("grid-fields")
                    .num_columns(2)
                    .show(ui, |ui| {
                        for (label, value) in [
                            (tr("Columns"), &mut grid.columns),
                            (tr("Rows"), &mut grid.rows),
                        ] {
                            let field = crate::sums::drag(value).range(0..=GRID_LIMIT);
                            crate::mirror::two(
                                ui,
                                |ui| _ = ui.label(label),
                                |ui| _ = ui.add(field),
                            );
                            ui.end_row();
                        }
                        for (label, value) in [
                            (tr("Gutter"), &mut grid.gutter),
                            (tr("Margin"), &mut grid.margin),
                        ] {
                            let field = crate::sums::drag(value).range(0.0..=500.0);
                            crate::mirror::two(
                                ui,
                                |ui| _ = ui.label(label),
                                |ui| _ = ui.add(field.suffix(" px")),
                            );
                            ui.end_row();
                        }
                    });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                done = ui.add(dialog::primary(tr("Done"))).clicked();
                remove = ui.add(dialog::secondary(tr("Remove grid"))).clicked();
            });
        });
        if remove {
            self.editor.run_step([Command::SetGrid { grid: None }]);
        } else if grid != before {
            self.editor.run(Command::SetGrid { grid: Some(grid) });
        }
        if done || remove || enter || modal.should_close() {
            self.grid_open = false;
        }
    }
}
