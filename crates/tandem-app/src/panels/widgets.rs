//! Small widgets shared by the side panels.

use eframe::egui::{self, Color32, CornerRadius, FontId, Key, Rect, RichText, Sense, pos2, vec2};
use tandem_i18n::tr;
use unicode_normalization::UnicodeNormalization;

use crate::theme;

use super::*;

pub(super) fn heading(ui: &mut egui::Ui, title: &str) {
    ui.label(
        RichText::new(tr(title))
            .font(theme::semibold(13.0))
            .color(theme::TEXT),
    );
}

/// A part of a panel that stays folded until someone opens it. It starts open
/// when what is selected already uses it.
pub(super) fn fold(ui: &mut egui::Ui, title: &str, used: bool, add: impl FnOnce(&mut egui::Ui)) {
    let text = RichText::new(tr(title))
        .font(theme::semibold(13.0))
        .color(theme::TEXT);
    egui::CollapsingHeader::new(text)
        // Kept apart, so that closing it on one layer does not hide what
        // another one has.
        .id_salt((title, used))
        .default_open(used)
        .show_unindented(ui, add);
}

/// How tall a row of the formats and layers lists is.
pub(super) const ROW_HEIGHT: f32 = 28.0;

/// Text as a search compares it: in lower case and without accents, so that
/// "codigo" finds "Código". Only the accents of Latin, Greek and Cyrillic come
/// off; the vowel signs of other scripts are letters of their own.
pub(super) fn folded(text: &str) -> String {
    text.nfd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Gives a control that is painted by hand its name for a screen reader, which
/// only egui's own widgets have by themselves.
pub(super) fn named(response: &egui::Response, on: bool, name: &str) {
    let role = egui::Role::Button;
    response.widget_info(|| egui::WidgetInfo::selected(role, response.enabled(), on, name));
}

/// Names a button whose face does not say what it does, such as a cross or a
/// picture, and hands it back.
pub(super) fn called(response: egui::Response, name: &str) -> egui::Response {
    let role = egui::Role::Button;
    response.widget_info(|| egui::WidgetInfo::labeled(role, response.enabled(), name));
    response
}

/// The same for one that switches something on and off.
pub(super) fn named_switch(response: &egui::Response, on: bool, name: &str) {
    let role = egui::Role::CheckBox;
    response.widget_info(|| egui::WidgetInfo::selected(role, response.enabled(), on, name));
}

pub(super) fn row(ui: &mut egui::Ui, fill: Color32) -> (Rect, egui::Response) {
    tall_row(ui, fill, ROW_HEIGHT)
}

pub(super) fn tall_row(ui: &mut egui::Ui, fill: Color32, height: f32) -> (Rect, egui::Response) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    let fill = if fill == Color32::TRANSPARENT && response.hovered() {
        theme::ROW_ACTIVE.linear_multiply(0.5)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, CornerRadius::same(9), fill);
    (rect, response)
}

/// Draws the name of a row, or the field that renames it. Returns a new name.
pub(super) fn name_field(
    ui: &mut egui::Ui,
    state: &mut PanelState,
    what: Renamed,
    rect: Rect,
    name: &str,
    color: Color32,
) -> Option<String> {
    if let Some((target, text, first)) = &mut state.renaming
        && *target == what
    {
        let id = egui::Id::unique("rename-field");
        let response = ui.put(rect, egui::TextEdit::singleline(text).id(id));
        if std::mem::take(first) {
            // The whole name is selected, so typing replaces it.
            let mut field = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            field
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::default(),
                    egui::text::CCursor::new(text.chars().count()),
                )));
            field.store(ui.ctx(), id);
            response.request_focus();
            return None;
        }
        if response.lost_focus() {
            let new = text.trim().to_string();
            let cancelled = ui.input(|i| i.key_pressed(Key::Escape));
            state.renaming = None;
            return (!cancelled && !new.is_empty() && new != name).then_some(new);
        }
        return None;
    }
    // A name too long for its row ends in an ellipsis.
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_string(),
        FontId::proportional(12.5),
        color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let galley = ui.painter().layout_job(job);
    let at = pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    ui.painter().with_clip_rect(rect).galley(at, galley, color);
    None
}

/// Whether `id` asked this on the frame before too, which tells something that
/// has just opened from something already open.
pub(crate) fn was_shown(ctx: &egui::Context, id: egui::Id) -> bool {
    let now = ctx.cumulative_pass_nr();
    let id = id.with("shown");
    let last: Option<u64> = ctx.data_mut(|d| d.get_temp(id));
    ctx.data_mut(|d| d.insert_temp(id, now));
    last.is_some_and(|last| last + 1 >= now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_ignores_case_and_accents() {
        assert_eq!(folded("Código QR"), "codigo qr");
        assert_eq!(folded("RETÂNGULO"), folded("retangulo"));
        assert_eq!(folded("Ça dépend"), "ca depend");
        // A vowel sign is not an accent.
        assert_ne!(folded("की"), folded("क"));
    }

    #[test]
    fn typing_in_a_rename_replaces_the_name() {
        let ctx = egui::Context::default();
        let mut state = PanelState {
            renaming: Some((Renamed::Format(1), "Square".into(), true)),
            ..PanelState::default()
        };
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut new = None;
            let mut output = ctx.run_ui(input, |ui| {
                let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(200.0, 24.0));
                let format = Renamed::Format(1);
                new = name_field(ui, &mut state, format, rect, "Square", Color32::WHITE);
            });
            output.textures_delta.clear();
            new
        };
        frame(Vec::new());
        frame(vec![egui::Event::Text("Card".into())]);
        let enter = egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(frame(vec![enter]), Some("Card".into()));
    }
}

/// How a layer stands in one format.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Link {
    /// The same as everywhere else.
    Shared,
    /// Changed for this format alone.
    Own,
    Hidden,
}

/// The small stroke that says how something stands: slanted and teal when
/// shared, upright and orange when a format's own, an outline when hidden.
pub(super) fn mark(painter: &egui::Painter, at: egui::Pos2, link: Link) {
    let size = vec2(5.0, 13.0);
    match link {
        Link::Own => {
            painter.rect_filled(Rect::from_center_size(at, size), 2.5, theme::LOCAL);
        }
        Link::Hidden => {
            let stroke = egui::Stroke::new(1.5, theme::DIM);
            let rect = Rect::from_center_size(at, size);
            painter.rect_stroke(rect, 2.5, stroke, egui::StrokeKind::Inside);
        }
        Link::Shared => {
            // Half the length, turned 30 degrees.
            let half = vec2(2.6, -4.4);
            let stroke = egui::Stroke::new(4.5, theme::SHARED);
            painter.line_segment([at - half, at + half], stroke);
            painter.circle_filled(at - half, 2.25, theme::SHARED);
            painter.circle_filled(at + half, 2.25, theme::SHARED);
        }
    }
}
