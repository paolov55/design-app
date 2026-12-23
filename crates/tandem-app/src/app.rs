//! The window: layout, keyboard, files and dialogs.

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui::{self, Event, Key, Modifiers};
use tandem_core::{Command, Document, FormatId, LayerKind, Scope, TextEngine, Value, io};

use crate::canvas::Canvas;
use crate::editor::{Editor, Tool};
use crate::icons::Icons;
use crate::panels::{self, Action, PanelState};
use crate::{sample, theme};

/// Put on the system clipboard so that paste events arrive for copied layers.
const CLIPBOARD_MARKER: &str = "tandem:layers";
const IMAGE_TYPES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
/// Q held longer than this switches the scope only while held.
const SPRING_AFTER_MS: u128 = 300;

/// Something that would lose unsaved work.
#[derive(Clone, PartialEq)]
enum Leaving {
    New,
    Open,
    OpenPath(PathBuf),
    Sample,
    Quit,
}

struct CustomFormat {
    name: String,
    width: u32,
    height: u32,
}

pub struct TandemApp {
    editor: Editor,
    canvas: Canvas,
    icons: Icons,
    panels: PanelState,
    show_panels: bool,
    leaving: Option<Leaving>,
    quitting: bool,
    custom_format: Option<CustomFormat>,
    shortcuts_open: bool,
    q_down_since: Option<Instant>,
    title: String,
}

