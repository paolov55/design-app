//! Where an edit lands: every format, or one of them. Sits over the canvas.

use eframe::egui::{self, Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use tandem_core::{FormatId, Scope};

use crate::canvas::Canvas;
use crate::editor::Editor;
use crate::icons::{Icon, Icons};
use crate::{mirror, theme};
use tandem_i18n::{tr, trf};

use super::formats::{add_format_menu, custom_count, format_menu};
use super::*;

const HEIGHT: f32 = 32.0;
/// Between the segments and the edge of the pill that holds them.
const PAD: f32 = 4.0;
/// Room beside the words of a segment, and less of it when the bar is narrow.
const SIDE: f32 = 13.0;
const TIGHT_SIDE: f32 = 7.0;
/// The long side of a format's little outline, and the gap after it.
const SHAPE: f32 = 14.0;
const GAP: f32 = 8.0;
const BARS: f32 = 19.0;

struct Segment {
    /// None for "all formats".
    format: Option<(FormatId, u32, u32)>,
    name: String,
    /// How many layers have their own adjustments here.
    custom: usize,
    on: bool,
}

impl Segment {
    fn width(&self, ui: &egui::Ui, named: bool, side: f32) -> f32 {
        let text = |text: String, font| {
            ui.painter()
                .layout_no_wrap(text, font, theme::TEXT)
                .size()
                .x
        };
        let mut width = 2.0 * side;
        width += if self.format.is_some() { SHAPE } else { BARS };
        if named {
            width += GAP + text(self.name.clone(), theme::semibold(13.0));
        }
        if self.custom > 0 {
            width += GAP + 8.0 + text(self.custom.to_string(), egui::FontId::monospace(11.0));
        }
        width
    }
}

pub fn scope_bar(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    let mut segments = vec![Segment {
        format: None,
        name: tr("All formats").into(),
        custom: 0,
        on: editor.scope == Scope::All,
    }];
    segments.extend(editor.doc.formats.iter().map(|f| Segment {
        format: Some((f.id, f.width, f.height)),
        name: f.name.clone(),
        custom: custom_count(&editor.doc, f.id),
        on: editor.scope == Scope::Format && editor.active == f.id,
    }));

    // The pill holds the segments, a line and the button that adds a format.
    let after = 9.0 + HEIGHT;
    let room = ui.available_width() - 16.0;
    let total = |widths: &[f32]| widths.iter().sum::<f32>() + after + 2.0 * PAD;
    let mut named: Vec<bool> = vec![true; segments.len()];
    let mut side = SIDE;
    let mut widths: Vec<f32> = segments.iter().map(|s| s.width(ui, true, side)).collect();
    // A narrow bar first closes up, and only then drops names.
    if total(&widths) > room {
        side = TIGHT_SIDE;
        widths = segments.iter().map(|s| s.width(ui, true, side)).collect();
    }
    // With many formats, only the one in use keeps its name.
    if total(&widths) > room {
        named = segments
            .iter()
            .map(|s| s.on || s.format.is_none())
            .collect();
        widths = segments
            .iter()
            .zip(&named)
            .map(|(s, named)| s.width(ui, *named, side))
            .collect();
    }
    let width = total(&widths);

    // Laid out from left to right and turned where reading starts at the
    // right, where a bar too long for its room is shown from that end.
    let rtl = mirror::rtl();
    egui::ScrollArea::horizontal()
        .id_salt("scope")
        .stick_to_right(rtl)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(((ui.available_width() - width) / 2.0).max(8.0));
                let size = vec2(width, HEIGHT + 2.0 * PAD);
                let (pill, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter().rect(
                    pill,
                    CornerRadius::same(99),
                    theme::PANEL,
                    Stroke::new(1.0, theme::BORDER),
                    StrokeKind::Inside,
                );
                let turned = |part: Rect| mirror::flipped(rtl, pill, part);
                let mut left = pill.left() + PAD;
                let only = editor.doc.formats.len() == 1;
                for ((segment, width), named) in segments.iter().zip(widths).zip(named) {
                    let at = Rect::from_min_size(pos2(left, pill.top() + PAD), vec2(width, HEIGHT));
                    let at = turned(at);
                    left += width;
                    let key = segment.format.map(|f| f.0);
                    let id = ui.scope_id().with(("scope", key));
                    let response = ui.interact(at, id, Sense::click());
                    paint(ui, icons, segment, (named, side), at, response.hovered());
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            true,
                            segment.on,
                            &segment.name,
                        )
                    });
                    let clicked = response.clicked() && !segment.on;
                    match segment.format {
                        None => {
                            response.on_hover_text(tr(
                                "Edits reach every format. Tap Q to switch, or hold it.",
                            ));
                            if clicked {
                                actions.push(Action::ToggleScope);
                            }
                        }
                        Some((id, w, h)) => {
                            if clicked {
                                editor.commit();
                                editor.scope = Scope::Format;
                                editor.active = id;
                                editor.status = None;
                            }
                            let response = response.on_hover_text(trf!(
                                "Edit only {name} ({w} × {h})",
                                name = segment.name,
                                w,
                                h
                            ));
                            response.context_menu(|ui| {
                                crate::mirror::menu(ui, |ui| {
                                    format_menu(
                                        ui,
                                        editor,
                                        canvas,
                                        state,
                                        actions,
                                        (id, &segment.name),
                                        only,
                                    );
                                });
                            });
                        }
                    }
                }
                let line =
                    Rect::from_center_size(pos2(left + 4.5, pill.center().y), vec2(1.0, 20.0));
                ui.painter().rect_filled(turned(line), 0.0, theme::OUTLINE);
                let at =
                    Rect::from_min_size(pos2(left + 9.0, pill.top() + PAD), vec2(HEIGHT, HEIGHT));
                let at = turned(at);
                let plus = ui.interact(at, ui.scope_id().with("add-format"), Sense::click());
                if plus.hovered() {
                    ui.painter().rect_filled(at, 99.0, theme::ROW_ACTIVE);
                }
                icons.paint(ui.painter(), at, Icon::Plus, 16.0, theme::TEXT);
                plus.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Add a format"))
                });
                let plus = plus.on_hover_text(tr("Add a format"));
                egui::Popup::menu(&plus).show(|ui| {
                    crate::mirror::menu(ui, |ui| add_format_menu(ui, editor, canvas, actions))
                });
            });
        });
}

