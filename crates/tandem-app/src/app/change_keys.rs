//! The window for choosing other keys.

use super::dialog;
use eframe::egui::{self, Event, Key};
use tandem_i18n::{tr, trf};

use crate::keymap::{self, Chord, Keymap, Lost, PRESETS, Target};
use crate::panels;

use super::*;

#[derive(Default)]
pub(super) struct ChangeKeys {
    /// What can be given a key, with its name, read on the first frame.
    rows: Vec<(Target, String)>,
    /// The line waiting for its new keys to be pressed.
    waiting: Option<Target>,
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

/// The name of what lost its key, if it is one of the lines.
fn name(rows: &[(Target, String)], lost: Lost) -> Option<&str> {
    let target = match lost {
        Lost::Shipped(chord) => Target::Key(chord),
        Lost::Command(id) => Target::Command(id),
    };
    let row = rows.iter().find(|r| r.0 == target);
    row.map(|r| r.1.as_str())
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
        if let Some(target) = window.waiting.clone()
            && let Some(press) = take_press(ctx)
        {
            window.waiting = None;
            window.note.clear();
            match press {
                Press::Cancel => {}
                Press::Refused => window.note = tr("Those keys are used by the app itself.").into(),
                Press::Keys(chord) => {
                    let lost = self.keymap.give(&target, chord);
                    if let Some(lost) = lost.and_then(|l| name(&window.rows, l)) {
                        window.note = trf!("{chord} was taken from {lost}.", chord, lost);
                    }
                    self.keep_keys(ctx);
                }
            }
        }
        let mut changed = false;
        let modal = dialog::modal("change-keys").show(ctx, |ui| {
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
            dialog::title(ui, tr("Change shortcuts"));
            ui.horizontal(|ui| {
                ui.label(tr("Ready-made set"));
                let now = PRESETS.iter().find(|p| self.keymap.is(p));
                egui::ComboBox::from_id_salt("key-preset")
                    .selected_text(now.map_or(tr("Your own"), |p| p.name))
                    .show_ui(ui, |ui| {
                        for preset in &PRESETS {
                            let on = self.keymap.is(preset);
                            if ui.selectable_label(on, preset.name).clicked() {
                                self.keymap.switch_to(preset);
                                window.note.clear();
                                changed = true;
                            }
                        }
                    });
            });
            let field = ui.add(
                egui::TextEdit::singleline(&mut window.find)
                    .hint_text(tr("Find a command"))
                    .desired_width(f32::INFINITY),
            );
            crate::panels::field_name(ui, &field, tr("Find a command"));
            let height = (ui.ctx().content_rect().height() - 290.0).max(160.0);
            let find = panels::folded(&window.find);
            egui::ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    crate::mirror::table(ui, |ui| {
                        egui::Grid::new("key-rows")
                            .striped(true)
                            .num_columns(3)
                            .min_col_width(60.0)
                            .show(ui, |ui| {
                                for (target, what) in &window.rows {
                                    if !panels::folded(what).contains(&find) {
                                        continue;
                                    }
                                    let rtl = crate::mirror::rtl();
                                    let name = |ui: &mut egui::Ui| {
                                        let near = crate::mirror::near(rtl);
                                        ui.allocate_ui_with_layout(
                                            [230.0, 20.0].into(),
                                            near,
                                            |ui| {
                                                ui.set_width(230.0);
                                                // Cut short, many names would read the same.
                                                ui.add(egui::Label::new(what).wrap());
                                            },
                                        );
                                    };
                                    if !rtl {
                                        name(ui);
                                    }
                                    let keys = if window.waiting.as_ref() == Some(target) {
                                        tr("Press keys (Esc cancels)").to_string()
                                    } else {
                                        let current = self.keymap.keys_of(target);
                                        let keys: Vec<String> =
                                            current.iter().map(Chord::to_string).collect();
                                        if keys.is_empty() {
                                            "—".into()
                                        } else {
                                            tandem_i18n::join(&keys)
                                        }
                                    };
                                    // The keys alone do not say whose they are.
                                    let spoken = [what.to_string(), keys.clone()].join(": ");
                                    let button = egui::Button::new(keys);
                                    let press = |ui: &mut egui::Ui| {
                                        let button = ui.add_sized([150.0, 20.0], button);
                                        button.widget_info(|| {
                                            let role = egui::Role::Button;
                                            egui::WidgetInfo::labeled(role, true, &spoken)
                                        });
                                        if button.clicked() {
                                            window.waiting = Some(target.clone());
                                        }
                                    };
                                    let differs = self.keymap.differs(target);
                                    let mut reset = false;
                                    // From right to left it is the first column,
                                    // which every row has to fill.
                                    if rtl {
                                        if differs {
                                            reset = ui.button(tr("Reset")).clicked();
                                        } else {
                                            ui.label("");
                                        }
                                        press(ui);
                                        name(ui);
                                    } else {
                                        press(ui);
                                        reset = differs && ui.button(tr("Reset")).clicked();
                                    }
                                    if reset {
                                        self.keymap.restore(target);
                                        changed = true;
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                });
            ui.label(&window.note);
            let mut done = false;
            ui.horizontal(|ui| {
                let any = !self.keymap.is_empty();
                if ui
                    .add_enabled(any, dialog::secondary(tr("Reset all")))
                    .clicked()
                {
                    self.keymap = Keymap::default();
                    window.note.clear();
                    changed = true;
                }
                done = ui.add(dialog::primary(tr("Done"))).clicked();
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
