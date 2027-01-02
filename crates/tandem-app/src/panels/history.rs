//! The history list under the layers: every step that can be undone, newest
//! first, to jump back to. Each says whether it reached every format or one.

use eframe::egui::{self, Color32, CornerRadius, FontId, Rect, Sense, pos2, vec2};
use tandem_core::FormatId;
use tandem_i18n::tr;

use crate::canvas::Canvas;
use crate::editor::Editor;
use crate::theme;

use super::widgets::{Link, heading, mark};

const ROW: f32 = 28.0;

#[derive(Default)]
pub(super) struct HistoryList {
    pub(super) hidden: bool,
    /// The steps as last named, and the history they were named from.
    steps: Vec<(String, Option<FormatId>)>,
    named: Option<(u64, u64)>,
}

impl HistoryList {
    /// Names the steps again next time, for another design.
    pub(super) fn forget(&mut self) {
        self.named = None;
    }
}

pub(super) fn history(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    list: &mut HistoryList,
) {
    heading(ui, "History");
    let version = editor.history_version();
    let moved = list.named != Some(version);
    if moved {
        list.steps = editor.history_steps();
        list.named = Some(version);
    }
    let at = editor.history_position();
    let mut go = None;
    egui::ScrollArea::vertical()
        .id_salt("history")
        // Never taller than the room there is.
        .min_scrolled_height(ROW)
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (step, (name, only)) in list.steps.iter().enumerate().rev() {
                let size = vec2(ui.available_width(), ROW);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                let current = step == at;
                if current && moved {
                    response.scroll_to_me(None);
                }
                if response.clicked() {
                    go = Some(step);
                }
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, current, name)
                });
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let fill = if current {
                    theme::ROW_ACTIVE
                } else if response.hovered() {
                    theme::ROW_ACTIVE.linear_multiply(0.5)
                } else {
                    Color32::TRANSPARENT
                };
                ui.painter().rect_filled(rect, CornerRadius::same(9), fill);
                let format = only.and_then(|id| editor.doc.format(id));
                // What was undone is still there to go forward to.
                let strength = if step > at { 0.55 } else { 1.0 };
                row(ui, rect, name, format.map(|f| f.name.as_str()), strength);
            }
            crate::app::focus::follow(ui);
        });
    if let Some(step) = go {
        canvas.finish_text_editing(editor);
        editor.go_to_step(step);
    }
}

/// One step: its mark, what it did and where.
fn row(ui: &egui::Ui, rect: Rect, name: &str, format: Option<&str>, strength: f32) {
    let painter = ui.painter();
    let link = if format.is_some() {
        Link::Own
    } else {
        Link::Shared
    };
    // Laid out from left to right, and turned where reading starts at the right.
    let rtl = crate::mirror::rtl();
    let x = |at: f32| crate::mirror::flip_x(rtl, rect, at);
    mark(painter, pos2(x(rect.left() + 11.0), rect.center().y), link);
    let place = painter.layout_no_wrap(
        format.unwrap_or_else(|| tr("All")).to_string(),
        FontId::proportional(11.5),
        theme::DIM.gamma_multiply(strength),
    );
    // The place keeps up to a third of the row; the name takes the rest.
    let right = rect.right() - 8.0;
    let left = right - place.size().x.min(rect.width() / 3.0);
    let at = pos2(left, rect.center().y - place.size().y / 2.0);
    let shown = Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom()));
    let turned = |part: Rect| crate::mirror::flipped(rtl, rect, part);
    let at = turned(Rect::from_min_size(at, place.size())).min;
    painter
        .with_clip_rect(turned(shown))
        .galley(at, place, theme::DIM);

    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_string(),
        FontId::proportional(12.5),
        theme::TEXT.gamma_multiply(strength),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(left - rect.left() - 30.0);
    let said = painter.layout_job(job);
    let at = pos2(rect.left() + 22.0, rect.center().y - said.size().y / 2.0);
    let at = turned(Rect::from_min_size(at, said.size())).min;
    painter.galley(at, said, theme::TEXT);
}
