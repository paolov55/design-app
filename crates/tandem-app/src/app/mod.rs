//! The window and its layout.

use std::path::PathBuf;
use std::time::Instant;
use tandem_i18n::{tr, trf};

use eframe::egui::{self};
use tandem_core::{Document, TextEngine};

use crate::ai::Ai;
use crate::canvas::Canvas;
use crate::editor::{Editor, Tool};
use crate::icons::Icons;
use crate::looks::Looks;
use crate::mirror;
use crate::panels::{self, PanelState};
use crate::{sample, theme};
use workspace::Part;

mod actions;
mod auto_layout;
mod brand_file;
mod data_merge;
pub(crate) use data_merge::{export_from_file, versions_for_ai};
mod chart;
mod default_button;
pub(crate) mod dialog;
mod dialogs;
mod distort;
mod export_again;
mod export_checks;
mod export_cli;
mod export_layers;
mod export_presets;
mod export_scene;
mod export_selection;
mod export_sizes;
mod export_window;
mod export_zip;
mod find_replace;
pub(crate) mod focus;
mod package;
mod qr;
mod table;
pub(crate) use package::package;
mod transform_each;

pub(crate) use export_cli::{export_pictures, export_with_preset};
pub(crate) use export_window::{ExportOptions, check_ai_settings, export_for_ai};
mod change_keys;
mod files;
mod fonts;
mod grid;
mod guide;
mod import;
mod keyboard;
pub(crate) mod library;
mod linked;
mod look_dialog;
#[cfg(target_os = "macos")]
mod mac_menu;
mod preview;
mod recent;
mod recovery;
#[cfg(feature = "ai-remove")]
pub(crate) mod remove_object;
mod rename;
mod shortcuts;
mod start_screen;
mod tabs;
pub(crate) use tabs::{NEXT_KEYS, PREVIOUS_KEYS};
mod versions;
pub(crate) use recovery::bring_old_files;
pub(crate) use recovery::default_folder as recovery_folder;
mod templates;
pub(crate) mod workspace;

/// The bar with the logo and the menus.
pub(crate) const MENU_HEIGHT: f32 = 44.0;
/// How wide the tool rail is.
pub(crate) const RAIL_WIDTH: f32 = 56.0;
/// Put on the system clipboard so that paste events arrive for copied layers.
pub(super) const CLIPBOARD_MARKER: &str = "kinwell:layers";
pub(crate) const IMAGE_TYPES: [&str; 9] = [
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "heic", "heif", "avif",
];
/// Q held longer than this switches the scope only while held.
pub(super) const SPRING_AFTER_MS: u128 = 300;

/// Something that would lose unsaved work.
#[derive(Clone, PartialEq)]
pub(super) enum Leaving {
    New,
    Open,
    OpenPath(PathBuf),
    /// Files to open as the formats of one design.
    OpenTogether(Vec<PathBuf>),
    Sample,
    /// The template picked on the template screen.
    Template,
    CloseTab,
    Quit,
}

pub(super) struct CustomFormat {
    pub(super) name: String,
    pub(super) width: u32,
    pub(super) height: u32,
}

