//! The list of formats.

use eframe::egui::{self, Color32, FontId, Rect, Stroke, StrokeKind, pos2, vec2};
use tandem_core::carousel::{SLIDE_WIDTH, slides_in};
use tandem_core::presets::PRESETS;
use tandem_core::{Command, Document, FormatId};
use tandem_i18n::{tr, trf};

use crate::canvas::Canvas;
use crate::editor::Editor;
use crate::icons::{Icon, Icons};
use crate::theme;

use super::*;

pub(super) fn formats(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        heading(ui, "Formats");
        ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
            let plus = icons.button(ui, Icon::Plus, 22.0, false, tr("Add a format"));
            egui::Popup::menu(&plus).show(|ui| {
                crate::mirror::menu(ui, |ui| add_format_menu(ui, editor, canvas, actions))
            });
        });
    });

    let list: Vec<(FormatId, String, u32, u32, usize)> = editor
        .doc
        .formats
        .iter()
        .map(|f| {
            let custom = custom_count(&editor.doc, f.id);
            (f.id, f.name.clone(), f.width, f.height, custom)
        })
        .collect();
    let only = list.len() == 1;
    egui::ScrollArea::vertical()
        .id_salt("formats")
        // Fewer at once where there is little height; the rest scroll.
        .max_height((ui.available_height() - 180.0).clamp(72.0, 190.0))
        .show(ui, |ui| {
            for (id, name, w, h, custom) in list {
                let active = editor.active == id;
                let (rect, response) = row(
                    ui,
                    if active {
                        theme::ROW_ACTIVE
                    } else {
                        Color32::TRANSPARENT
                    },
                );
                named(&response, active, &name);
                // The row is laid out from left to right and turned where
                // reading starts at the right.
                let rtl = crate::mirror::rtl();
                let turned = |part: Rect| crate::mirror::flipped(rtl, rect, part);
                if active {
                    let bar = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
                    ui.painter()
                        .rect_filled(turned(bar), 1.0, accent(editor.scope));
                }
                // A thumbnail with the proportions of the format.
                let long = 16.0 / w.max(h) as f32;
                let thumb = Rect::from_center_size(
                    pos2(rect.left() + 16.0, rect.center().y),
                    vec2(w as f32 * long, h as f32 * long),
                );
                ui.painter().rect_stroke(
                    turned(thumb),
                    2.0,
                    Stroke::new(1.0, theme::DIM),
                    StrokeKind::Inside,
                );
                let size = ui.painter().layout_no_wrap(
                    format!("{w}×{h}"),
                    FontId::proportional(11.0),
                    theme::DIM,
                );
                let right = rect.right() - 6.0;
                let pill_width = if custom > 0 { 24.0 } else { 0.0 };
                let size_at = pos2(
                    right - pill_width - size.size().x,
                    rect.center().y - size.size().y / 2.0,
                );
                let name_rect = turned(Rect::from_min_max(
                    pos2(rect.left() + 32.0, rect.top() + 3.0),
                    pos2(size_at.x - 6.0, rect.bottom() - 3.0),
                ));
                let size_rect = turned(Rect::from_min_size(size_at, size.size()));
                ui.painter().galley(size_rect.min, size, theme::DIM);
                if custom > 0 {
                    let pill = turned(Rect::from_center_size(
                        pos2(right - 9.0, rect.center().y),
                        vec2(18.0, 14.0),
                    ));
                    ui.painter().rect_filled(pill, 7.0, theme::LOCAL);
                    ui.painter().text(
                        pill.center(),
                        egui::Align2::CENTER_CENTER,
                        custom.to_string(),
                        theme::semibold(10.0),
                        theme::ON_ACCENT,
                    );
                }
                if let Some(new) = name_field(
                    ui,
                    state,
                    Renamed::Format(id),
                    name_rect,
                    &name,
                    theme::TEXT,
                ) {
                    editor.run_step([Command::RenameFormat { id, name: new }]);
                }
                if response.clicked() {
                    editor.active = id;
                }
                if response.double_clicked() {
                    state.renaming = Some((Renamed::Format(id), name.clone(), true));
                }
                response.context_menu(|ui| {
                    crate::mirror::menu(ui, |ui| {
                        format_menu(ui, editor, canvas, state, actions, (id, &name), only);
                    });
                });
            }
        });
}

/// How many layers have their own adjustments in a format.
pub(super) fn custom_count(doc: &Document, format: FormatId) -> usize {
    doc.layers.iter().filter(|l| l.is_custom(format)).count()
}

/// The width a preset is added with: beside a carousel, a size that can hold
/// slides gets as many of them.
fn preset_width(width: u32, height: u32, slides: u32) -> u32 {
    if width == SLIDE_WIDTH && slides_in(width * 2, height) == 2 {
        width * slides
    } else {
        width
    }
}

/// The sizes a new format can have.
pub(super) fn add_format_menu(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    actions: &mut Vec<Action>,
) {
    for &(name, width, height) in PRESETS {
        let (w, h) = (preset_width(width, height, editor.slides()), height);
        if ui
            .button(trf!("{name}   {w} × {h}", name = tr(name), w, h))
            .clicked()
        {
            let made = editor.run_step([Command::AddFormat {
                name: tr(name).into(),
                width: w,
                height: h,
            }]);
            if let Some(id) = made.first() {
                editor.active = *id;
                canvas.fit_requested = true;
            }
            ui.close();
        }
    }
    ui.separator();
    if ui.button(tr("Custom size…")).clicked() {
        actions.push(Action::CustomFormat);
        ui.close();
    }
}

/// What can be done with a format: its right-click menu.
pub(super) fn format_menu(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
    (id, name): (FormatId, &str),
    only: bool,
) {
    if ui.button(tr("Rename")).clicked() {
        state.renaming = Some((Renamed::Format(id), name.to_string(), true));
        ui.close();
    }
    if ui.button(tr("Duplicate")).clicked() {
        editor.run_step([Command::DuplicateFormat { id }]);
        canvas.fit_requested = true;
        ui.close();
    }
    crate::mirror::menu_button(ui, tr("Change size"), |ui| {
        for (preset, w, h) in PRESETS {
            if ui
                .button(trf!("{preset}   {w} × {h}", preset = tr(preset), w, h))
                .clicked()
            {
                editor.run_step([Command::ResizeFormat {
                    id,
                    width: *w,
                    height: *h,
                }]);
                canvas.fit_requested = true;
                ui.close();
            }
        }
    });
    if ui.button(tr("Export this format…")).clicked() {
        actions.push(Action::ExportFormat(id));
        ui.close();
    }
    ui.separator();
    if ui
        .add_enabled(!only, egui::Button::new(tr("Delete format")))
        .clicked()
    {
        editor.run_step([Command::RemoveFormat { id }]);
        canvas.fit_requested = true;
        ui.close();
    }
}
