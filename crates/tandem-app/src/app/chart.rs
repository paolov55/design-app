//! The Chart window: numbers typed or pasted in become a graph on the design.

use super::dialog;
use eframe::egui;
use tandem_core::props::Rgba;
use tandem_core::{Chart, ChartKind, Command, GroupId, Rect};
use tandem_i18n::{noop, tr};

use super::*;

/// What the window holds. It stays after closing, so that a chart can be
/// deleted and made again with one number changed.
pub(crate) struct ChartForm {
    pub open: bool,
    /// The chart being changed, or none to add one.
    editing: Option<GroupId>,
    colors: Vec<Rgba>,
    text_color: Option<Rgba>,
    kind: ChartKind,
    numbers: String,
    show_values: bool,
    error: String,
}

impl Default for ChartForm {
    fn default() -> Self {
        ChartForm {
            open: false,
            editing: None,
            colors: Vec::new(),
            text_color: None,
            kind: ChartKind::Column,
            numbers: String::new(),
            show_values: true,
            error: String::new(),
        }
    }
}

const KINDS: [(&str, ChartKind); 5] = [
    (noop("Column"), ChartKind::Column),
    (noop("Bar##chart"), ChartKind::Bar),
    (noop("Line##chart"), ChartKind::Line),
    (noop("Pie"), ChartKind::Pie),
    (noop("Donut"), ChartKind::Donut),
];

impl crate::editor::Editor {
    /// Draws a chart in the middle of the active format and selects it.
    pub(crate) fn add_chart(&mut self, chart: Chart) -> Result<(), String> {
        let Some(format) = self.doc.format(self.active) else {
            return Err(tr("There is no format to draw in.").into());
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

    /// The chart that a selected layer is part of.
    pub(crate) fn selected_chart(&self) -> Option<GroupId> {
        self.selection.iter().find_map(|&id| self.doc.chart_of(id))
    }

    /// Draws a chart again with what the window holds, and selects it.
    pub(crate) fn edit_chart(&mut self, group: GroupId, chart: Chart) -> Result<(), String> {
        let command = Command::EditChart { group, chart };
        let target = self.target();
        self.commit();
        self.selection = self.apply_batch(&[(target, command)])?;
        Ok(())
    }
}

impl TandemApp {
    pub(super) fn open_edit_chart(&mut self) {
        let found = self.editor.selected_chart().and_then(|group| {
            let data = self.editor.doc.group(group)?.chart.as_ref()?;
            Some((group, data.chart.clone()))
        });
        let Some((group, chart)) = found else {
            self.editor.say("Select a chart first.");
            return;
        };
        self.chart = ChartForm {
            open: true,
            editing: Some(group),
            numbers: chart.lines(),
            colors: chart.colors,
            text_color: chart.text_color,
            kind: chart.kind,
            show_values: chart.show_values,
            error: String::new(),
        };
    }

    pub(super) fn open_chart(&mut self) {
        if self.chart.editing.take().is_some() {
            self.chart.colors.clear();
            self.chart.text_color = None;
        }
        self.chart.open = true;
        self.chart.error.clear();
    }

    pub(super) fn chart_dialog(&mut self, ctx: &egui::Context) {
        if !self.chart.open {
            return;
        }
        // In the list of numbers Enter starts a new line.
        let enter = super::default_button::entered(ctx, "chart") && !ctx.text_edit_focused();
        let form = &mut self.chart;
        let mut add = false;
        let mut close = false;
        let modal = dialog::modal("chart").show(ctx, |ui| {
            ui.set_width(320.0);
            let title = match form.editing {
                Some(_) => tr("Edit chart"),
                None => tr("Chart"),
            };
            dialog::title(ui, title);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                for (name, kind) in KINDS {
                    ui.selectable_value(&mut form.kind, kind, tr(name));
                }
            });
            ui.add_space(8.0);
            let help = ui.label(tr(
                "One name and number on each line, or paste two columns.",
            ));
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    let field = ui.add(
                        egui::TextEdit::multiline(&mut form.numbers)
                            .hint_text(tr("Jan 12\nFeb 30\nMar 18"))
                            .desired_rows(7)
                            .desired_width(f32::INFINITY),
                    );
                    field.labelled_by(help.id);
                });
            crate::mirror::checkbox(ui, &mut form.show_values, tr("Write the numbers"));
            if !form.error.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &form.error);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let label = match form.editing {
                    Some(_) => tr("Update"),
                    None => tr("Add chart"),
                };
                add = ui.add(dialog::primary(label)).clicked() || enter;
                close = ui.add(dialog::secondary(tr("Cancel"))).clicked();
            });
        });
        if add {
            let chart = tandem_core::chart::parse(&form.numbers).and_then(|data| {
                let chart = Chart {
                    kind: form.kind,
                    data,
                    show_values: form.show_values,
                    colors: form.colors.clone(),
                    text_color: form.text_color,
                };
                match form.editing {
                    Some(group) => self.editor.edit_chart(group, chart),
                    None => self.editor.add_chart(chart),
                }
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
        editor.add_chart(chart.clone()).unwrap();
        assert_eq!(editor.doc.layers.len(), before + 6);
        assert_eq!(editor.selection.len(), 6);
        let group = editor.selected_chart().unwrap();
        let more = Chart {
            data: tandem_core::chart::parse("Yes 60\nNo 30\nMaybe 10").unwrap(),
            ..chart
        };
        editor.edit_chart(group, more).unwrap();
        assert_eq!(editor.selection.len(), 9);
        editor.undo();
        editor.undo();
        assert_eq!(editor.doc.layers.len(), before);
    }
}