pub struct TandemApp {
    editor: Editor,
    canvas: Canvas,
    icons: Icons,
    panels: PanelState,
    show_panels: bool,
    workspaces: workspace::Workspaces,
    leaving: Option<Leaving>,
    /// Save found the file written by something else and asks what to do,
    /// then what to go on to.
    changed_on_disk: Option<Option<Leaving>>,
    /// Why the design could not be saved, and what was waiting for it to be.
    save_failed: Option<(String, Option<Leaving>)>,
    quitting: bool,
    custom_format: Option<CustomFormat>,
    distort: Option<distort::DistortDialog>,
    transform_each: Option<transform_each::TransformEachDialog>,
    chart: chart::ChartForm,
    table: table::TableForm,
    qr: qr::QrForm,
    templates: Option<templates::Picker>,
    /// The first screen, while it is up.
    start: Option<start_screen::StartScreen>,
    chosen_template: Option<Document>,
    shortcuts_open: bool,
    keymap: crate::keymap::Keymap,
    keys_path: Option<PathBuf>,
    change_keys: Option<change_keys::ChangeKeys>,
    /// Commands whose own keys were just pressed.
    keyed: Vec<String>,
    search: Option<panels::Search>,
    help: Option<panels::Help>,
    grid_open: bool,
    guide: guide::Guide,
    /// The menus, in the Mac's own menu bar.
    #[cfg(target_os = "macos")]
    mac_menu: mac_menu::MacMenu,
    focus: focus::Focus,
    /// What is typed in the dialog that saves a look, while it is open.
    look_name: Option<String>,
    /// Remove object (AI), from the first question to the answer.
    #[cfg(feature = "ai-remove")]
    removal: Option<remove_object::Removal>,
    tabs: tabs::Tabs,
    find_replace: find_replace::FindReplace,
    rename: rename::Rename,
    versions: versions::Versions,
    preview: preview::Preview,
    export_window: Option<export_window::ExportWindow>,
    export_options: export_window::ExportOptions,
    /// What "Export again" repeats.
    last_export: Option<export_again::LastExport>,
    /// Where the last export went, in an earlier run of Tandem.
    export_folder_before: Option<PathBuf>,
    export_presets: export_presets::Presets,
    recent: recent::Recent,
    q_down_since: Option<Instant>,
    typed_percent: keyboard::TypedPercent,
    title: String,
    ai: Ai,
    autosave: recovery::Autosave,
    importing: Option<import::Importing>,
    /// Files to open once the one being read is in, each alone or together.
    waiting: std::collections::VecDeque<Vec<PathBuf>>,
    import_notes: Option<import::ImportNotes>,
    /// Pictures that came from files, to update when the files change.
    links: linked::Links,
    /// A brand file being saved or added.
    sharing: Option<brand_file::Sharing>,
    /// A spreadsheet the design is being filled from.
    data_merge: Option<data_merge::DataMerge>,
    missing_fonts: Option<fonts::MissingFonts>,
}

