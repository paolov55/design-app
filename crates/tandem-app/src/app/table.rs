//! The Table window: rows typed or pasted in become a table on the design.

use super::dialog;
use eframe::egui;
use tandem_core::props::Rgba;
use tandem_core::{Command, GroupId, Rect, Table, TableFit, TableStyle};
use tandem_i18n::{noop, tr};

use super::*;

/// What the window holds. It stays after closing.
pub(crate) struct TableForm {
    pub open: bool,
    /// The table being changed, or none to add one.
    editing: Option<GroupId>,
    words: String,
    header: bool,
    style: TableStyle,
    fit: TableFit,
    color: Option<Rgba>,
    text_color: Option<Rgba>,
    error: String,
}

impl Default for TableForm {
    fn default() -> Self {
        TableForm {
            open: false,
            editing: None,
            words: String::new(),
            header: true,
            style: TableStyle::Lines,
            fit: TableFit::Auto,
            color: None,
            text_color: None,
            error: String::new(),
        }
    }
}

const STYLES: [(&str, TableStyle); 4] = [
    (noop("Lines"), TableStyle::Lines),
    (noop("Striped"), TableStyle::Striped),
    (noop("Grid"), TableStyle::Grid),
    (noop("Plain"), TableStyle::Plain),
];

const FITS: [(&str, TableFit); 3] = [
    (noop("Turn where narrow"), TableFit::Auto),
    (noop("Rows across"), TableFit::AsTyped),
    (noop("Rows down"), TableFit::Turned),
];

impl crate::editor::Editor {
    /// Draws a table in the middle of the active format and selects it.
    pub(crate) fn add_table(&mut self, table: Table) -> Result<(), String> {
        let Some(format) = self.doc.format(self.active) else {
            return Err(tr("There is no format to draw in.").into());
        };
        let (width, height) = format.size();
        let rect = Rect::new(width * 0.08, height * 0.25, width * 0.84, height * 0.55);
        let command = Command::AddTable { table, rect };
        let target = self.target();
        self.commit();
        self.selection = self.apply_batch(&[(target, command)])?;
        Ok(())
    }

    /// The table that a selected layer is part of.
    pub(crate) fn selected_table(&self) -> Option<GroupId> {
        self.selection.iter().find_map(|&id| self.doc.table_of(id))
    }

    /// Puts cells copied from a spreadsheet on the design: over the selected
    /// cell and those after it, in place of the selected table's words, or as
    /// a new table. None if the text is not cells.
    pub(crate) fn paste_cells(&mut self, text: &str) -> Option<Result<(), String>> {
        let cells = tandem_core::table::pasted(text);
        let cell = match self.selection[..] {
            [one] => self.doc.table_cell(one).zip(self.doc.table_of(one)),
            _ => None,
        };
        if let Some((at, group)) = cell {
            let mut table = self.doc.table(group)?;
            table.fill(at, &cells);
            return Some(self.edit_table(group, table));
        }
        // Anything else is only taken for cells with a tab in it.
        if !text.contains('\t') || cells.len() < 2 || cells.iter().all(|r| r.len() < 2) {
            return None;
        }
        if let Some(group) = self.selected_table() {
            let mut table = self.doc.table(group)?;
            table.rows = cells;
            return Some(self.edit_table(group, table));
        }
        let header = !cells[0]
            .iter()
            .any(|c| c.chars().any(|c| c.is_ascii_digit()));
        Some(self.add_table(Table {
            rows: tandem_core::table::parse(text),
            header,
            style: TableStyle::Lines,
            fit: TableFit::Auto,
            color: None,
            text_color: None,
        }))
    }

    /// Lays a table out again with what the window holds, and selects it.
    pub(crate) fn edit_table(&mut self, group: GroupId, table: Table) -> Result<(), String> {
        let command = Command::EditTable { group, table };
        let target = self.target();
        self.commit();
        self.selection = self.apply_batch(&[(target, command)])?;
        Ok(())
    }
}

impl TandemApp {
    pub(super) fn open_edit_table(&mut self) {
        let found = self
            .editor
            .selected_table()
            .and_then(|group| Some((group, self.editor.doc.table(group)?)));
        let Some((group, table)) = found else {
            self.editor.say("Select a table first.");
            return;
        };
        self.table = TableForm {
            open: true,
            editing: Some(group),
            words: table.lines(),
            header: table.header,
            style: table.style,
            fit: table.fit,
            color: table.color,
            text_color: table.text_color,
            error: String::new(),
        };
    }

    pub(super) fn open_table(&mut self) {
        if self.table.editing.take().is_some() {
            self.table.color = None;
            self.table.text_color = None;
        }
        self.table.open = true;
        self.table.error.clear();
    }

