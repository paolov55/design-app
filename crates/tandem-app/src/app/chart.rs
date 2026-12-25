//! The Chart window: numbers typed or pasted in become a graph on the design.

use eframe::egui;
use tandem_core::{Chart, ChartKind, Command, Rect};

use crate::theme;

use super::*;

/// What the window holds. It stays after closing, so that a chart can be
/// deleted and made again with one number changed.
pub(crate) struct ChartForm {
    pub open: bool,
    kind: ChartKind,
    numbers: String,
    show_values: bool,
    error: String,
}

impl Default for ChartForm {
    fn default() -> Self {
        ChartForm {
            open: false,
            kind: ChartKind::Column,
            numbers: String::new(),
            show_values: true,
            error: String::new(),
        }
    }
}

const KINDS: [(&str, ChartKind); 5] = [
    ("Column", ChartKind::Column),
    ("Bar", ChartKind::Bar),
    ("Line", ChartKind::Line),
    ("Pie", ChartKind::Pie),
    ("Donut", ChartKind::Donut),
];

impl crate::editor::Editor {
    /// Draws a chart in the middle of the active format and selects it.
    pub(crate) fn add_chart(&mut self, chart: Chart) -> Result<(), String> {
        let Some(format) = self.doc.format(self.active) else {
            return Err("There is no format to draw in.".into());
        };
        let (width, height) = format.size();
        let w = width * 0.8;
        let h = (height * 0.6).min(w * 0.75);
        let rect = Rect::new((width - w) / 2.0, (height - h) / 2.0, w, h);
        let command = Command::AddChart { chart, rect };
        let target = self.target();
        self.commit();
        self.selection = self.apply_batch(&[(target, command)])?;
        Ok(())
    }
}

impl TandemApp {
    pub(super) fn open_chart(&mut self) {
        self.chart.open = true;
        self.chart.error.clear();
    }

    pub(super) fn chart_dialog(&mut self, ctx: &egui::Context) {
        if !self.chart.open {
            return;
        }
        let form = &mut self.chart;
        let mut add = false;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("chart")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.label(egui::RichText::new("Chart").font(theme::semibold(14.0)));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                for (name, kind) in KINDS {
                    ui.selectable_value(&mut form.kind, kind, name);
                }
            });
            ui.add_space(8.0);
            ui.label("One name and number on each line, or paste two columns.");
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut form.numbers)
                            .hint_text("Jan 12\nFeb 30\nMar 18")
                            .desired_rows(7)
                            .desired_width(f32::INFINITY),
                    );
                });
            ui.checkbox(&mut form.show_values, "Write the numbers");
            if !form.error.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &form.error);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                add = ui.button("Add chart").clicked();
                close = ui.button("Cancel").clicked();
            });
        });
        if add {
            let chart = tandem_core::chart::parse(&form.numbers).and_then(|data| {
                self.editor.add_chart(Chart {
                    kind: form.kind,
                    data,
                    show_values: form.show_values,
                    colors: Vec::new(),
                    text_color: None,
                })
            });
            match chart {
                Ok(()) => close = true,
                Err(error) => form.error = error,
            }
        }
        if close || modal.should_close() {
            form.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;

    #[test]
    fn a_chart_is_added_selected_and_undone_in_one_step() {
        let doc = tandem_core::Document::new_social();
        let mut editor = Editor::new(doc, tandem_core::TextEngine::bundled_only());
        editor.active = editor.doc.formats[0].id;
        let before = editor.doc.layers.len();
        let chart = Chart {
            kind: ChartKind::Pie,
            data: tandem_core::chart::parse("Yes 70\nNo 30").unwrap(),
            show_values: true,
            colors: Vec::new(),
            text_color: None,
        };
        editor.add_chart(chart).unwrap();
        assert_eq!(editor.doc.layers.len(), before + 6);
        assert_eq!(editor.selection.len(), 6);
        editor.undo();
        assert_eq!(editor.doc.layers.len(), before);
    }
}