impl TandemApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        mut open: Vec<PathBuf>,
        show_sample: bool,
    ) -> Self {
        theme::apply(&cc.egui_ctx);
        crate::interface_size::start(&cc.egui_ctx);
        let doc = if show_sample {
            sample::document()
        } else {
            crate::editor::new_design()
        };
        let mut editor = Editor::new(doc, TextEngine::new());
        let start = (open.is_empty() && !show_sample).then(Default::default);
        // A file from other software is read once the window exists.
        let mut foreign = None;
        let mut several = Vec::new();
        // A brand file or a spreadsheet goes with the design, not in place of it.
        let mut take = |endings: &[&str]| {
            let found = |p: &PathBuf| endings.contains(&import::extension(p).as_str());
            let at = open.iter().position(found);
            at.map(|at| open.remove(at))
        };
        let brand = take(&[brand_file::EXTENSION]);
        let spreadsheet = take(&data_merge::SPREADSHEETS);
        if open.len() > 1 {
            several = open;
        } else if let Some(path) = open.pop() {
            if crate::palette::is_palette(&path) {
                crate::palette::open(&mut editor, &path);
            } else if import::can_import(&path) {
                foreign = Some(path);
            } else if files::is_large(&path) {
                // Read once the window exists, which then shows how far it is.
                several = vec![path];
            } else if let Err(error) = editor.open(&path) {
                editor.say(error);
            }
        }
        if !show_sample {
            editor.start_blank();
        }
        let autosave = recovery::Autosave::start(&mut editor);
        let recalled = export_presets::last_path().and_then(|path| export_presets::recall(&path));
        let last_export = recalled
            .as_ref()
            .map(|(options, _)| export_again::LastExport::remembered(options.clone()));
        let (export_options, export_folder_before) = recalled.unwrap_or_default();
        editor.looks = Looks::load(Looks::default_path());
        let keys_path = crate::keymap::Keymap::default_path();
        let keymap = crate::keymap::Keymap::load(keys_path.as_ref());
        crate::keymap::publish(&cc.egui_ctx, &keymap);
        let mut app = TandemApp {
            editor,
            canvas: Canvas::default(),
            icons: Icons::default(),
            panels: PanelState::default(),
            show_panels: true,
            workspaces: workspace::Workspaces::start(),
            leaving: None,
            changed_on_disk: None,
            save_failed: None,
            quitting: false,
            custom_format: None,
            distort: None,
            transform_each: None,
            chart: Default::default(),
            table: Default::default(),
            qr: Default::default(),
            templates: None,
            start,
            chosen_template: None,
            shortcuts_open: false,
            keymap,
            keys_path,
            change_keys: None,
            keyed: Vec::new(),
            search: None,
            help: None,
            grid_open: false,
            guide: guide::Guide::start(),
            #[cfg(target_os = "macos")]
            mac_menu: mac_menu::MacMenu::new(&cc.egui_ctx),
            focus: Default::default(),
            look_name: None,
            #[cfg(feature = "ai-remove")]
            removal: None,
            tabs: Default::default(),
            find_replace: Default::default(),
            rename: Default::default(),
            versions: Default::default(),
            preview: Default::default(),
            export_window: None,
            export_options,
            last_export,
            export_folder_before,
            export_presets: export_presets::Presets::load(export_presets::Presets::default_path()),
            recent: recent::Recent::load(recent::Recent::default_store()),
            q_down_since: None,
            typed_percent: Default::default(),
            title: String::new(),
            ai: Ai::new(&cc.egui_ctx),
            autosave,
            importing: None,
            waiting: Default::default(),
            import_notes: None,
            links: linked::Links::load(linked::Links::default_path()),
            sharing: None,
            data_merge: None,
            missing_fonts: None,
        };
        if !several.is_empty() {
            app.open_paths(&cc.egui_ctx, several);
        }
        if let Some(path) = brand {
            app.open_path(&cc.egui_ctx, &path);
        }
        if let Some(path) = spreadsheet {
            app.open_path(&cc.egui_ctx, &path);
        }
        if let Some(path) = foreign {
            app.import_design(&cc.egui_ctx, path);
        }
        let layout = app.workspaces.layout();
        app.panels.show_history(layout.history);
        app
    }
}

impl TandemApp {
    fn command_search(&mut self, ctx: &egui::Context) {
        let Some(search) = &mut self.search else {
            return;
        };
        let presets: Vec<&str> = self.export_presets.offered().collect();
        let outcome = panels::command_search(
            ctx,
            search,
            &self.editor,
            &self.canvas,
            &presets,
            self.recent.files(),
        );
        if matches!(outcome, panels::Outcome::Stay) {
            return;
        }
        self.search = None;
        match outcome {
            panels::Outcome::Pick(panels::Found::Run(action)) => self.run(ctx, action),
            // Its button places a picture straight away.
            panels::Outcome::Pick(panels::Found::Tool(Tool::Image)) => {
                self.run(ctx, panels::Action::PlaceImage)
            }
            panels::Outcome::Pick(panels::Found::Tool(tool)) => self.editor.tool = tool,
            _ => {}
        }
    }
}

