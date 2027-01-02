//! AI access: the assistant window, and the bridge to external assistants.

use ai_bridge::agent::{MODELS, PromptEvent, PromptSettings};
use ai_bridge::server::DEFAULT_PORT;
use ai_bridge::{AiService, Connection, ServiceEvent};
use eframe::egui;
use tandem_core::Command;
use tandem_i18n::{tr, trf};
use tandem_templates::Library;

use crate::app::IMAGE_TYPES;
use crate::editor::Editor;
use host::{AiHistory, EditorHost, LastRead};
use review::{Baseline, Review};
use shares::Shares;

mod brands;
pub(crate) mod checks;
mod connect;
mod guard;
mod host;
mod ideas;
mod photo;
mod prefs;
mod review;
mod shares;
mod window;

/// One line of the conversation shown in the window.
enum Line {
    Person(String),
    Assistant(String),
    /// What the assistant is doing.
    Step(String),
    Problem(String),
}

pub struct Ai {
    /// Missing only if its background threads could not be started.
    service: Option<AiService>,
    history: AiHistory,
    /// What the assistant last read, kept across designs to notice a switch.
    last_read: Option<LastRead>,
    /// The document the conversation is about.
    document: u64,
    pub open: bool,
    prompt: String,
    lines: Vec<Line>,
    settings: PromptSettings,
    prefs: prefs::Prefs,
    /// Connections were left on last time, and are still to be opened.
    restore_connections: bool,
    key_field: String,
    /// Asked once, as reading the credential store is not free.
    has_key: Option<bool>,
    key_problem: Option<String>,
    connection: Option<Connection>,
    connection_problem: Option<String>,
    /// How adding Tandem to Claude Desktop went.
    desktop_note: Option<Result<(), String>>,
    guide: connect::Guide,
    /// Open the section about connecting an assistant.
    show_connections: bool,
    /// The request about the comments was put on the clipboard.
    request_copied: bool,
    /// The prompt box should take the keyboard.
    focus_prompt: bool,
    /// Whether the design has comments still to deal with.
    open_comments: bool,
    shares: Shares,
    /// Where colours and text styles are kept across designs.
    kept: Option<std::path::PathBuf>,
    brands: brands::Brands,
    /// The brand the open design names, kept here for the window to show.
    design_brand: Option<String>,
    /// Chosen in the window, to be written into the design.
    pick_brand: Option<Option<String>>,
    new_brand: String,
    /// Deleting a brand takes a second click.
    delete_asked: bool,
    share_problem: Option<String>,
    templates: Option<Library>,
    /// The design as the running request found it.
    baseline: Option<Baseline>,
    /// What the last request changed.
    review: Option<Review>,
    undo_review: bool,
    /// The design before a connected assistant's changes, while connections are
    /// allowed and no prompt is running.
    before_connected: Option<Baseline>,
    /// `review` shows those changes, not a prompt's.
    review_connected: bool,
    /// The request being worked on, to put back in the box if nothing comes of it.
    sent: Option<String>,
    /// The saved key was not accepted, so another one is offered.
    key_refused: bool,
}

impl Ai {
    /// What is written about a brand, as it is on disk now.
    pub(crate) fn notes_of(&mut self, name: &str) -> String {
        self.brands.reload();
        (self.brands.get(name)).map_or_else(String::new, |b| b.notes.clone())
    }

    /// Adds a brand that came from a file, or finds the one of that name. Notes
    /// that came with it take the place of the ones here. Returns its name here.
    pub(crate) fn take_brand(&mut self, name: &str, notes: &str) -> Result<String, String> {
        let name = self.brands.add(name);
        if let Some(name) = &name
            && !notes.trim().is_empty()
        {
            self.brands.set_notes(name, notes);
        }
        match (name, &self.brands.problem) {
            (Some(name), None) => Ok(name),
            (_, problem) => Err(problem
                .clone()
                .unwrap_or_else(|| tr("The brand has no name.").into())),
        }
    }

    /// Whether a request is running, during which the design keeps its brand.
    pub(crate) fn is_busy(&self) -> bool {
        self.service.as_ref().is_some_and(|s| s.is_busy())
    }

