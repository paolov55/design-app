//! Keyboard shortcuts.

use std::time::Instant;
use tandem_i18n::tr;

use eframe::egui::{self, Event, Key, Modifiers};
use tandem_core::{LayerId, LayerKind, TextAlign, Value};

use crate::editor::{Align, Tool};
use crate::image_edits::{AreaShape, ImageOp};
use crate::panels::Action;

use super::*;

/// How soon a second number key still belongs to the first, in seconds.
const SECOND_DIGIT: f64 = 1.0;

/// The figure typed with the number keys, as in Photoshop: one digit is tens
/// of a percent with 0 for all of it, and a second one soon after makes the
/// figure exact.
#[derive(Default)]
pub(super) struct TypedPercent {
    first: Option<(u8, f64)>,
}

impl TypedPercent {
    fn take(&mut self, digit: u8, now: f64) -> f32 {
        let percent = match self.first.take() {
            Some((first, at)) if now - at < SECOND_DIGIT => first * 10 + digit,
            _ => {
                self.first = Some((digit, now));
                if digit == 0 { 100 } else { digit * 10 }
            }
        };
        f32::from(percent) / 100.0
    }
}

fn digit(key: Key) -> Option<u8> {
    [
        Key::Num0,
        Key::Num1,
        Key::Num2,
        Key::Num3,
        Key::Num4,
        Key::Num5,
        Key::Num6,
        Key::Num7,
        Key::Num8,
        Key::Num9,
    ]
    .iter()
    .position(|&k| k == key)
    .map(|at| at as u8)
}