impl TandemApp {
    /// The tools and the two panels beside the canvas, as the workspace has them.
    fn side_panels(
        &mut self,
        root: &mut egui::Ui,
        side: &egui::Frame,
        actions: &mut Vec<panels::Action>,
    ) {
        let layout = self.workspaces.layout();
        // From right to left the tools and layers are on the right.
        let rtl = mirror::rtl();
        let (first, last) = if rtl {
            (egui::Panel::right as Side, egui::Panel::left as Side)
        } else {
            (egui::Panel::left as Side, egui::Panel::right as Side)
        };
        if layout.tools {
            first("tools")
                .exact_size(RAIL_WIDTH)
                .resizable(false)
                .frame(egui::Frame::new().fill(theme::PANEL))
                .show(root, |ui| {
                    focus::part(ui, "tools");
                    mirror::inside(ui, |ui| {
                        panels::tool_rail(ui, &mut self.editor, &mut self.icons, actions);
                    });
                });
        }
        let narrow = root.ctx().content_rect().width() < 1280.0;
        let by_hand = root.input(|i| i.pointer.any_down() || i.pointer.any_released());
        if layout.layers {
            let usual = if narrow { 208.0 } else { 264.0 };
            let mut panel = first("layers")
                .default_size(usual)
                .size_range(180.0..=360.0)
                .resizable(true)
                .frame(*side);
            if let Some(width) = self.workspaces.width_to_set(Part::Layers, usual) {
                panel = panel.exact_size(width);
            }
            let shown = panel.show(root, |ui| {
                focus::part(ui, "layers");
                mirror::inside(ui, |ui| {
                    panels::left_panel(
                        ui,
                        &mut self.editor,
                        &mut self.canvas,
                        &mut self.icons,
                        &mut self.panels,
                        actions,
                    );
                });
            });
            let width = shown.response.rect.width();
            self.workspaces
                .saw_width(Part::Layers, width, usual, by_hand);
        }
        if layout.properties {
            let usual = if narrow { 260.0 } else { 280.0 };
            let mut panel = last("inspector")
                .default_size(usual)
                .size_range(240.0..=380.0)
                .resizable(true)
                .frame(*side);
            if let Some(width) = self.workspaces.width_to_set(Part::Properties, usual) {
                panel = panel.exact_size(width);
            }
            let shown = panel.show(root, |ui| {
                focus::part(ui, "properties");
                mirror::inside(ui, |ui| {
                    panels::inspector(
                        ui,
                        &mut self.editor,
                        &mut self.canvas,
                        &mut self.icons,
                        &mut self.panels,
                        actions,
                    );
                });
            });
            let width = shown.response.rect.width();
            self.workspaces
                .saw_width(Part::Properties, width, usual, by_hand);
        }
    }
}

