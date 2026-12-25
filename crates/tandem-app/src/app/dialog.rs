//! What every dialog shares, in the mockups' style: its frame, its title, and a
//! white pill for the button Enter presses beside outlined pills for the rest.

use eframe::egui::{self, Color32, RichText, Stroke, vec2};

use crate::theme;

/// A modal on the panel colour, with wide corners and room around.
pub(crate) fn modal(id: &str) -> egui::Modal {
    egui::Modal::new(egui::Id::unique(id)).frame(frame())
}

/// The frame of a modal whose id is also used for something else.
pub(crate) fn frame() -> egui::Frame {
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(Stroke::new(1.0, theme::OUTLINE))
        .corner_radius(20.0)
        .inner_margin(24)
}

pub(crate) fn title(ui: &mut egui::Ui, text: impl Into<String>) {
    let text = RichText::new(text)
        .font(theme::semibold(18.0))
        .color(theme::TEXT);
    ui.label(text);
    ui.add_space(6.0);
}

/// The button that does what the dialog is for.
pub(crate) fn primary(text: impl Into<String>) -> egui::Button<'static> {
    let text = RichText::new(text)
        .font(theme::semibold(13.0))
        .color(theme::ON_ACCENT);
    egui::Button::new(text)
        .fill(theme::TEXT)
        .corner_radius(99.0)
        .min_size(vec2(96.0, 32.0))
}

/// A button on a line of its own. In a row, its words sit in the middle of it.
pub(crate) fn alone(ui: &mut egui::Ui, button: egui::Button<'_>) -> egui::Response {
    ui.horizontal(|ui| ui.add(button)).inner
}

/// Any other button at the foot of a dialog.
pub(crate) fn secondary(text: impl Into<String>) -> egui::Button<'static> {
    let text = RichText::new(text).font(theme::semibold(13.0));
    egui::Button::new(text)
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::new(1.0, theme::OUTLINE))
        .corner_radius(99.0)
        .min_size(vec2(80.0, 32.0))
}