    pub fn new(ctx: &egui::Context) -> Self {
        let ctx = ctx.clone();
        let prefs = prefs::Prefs::load(prefs::Prefs::default_path());
        let mut settings = PromptSettings::default();
        // A model no longer offered gives way to the usual one.
        if let Some(model) = &prefs.saved.model
            && MODELS.iter().any(|(id, _)| id == model)
        {
            settings.model = model.clone();
        }
        Ai {
            restore_connections: prefs.saved.keep_connections,
            prefs,
            service: AiService::new(move || ctx.request_repaint()).ok(),
            history: AiHistory::default(),
            last_read: None,
            document: 0,
            open: false,
            prompt: String::new(),
            lines: Vec::new(),
            settings,
            key_field: String::new(),
            has_key: None,
            key_problem: None,
            connection: None,
            connection_problem: None,
            desktop_note: None,
            guide: connect::Guide::default(),
            show_connections: false,
            request_copied: false,
            focus_prompt: false,
            open_comments: false,
            shares: Shares::default(),
            kept: crate::app::library::Library::default_folder(),
            brands: brands::Brands::load(brands::Brands::default_path()),
            design_brand: None,
            pick_brand: None,
            new_brand: String::new(),
            delete_asked: false,
            share_problem: None,
            templates: None,
            baseline: None,
            review: None,
            undo_review: false,
            before_connected: None,
            review_connected: false,
            sent: None,
            key_refused: false,
        }
    }

    /// Whether a prompt is being worked on.
    pub fn busy(&self) -> bool {
        self.service.as_ref().is_some_and(AiService::is_busy)
    }

    /// Carries out what the AI asked for. Waits while the person is in the middle
    /// of a drag, which would otherwise overwrite the AI's edit. `fit` is set when
    /// the canvas should show the whole design again.
    pub fn update(&mut self, editor: &mut Editor, fit: &mut bool, busy: bool) {
        if std::mem::take(&mut self.restore_connections) {
            self.allow_connections(true);
        }
        self.open_comments = editor.doc.comments.iter().any(|c| !c.done);
        let Some(service) = &mut self.service else {
            return;
        };
        if self.document != editor.generation {
            // Another document was opened: nothing said about the old one applies.
            self.document = editor.generation;
            self.history = AiHistory::default();
            service.new_conversation();
            service.poll();
            self.lines.clear();
            self.sent = None;
            self.baseline = None;
            self.review = None;
            self.undo_review = false;
            self.before_connected = None;
            self.design_brand = editor.doc.brand.clone();
            self.pick_brand = None;
            self.delete_asked = false;
        }
        if !busy {
            if let Some(brand) = self.pick_brand.take()
                && brand != editor.doc.brand
            {
                editor.run_step([Command::SetBrand { brand }]);
            }
            // The conversation so far was held for another brand, whether it was
            // changed here or by undo: the assistant must not carry it over.
            if self.design_brand != editor.doc.brand {
                self.design_brand = editor.doc.brand.clone();
                self.delete_asked = false;
                service.new_conversation();
                if !self.lines.is_empty() {
                    self.lines.push(Line::Step(
                        tr("The brand changed, so the assistant starts afresh.").into(),
                    ));
                }
            }
            if service.is_busy() && self.baseline.is_none() {
                self.baseline = Some(Baseline::take(editor, &mut self.history));
            }
            if std::mem::take(&mut self.undo_review)
                && let Some(review) = self.review.take()
            {
                review.undo(editor, &mut self.history);
            }
            // A prompt's changes have their own preview, so are not counted here.
            if !service.connections_allowed() || service.is_busy() {
                self.before_connected = None;
            } else if !self
                .before_connected
                .as_ref()
                .is_some_and(|b| b.holds(editor, &mut self.history))
            {
                self.before_connected = Some(Baseline::take(editor, &mut self.history));
            }
            let brand_notes = self.brands.for_ai(editor.doc.brand.as_deref());
            service.pump(&mut EditorHost {
                editor,
                history: &mut self.history,
                read: &mut self.last_read,
                shares: &self.shares,
                templates: &mut self.templates,
                brand_notes: brand_notes.as_deref(),
                kept: self.kept.as_deref(),
                fit,
            });
        }
        for event in service.poll() {
            match event {
                ServiceEvent::Checked(probe) => self.guide.checked(probe),
                ServiceEvent::Progress(PromptEvent::Waiting) => {}
                ServiceEvent::Progress(PromptEvent::Working(step)) => {
                    self.lines.push(Line::Step(step));
                }
                ServiceEvent::Progress(PromptEvent::Said(text)) => {
                    self.lines.push(Line::Assistant(text));
                }
                ServiceEvent::KeyRefused => self.key_refused = true,
                ServiceEvent::Finished(result) => {
                    let failed = result.is_err();
                    if let Err(problem) = result {
                        self.lines.push(Line::Problem(problem));
                    }
                    self.review = self
                        .baseline
                        .take()
                        .and_then(|from| Review::new(editor, &mut self.history, &from));
                    self.review_connected = false;
                    self.before_connected = None;
                    // With nothing changed, it can simply be sent again.
                    if let Some(sent) = self.sent.take()
                        && failed
                        && self.review.is_none()
                        && self.prompt.is_empty()
                    {
                        self.prompt = sent;
                    }
                }
            }
        }
        // Changed since, by the person or a connected assistant: no longer offered.
        if self.review.as_ref().is_some_and(|r| !r.is_current(editor)) {
            self.review = None;
        }
        // Drawn only while there is a window to show it in.
        if self.open
            && !busy
            && self.review.is_none()
            && let Some(from) = &self.before_connected
        {
            self.review = Review::new(editor, &mut self.history, from);
            self.review_connected = self.review.is_some();
            // The request has been pasted and acted on.
            self.request_copied &= !self.review_connected;
        }
    }