impl TandemApp {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>, show_sample: bool) -> Self {
        theme::apply(&cc.egui_ctx);
        let doc = if show_sample {
            sample::document()
        } else {
            Document::new_social()
        };
        let mut editor = Editor::new(doc, TextEngine::new());
        if let Some(path) = open
            && let Err(error) = editor.open(&path)
        {
            editor.say(error);
        }
        TandemApp {
            editor,
            canvas: Canvas::default(),
            icons: Icons::default(),
            panels: PanelState::default(),
            show_panels: true,
            leaving: None,
            quitting: false,
            custom_format: None,
            shortcuts_open: false,
            q_down_since: None,
            title: String::new(),
        }
    }

    // ----- files ---------------------------------------------------------

    fn file_dialog(&self) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new().add_filter("Tandem design", &[io::EXTENSION]);
        match self.editor.path.as_ref().and_then(|p| p.parent()) {
            Some(folder) => dialog.set_directory(folder),
            None => dialog,
        }
    }

    /// Returns false when the user cancels or saving fails.
    fn save(&mut self, choose: bool) -> bool {
        let path = match &self.editor.path {
            Some(path) if !choose => Some(path.clone()),
            _ => self
                .file_dialog()
                .set_file_name(format!("{}.{}", self.editor.stem(), io::EXTENSION))
                .save_file(),
        };
        let Some(path) = path else {
            return false;
        };
        match self.editor.save_to(&path) {
            Ok(()) => {
                self.editor.say("Saved.");
                true
            }
            Err(error) => {
                self.editor.say(format!("Could not save: {error}"));
                false
            }
        }
    }

    fn open_path(&mut self, path: &Path) {
        match self.editor.open(path) {
            Ok(()) => self.canvas.reset(),
            Err(error) => self.editor.say(format!("Could not open: {error}")),
        }
    }

    fn leave(&mut self, ctx: &egui::Context, leaving: Leaving) {
        match leaving {
            Leaving::New => {
                self.editor.replace_document(Document::new_social(), None);
                self.canvas.reset();
            }
            Leaving::Sample => {
                self.editor.replace_document(sample::document(), None);
                self.canvas.reset();
            }
            Leaving::Open => {
                if let Some(path) = self.file_dialog().pick_file() {
                    self.open_path(&path);
                }
            }
            Leaving::OpenPath(path) => self.open_path(&path),
            Leaving::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Asks first if there is unsaved work.
    fn request_leave(&mut self, ctx: &egui::Context, leaving: Leaving) {
        self.canvas.finish_text_editing(&mut self.editor);
        if self.editor.dirty {
            self.leaving = Some(leaving);
        } else {
            self.leave(ctx, leaving);
        }
    }

    fn pick_image(&self) -> Option<(String, Result<Vec<u8>, String>)> {
        let path = rfd::FileDialog::new()
            .add_filter("Images", &IMAGE_TYPES)
            .pick_file()?;
        let name = file_name(&path);
        Some((name, std::fs::read(&path).map_err(|e| e.to_string())))
    }

    fn place_image(&mut self, name: &str, data: Result<Vec<u8>, String>, at: Option<(f32, f32)>) {
        let result = data.and_then(|data| self.editor.add_image(name, data, at));
        if let Err(error) = result {
            self.editor.say(format!("Could not place {name}: {error}"));
        }
        self.editor.tool = Tool::Move;
    }

    fn replace_image(&mut self) {
        let Some((name, data)) = self.pick_image() else {
            return;
        };
        match data.and_then(|d| tandem_core::Asset::decode(&name, d)) {
            Ok(asset) => {
                self.editor.commit();
                let asset = self.editor.change(|doc, _| doc.add_asset(asset));
                self.editor.set_selected(Value::Asset(Some(asset)));
                self.editor.commit();
            }
            Err(error) => self.editor.say(error),
        }
    }

    fn export(&mut self, only: Option<FormatId>) {
        let Some(folder) = rfd::FileDialog::new()
            .set_title("Choose a folder for the PNG files")
            .pick_folder()
        else {
            return;
        };
        let mut doc = self.editor.doc.clone();
        if let Some(only) = only {
            doc.formats.retain(|f| f.id == only);
        }
        let stem = self.editor.stem();
        match io::export_png(&doc, &mut self.editor.text, &folder, &stem, 1.0) {
            Ok(files) => self.editor.say(format!(
                "Exported {} PNG file{} to {}",
                files.len(),
                if files.len() == 1 { "" } else { "s" },
                folder.display()
            )),
            Err(error) => self.editor.say(format!("Export failed: {error}")),
        }
    }

    fn dropped_files(&mut self, ctx: &egui::Context) {
        let (files, pointer) = ctx.input(|i| (i.raw.dropped_files.clone(), i.pointer.latest_pos()));
        for file in files {
            let path = file.path().to_path_buf();
            let extension = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if extension == io::EXTENSION {
                self.request_leave(ctx, Leaving::OpenPath(path));
            } else if IMAGE_TYPES.contains(&extension.as_str()) {
                let at = pointer.and_then(|p| self.canvas.drop_target(&self.editor.doc, p));
                if let Some((format, ..)) = at {
                    self.editor.active = format;
                }
                self.place_image(&file_name(&path), file.bytes(), at.map(|a| (a.1, a.2)));
            } else {
                self.editor
                    .say("Drop a .tandem design or a PNG, JPEG, WebP, GIF or BMP image.");
            }
        }
    }

    // ----- actions -------------------------------------------------------

    fn run(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::New => self.request_leave(ctx, Leaving::New),
            Action::Open => self.request_leave(ctx, Leaving::Open),
            Action::OpenSample => self.request_leave(ctx, Leaving::Sample),
            Action::Quit => self.request_leave(ctx, Leaving::Quit),
            Action::Save => {
                self.save(false);
            }
            Action::SaveAs => {
                self.save(true);
            }
            Action::PlaceImage => {
                if let Some((name, data)) = self.pick_image() {
                    self.place_image(&name, data, None);
                }
            }
            Action::ReplaceImage => self.replace_image(),
            Action::ExportAll => self.export(None),
            Action::ExportFormat(id) => self.export(Some(id)),
            Action::Undo => self.editor.undo(),
            Action::Redo => self.editor.redo(),
            Action::Copy => {
                if self.editor.copy() {
                    ctx.copy_text(CLIPBOARD_MARKER.into());
                }
            }
            Action::Cut => {
                if self.editor.copy() {
                    ctx.copy_text(CLIPBOARD_MARKER.into());
                    self.editor.delete_selected();
                }
            }
            Action::Paste => self.editor.paste(false),
            Action::PasteInPlace => self.editor.paste(true),
            Action::Duplicate => self.editor.duplicate(),
            Action::Delete => self.editor.delete_selected(),
            Action::SelectAll => self.editor.select_all(),
            Action::Deselect => self.editor.selection.clear(),
            Action::Forward => self.editor.reorder(true, false),
            Action::Backward => self.editor.reorder(false, false),
            Action::Front => self.editor.reorder(true, true),
            Action::Back => self.editor.reorder(false, true),
            Action::Hide => self.editor.toggle_hidden(),
            Action::Lock => self.editor.toggle_locked(),
            Action::ResetToShared => self.editor.reset_selected(),
            Action::ApplyToAll => self.editor.apply_selected_to_all(),
            Action::ToggleScope => self.toggle_scope(),
            Action::ZoomIn => self.canvas.zoom_about(1.25, None),
            Action::ZoomOut => self.canvas.zoom_about(0.8, None),
            Action::Zoom100 => self.canvas.zoom_to = Some(1.0 / ctx.pixels_per_point()),
            Action::FitAll => self.canvas.fit_requested = true,
            Action::FitSelection => self.canvas.fit_selection_requested = true,
            Action::ToggleSafeZones => {
                self.canvas.show_safe_zones = !self.canvas.show_safe_zones;
            }
            Action::ToggleSnapping => self.canvas.snapping = !self.canvas.snapping,
            Action::TogglePanels => self.show_panels = !self.show_panels,
            Action::Shortcuts => self.shortcuts_open = true,
            Action::CustomFormat => {
                self.custom_format = Some(CustomFormat {
                    name: "Custom".into(),
                    width: 1080,
                    height: 1080,
                });
            }
        }
    }

    fn toggle_scope(&mut self) {
        self.editor.commit();
        self.editor.scope = match self.editor.scope {
            Scope::All => Scope::Format,
            Scope::Format => Scope::All,
        };
        self.editor.status = None;
    }

    fn next_format(&mut self, step: isize) {
        let formats = &self.editor.doc.formats;
        let at = formats
            .iter()
            .position(|f| f.id == self.editor.active)
            .unwrap_or(0);
        let next = (at as isize + step).rem_euclid(formats.len() as isize) as usize;
        self.editor.active = formats[next].id;
    }

    // ----- keyboard ------------------------------------------------------

    fn keyboard(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input() || self.canvas.is_editing_text();
        let dialog = self.leaving.is_some() || self.custom_format.is_some() || self.shortcuts_open;
        self.canvas.space_held = !typing && !dialog && ctx.input(|i| i.key_down(Key::Space));
        if dialog {
            return;
        }
        let mut actions = Vec::new();
        let command = Modifiers::COMMAND;
        let shift = Modifiers::SHIFT;
        let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let none = Modifiers::NONE;
        let key = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));

        // Commands that also work while a field has the keyboard. Those with
        // more modifiers come first, because matching ignores extra Shift.
        for (modifiers, k, action) in [
            (command_shift, Key::S, Action::SaveAs),
            (command, Key::S, Action::Save),
            (command, Key::N, Action::New),
            (command, Key::O, Action::Open),
            (command_shift, Key::E, Action::ExportAll),
            (command_shift, Key::K, Action::PlaceImage),
        ] {
            if key(modifiers, k) {
                actions.push(action);
            }
        }

        if !typing {
            self.scope_key(ctx);
            for (modifiers, k, action) in [
                (command_shift, Key::Z, Action::Redo),
                (command, Key::Z, Action::Undo),
                (command, Key::Y, Action::Redo),
                (command_shift, Key::A, Action::Deselect),
                (command, Key::A, Action::SelectAll),
                (command, Key::D, Action::Duplicate),
                (command, Key::J, Action::Duplicate),
                (command_shift, Key::H, Action::Hide),
                (command, Key::Num3, Action::Hide),
                (command_shift, Key::L, Action::Lock),
                (command, Key::Num2, Action::Lock),
                (command_shift, Key::CloseBracket, Action::Front),
                (command_shift, Key::OpenBracket, Action::Back),
                (command, Key::CloseBracket, Action::Forward),
                (command, Key::OpenBracket, Action::Backward),
                (none, Key::CloseBracket, Action::Front),
                (none, Key::OpenBracket, Action::Back),
                (command, Key::Plus, Action::ZoomIn),
                (command, Key::Equals, Action::ZoomIn),
                (command, Key::Minus, Action::ZoomOut),
                (command, Key::Num0, Action::FitAll),
                (command, Key::Num1, Action::Zoom100),
                (shift, Key::Num1, Action::FitAll),
                (shift, Key::Num2, Action::FitSelection),
                (shift, Key::Num0, Action::Zoom100),
                (command, Key::Backslash, Action::TogglePanels),
                (none, Key::Tab, Action::TogglePanels),
                (none, Key::Delete, Action::Delete),
                (none, Key::Backspace, Action::Delete),
            ] {
                // Plain bracket keys must not swallow the Ctrl versions.
                let plain = modifiers == none;
                let held = ctx.input(|i| i.modifiers);
                if plain && (held.command || held.alt) {
                    continue;
                }
                if key(modifiers, k) {
                    actions.push(action);
                }
            }
            self.clipboard_events(ctx, &mut actions);
            if key(command, Key::B) {
                self.toggle_style(true);
            }
            if key(command, Key::I) {
                self.toggle_style(false);
            }
            self.single_keys(ctx);
            self.arrows(ctx);
        }
        for action in actions {
            self.run(ctx, action);
        }
    }

    fn scope_key(&mut self, ctx: &egui::Context) {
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

    fn clipboard_events(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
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
                Event::Paste(text) if !text.trim().is_empty() => self.paste_text(&text),
                _ => {}
            }
        }
    }

    /// Text copied from elsewhere becomes a text layer.
    fn paste_text(&mut self, text: &str) {
        let Some(size) = self.editor.doc.format(self.editor.active).map(|f| f.size()) else {
            return;
        };
        let unit = tandem_core::adapt::unit(size);
        let (w, h) = (800.0 * unit, 80.0 * unit);
        let rect = tandem_core::Rect::new((size.0 - w) / 2.0, (size.1 - h) / 2.0, w, h);
        let props = tandem_core::Props {
            text: text.trim_end().to_string(),
            font_size: 64.0 * unit,
            fill: [20, 20, 20, 255],
            ..Default::default()
        };
        self.editor.add_layer(LayerKind::Text, rect, props);
    }

    fn toggle_style(&mut self, bold: bool) {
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
        self.editor.set_selected(if bold {
            Value::Bold(!props.bold)
        } else {
            Value::Italic(!props.italic)
        });
        self.editor.commit();
    }

    fn single_keys(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.modifiers.command || i.modifiers.alt) {
            return;
        }
        let pressed = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        for (k, tool) in [
            (Key::V, Tool::Move),
            (Key::F, Tool::Format),
            (Key::T, Tool::Text),
            (Key::R, Tool::Rect),
            (Key::M, Tool::Rect),
            (Key::O, Tool::Ellipse),
            (Key::H, Tool::Hand),
            (Key::Z, Tool::Zoom),
        ] {
            if pressed(k) {
                self.editor.tool = tool;
            }
        }
        let shift = ctx.input(|i| i.modifiers.shift);
        if pressed(Key::N) {
            self.next_format(if shift { -1 } else { 1 });
        }
        if pressed(Key::Escape) {
            if self.editor.tool == Tool::Move {
                self.editor.selection.clear();
            } else {
                self.editor.tool = Tool::Move;
            }
        }
        if pressed(Key::Enter)
            && let [id] = self.editor.selection[..]
            && self
                .editor
                .doc
                .layer(id)
                .is_some_and(|l| l.kind == LayerKind::Text)
        {
            self.canvas.edit_text(&mut self.editor, id);
        }
        if !shift && !self.editor.selection.is_empty() {
            for (k, opacity) in [
                (Key::Num1, 0.1),
                (Key::Num2, 0.2),
                (Key::Num3, 0.3),
                (Key::Num4, 0.4),
                (Key::Num5, 0.5),
                (Key::Num6, 0.6),
                (Key::Num7, 0.7),
                (Key::Num8, 0.8),
                (Key::Num9, 0.9),
                (Key::Num0, 1.0),
            ] {
                if pressed(k) {
                    self.editor.set_opacity(opacity);
                }
            }
        }
    }

    fn arrows(&mut self, ctx: &egui::Context) {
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

    // ----- dialogs -------------------------------------------------------

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(leaving) = self.leaving.clone() {
            let mut choice = None;
            let modal = egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
                ui.set_width(300.0);
                ui.label(
                    egui::RichText::new(format!("Save changes to {}?", self.editor.title()))
                        .font(theme::semibold(14.0)),
                );
                ui.label("Unsaved changes will be lost if you don't save them.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        choice = Some(Some(true));
                    }
                    if ui.button("Don't save").clicked() {
                        choice = Some(Some(false));
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(None);
                    }
                });
            });
            if choice.is_none() && modal.should_close() {
                choice = Some(None);
            }
            match choice {
                Some(Some(true)) => {
                    self.leaving = None;
                    if self.save(false) {
                        self.leave(ctx, leaving);
                    }
                }
                Some(Some(false)) => {
                    self.leaving = None;
                    self.leave(ctx, leaving);
                }
                Some(None) => self.leaving = None,
                None => {}
            }
        }

        if let Some(custom) = &mut self.custom_format {
            let mut choice = None;
            let modal = egui::Modal::new(egui::Id::unique("custom-format")).show(ctx, |ui| {
                ui.set_width(260.0);
                ui.label(egui::RichText::new("New format").font(theme::semibold(14.0)));
                ui.text_edit_singleline(&mut custom.name);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut custom.width)
                            .range(16..=8192)
                            .prefix("W  "),
                    );
                    ui.add(
                        egui::DragValue::new(&mut custom.height)
                            .range(16..=8192)
                            .prefix("H  "),
                    );
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Add").clicked() {
                        choice = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(false);
                    }
                });
            });
            if choice.is_none() && modal.should_close() {
                choice = Some(false);
            }
            if choice == Some(true) {
                let made = self.editor.run_step([Command::AddFormat {
                    name: custom.name.clone(),
                    width: custom.width,
                    height: custom.height,
                }]);
                if let Some(id) = made.first() {
                    self.editor.active = *id;
                    self.canvas.fit_requested = true;
                }
            }
            if choice.is_some() {
                self.custom_format = None;
            }
        }

        if self.shortcuts_open {
            let modal = egui::Modal::new(egui::Id::unique("shortcuts")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(egui::RichText::new("Keyboard shortcuts").font(theme::semibold(14.0)));
                ui.label("Ctrl means Cmd on macOS.");
                egui::Grid::new("keys").striped(true).show(ui, |ui| {
                    for (keys, what) in [
                        ("Q", "All formats / this format (hold to switch briefly)"),
                        ("V, F, T, R, O", "Move, Format, Text, Rectangle, Ellipse"),
                        ("H or Space, Z", "Pan, Zoom"),
                        ("Ctrl+Z, Ctrl+Shift+Z", "Undo, redo"),
                        ("Ctrl+C, X, V, D", "Copy, cut, paste, duplicate"),
                        ("Alt+drag", "Drag a copy"),
                        ("Arrows, Shift+arrows", "Move 1 px, 10 px"),
                        ("Ctrl+], Ctrl+[", "Forward, backward"),
                        ("1 to 9, 0", "Opacity 10% to 100%"),
                        ("N, Shift+N", "Next, previous format"),
                        ("Ctrl+0, Ctrl+1", "Fit all, actual size"),
                        ("Tab", "Show or hide panels"),
                        ("Ctrl+Shift+E", "Export all formats"),
                    ] {
                        ui.label(keys);
                        ui.label(what);
                        ui.end_row();
                    }
                });
                ui.button("Close").clicked()
            });
            if modal.inner || modal.should_close() {
                self.shortcuts_open = false;
            }
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".into())
}