impl TandemApp {
    pub(super) fn keyboard(&mut self, ctx: &egui::Context) {
        let typing = ctx.text_edit_focused() || self.canvas.is_editing_text();
        // On a button or the like, which has its own use for some keys.
        let walking = super::focus::walking(ctx);
        let dialog = self.leaving.is_some()
            || self.changed_on_disk.is_some()
            || self.save_failed.is_some()
            || self.custom_format.is_some()
            || self.distort.is_some()
            || self.chart.open
            || self.table.open
            || self.templates.is_some()
            || self.shortcuts_open
            || self.change_keys.is_some()
            || self.find_replace.open
            || self.rename.open
            || self.versions.open
            || self.preview.open
            || self.grid_open
            || self.look_name.is_some()
            || self.export_window.is_some()
            // Each of these works on the design showing, which a shortcut
            // for tabs would swap from under it.
            || self.transform_each.is_some()
            || self.importing.is_some()
            || self.missing_fonts.is_some()
            // Any other, such as the command search. Escape takes the focus
            // from a dialog's text field before this runs, so without this
            // the key would clear the selection and leave the dialog open.
            || ctx.memory(|m| m.top_modal_layer().is_some());
        self.canvas.space_held =
            !typing && !walking && !dialog && ctx.input(|i| i.key_down(Key::Space));
        if dialog {
            return;
        }
        if self.focus.lets_go(ctx) {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F6)) {
            super::focus::step(ctx, true);
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F6)) {
            super::focus::step(ctx, false);
        }
        // Escape in the box that searches the layers empties it, and leaves
        // the selection alone.
        if ctx.input(|i| i.key_pressed(Key::Escape)) && self.panels.escape_search() {
            return;
        }
        // And in a comment's card closes it, dropping what was typed.
        if ctx.input(|i| i.key_pressed(Key::Escape)) && self.canvas.drop_comment_card() {
            return;
        }
        if self.focus.leaves_field(ctx) {
            return;
        }
        if closes_a_menu(ctx) {
            return;
        }
        let keymap = &self.keymap;
        let pressed = ctx.input_mut(|i| {
            number_row(&mut i.events);
            keymap.translate(&mut i.events, &mut i.modifiers, typing)
        });
        self.keyed = pressed;
        let mut actions = Vec::new();
        let command = Modifiers::COMMAND;
        let shift = Modifiers::SHIFT;
        let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let none = Modifiers::NONE;
        let key = |m: Modifiers, k: Key| ctx.input_mut(|i| takes(i, m, k));

        // Commands that also work while a field has the keyboard. Those with
        // more modifiers come first, because matching ignores extra Shift.
        // Before Open, which ignores an extra Shift.
        if !typing && key(command_shift, Key::O) {
            actions.push(Action::ConvertToPath);
        }
        for (modifiers, k, action) in [
            (command_shift, Key::S, Action::SaveAs),
            (command, Key::S, Action::Save),
            // With Alt first, because matching ignores an extra Alt.
            (
                command_shift | Modifiers::ALT,
                Key::N,
                Action::NewPaintLayer,
            ),
            (command_shift, Key::N, Action::NewFromTemplate),
            (command, Key::N, Action::New),
            (command, Key::O, Action::Open),
            (command, Key::K, Action::SearchCommands),
            (command_shift, Key::E, Action::ExportAll),
            (command_shift, Key::K, Action::PlaceImage),
            // Illustrator's Place.
            (command_shift, Key::P, Action::PlaceImage),
        ] {
            if key(modifiers, k) {
                actions.push(action);
            }
        }

        // Photoshop's and Illustrator's keys for a text being typed.
        if self.canvas.is_editing_text() {
            for (k, align) in [
                (Key::L, TextAlign::Left),
                (Key::C, TextAlign::Center),
                (Key::R, TextAlign::Right),
            ] {
                if key(command_shift, k) {
                    self.editor.set_selected(Value::Align(align));
                    self.editor.commit();
                }
            }
            // With Shift these still select by word on a Mac.
            if !ctx.input(|i| i.modifiers.shift) {
                for (k, tracking, leading) in [
                    (Key::ArrowLeft, -20.0, 0.0),
                    (Key::ArrowRight, 20.0, 0.0),
                    (Key::ArrowUp, 0.0, -0.05),
                    (Key::ArrowDown, 0.0, 0.05),
                ] {
                    if key(Modifiers::ALT, k) {
                        self.editor.step_spacing(tracking, leading);
                    }
                }
            }
        }

        // With part of a picture selected, these are Photoshop's Deselect,
        // Reselect and Inverse.
        if !typing {
            let part = self.editor.area.as_ref();
            let part = part.is_some_and(|a| self.editor.selection.contains(&a.layer));
            let (shift, alt) = ctx.input(|i| (i.modifiers.shift, i.modifiers.alt));
            if part && key(command_shift, Key::I) {
                self.editor.invert_area();
            }
            if !alt && shift && self.editor.last_area.is_some() && key(command_shift, Key::D) {
                self.editor.reselect_area();
            }
            // Otherwise Ctrl+D duplicates the layer, as in Figma and Canva.
            if part && !shift && !alt && key(command, Key::D) {
                self.editor.deselect_area();
            }
        }

        // These also work while typing on the canvas, as in Photoshop.
        if !typing || self.canvas.is_editing_text() {
            // Text size, with the keys the design tools share.
            for (k, step) in [(Key::Period, 2.0), (Key::Comma, -2.0)] {
                if key(command_shift, k) {
                    self.editor.step_font_size(step);
                }
            }
            // French and German keyboards type < and > on one key of its
            // own: with Ctrl alone it makes text smaller, with Shift larger.
            if key(command_shift, Key::IntlBackslash) {
                self.editor.step_font_size(2.0);
            }
            if key(command, Key::IntlBackslash) {
                self.editor.step_font_size(-2.0);
            }
            // Bold for text, and otherwise Illustrator's Paste in Back.
            if key(command, Key::B) {
                if self.canvas.is_editing_text() || self.text_is_selected() {
                    self.toggle_style(Value::Bold);
                } else {
                    actions.push(Action::PasteBack);
                }
            }
            // With only pictures selected these are Photoshop's Invert and
            // Desaturate; otherwise italic and underline.
            let picture = !self.canvas.is_editing_text()
                && !self.text_is_selected()
                && !self.editor.selected_images().is_empty();
            // Before plain Ctrl+I, which would match with Shift held too.
            if key(command_shift, Key::U) {
                if picture {
                    actions.push(Action::Image(ImageOp::BlackAndWhite));
                } else {
                    self.toggle_style(Value::Underline);
                }
            }
            if key(command, Key::I) {
                if picture {
                    actions.push(Action::Image(ImageOp::Invert));
                } else {
                    self.toggle_style(Value::Italic);
                }
            }
            if key(command_shift, Key::Slash) {
                self.toggle_style(Value::Strikethrough);
            }
        }

        if !typing {
            // A path being drawn or edited takes Delete, Enter and the like.
            self.canvas.vector_keys(ctx, &mut self.editor);
            self.scope_key(ctx);
            let brushing = matches!(
                self.editor.tool,
                Tool::Brush | Tool::Eraser | Tool::BlobBrush | Tool::Clone | Tool::Heal
            ) || self.editor.tool == Tool::Area
                && matches!(self.editor.area_shape, AreaShape::Brush | AreaShape::Quick);
            if brushing && !ctx.input(|i| i.modifiers.command || i.modifiers.alt) {
                for (bracket, curly, factor, hardness) in [
                    (Key::OpenBracket, Key::OpenCurlyBracket, 0.8, -0.25),
                    (Key::CloseBracket, Key::CloseCurlyBracket, 1.25, 0.25),
                ] {
                    // Shift changes the hardness, as in Photoshop. Some
                    // keyboards then report a curly bracket.
                    if key(shift, bracket) || key(none, curly) {
                        let brush = &mut self.editor.brush;
                        brush.hardness = (brush.hardness + hardness).clamp(0.0, 1.0);
                    } else if key(none, bracket) {
                        let size = &mut self.editor.brush.size;
                        *size = (*size * factor).round().clamp(1.0, 2000.0);
                    }
                }
            }
            // Photoshop's keys to walk through the layers.
            for (bracket, up) in [(Key::CloseBracket, true), (Key::OpenBracket, false)] {
                if key(Modifiers::ALT, bracket) {
                    self.editor.step_selection(up);
                }
            }
            for (modifiers, k, action) in [
                (command_shift, Key::Z, Action::Redo),
                (command, Key::Z, Action::Undo),
                // Before Redo, which ignores an extra Shift.
                (command_shift, Key::Y, Action::ToggleOutlineView),
                (command, Key::Y, Action::Redo),
                (command_shift, Key::G, Action::Ungroup),
                (command, Key::G, Action::Group),
                (command_shift, Key::A, Action::Deselect),
                (command, Key::A, Action::SelectAll),
                // Before Duplicate, which ignores an extra Shift and Alt.
                (
                    command_shift | Modifiers::ALT,
                    Key::D,
                    Action::TransformEach,
                ),
                (command, Key::D, Action::Duplicate),
                // With Shift first, because matching ignores an extra Shift.
                (command_shift, Key::J, Action::LayerViaCut),
                (command, Key::J, Action::LayerViaCopy),
                // "Copy merged" elsewhere. Plain Ctrl+C arrives as a copy event.
                (command_shift, Key::C, Action::CopyPicture),
                // Not while typing: AltGr arrives as Ctrl+Alt.
                (command | Modifiers::ALT, Key::E, Action::ExportAgain),
                // With Alt first, because matching ignores an extra Alt.
                (command | Modifiers::ALT, Key::Num7, Action::ReleaseMask),
                (command, Key::Num7, Action::ClipMask),
                (
                    command | Modifiers::ALT,
                    Key::Num8,
                    Action::ReleaseCompoundPath,
                ),
                (command, Key::Num8, Action::CompoundPath),
                (command | Modifiers::ALT, Key::G, Action::ToggleMask),
                (command | Modifiers::ALT, Key::Num2, Action::UnlockAll),
                (command | Modifiers::ALT, Key::Num3, Action::ShowAll),
                (command_shift, Key::H, Action::Hide),
                (command, Key::Num3, Action::Hide),
                (command_shift, Key::L, Action::Lock),
                (command, Key::Num2, Action::Lock),
                (command, Key::F, Action::PasteFront),
                (command, Key::L, Action::Filter("levels")),
                (command, Key::M, Action::Filter("curves")),
                (command, Key::U, Action::Filter("hue_saturation")),
                (command_shift, Key::CloseBracket, Action::Front),
                (command_shift, Key::OpenBracket, Action::Back),
                (command, Key::CloseBracket, Action::Forward),
                (command, Key::OpenBracket, Action::Backward),
                (none, Key::CloseBracket, Action::Front),
                (none, Key::OpenBracket, Action::Back),
                (command, Key::Plus, Action::ZoomIn),
                (command, Key::Equals, Action::ZoomIn),
                (command, Key::Minus, Action::ZoomOut),
                // Photoshop's. Before Fit, which ignores an extra Alt.
                (command | Modifiers::ALT, Key::Num0, Action::Zoom100),
                (command, Key::Num0, Action::FitAll),
                (command, Key::Num1, Action::Zoom100),
                (shift, Key::Num1, Action::FitAll),
                (shift, Key::Num2, Action::FitSelection),
                (shift, Key::Num0, Action::Zoom100),
                (command, Key::W, Action::CloseTab),
                // Before Next, which ignores an extra Shift. Both before the
                // plain Tab that hides the panels.
                // Control on a Mac too, where Cmd+Tab changes apps and never
                // gets here. `command` is for keys given to these by hand.
                (
                    Modifiers::CTRL | Modifiers::SHIFT,
                    Key::Tab,
                    Action::PreviousTab,
                ),
                (command_shift, Key::Tab, Action::PreviousTab),
                (Modifiers::CTRL, Key::Tab, Action::NextTab),
                (command, Key::Tab, Action::NextTab),
                (command, Key::Backslash, Action::TogglePanels),
                (command, Key::R, Action::ToggleRulers),
                (command, Key::Semicolon, Action::ToggleGuides),
                (command, Key::Quote, Action::ToggleGrid),
                (none, Key::Tab, Action::TogglePanels),
                // Before plain Delete, which would match with Alt held too.
                (Modifiers::ALT, Key::Delete, Action::FillSelection),
                (Modifiers::ALT, Key::Backspace, Action::FillSelection),
                (none, Key::Delete, Action::Clear),
                (none, Key::Backspace, Action::Clear),
            ] {
                // Tab goes from control to control once it is on one.
                if super::focus::tabbing(ctx) && k == Key::Tab && modifiers == none {
                    continue;
                }
                // Plain bracket keys must not swallow the Ctrl versions.
                let plain = modifiers == none;
                let held = ctx.input(|i| i.modifiers);
                if plain && (held.command || held.alt) {
                    continue;
                }
                if key(modifiers, k) {
                    // The panels' Tab is not also egui's, which would put
                    // the keyboard on a control.
                    if k == Key::Tab && modifiers == none {
                        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
                    }
                    actions.push(action);
                }
            }
            self.clipboard_events(ctx, &mut actions);
            if paste_in_place_key(ctx) {
                actions.push(Action::PasteInPlace);
            }
            // Figma's and Canva's keys for a layer's style.
            let styles = command | Modifiers::ALT;
            if key(styles, Key::C) {
                actions.push(Action::CopyStyle);
            }
            if key(styles, Key::V) {
                actions.push(Action::PasteStyle);
            }
            // Figma's keys to align.
            for (k, how) in [
                (Key::A, Align::Left),
                (Key::H, Align::HCenter),
                (Key::D, Align::Right),
                (Key::W, Align::Top),
                (Key::V, Align::VCenter),
                (Key::S, Align::Bottom),
            ] {
                // Not with Ctrl, which is also how AltGr arrives.
                if !ctx.input(|i| i.modifiers.command) && key(Modifiers::ALT, k) {
                    actions.push(Action::Align(how));
                }
            }
            // Photoshop's Free Transform: here the handles are always there.
            if key(command, Key::T) {
                self.editor.tool = Tool::Move;
                if !self.editor.selection.is_empty() {
                    let how = tr("Drag a handle to resize, or just outside a corner to rotate.");
                    self.editor.say(how);
                }
            }
            // Before the other uses of Enter and Esc.
            ends_distort(ctx, &mut self.editor.distorting);
            self.single_keys(ctx);
            if !walking {
                self.group_keys(ctx);
                self.arrows(ctx);
            }
        }
        for action in actions {
            self.run(ctx, action);
        }
    }

    /// Enter goes into the selected group, Shift+Enter back out.
    pub(super) fn group_keys(&mut self, ctx: &egui::Context) {
        if self.editor.tool != Tool::Move {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Enter)) {
            self.editor.leave_group();
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            self.editor.enter_group(None);
        }
    }

    pub(super) fn scope_key(&mut self, ctx: &egui::Context) {
        let events: Vec<(bool, bool, bool)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    Event::Key {
                        key: Key::Q,
                        pressed,
                        repeat,
                        modifiers,
                        ..
                    } => Some((*pressed, *repeat, modifiers.command || modifiers.alt)),
                    _ => None,
                })
                .collect()
        });
        for (pressed, repeat, modified) in events {
            if pressed && !repeat && !modified {
                self.q_down_since = Some(Instant::now());
                self.toggle_scope();
            } else if !pressed
                && let Some(since) = self.q_down_since.take()
                && since.elapsed().as_millis() > SPRING_AFTER_MS
            {
                self.toggle_scope();
            }
        }
    }

    pub(super) fn clipboard_events(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let (events, shift) = ctx.input(|i| (i.events.clone(), i.modifiers.shift));
        for event in events {
            match event {
                Event::Copy => actions.push(Action::Copy),
                Event::Cut => actions.push(Action::Cut),
                Event::Paste(text) if text == CLIPBOARD_MARKER => actions.push(if shift {
                    Action::PasteInPlace
                } else {
                    Action::Paste
                }),
                Event::Paste(text) if is_svg(&text) => self.paste_svg(ctx, text),
                Event::Paste(text) if !text.trim().is_empty() => self.paste_text(&text),
                Event::PasteImage(image) => self.paste_picture(&image),
                _ => {}
            }
        }
    }

    /// A picture copied from elsewhere, such as a screenshot or an image on a
    /// web page.
    fn paste_picture(&mut self, image: &egui::ColorImage) {
        let [width, height] = image.resolution().map(|v| v as u32);
        let png = tiny_skia::IntSize::from_wh(width, height)
            .and_then(|size| {
                let pixels = image.pixels().iter().flat_map(|p| p.to_array()).collect();
                tiny_skia::Pixmap::from_vec(pixels, size)
            })
            .and_then(|pixmap| pixmap.encode_png().ok())
            .ok_or_else(|| tr("the copied picture could not be read").to_string());
        self.place_image(tr("Pasted picture"), png, None);
    }

    /// Text copied from elsewhere becomes a text layer.
    pub(super) fn paste_text(&mut self, text: &str) {
        if let Some(done) = self.editor.paste_cells(text) {
            if let Err(error) = done {
                self.editor.say(error);
            }
            return;
        }
        let Some(format) = self.editor.doc.format(self.editor.active) else {
            return;
        };
        let unit = format.unit();
        let rect = format.in_middle(800.0 * unit, 80.0 * unit);
        let props = tandem_core::Props {
            text: text.trim_end().to_string(),
            font_size: 64.0 * unit,
            fill: self.editor.ink_for(rect),
            ..Default::default()
        };
        self.editor.add_layer(LayerKind::Text, rect, props);
    }

    /// Turns an on or off style of the selected text the other way.
    pub(super) fn toggle_style(&mut self, style: fn(bool) -> Value) {
        let format = self.editor.active;
        let Some(props) = self
            .editor
            .selection
            .first()
            .and_then(|id| self.editor.doc.layer(*id))
            .map(|l| l.props(format))
        else {
            return;
        };
        let props = self.editor.shown_style(props);
        let on = props.get(style(false).prop()) == style(true);
        self.editor.set_selected(style(!on));
        self.editor.commit();
    }

    fn text_is_selected(&self) -> bool {
        self.editor.selection.iter().any(|id| {
            let layer = self.editor.doc.layer(*id);
            layer.is_some_and(|l| l.kind == LayerKind::Text)
        })
    }

    pub(super) fn single_keys(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.modifiers.command || i.modifiers.alt) {
            return;
        }
        let pressed = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        // Matched on the key press itself: a quick Shift+letter can be let go
        // again before the frame that reads it.
        let shifted = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, k));
        let shift = ctx.input(|i| i.modifiers.shift);
        if pressed(Key::Y) {
            self.editor.tool = Tool::MagicWand;
        }
        // Figma's Flip. Before H and V, which ignore an extra Shift.
        for (k, horizontal) in [(Key::H, true), (Key::V, false)] {
            if !self.editor.selection.is_empty() && shifted(k) {
                self.editor.flip(horizontal);
            }
        }
        // Before G, which ignores an extra Shift.
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::G)) {
            self.editor.tool = Tool::PaintBucket;
        }
        // Before S, which ignores an extra Shift.
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::S)) {
            self.editor.tool = Tool::Scale;
        }
        // Before R, which ignores an extra Shift.
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::R)) {
            self.editor.tool = Tool::Rotate;
        }
        // Before P, which ignores an extra Shift.
        if shifted(Key::P) {
            self.editor.tool = Tool::Pencil;
        }
        if pressed(Key::P) {
            self.editor.tool = Tool::Pen;
        }
        // Before B, which ignores an extra Shift.
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::B)) {
            self.editor.tool = Tool::BlobBrush;
        }
        // Before C, which ignores an extra Shift.
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::C)) {
            self.editor.tool = Tool::Comment;
        }
        // Before I, which ignores an extra Shift.
        if shifted(Key::I) {
            self.editor.tool = Tool::Measure;
        }
        // Before K, which ignores an extra Shift.
        if shifted(Key::K) {
            self.editor.tool = Tool::Scissors;
        }
        // Before W, which ignores an extra Shift.
        if shifted(Key::W) {
            self.editor.tool = Tool::Width;
        }
        if shifted(Key::Backtick) {
            self.editor.tool = Tool::Curvature;
        }
        if shifted(Key::M) {
            self.editor.tool = Tool::ShapeBuilder;
        }
        // Figma's key, before A, which ignores an extra Shift.
        if shifted(Key::A)
            && let Err(error) = self.editor.add_auto_layout()
        {
            self.editor.say(error);
        }
        // Illustrator's Artboard tool, before O, which ignores an extra Shift.
        // Matched on the key press itself, so a quick tap of Shift still counts.
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::O)) {
            self.editor.tool = Tool::Format;
        }
        for (k, tool) in [
            (Key::V, Tool::Move),
            (Key::C, Tool::Crop),
            (Key::W, Tool::Area),
            (Key::B, Tool::Brush),
            (Key::E, Tool::Eraser),
            (Key::S, Tool::Clone),
            (Key::J, Tool::Heal),
            (Key::A, Tool::Node),
            (Key::L, Tool::Line),
            (Key::K, Tool::Knife),
            (Key::I, Tool::Eyedropper),
            (Key::G, Tool::Gradient),
            (Key::F, Tool::Format),
            (Key::T, Tool::Text),
            (Key::R, Tool::Rect),
            (Key::M, Tool::Rect),
            // Photoshop's shape tools.
            (Key::U, Tool::Rect),
            (Key::O, Tool::Ellipse),
            (Key::H, Tool::Hand),
            (Key::Z, Tool::Zoom),
        ] {
            if pressed(k) {
                self.editor.tool = tool;
            }
        }
        if !shift && pressed(Key::D) {
            self.editor.default_colors();
        }
        // X in Photoshop, Shift+X in Illustrator.
        if pressed(Key::X) {
            self.editor.swap_fill_and_line();
        }
        if pressed(Key::N) {
            self.next_format(if shift { -1 } else { 1 });
        }
        if pressed(Key::Escape) {
            if self.editor.area.is_some() {
                self.editor.deselect_area();
                // First the selection inside the picture, then the rest.
            } else if self.editor.tool == Tool::Move {
                self.editor.selection.clear();
            } else {
                self.editor.tool = Tool::Move;
            }
        }
        // Enter is done cropping.
        let enter = design_enter(ctx);
        if enter && self.editor.tool == Tool::Crop {
            self.editor.tool = Tool::Move;
        } else if enter
            && !shift
            && let [id] = self.editor.selection[..]
            && self
                .editor
                .doc
                .layer(id)
                .is_some_and(|l| l.kind == LayerKind::Text)
            // Last, as this uses the key up: on a group it goes inside.
            && pressed(Key::Enter)
        {
            self.canvas.edit_text(&mut self.editor, id);
        }
        // With a brush in hand the numbers are its opacity, as in Photoshop.
        let brushing = matches!(
            self.editor.tool,
            Tool::Brush | Tool::Eraser | Tool::Clone | Tool::Heal
        );
        if !shift && (brushing || !self.editor.selection.is_empty()) {
            // In the order they were typed, as two in a row make one figure.
            let (digits, now) = ctx.input(|i| {
                let typed = i.events.iter().filter_map(|event| match event {
                    Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if modifiers.is_none() => digit(*key).map(|d| (*key, d)),
                    _ => None,
                });
                (typed.collect::<Vec<_>>(), i.time)
            });
            for (key, digit) in digits {
                pressed(key);
                let opacity = self.typed_percent.take(digit, now);
                if brushing {
                    self.editor.brush.opacity = opacity;
                } else {
                    self.editor.set_opacity(opacity);
                }
            }
        }
    }

    pub(super) fn arrows(&mut self, ctx: &egui::Context) {
        if self.editor.selection.is_empty() {
            return;
        }
        for (k, dx, dy) in [
            (Key::ArrowLeft, -1.0, 0.0),
            (Key::ArrowRight, 1.0, 0.0),
            (Key::ArrowUp, 0.0, -1.0),
            (Key::ArrowDown, 0.0, 1.0),
        ] {
            let step = if ctx.input(|i| i.modifiers.shift) {
                10.0
            } else {
                1.0
            };
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k)) {
                self.editor.nudge(dx * step, dy * step);
            }
        }
    }
}