    fn send(&mut self) {
        let prompt = self.prompt.trim().to_string();
        let Some(service) = &mut self.service else {
            return;
        };
        if prompt.is_empty() || service.is_busy() {
            return;
        }
        match service.send_prompt(&prompt, &self.settings) {
            Ok(()) => {
                self.sent = Some(prompt.clone());
                self.key_refused = false;
                self.lines.push(Line::Person(prompt));
                self.prompt.clear();
                self.baseline = None;
                self.review = None;
            }
            Err(problem) => self.lines.push(Line::Problem(problem)),
        }
    }

    fn add_to_claude_desktop(&mut self) {
        let Some(connection) = &self.connection else {
            return;
        };
        self.desktop_note = Some(ai_bridge::setup::add_to_claude_desktop(connection));
    }

    fn allow_connections(&mut self, allow: bool) {
        let Some(service) = &mut self.service else {
            return;
        };
        self.connection_problem = None;
        self.desktop_note = None;
        self.guide.reset();
        if !allow {
            service.stop_connections();
            self.connection = None;
            return;
        }
        match service.allow_connections(DEFAULT_PORT) {
            Ok(connection) => self.connection = Some(connection),
            Err(problem) => self.connection_problem = Some(problem),
        }
    }

    fn reset_token(&mut self) {
        let Some(service) = &mut self.service else {
            return;
        };
        self.guide.reset();
        self.desktop_note = None;
        match service.reset_token() {
            Ok(connection) => self.connection = connection,
            Err(problem) => {
                self.connection = None;
                self.connection_problem = Some(problem);
            }
        }
    }

    /// Saves the typed key, or removes the stored one when `key` is empty.
    fn set_key(&mut self, key: &str) {
        let Some(service) = &mut self.service else {
            return;
        };
        let key = if key.is_empty() {
            Ok(String::new())
        } else {
            ai_bridge::setup::clean_api_key(key)
        };
        let saved = key.and_then(|key| service.set_api_key(&key).map(|()| key));
        match saved {
            Ok(key) => {
                self.has_key = Some(!key.is_empty());
                self.key_refused = false;
                self.key_problem = None;
                self.key_field.clear();
            }
            // What was typed stays, so it can be put right.
            Err(problem) => self.key_problem = Some(problem),
        }
    }

    /// Lets the person pick pictures the AI may place.
    fn share_pictures(&mut self) {
        let Some(paths) = rfd::FileDialog::new()
            .set_title(tr("Pictures the AI may use"))
            .add_filter(tr("Images"), &IMAGE_TYPES)
            .pick_files()
        else {
            return;
        };
        self.share_problem = None;
        for path in paths {
            let name = path
                .file_name()
                .map_or_else(|| "picture".into(), |n| n.to_string_lossy().into_owned());
            let added = crate::heic::read_picture(&path)
                .map_err(|e| trf!("{name}: {e}", name, e))
                .and_then(|data| self.shares.add_picture(&name, data));
            if let Err(problem) = added {
                self.share_problem = Some(problem);
            }
        }
    }

    fn choose_export_folder(&mut self) {
        let folder = rfd::FileDialog::new()
            .set_title(tr("Folder the AI may export to"))
            .pick_folder();
        if folder.is_some() {
            self.shares.export_folder = folder;
        }
    }

    fn model_name(&self) -> &'static str {
        MODELS
            .iter()
            .find(|(id, _)| *id == self.settings.model)
            .map_or(tr("Model"), |(_, name)| tr(name))
    }
}
