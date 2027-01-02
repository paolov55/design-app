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
    // Kept apart, so that closing it on one layer does not hide what another
    // one has.
    crate::mirror::folding(ui, text, (title, used), (used, None, false), add);
}

/// How tall a row of the formats and layers lists is.
pub(super) const ROW_HEIGHT: f32 = 28.0;

/// Text as a search compares it: in lower case and without accents, so that
/// "codigo" finds "Código". Only the accents of Latin, Greek and Cyrillic come
/// off; the vowel signs of other scripts are letters of their own.
pub(crate) fn folded(text: &str) -> String {
    text.nfd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Names a text field for a screen reader, which does not read the words
/// shown inside an empty one.
pub(crate) fn field_name(ui: &egui::Ui, field: &egui::Response, name: &str) {
    ui.ctx()
        .accesskit_node_builder(field.id, |node| node.set_label(name));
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
        field_name(ui, &response, tr("Name"));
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
    // The name starts where reading does.
    let x = if crate::mirror::rtl() {
        rect.right() - galley.size().x
    } else {
        rect.left()
    };
    let at = pos2(x, rect.center().y - galley.size().y / 2.0);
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

/// A setting drawn as the mockups draw it: its name and value over a thin track that
/// fills from `zero`. The value takes typed sums; a double click goes back to `zero`.
pub(super) struct TrackSlider<'a> {
    pub label: &'a str,
    pub range: std::ops::RangeInclusive<f32>,
    pub zero: f32,
    pub decimals: usize,
    pub suffix: &'a str,
    /// Teal for every format, orange for a value one format has to itself.
    pub accent: Color32,
    pub own: bool,
    /// What other formats have instead, such as "Story −8".
    pub others: String,
}

impl TrackSlider<'_> {
    /// True when the value changed.
    pub fn show(self, ui: &mut egui::Ui, value: &mut f32) -> bool {
        // The name sits right on its track, so a column of them reads in pairs.
        let changed = ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.rows(ui, value)
        });
        changed.inner
    }

    fn rows(self, ui: &mut egui::Ui, value: &mut f32) -> bool {
        let (min, max) = (*self.range.start(), *self.range.end());
        let before = *value;
        let signed = min < 0.0;
        let (decimals, suffix) = (self.decimals, self.suffix);
        let mut name = None;
        ui.horizontal(|ui| {
            name = Some(ui.label(RichText::new(self.label).color(theme::SOFT)).id);
            ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
                let color = if self.own { theme::LOCAL } else { theme::TEXT };
                ui.visuals_mut().override_text_color = Some(color);
                ui.style_mut().override_font_id = Some(FontId::monospace(12.0));
                ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                ui.add(
                    crate::sums::drag(value)
                        .range(min..=max)
                        .speed((max - min) / 300.0)
                        .custom_formatter(move |v, _| {
                            format!("{}{suffix}", signed_number(v, decimals, signed))
                        }),
                );
                if !self.others.is_empty() {
                    ui.style_mut().override_font_id = None;
                    ui.visuals_mut().override_text_color = None;
                    ui.add(
                        egui::Label::new(RichText::new(&self.others).small().color(theme::LOCAL))
                            .truncate(),
                    );
                }
            });
        });

        let (rect, mut response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::click_and_drag());
        if let Some(name) = name {
            response = response.labelled_by(name);
        }
        let knob = 6.0;
        // The low end is where reading starts.
        let rtl = crate::mirror::rtl();
        let from = crate::mirror::flip_x(rtl, rect, rect.left() + knob);
        let to = crate::mirror::flip_x(rtl, rect, rect.right() - knob);
        let at = |v: f32| from + (to - from) * ((v - min) / (max - min)).clamp(0.0, 1.0);
        let step = 10f32.powi(-(decimals as i32));
        let round = |v: f32| (v / step).round() * step;
        if (response.clicked() || response.dragged())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let along = ((pointer.x - from) / (to - from)).clamp(0.0, 1.0);
            *value = round(min + along * (max - min));
        }
        if response.double_clicked() {
            *value = self.zero;
        }
        if response.has_focus() {
            // Keep the arrows for the slider instead of moving the focus or a layer.
            ui.memory_mut(|m| {
                let keep = egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                };
                m.set_focus_lock_filter(response.id, keep);
            });
            let (more, less) = if rtl {
                (Key::ArrowLeft, Key::ArrowRight)
            } else {
                (Key::ArrowRight, Key::ArrowLeft)
            };
            let arrows = ui.input(|i| i.num_presses(more) as f32 - i.num_presses(less) as f32);
            if arrows != 0.0 {
                *value = round(*value + arrows * step).clamp(min, max);
            }
        }
        let shown = *value;
        response
            .widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), shown as f64, self.label));

        let painter = ui.painter();
        let y = rect.center().y;
        let line = |from: f32, to: f32, color: Color32| {
            painter.rect_filled(
                Rect::from_two_pos(pos2(from, y - 1.0), pos2(to, y + 1.0)),
                CornerRadius::same(1),
                color,
            );
        };
        line(from, to, theme::OUTLINE);
        let (zero, now) = (at(self.zero), at(*value));
        line(zero.min(now), zero.max(now), self.accent);
        let ring = if response.hovered() || response.has_focus() {
            self.accent
        } else {
            theme::PANEL
        };
        painter.circle(
            pos2(now, y),
            knob - 1.0,
            theme::TEXT,
            egui::Stroke::new(2.0, ring),
        );
        *value != before
    }
}

/// `v` with a real minus sign, and a plus where the range goes both ways.
pub(super) fn signed_number(v: f64, decimals: usize, signed: bool) -> String {
    let text = format!("{v:.decimals$}");
    let zero = text.chars().all(|c| matches!(c, '-' | '0' | '.'));
    match text.strip_prefix('-') {
        Some(rest) if zero => rest.to_string(),
        Some(rest) => format!("−{rest}"),
        None if signed && !zero => format!("+{text}"),
        None => text,
    }
}

#[cfg(test)]
mod slider_tests {
    use super::*;

    /// A click on the track moves the value there.
    #[test]
    fn the_track_takes_a_click() {
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(256.0, 100.0));
        let mut value = 0.0;
        let mut track = Rect::NOTHING;
        let mut frame = |events: Vec<egui::Event>, value: &mut f32| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let slider = TrackSlider {
                    label: "Contrast",
                    range: -100.0..=100.0,
                    zero: 0.0,
                    decimals: 0,
                    suffix: "",
                    accent: theme::SHARED,
                    own: false,
                    others: String::new(),
                };
                slider.show(ui, value);
                track = ui.min_rect();
            });
            output.textures_delta.clear();
            track
        };
        let area = frame(Vec::new(), &mut value);
        let at = pos2(area.right() - 7.0, area.bottom() - 9.0);
        frame(vec![egui::Event::PointerMoved(at)], &mut value);
        for pressed in [true, false] {
            let press = egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(vec![press], &mut value);
        }
        assert!(value > 90.0, "{value} in {area:?}");
    }

    #[test]
    fn values_carry_their_sign() {
        assert_eq!(signed_number(-8.0, 0, true), "−8");
        assert_eq!(signed_number(12.0, 0, true), "+12");
        assert_eq!(signed_number(-0.001, 2, true), "0.00");
        assert_eq!(signed_number(50.0, 0, false), "50");
    }
}