impl eframe::App for TandemApp {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        self.editor.validate();

        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && self.editor.dirty {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.canvas.finish_text_editing(&mut self.editor);
            self.leaving = Some(Leaving::Quit);
        }
        self.dropped_files(&ctx);
        self.keyboard(&ctx);

        let mut actions = Vec::new();
        let bar = |fill| {
            egui::Frame::new()
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(10, 0))
        };
        let side = egui::Frame::new().fill(theme::PANEL).inner_margin(12);

        egui::Panel::top("menu")
            .exact_size(40.0)
            .frame(bar(theme::PANEL))
            .show(root, |ui| {
                panels::menu_bar(ui, &self.editor, &self.canvas, &mut actions);
            });
        egui::Panel::top("context")
            .exact_size(40.0)
            .frame(bar(theme::PANEL))
            .show(root, |ui| {
                panels::context_bar(ui, &mut self.editor, &mut self.icons, &mut actions);
            });
        egui::Panel::bottom("status")
            .exact_size(28.0)
            .frame(bar(theme::PANEL))
            .show(root, |ui| {
                panels::status_bar(ui, &self.editor, &mut self.canvas, &mut actions);
            });
        if self.show_panels {
            egui::Panel::left("tools")
                .exact_size(44.0)
                .resizable(false)
                .frame(egui::Frame::new().fill(theme::PANEL))
                .show(root, |ui| {
                    panels::tool_rail(ui, &mut self.editor, &mut self.icons, &mut actions);
                });
            let narrow = root.ctx().content_rect().width() < 1280.0;
            egui::Panel::left("layers")
                .default_size(if narrow { 200.0 } else { 248.0 })
                .size_range(180.0..=360.0)
                .resizable(true)
                .frame(side)
                .show(root, |ui| {
                    panels::left_panel(
                        ui,
                        &mut self.editor,
                        &mut self.canvas,
                        &mut self.icons,
                        &mut self.panels,
                        &mut actions,
                    );
                });
            egui::Panel::right("inspector")
                .default_size(if narrow { 260.0 } else { 280.0 })
                .size_range(240.0..=380.0)
                .resizable(true)
                .frame(side)
                .show(root, |ui| {
                    panels::inspector(
                        ui,
                        &mut self.editor,
                        &mut self.canvas,
                        &mut self.icons,
                        &mut self.panels,
                        &mut actions,
                    );
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::CANVAS))
            .show(root, |ui| {
                self.canvas.show(ui, &mut self.editor);
            });

        for action in actions {
            self.run(&ctx, action);
        }
        self.dialogs(&ctx);

        // An edit becomes one undo step when the mouse and text fields let go.
        let busy = ctx.input(|i| i.pointer.any_down())
            || ctx.egui_wants_keyboard_input()
            || self.canvas.is_dragging()
            || self.canvas.is_editing_text();
        if !busy {
            self.editor.commit();
        }

        let mark = if self.editor.dirty { " •" } else { "" };
        let title = format!("{}{mark} - Tandem", self.editor.title());
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}