/// A panel at one side of the window.
type Side = fn(&'static str) -> egui::Panel;

/// How long the full size of a large photo stays in memory after its last use.
const PHOTOS_KEPT: std::time::Duration = std::time::Duration::from_secs(30);

impl eframe::App for TandemApp {
    // Also runs while the window is hidden, so assistants are served then too.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dragging = ctx.input(|i| i.pointer.any_down()) || self.canvas.is_dragging();
        // Edits also wait while a file is being opened, which would replace them.
        let previewing = self.distort.is_some() || self.transform_each.is_some();
        let busy = dragging || self.importing.is_some() || previewing;
        self.ai
            .update(&mut self.editor, &mut self.canvas.fit_requested, busy);
        // Nothing is saved while an effect is only being previewed.
        let unfinished = dragging || previewing;
        self.autosave.update(ctx, &mut self.editor, unfinished);
        // Large photos nothing has needed for a while give their memory back.
        if let Some(wait) = tandem_core::asset::trim(PHOTOS_KEPT) {
            ctx.request_repaint_after(wait);
        }
    }

    #[cfg(target_os = "macos")]
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        self.mac_menu_input(ctx, input);
    }

    fn on_exit(&mut self) {
        // `quitting` means the user chose to close, saved or not.
        self.autosave.close(&self.editor, self.quitting);
        self.close_parked(self.quitting);
    }

    fn ui(&mut self, root: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        self.editor.validate();
        if crate::interface_size::apply(&ctx) {
            self.canvas.fit_requested = true;
        }
        self.workspaces.publish(&ctx, self.show_panels);

        let unsaved = self.editor.dirty || self.tabs.unsaved().is_some();
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && unsaved {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.canvas.finish_text_editing(&mut self.editor);
            if let Some(tab) = self.tabs.unsaved()
                && !self.editor.dirty
            {
                self.switch_tab(tab);
            }
            self.leaving = Some(Leaving::Quit);
        }
        self.poll_import();
        self.open_waiting(&ctx);
        self.links.watch(&ctx, &self.editor.doc);
        let drag_at = files::file_drag_position(&ctx, frame);
        self.dropped_files(&ctx, drag_at);
        self.system_opened_files(&ctx);
        #[cfg(target_os = "macos")]
        self.mac_menu_frame(&ctx);
        self.focus.notice(&ctx);
        let mut asked = Vec::new();
        if self.start_screen(root, &mut asked) {
            for action in asked {
                self.run(&ctx, action);
            }
            self.windows(&ctx);
            return;
        }
        // Nothing can be edited while a file is being read or reported on.
        if self.importing.is_none()
            && self.import_notes.is_none()
            && self.missing_fonts.is_none()
            && !self.links.asking(&self.editor.doc)
        {
            self.keyboard(&ctx);
        }

        let mut actions = Vec::new();
        let bar = |fill| {
            egui::Frame::new()
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(10, 0))
        };
        let side = egui::Frame::new().fill(theme::PANEL).inner_margin(12);

        egui::Panel::top("menu")
            .exact_size(MENU_HEIGHT)
            .frame(bar(theme::PANEL))
            .show(root, |ui| {
                focus::part(ui, "menus");
                let presets: Vec<&str> = self.export_presets.offered().collect();
                let recent = self.recent.files();
                let bar = ui.max_rect();
                let rtl = mirror::rtl();
                let menus_end = ui
                    .with_layout(mirror::near(rtl), |ui| {
                        ui.add_space(6.0);
                        self.icons.wordmark(ui, 18.0);
                        ui.add_space(12.0);
                        // On the Mac the menus are in the menu bar.
                        if cfg!(target_os = "macos") {
                            let next = ui.cursor();
                            return if rtl { next.right() } else { next.left() };
                        }
                        panels::menu_bar(
                            ui,
                            &self.editor,
                            &self.canvas,
                            &presets,
                            recent,
                            &mut actions,
                        )
                    })
                    .inner;
                let mut rest = bar;
                if rtl {
                    rest.max.x = menus_end - 8.0;
                } else {
                    rest.min.x = menus_end + 8.0;
                }
                ui.scope_builder(egui::UiBuilder::new().max_rect(rest), |ui| {
                    panels::header(ui, &self.editor, &mut self.icons, &mut actions);
                });
                if !self.keyed.is_empty() {
                    let ids = std::mem::take(&mut self.keyed);
                    let editor = &self.editor;
                    let found = panels::keyed(ui, editor, &self.canvas, &presets, recent, &ids);
                    for found in found {
                        match found {
                            panels::Found::Run(action) => actions.push(action),
                            panels::Found::Tool(Tool::Image) => {
                                actions.push(panels::Action::PlaceImage)
                            }
                            panels::Found::Tool(tool) => self.editor.tool = tool,
                        }
                    }
                }
            });
        egui::Panel::top("context")
            .exact_size(40.0)
            .frame(bar(theme::PANEL))
            .show(root, |ui| {
                focus::part(ui, "options");
                // In some languages the settings are longer than a small window.
                mirror::scrolling_row(ui, |ui| {
                    panels::context_bar(ui, &mut self.editor, &mut self.icons, &mut self.panels);
                });
            });
        egui::Panel::bottom("status")
            .exact_size(28.0)
            .frame(bar(theme::PANEL))
            .show(root, |ui| {
                focus::part(ui, "status");
                mirror::inside(ui, |ui| {
                    panels::status_bar(ui, &self.editor, &mut self.canvas, &mut actions);
                });
            });
        if self.show_panels {
            self.side_panels(root, &side, &mut actions);
        }
        self.tab_strip(root, &mut actions);
        // Over the canvas alone, and kept when the panels are hidden.
        let scope = egui::Panel::top("scope")
            .exact_size(56.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(theme::CANVAS))
            .show(root, |ui| {
                focus::part(ui, "canvas");
                panels::scope_bar(
                    ui,
                    &mut self.editor,
                    &mut self.canvas,
                    &mut self.icons,
                    &mut self.panels,
                    &mut actions,
                );
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::CANVAS))
            .show(root, |ui| {
                let canvas = self.canvas.show(ui, &mut self.editor);
                if let Some(at) = drag_at
                    && files::placeable_hovering(ui.ctx())
                {
                    self.canvas.mark_drop_target(ui, &self.editor.doc, at);
                }
                canvas.context_menu(|ui| {
                    let under = &self.canvas.under_menu;
                    mirror::menu(ui, |ui| {
                        panels::context_menu(ui, &self.editor, under, &mut actions);
                    });
                });
                let busy = self.canvas.is_dragging() || self.canvas.is_editing_text();
                if self.editor.doc.layers.is_empty() && !busy {
                    let hint = self.canvas.start_hint(ui.ctx()).0;
                    start_buttons(ui.ctx(), hint, &mut actions);
                }
            });

        self.guide.show(&ctx, scope.response.rect);

        for action in actions {
            self.run(&ctx, action);
        }
        self.windows(&ctx);
        self.workspaces.keep(&ctx, self.panels.history_shown());
    }
}

