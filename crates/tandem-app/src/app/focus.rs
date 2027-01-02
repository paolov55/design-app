//! Getting around without a mouse: F6 goes from one part of the window to the
//! next, Tab from one control to the next, and a ring shows where the keys go.

use eframe::egui::{self, Id, Key, Sense, Stroke, StrokeKind};
use tandem_i18n::{noop, tr};

use crate::theme;

/// The parts F6 visits, in order, each with what a screen reader calls it.
const PARTS: [(&str, &str); 7] = [
    ("menus", noop("Menus")),
    ("options", noop("Tool options")),
    ("tools", noop("Tools")),
    ("layers", noop("Layers")),
    ("canvas", noop("Canvas formats")),
    ("properties", noop("Properties")),
    ("status", noop("Status bar")),
];

fn part_id(key: &str) -> Id {
    Id::unique(("window-part", key))
}

/// Marks the panel being drawn as one of the parts. Call before its controls,
/// so that Tab goes from the panel into them.
pub(crate) fn part(ui: &mut egui::Ui, key: &str) {
    let Some((_, name)) = PARTS.iter().find(|part| part.0 == key) else {
        return;
    };
    let sense = Sense::focusable_noninteractive();
    let response = ui.interact(ui.max_rect(), part_id(key), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, tr(name)));
}

/// Whether Tab is going from control to control: the keyboard is on one of
/// them, or on the canvas, and not in a text field.
pub(crate) fn tabbing(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused()).is_some() && !ctx.text_edit_focused()
}

/// Whether the keyboard is on a control. Enter, Space and the arrows are then
/// the control's. On the canvas they are the design's.
pub(crate) fn walking(ctx: &egui::Context) -> bool {
    tabbing(ctx) && ctx.memory(|m| m.focused()) != Some(crate::canvas::keys_id())
}

#[derive(Default)]
pub(crate) struct Focus {
    /// The focus was last moved with a key, so the ring is shown.
    by_key: bool,
    /// A control other than a text field had the focus when the last frame
    /// ended.
    held: bool,
    /// A text or number field had it.
    typed: bool,
}

impl Focus {
    /// Sees what the person is using. Call before anything reads the input.
    pub(crate) fn notice(&mut self, ctx: &egui::Context) {
        ctx.input(|i| {
            if i.pointer.any_pressed() {
                self.by_key = false;
            } else if i.key_pressed(Key::Tab) || i.key_pressed(Key::F6) {
                self.by_key = true;
            }
        });
    }

    /// Whether this Escape only takes the keyboard off a control, which egui
    /// has already done, and so is not for the design as well.
    pub(crate) fn lets_go(&self, ctx: &egui::Context) -> bool {
        self.held && ctx.input(|i| i.key_pressed(Key::Escape))
    }

    /// Whether this Escape only leaves a field. As elsewhere, what is
    /// selected stays.
    pub(crate) fn leaves_field(&self, ctx: &egui::Context) -> bool {
        self.typed && ctx.input(|i| i.key_pressed(Key::Escape))
    }

    /// Rings what has the keyboard, over everything drawn. Call last.
    pub(crate) fn ring(&mut self, ctx: &egui::Context) {
        self.held = walking(ctx);
        self.typed = ctx.text_edit_focused();
        if !self.by_key {
            return;
        }
        let Some(id) = ctx.memory(|m| m.focused()) else {
            return;
        };
        let Some(response) = ctx.read_response(id) else {
            return;
        };
        let seen = response.interact_rect;
        if !seen.is_positive() {
            return;
        }
        let whole_part = PARTS.iter().any(|part| part_id(part.0) == id);
        let rect = if whole_part {
            response.rect.shrink(1.5)
        } else {
            response.rect.expand(2.0)
        };
        ctx.layer_painter(response.layer_id)
            .with_clip_rect(seen.expand(4.0))
            .rect_stroke(
                rect,
                6.0,
                Stroke::new(2.0, theme::SHARED),
                StrokeKind::Middle,
            );
    }
}