/// Escape closes an open menu, and only that: the selection and tool stay.
fn closes_a_menu(ctx: &egui::Context) -> bool {
    egui::Popup::is_any_open(ctx) && ctx.input(|i| i.key_pressed(Key::Escape))
}

/// Makes a plain press on the number row count as its number. Unshifted,
/// French keyboards type punctuation there, and two of those characters have
/// shortcuts of their own, which only count with Ctrl.
pub(super) fn number_row(events: &mut [Event]) {
    for event in events {
        if let Event::Key {
            key,
            physical_key: Some(place),
            modifiers,
            ..
        } = event
            && !modifiers.command
            && !modifiers.alt
            && matches!(*key, Key::Quote | Key::Minus)
            && is_digit(*place)
        {
            *key = *place;
        }
    }
}

fn is_digit(key: Key) -> bool {
    matches!(
        key,
        Key::Num0
            | Key::Num1
            | Key::Num2
            | Key::Num3
            | Key::Num4
            | Key::Num5
            | Key::Num6
            | Key::Num7
            | Key::Num8
            | Key::Num9
    )
}

/// The name a key goes by while Shift is held, where egui has a separate one
/// for the character it then types, on US and Brazilian keyboards alike.
fn shifted(key: Key) -> Option<Key> {
    match key {
        Key::OpenBracket => Some(Key::OpenCurlyBracket),
        Key::CloseBracket => Some(Key::CloseCurlyBracket),
        Key::Num1 => Some(Key::Exclamationmark),
        Key::Slash => Some(Key::Questionmark),
        _ => None,
    }
}