impl TandemApp {
    /// What sits over the window, whichever screen is under it, and what
    /// every frame ends with.
    fn windows(&mut self, ctx: &egui::Context) {
        self.command_search(ctx);
        self.template_picker(ctx);
        self.change_keys_window(ctx);
        self.dialogs(ctx);
        self.grid_dialog(ctx);
        self.look_dialog(ctx);
        #[cfg(feature = "ai-remove")]
        self.removal_dialog(ctx);
        self.find_replace_dialog(ctx);
        self.rename_dialog(ctx);
        self.versions_dialog(ctx);
        self.preview_dialog(ctx);
        self.distort_dialog(ctx);
        self.transform_each_dialog(ctx);
        self.chart_dialog(ctx);
        self.table_dialog(ctx);
        self.qr_dialog(ctx);
        self.workspaces.dialog(ctx);
        self.export_dialog(ctx);
        self.data_merge_dialog(ctx);
        if self.help.as_mut().is_some_and(|help| !help.show(ctx)) {
            self.help = None;
        }
        // Recovering waits for an import, which would replace what came back.
        if self.importing.is_none() && self.import_notes.is_none() && self.missing_fonts.is_none() {
            self.recovery_dialog(ctx);
        }
        self.import_dialogs(ctx);
        self.brand_dialog(ctx);
        self.missing_fonts_dialog(ctx);
        let format = self.editor.format_name(self.editor.active);
        self.ai.window(ctx, &format);

        // An edit becomes one undo step when the mouse and text fields let go.
        let busy = ctx.input(|i| i.pointer.any_down())
            || ctx.text_edit_focused()
            || self.canvas.is_dragging()
            || self.canvas.is_editing_text()
            // An effect being previewed is only kept on OK.
            || self.distort.is_some()
            || self.transform_each.is_some();
        if !busy {
            self.editor.commit();
        }

        self.recent.follow(self.editor.path.as_deref());

        let mark = if self.editor.dirty { " •" } else { "" };
        let title = trf!(
            "{title}{mark} - Kinwell Design",
            title = self.editor.title(),
            mark
        );
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        self.focus.ring(ctx);
    }
}

/// Ways to begin, offered under an empty design, just over the line that says
/// how to draw. They sit on their own layer so that a press on them never
/// starts a drag on the canvas.
fn start_buttons(ctx: &egui::Context, hint: egui::Pos2, actions: &mut Vec<panels::Action>) {
    egui::Area::new(egui::Id::unique("start-buttons"))
        .order(egui::Order::Background)
        .pivot(egui::Align2::CENTER_BOTTOM)
        .fixed_pos(hint - egui::vec2(0.0, 8.0))
        .show(ctx, |ui| {
            mirror::inside(ui, |ui| {
                ui.horizontal(|ui| {
                    let size = egui::vec2(170.0, 32.0);
                    let template = dialog::primary(tr("Start from a template…")).min_size(size);
                    if ui.add(template).clicked() {
                        actions.push(panels::Action::NewFromTemplate);
                    }
                    // Filled, so the canvas does not show through it.
                    let open = dialog::secondary(tr("Open a file…"))
                        .fill(theme::PANEL)
                        .min_size(size);
                    if ui.add(open).clicked() {
                        actions.push(panels::Action::Open);
                    }
                });
            });
        });
}