/// Moves the keyboard to the next part on screen, or to the one before.
pub(crate) fn step(ctx: &egui::Context, back: bool) {
    let shown: Vec<(Id, egui::Rect)> = PARTS
        .iter()
        .filter_map(|part| {
            let id = part_id(part.0);
            ctx.read_response(id).map(|r| (id, r.rect))
        })
        .collect();
    if shown.is_empty() {
        return;
    }
    // The part that has the focus, or holds the control that has it.
    let here = ctx.memory(|m| m.focused()).and_then(|focused| {
        let own = shown.iter().position(|(id, _)| *id == focused);
        own.or_else(|| {
            let at = ctx.read_response(focused)?.rect.center();
            shown.iter().position(|(_, rect)| rect.contains(at))
        })
    });
    let last = shown.len() - 1;
    let next = match (here, back) {
        (None, false) => 0,
        (None, true) => last,
        (Some(at), false) => (at + 1) % shown.len(),
        (Some(at), true) => at.checked_sub(1).unwrap_or(last),
    };
    ctx.memory_mut(|m| m.request_focus(shown[next].0));
}

/// Scrolls the control that has just taken the focus into sight. Call at the
/// end of what a scroll area holds.
pub(crate) fn follow(ui: &egui::Ui) {
    let Some(response) = ui
        .memory(|m| m.focused())
        .and_then(|id| ui.ctx().read_response(id))
    else {
        return;
    };
    let rect = response.rect;
    if response.gained_focus()
        && response.layer_id == ui.layer_id()
        && ui.min_rect().contains(rect.center())
        && !ui.clip_rect().contains_rect(rect)
    {
        ui.scroll_to_rect(rect, None);
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Event, Modifiers, Pos2, RawInput, Rect, vec2};

    use super::*;

    /// A frame of two parts, each with a button, and the keys pressed in it.
    fn frame(ctx: &egui::Context, focus: &mut Focus, keys: &[(Key, Modifiers)]) -> [Id; 2] {
        let events = keys.iter().map(|(key, modifiers)| Event::Key {
            key: *key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: *modifiers,
        });
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))),
            events: events.collect(),
            ..Default::default()
        };
        let mut buttons = [Id::NULL; 2];
        let mut output = ctx.run_ui(input, |ui| {
            focus.notice(ui.ctx());
            if ui.input(|i| i.key_pressed(Key::F6)) {
                step(ui.ctx(), ui.input(|i| i.modifiers.shift));
            }
            egui::Panel::left("one").show(ui, |ui| {
                part(ui, "tools");
                buttons[0] = ui.button("a").id;
            });
            egui::CentralPanel::default().show(ui, |ui| {
                part(ui, "properties");
                buttons[1] = ui.button("b").id;
            });
            focus.ring(ui.ctx());
        });
        output.textures_delta.clear();
        buttons
    }

    #[test]
    fn f6_goes_from_part_to_part_and_tab_into_one() {
        let ctx = egui::Context::default();
        let mut focus = Focus::default();
        let focused = |ctx: &egui::Context| ctx.memory(|m| m.focused());
        let f6 = [(Key::F6, Modifiers::NONE)];
        frame(&ctx, &mut focus, &[]);
        frame(&ctx, &mut focus, &f6);
        frame(&ctx, &mut focus, &[]);
        assert_eq!(focused(&ctx), Some(part_id("tools")));
        let buttons = frame(&ctx, &mut focus, &[(Key::Tab, Modifiers::NONE)]);
        frame(&ctx, &mut focus, &[]);
        assert_eq!(focused(&ctx), Some(buttons[0]), "Tab goes into the part");
        assert!(walking(&ctx));
        // From a control inside a part, F6 still goes to the next one.
        frame(&ctx, &mut focus, &f6);
        frame(&ctx, &mut focus, &[]);
        assert_eq!(focused(&ctx), Some(part_id("properties")));
        frame(&ctx, &mut focus, &[(Key::F6, Modifiers::SHIFT)]);
        frame(&ctx, &mut focus, &[]);
        assert_eq!(focused(&ctx), Some(part_id("tools")));
    }

    #[test]
    fn escape_lets_go_of_a_control_and_of_nothing_else() {
        let ctx = egui::Context::default();
        let mut focus = Focus::default();
        let escape = [(Key::Escape, Modifiers::NONE)];
        frame(&ctx, &mut focus, &[]);
        assert!(!focus.held);
        frame(&ctx, &mut focus, &[(Key::F6, Modifiers::NONE)]);
        frame(&ctx, &mut focus, &[]);
        assert!(focus.held, "the next Escape is the control's");
        frame(&ctx, &mut focus, &escape);
        assert_eq!(ctx.memory(|m| m.focused()), None);
        frame(&ctx, &mut focus, &[]);
        assert!(!focus.held);
    }
}