fn paint(
    ui: &egui::Ui,
    icons: &mut Icons,
    segment: &Segment,
    (named, side): (bool, f32),
    at: Rect,
    hovered: bool,
) {
    let accent = if segment.format.is_some() {
        theme::LOCAL
    } else {
        theme::SHARED
    };
    let painter = ui.painter();
    if segment.on {
        painter.rect_filled(at, 99.0, accent);
    } else if hovered {
        painter.rect_filled(at, 99.0, theme::ROW_ACTIVE);
    }
    let ink = if segment.on {
        theme::ON_ACCENT
    } else {
        theme::TEXT
    };
    // The parts of a segment keep their reading order too.
    let rtl = mirror::rtl();
    let turned = |part: Rect| mirror::flipped(rtl, at, part);
    let mut x = at.left() + side;
    let middle = at.center().y;
    match segment.format {
        // Three of the logo's slanted strokes: all of them at once.
        None => {
            let area = Rect::from_min_size(pos2(x, middle - 8.0), vec2(BARS, 16.0));
            icons.paint(painter, turned(area), Icon::ScopeAll, 18.0, ink);
            x += BARS;
        }
        Some((_, w, h)) => {
            let unit = SHAPE / w.max(h) as f32;
            let shape = Rect::from_center_size(
                pos2(x + SHAPE / 2.0, middle),
                vec2((w as f32 * unit).max(5.0), (h as f32 * unit).max(5.0)),
            );
            let stroke = Stroke::new(1.6, ink);
            painter.rect_stroke(turned(shape), 2.5, stroke, StrokeKind::Inside);
            x += SHAPE;
        }
    }
    if named {
        let galley = painter.layout_no_wrap(segment.name.clone(), theme::semibold(13.0), ink);
        x += GAP;
        let corner = pos2(x, middle - galley.size().y / 2.0);
        let words = turned(Rect::from_min_size(corner, galley.size()));
        painter.galley(words.min, galley.clone(), ink);
        x += galley.size().x;
    }
    if segment.custom > 0 {
        let mark: Color32 = if segment.on { ink } else { theme::LOCAL };
        x += GAP;
        let bar = Rect::from_center_size(pos2(x + 2.0, middle), vec2(4.0, 12.0));
        painter.rect_filled(turned(bar), 2.0, mark);
        painter.text(
            pos2(mirror::flip_x(rtl, at, x + 8.0), middle),
            mirror::align(rtl, egui::Align2::LEFT_CENTER),
            segment.custom,
            egui::FontId::monospace(11.0),
            mark,
        );
    }
}