/// Uses up a shortcut's key press, under either of the key's names.
fn takes(input: &mut egui::InputState, modifiers: Modifiers, key: Key) -> bool {
    input.consume_key(modifiers, key)
        || modifiers.shift && shifted(key).is_some_and(|k| input.consume_key(modifiers, k))
}

/// Whether copied text is an SVG drawing, as design tools put it there.
fn is_svg(text: &str) -> bool {
    let text = text.trim_start();
    let starts = text.starts_with("<svg") || text.starts_with("<?xml") || text.starts_with("<!--");
    starts && text.contains("<svg") && text.trim_end().ends_with("</svg>")
}

/// Takes an Enter that is meant for the design. With the keyboard on a button
/// or a menu, Enter is left there, which is what presses it.
fn design_enter(ctx: &egui::Context) -> bool {
    !super::focus::walking(ctx) && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
}

/// Distort corners is a mode of its own: Enter or Esc leaves it and does
/// nothing else.
fn ends_distort(ctx: &egui::Context, distorting: &mut Option<LayerId>) {
    if distorting.is_some()
        && ctx.input_mut(|i| {
            takes(i, Modifiers::NONE, Key::Enter) || takes(i, Modifiers::NONE, Key::Escape)
        })
    {
        *distorting = None;
    }
}

