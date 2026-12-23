//! AI access: the assistant window, and the bridge to external assistants.

use ai_bridge::agent::{MODELS, PromptEvent, PromptSettings};
use ai_bridge::server::DEFAULT_PORT;
use ai_bridge::{AiService, Connection, ServiceEvent};
use eframe::egui;

use crate::editor::Editor;
use host::{AiHistory, EditorHost};

mod host;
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
    /// The document the conversation is about.
    document: u64,
    pub open: bool,
    prompt: String,
    lines: Vec<Line>,
    settings: PromptSettings,
    key_field: String,
    /// Asked once, as reading the credential store is not free.
    has_key: Option<bool>,
    connection: Option<Connection>,
    connection_problem: Option<String>,
}

impl Ai {
    pub fn new(ctx: &egui::Context) -> Self {
        let ctx = ctx.clone();
        Ai {
            service: AiService::new(move || ctx.request_repaint()).ok(),
            history: AiHistory::default(),
            document: 0,
            open: false,
            prompt: String::new(),
            lines: Vec::new(),
            settings: PromptSettings::default(),
            key_field: String::new(),
            has_key: None,
            connection: None,
            connection_problem: None,
        }
    }

    /// Carries out what the AI asked for. Waits while the person is in the middle
    /// of a drag, which would otherwise overwrite the AI's edit.
    pub fn update(&mut self, editor: &mut Editor, busy: bool) {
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
        }
        if !busy {
            service.pump(&mut EditorHost {
                editor,
                history: &mut self.history,
            });
        }
        for event in service.poll() {
            match event {
                ServiceEvent::Progress(PromptEvent::Waiting) => {}
                ServiceEvent::Progress(PromptEvent::Working(step)) => {
                    self.lines.push(Line::Step(step));
                }
                ServiceEvent::Progress(PromptEvent::Said(text)) => {
                    self.lines.push(Line::Assistant(text));
                }
                ServiceEvent::Finished(Ok(())) => {}
                ServiceEvent::Finished(Err(problem)) => self.lines.push(Line::Problem(problem)),
            }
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
                self.lines.push(Line::Person(prompt));
                self.prompt.clear();
            }
            Err(problem) => self.lines.push(Line::Problem(problem)),
        }
    }

    fn allow_connections(&mut self, allow: bool) {
        let Some(service) = &mut self.service else {
            return;
        };
        self.connection_problem = None;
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
        match service.set_api_key(key) {
            Ok(()) => self.has_key = Some(!key.trim().is_empty()),
            Err(problem) => self.lines.push(Line::Problem(problem)),
        }
        self.key_field.clear();
    }

    fn model_name(&self) -> &'static str {
        MODELS
            .iter()
            .find(|(id, _)| *id == self.settings.model)
            .map_or("Model", |(_, name)| name)
    }
}
