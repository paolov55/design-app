//! The scope switch and quick properties.

use eframe::egui::{self, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};
use tandem_core::{LayerKind, Scope, Value};

use crate::editor::{Editor, Tool};
use crate::icons::{Icon, Icons};
use crate::theme;

use super::*;

pub fn context_bar(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    actions: &mut Vec<Action>,
) {
    ui.horizontal_centered(|ui| {
        // The scope switch comes first and never moves.
        let (rect, _) = ui.allocate_exact_size(vec2(272.0, 30.0), Sense::hover());
        ui.painter().rect_stroke(
            rect,
            7.0,
            Stroke::new(1.0, accent(editor.scope)),
            StrokeKind::Inside,
        );
        let half = vec2((rect.width() - 6.0) / 2.0, rect.height() - 6.0);
        for (i, (scope, icon, label)) in [
            (Scope::All, Icon::ScopeAll, "All formats"),
            (Scope::Format, Icon::ScopeOne, "This format"),
        ]
        .into_iter()
        .enumerate()
        {
            let at = Rect::from_min_size(rect.min + vec2(3.0 + i as f32 * half.x, 3.0), half);
            let response = ui.interact(at, ui.scope_id().with(("scope", i)), Sense::click());
            let on = editor.scope == scope;
            if on {
                ui.painter().rect_filled(at, 5.0, accent(scope));
            } else if response.hovered() {
                ui.painter().rect_filled(at, 5.0, theme::ROW_ACTIVE);
            }
            let color = if on { theme::ON_ACCENT } else { theme::DIM };
            let galley = ui
                .painter()
                .layout_no_wrap(label.into(), theme::semibold(12.0), color);
            let width = 16.0 + 6.0 + galley.size().x;
            let left = at.center().x - width / 2.0;
            let icon_at = Rect::from_min_size(pos2(left, at.center().y - 8.0), vec2(16.0, 16.0));
            icons.paint(ui.painter(), icon_at, icon, 16.0, color);
            ui.painter().galley(
                pos2(left + 22.0, at.center().y - galley.size().y / 2.0),
                galley,
                color,
            );
            if response.clicked() && !on {
                actions.push(Action::ToggleScope);
            }
        }
        ui.label(RichText::new("Q").small().color(theme::DIM))
            .on_hover_text("Tap Q to switch, or hold it to switch while held");
        ui.separator();

        // The most used properties of the selection.
        let format = editor.active;
        let Some(layer) = editor
            .selection
            .first()
            .and_then(|id| editor.doc.layer(*id))
        else {
            let hint = match editor.tool {
                Tool::Rect => "Drag to draw a rectangle. Shift for a square, Alt from the centre.",
                Tool::Ellipse => {
                    "Drag to draw an ellipse. Shift for a circle, Alt from the centre."
                }
                Tool::Text => "Click or drag inside a format to add text.",
                Tool::Format => "Drag on the canvas to make a new format.",
                Tool::Hand => "Drag to move the view.",
                Tool::Zoom => "Click to zoom in, Alt+click to zoom out, or drag an area.",
                _ => "Nothing selected",
            };
            ui.label(RichText::new(hint).color(theme::DIM));
            return;
        };
        let props = layer.props(format);
        let scale = layer.placements.get(&format).map_or(1.0, |p| p.scale);
        let kind = layer.kind;
        if kind != LayerKind::Image {
            ui.label(RichText::new("Fill").color(theme::DIM));
            let mut fill = props.fill;
            if ui.color_edit_button_srgba_unmultiplied(&mut fill).changed() {
                editor.set_selected(Value::Fill(fill));
            }
        }
        if kind == LayerKind::Text {
            let mut size = props.font_size * scale;
            if number(ui, "Size", &mut size, 1.0..=2000.0, 1.0, "") {
                editor.set_selected(Value::FontSize(size / scale));
            }
        }
        if matches!(kind, LayerKind::Rect | LayerKind::Image) {
            let mut radius = props.corner_radius * scale;
            if number(ui, "Radius", &mut radius, 0.0..=4000.0, 1.0, "") {
                editor.set_selected(Value::CornerRadius(radius / scale));
            }
        }
        let mut opacity = props.opacity * 100.0;
        if number(ui, "Opacity", &mut opacity, 0.0..=100.0, 1.0, "%") {
            editor.set_selected(Value::Opacity(opacity / 100.0));
        }
    });
}

/// A labelled number that can be typed or dragged.
fn number(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
    suffix: &str,
) -> bool {
    ui.add(
        egui::DragValue::new(value)
            .range(range)
            .speed(speed)
            .max_decimals(1)
            .prefix(format!("{label}  "))
            .suffix(suffix),
    )
    .changed()
}