/// The window reports a paste only for Ctrl+V on its own, so Paste in place
/// has to be read from the keys.
fn paste_in_place_key(ctx: &egui::Context) -> bool {
    let held = Modifiers::COMMAND | Modifiers::SHIFT;
    ctx.input_mut(|i| takes(i, held, Key::V))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_and_escape_leave_distort_corners_and_are_used_up() {
        let ctx = egui::Context::default();
        for key in [Key::Enter, Key::Escape] {
            for distorting in [Some(7), None] {
                let input = egui::RawInput {
                    events: vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                    ..Default::default()
                };
                let mut state = distorting;
                let mut left = false;
                let mut output = ctx.run_ui(input, |ui| {
                    ends_distort(ui.ctx(), &mut state);
                    left = ui.input(|i| i.key_pressed(key));
                });
                output.textures_delta.clear();
                assert_eq!(state, None);
                // With no handles up the key is left for its other uses.
                assert_eq!(left, distorting.is_none(), "{key:?}");
            }
        }
    }

    #[test]
    fn enter_presses_the_button_that_has_the_keyboard() {
        let ctx = egui::Context::default();
        let enter = Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        // A frame with one button, where the design reads its keys first.
        let frame = |events: Vec<Event>, focus: bool| {
            let mut seen = (false, false);
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                seen.0 = design_enter(ui.ctx());
                let button = ui.button("Add");
                if focus {
                    button.request_focus();
                }
                seen.1 = button.clicked();
            });
            output.textures_delta.clear();
            seen
        };
        assert_eq!(frame(vec![enter.clone()], false), (true, false));
        frame(Vec::new(), true);
        assert_eq!(frame(vec![enter], false), (false, true));
    }

    #[test]
    fn ctrl_shift_v_asks_for_paste_in_place() {
        let ctx = egui::Context::default();
        for (held, wanted) in [
            (Modifiers::COMMAND | Modifiers::SHIFT, true),
            (Modifiers::COMMAND, false),
        ] {
            let input = egui::RawInput {
                events: vec![Event::Key {
                    key: Key::V,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: held,
                }],
                ..Default::default()
            };
            let mut got = false;
            let mut output = ctx.run_ui(input, |ui| got = paste_in_place_key(ui.ctx()));
            output.textures_delta.clear();
            assert_eq!(got, wanted);
        }
    }

    #[test]
    fn two_number_keys_in_a_row_make_an_exact_figure() {
        let mut typed = TypedPercent::default();
        assert_eq!(typed.take(4, 0.0), 0.4);
        assert_eq!(typed.take(5, 0.3), 0.45);
        // The next one starts over, and so does one that comes late.
        assert_eq!(typed.take(0, 0.5), 1.0);
        assert_eq!(typed.take(7, 5.0), 0.7);
        assert_eq!(typed.take(0, 5.2), 0.7);
    }

    #[test]
    fn shifted_keys_are_known_by_the_character_they_type() {
        let ctx = egui::Context::default();
        let takes_press = |pressed: Key, held: Modifiers, wanted: Key| {
            let input = egui::RawInput {
                events: vec![Event::Key {
                    key: pressed,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: held,
                }],
                ..Default::default()
            };
            let mut taken = false;
            let mut output = ctx.run_ui(input, |ui| {
                taken = ui.ctx().input_mut(|i| takes(i, held, wanted));
            });
            output.textures_delta.clear();
            taken
        };
        let both = Modifiers::COMMAND | Modifiers::SHIFT;
        // Send to back, bring to front and fit all.
        assert!(takes_press(Key::OpenCurlyBracket, both, Key::OpenBracket));
        assert!(takes_press(Key::CloseCurlyBracket, both, Key::CloseBracket));
        assert!(takes_press(
            Key::Exclamationmark,
            Modifiers::SHIFT,
            Key::Num1
        ));
        // Without Shift the character is another key altogether.
        assert!(!takes_press(
            Key::Exclamationmark,
            Modifiers::NONE,
            Key::Num1
        ));
    }

    #[test]
    fn the_french_number_row_types_numbers_without_ctrl() {
        let press = |key, place, modifiers| Event::Key {
            key,
            physical_key: Some(place),
            pressed: true,
            repeat: false,
            modifiers,
        };
        let mut events = vec![
            // The 4 and 6 keys, then the same 4 key with Ctrl for the grid.
            press(Key::Quote, Key::Num4, Modifiers::NONE),
            press(Key::Minus, Key::Num6, Modifiers::NONE),
            press(Key::Quote, Key::Num4, Modifiers::COMMAND),
            // The quote key of other keyboards.
            press(Key::Quote, Key::Backtick, Modifiers::NONE),
        ];
        number_row(&mut events);
        let keys: Vec<Key> = events
            .iter()
            .filter_map(|e| match e {
                Event::Key { key, .. } => Some(*key),
                _ => None,
            })
            .collect();
        assert_eq!(keys, [Key::Num4, Key::Num6, Key::Quote, Key::Quote]);
    }

    #[test]
    fn escape_is_left_to_an_open_menu() {
        let ctx = egui::Context::default();
        let menu = egui::Id::unique("menu");
        let frame = |events: Vec<Event>, open: bool| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut seen = false;
            let mut output = ctx.run_ui(input, |ui| {
                // As in the app, shortcuts are read before the menus are drawn.
                seen = closes_a_menu(ui.ctx());
                let button = ui.button("File");
                egui::Popup::menu(&button)
                    .id(menu)
                    .open_memory(open.then_some(egui::SetOpenCommand::Bool(true)))
                    .show(|ui| ui.label("New"));
            });
            output.textures_delta.clear();
            seen
        };
        let escape = || {
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]
        };
        assert!(!frame(escape(), false));
        frame(Vec::new(), true);
        frame(Vec::new(), false);
        assert!(frame(escape(), false));
    }
}
