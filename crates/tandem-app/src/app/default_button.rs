//! Enter presses a dialog's main button, as in other design software.

use eframe::egui::{self, Event, Key};

use crate::panels;

/// Whether Enter was pressed for the main button of `dialog`. Call it before
/// drawing the dialog, every frame it is open: it looks at what had the
/// keyboard when the key went down.
///
/// A button reached with Tab keeps Enter for itself, and so does an open list.
pub(super) fn entered(ctx: &egui::Context, dialog: &str) -> bool {
    // The press that opened a dialog is not meant for it.
    if !panels::was_shown(ctx, egui::Id::unique(("enter", dialog))) {
        return false;
    }
    let elsewhere = ctx.memory(|m| m.focused()).is_some() && !ctx.text_edit_focused();
    if elsewhere || egui::Popup::is_any_open(ctx) {
        return false;
    }
    ctx.input(|i| {
        i.events.iter().any(|event| {
            matches!(
                event,
                Event::Key {
                    key: Key::Enter,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if modifiers.is_none()
            )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Enter pressed and let go.
    fn enter() -> Vec<Event> {
        [true, false]
            .map(|pressed| Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .to_vec()
    }

    /// One frame of a dialog with a name field and a button.
    fn frame(ctx: &egui::Context, events: Vec<Event>, focus: Option<&str>) -> bool {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut pressed = false;
        let mut name = String::new();
        let mut output = ctx.run_ui(input, |ui| {
            pressed = entered(ui.ctx(), "test");
            let field = ui.text_edit_singleline(&mut name);
            let button = ui.button("Cancel");
            match focus {
                Some("field") => field.request_focus(),
                Some("button") => button.request_focus(),
                _ => {}
            }
        });
        output.textures_delta.clear();
        pressed
    }

    #[test]
    fn enter_counts_once_the_dialog_is_open() {
        let ctx = egui::Context::default();
        assert!(!frame(&ctx, enter(), None));
        assert!(frame(&ctx, enter(), None));
    }

    #[test]
    fn a_field_passes_enter_on_and_a_button_keeps_it() {
        let ctx = egui::Context::default();
        frame(&ctx, Vec::new(), Some("field"));
        frame(&ctx, Vec::new(), Some("field"));
        assert!(frame(&ctx, enter(), None));
        frame(&ctx, Vec::new(), Some("button"));
        frame(&ctx, Vec::new(), Some("button"));
        assert!(!frame(&ctx, enter(), None));
    }
}
