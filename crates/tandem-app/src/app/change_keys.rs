//! The window for choosing other keys.

use eframe::egui::{self, Event, Key, RichText};

use crate::keymap::{self, Chord, Keymap, PRESETS};
use crate::{panels, theme};

use super::*;

#[derive(Default)]
pub(super) struct ChangeKeys {
    /// Each shipped shortcut with what it runs, read on the first frame.
    rows: Vec<(Chord, String)>,
    /// The shortcut waiting for its new keys to be pressed.
    waiting: Option<Chord>,
    find: String,
    note: String,
}

/// What happened to a press while a shortcut waited for one.
enum Press {
    Cancel,
    Refused,
    Keys(Chord),
}

/// Takes the key presses, so that nothing else acts on them.
fn take_press(ctx: &egui::Context) -> Option<Press> {
    ctx.input_mut(|i| {
        super::keyboard::number_row(&mut i.events);
        let mut found = None;
        i.events.retain(|event| {
            let press = match event {
                // Shift or Ctrl on its own is the start of a chord.
                Event::Key {
                    key:
                        Key::ShiftLeft
                        | Key::ShiftRight
                        | Key::ControlLeft
                        | Key::ControlRight
                        | Key::AltLeft
                        | Key::AltRight
                        | Key::SuperLeft
                        | Key::SuperRight,
                    ..
                } => return false,
                Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    ..
                } => Press::Cancel,
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let chord = Chord::pressed(*key, *modifiers);
                    if chord.reserved() {
                        Press::Refused
                    } else {
                        Press::Keys(chord)
                    }
                }
                Event::Copy | Event::Cut | Event::Paste(_) => Press::Refused,
                Event::Key { .. } => return false,
                _ => return true,
            };
            found.get_or_insert(press);
            false
        });
        found
    })
}

/// What a shortcut runs, for a message.
fn name(rows: &[(Chord, String)], shipped: Chord) -> String {
    let row = rows.iter().find(|r| r.0 == shipped);
    row.map_or_else(|| shipped.to_string(), |r| r.1.clone())
}

impl TandemApp {
    fn keep_keys(&mut self, ctx: &egui::Context) {
        self.keymap.save(self.keys_path.as_ref());
        keymap::publish(ctx, &self.keymap);
    }

    pub(super) fn change_keys_window(&mut self, ctx: &egui::Context) {
        let Some(mut window) = self.change_keys.take() else {
            return;
        };
        if let Some(shipped) = window.waiting
            && let Some(press) = take_press(ctx)
        {
            window.waiting = None;
            window.note.clear();
            match press {
                Press::Cancel => {}
                Press::Refused => window.note = "Those keys are used by the app itself.".into(),
                Press::Keys(chord) => {
                    if let Some(lost) = self.keymap.assign(shipped, chord)
                        && window.rows.iter().any(|r| r.0 == lost)
                    {
                        let lost = name(&window.rows, lost);
                        window.note = format!("{chord} was taken from {lost}.");
                    }
                    self.keep_keys(ctx);
                }
            }
        }
        let mut changed = false;
        let modal = egui::Modal::new(egui::Id::unique("change-keys")).show(ctx, |ui| {
            if window.rows.is_empty() {
                let presets: Vec<&str> = self.export_presets.offered().collect();
                window.rows = panels::shortcut_list(
                    ui,
                    &self.editor,
                    &self.canvas,
                    &presets,
                    self.recent.files(),
                );
            }
            ui.set_width(440.0);
            ui.label(RichText::new("Change shortcuts").font(theme::semibold(14.0)));
            ui.horizontal(|ui| {
                ui.label("Ready-made set");
                let now = PRESETS.iter().find(|p| Keymap::preset(p) == self.keymap);
                egui::ComboBox::from_id_salt("key-preset")
                    .selected_text(now.map_or("Your own", |p| p.name))
                    .show_ui(ui, |ui| {
                        for preset in &PRESETS {
                            let map = Keymap::preset(preset);
                            let on = map == self.keymap;
                            if ui.selectable_label(on, preset.name).clicked() {
                                self.keymap = map;
                                window.note.clear();
                                changed = true;
                            }
                        }
                    });
            });
            ui.add(
                egui::TextEdit::singleline(&mut window.find)
                    .hint_text("Find a command")
                    .desired_width(f32::INFINITY),
            );
            let height = (ui.ctx().content_rect().height() - 230.0).max(160.0);
            let find = window.find.to_lowercase();
            egui::ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .show(ui, |ui| {
                    egui::Grid::new("key-rows")
                        .striped(true)
                        .num_columns(3)
                        .min_col_width(60.0)
                        .show(ui, |ui| {
                            for (shipped, what) in &window.rows {
                                if !what.to_lowercase().contains(&find) {
                                    continue;
                                }
                                let left = egui::Layout::left_to_right(egui::Align::Center);
                                ui.allocate_ui_with_layout([230.0, 20.0].into(), left, |ui| {
                                    ui.set_min_width(230.0);
                                    ui.add(egui::Label::new(what).truncate());
                                });
                                let keys = if window.waiting == Some(*shipped) {
                                    "Press keys (Esc cancels)".to_string()
                                } else {
                                    let current = self.keymap.current(*shipped);
                                    let keys: Vec<String> =
                                        current.iter().map(Chord::to_string).collect();
                                    if keys.is_empty() {
                                        "—".into()
                                    } else {
                                        keys.join(", ")
                                    }
                                };
                                let button = egui::Button::new(keys);
                                if ui.add_sized([150.0, 20.0], button).clicked() {
                                    window.waiting = Some(*shipped);
                                }
                                if self.keymap.changed(*shipped) && ui.button("Reset").clicked() {
                                    self.keymap.reset(*shipped);
                                    changed = true;
                                }
                                ui.end_row();
                            }
                        });
                });
            ui.label(&window.note);
            let mut done = false;
            ui.horizontal(|ui| {
                let any = !self.keymap.is_empty();
                if ui
                    .add_enabled(any, egui::Button::new("Reset all"))
                    .clicked()
                {
                    self.keymap = Keymap::default();
                    window.note.clear();
                    changed = true;
                }
                done = ui.button("Done").clicked();
            });
            done
        });
        if changed {
            self.keep_keys(ctx);
        }
        if !(modal.inner || modal.should_close()) {
            self.change_keys = Some(window);
        }
    }
}