    pub(super) fn table_dialog(&mut self, ctx: &egui::Context) {
        if !self.table.open {
            return;
        }
        // In the list of rows Enter starts a new line.
        let enter = super::default_button::entered(ctx, "table") && !ctx.text_edit_focused();
        let form = &mut self.table;
        let mut add = false;
        let mut close = false;
        let modal = dialog::modal("table").show(ctx, |ui| {
            ui.set_width(380.0);
            let title = match form.editing {
                Some(_) => tr("Edit table"),
                None => tr("Table"),
            };
            dialog::title(ui, title);
            let help = ui.label(tr(
                "One row on each line, cells parted by |, or paste from a spreadsheet.",
            ));
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    let field = ui.add(
                        egui::TextEdit::multiline(&mut form.words)
                            .hint_text(tr("Plan | Price\nBasic | $29\nPro | $59"))
                            .desired_rows(7)
                            .desired_width(f32::INFINITY),
                    );
                    field.labelled_by(help.id);
                });
            crate::mirror::checkbox(ui, &mut form.header, tr("The first row names the columns"));
            ui.horizontal(|ui| {
                for (name, style) in STYLES {
                    ui.selectable_value(&mut form.style, style, tr(name));
                }
            });
            ui.horizontal(|ui| {
                for (name, fit) in FITS {
                    ui.selectable_value(&mut form.fit, fit, tr(name));
                }
            });
            if !form.error.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &form.error);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let label = match form.editing {
                    Some(_) => tr("Update"),
                    None => tr("Add table"),
                };
                add = ui.add(dialog::primary(label)).clicked() || enter;
                close = ui.add(dialog::secondary(tr("Cancel"))).clicked();
            });
        });
        if add {
            let table = Table {
                rows: tandem_core::table::parse(&form.words),
                header: form.header,
                style: form.style,
                fit: form.fit,
                color: form.color,
                text_color: form.text_color,
            };
            let done = match form.editing {
                Some(group) => self.editor.edit_table(group, table),
                None => self.editor.add_table(table),
            };
            match done {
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
    fn a_table_is_added_selected_and_undone_in_one_step() {
        let doc = tandem_core::Document::new_social();
        let mut editor = Editor::new(doc, tandem_core::TextEngine::bundled_only());
        editor.active = editor.doc.formats[0].id;
        let before = editor.doc.layers.len();
        let table = Table {
            rows: tandem_core::table::parse("Plan | Price\nPro | 59"),
            header: true,
            style: TableStyle::Lines,
            fit: TableFit::Auto,
            color: None,
            text_color: None,
        };
        editor.add_table(table.clone()).unwrap();
        // Background, header tint, two lines and four cells.
        assert_eq!(editor.doc.layers.len(), before + 8);
        assert_eq!(editor.selection.len(), 8);
        let group = editor.selected_table().unwrap();
        let more = Table {
            rows: tandem_core::table::parse("Plan | Price\nPro | 59\nTeam | 99"),
            ..table
        };
        editor.edit_table(group, more).unwrap();
        assert_eq!(editor.selection.len(), 11);
        editor.undo();
        editor.undo();
        assert_eq!(editor.doc.layers.len(), before);
    }

    #[test]
    fn cells_pasted_make_a_table_and_fill_it() {
        let doc = tandem_core::Document::new_social();
        let mut editor = Editor::new(doc, tandem_core::TextEngine::bundled_only());
        editor.active = editor.doc.formats[0].id;
        assert!(editor.paste_cells("Just a line").is_none());
        assert!(editor.paste_cells("One\nTwo").is_none());

        editor
            .paste_cells("Plan\tPrice\nPro\t59\n")
            .unwrap()
            .unwrap();
        let group = editor.selected_table().unwrap();
        assert_eq!(editor.doc.table(group).unwrap().rows.len(), 2);

        // Over the whole table.
        editor
            .paste_cells("Plan\tPrice\nTeam\t99")
            .unwrap()
            .unwrap();
        assert_eq!(editor.doc.table(group).unwrap().rows[1][0], "Team");

        // From one cell on, adding a row.
        let cell = editor
            .selection
            .iter()
            .copied()
            .find(|&id| editor.doc.table_cell(id) == Some((1, 0)))
            .unwrap();
        editor.selection = vec![cell];
        editor.paste_cells("Basic\t29\nFree\t0").unwrap().unwrap();
        let rows = editor.doc.table(group).unwrap().rows;
        assert_eq!(rows[1], ["Basic", "29"]);
        assert_eq!(rows[2], ["Free", "0"]);
    }
}
