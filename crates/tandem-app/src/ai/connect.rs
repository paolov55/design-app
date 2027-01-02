//! Setting up an assistant: the steps for each kind, whether it has got
//! through, and what to do when it has not.

use std::time::{Duration, Instant};

use ai_bridge::setup::{Desktop, claude_desktop_state, setup_blocker};
use ai_bridge::{Connection, Probe, Seen};
use eframe::egui::{self, RichText};
use tandem_i18n::{tr, trf};

use super::Ai;
use crate::theme;

/// How long what was read from Claude Desktop's settings is believed.
const FRESH: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Assistant {
    #[default]
    ClaudeDesktop,
    ClaudeCode,
    Other,
}

#[derive(Default)]
pub struct Guide {
    assistant: Assistant,
    desktop: Option<(Instant, Desktop)>,
    checking: bool,
    check: Option<Probe>,
}

impl Guide {
    /// The answer to "Check the connection".
    pub fn checked(&mut self, probe: Probe) {
        self.checking = false;
        self.check = Some(probe);
    }

    /// The connection was turned on or off, or its token changed.
    pub fn reset(&mut self) {
        *self = Self {
            assistant: self.assistant,
            ..Self::default()
        };
    }

    fn desktop(&mut self, connection: &Connection) -> Desktop {
        match self.desktop {
            Some((read, state)) if read.elapsed() < FRESH => state,
            _ => {
                let state = claude_desktop_state(connection);
                self.desktop = Some((Instant::now(), state));
                state
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    /// Gets a tick.
    Good,
    Plain,
    Bad,
}

/// What the person sees about who has connected.
fn news(seen: &Seen, now: Instant) -> Vec<(Tone, String)> {
    let ago = |at: Instant| now.saturating_duration_since(at).as_secs() / 60;
    let mut lines = Vec::new();
    if seen.connected.is_some() || seen.used.is_some() {
        lines.push((
            Tone::Good,
            match &seen.client {
                Some(name) => trf!("{name} connected.", name),
                None => tr("An assistant connected.").into(),
            },
        ));
        if let Some(used) = seen.used {
            lines.push((
                Tone::Plain,
                match ago(used) {
                    0 => tr("It used the design just now.").into(),
                    minutes @ 1..60 => {
                        trf!("It last used the design {minutes} min ago.", minutes)
                    }
                    _ => tr("It last used the design over an hour ago.").into(),
                },
            ));
        }
    } else {
        lines.push((
            Tone::Plain,
            tr("Waiting for an assistant to connect.").into(),
        ));
    }
    if seen.refused.is_some() {
        lines.push((
            Tone::Bad,
            tr(
                "An assistant was turned away: its access token is old or missing. Set it up \
                 again with the buttons above.",
            )
            .into(),
        ));
    }
    lines
}

/// What the answer to a check means, and what to do about it.
fn verdict(probe: Probe) -> (Tone, &'static str) {
    match probe {
        Probe::Works => (
            Tone::Good,
            tr(
                "Kinwell Design is answering. If your assistant still does not see it, quit \
                 the assistant completely and open it again.",
            ),
        ),
        Probe::NotStarted => (
            Tone::Bad,
            tr(
                "The assistant's link to Kinwell Design could not start. Move the app to where \
                 it belongs (Applications on a Mac) or install it again.",
            ),
        ),
        Probe::NoToken => (
            Tone::Bad,
            tr(
                "The access token could not be read from your computer's password store. Allow \
                 it if the computer asks, then check again.",
            ),
        ),
        Probe::Unreachable => (
            Tone::Bad,
            tr("Nothing is answering. Turn “Allow AI connections” off and on again."),
        ),
        Probe::Refused => (
            Tone::Bad,
            tr(
                "The access token does not match. Press “New access token”, then set up your \
                 assistant again.",
            ),
        ),
    }
}

fn line(ui: &mut egui::Ui, tone: Tone, text: impl Into<String>) {
    let text = RichText::new(text);
    match tone {
        // The tick is apart from the words: not every language's font has it.
        Tone::Good => {
            ui.horizontal(|ui| {
                ui.label(RichText::new("✔").color(theme::SHARED));
                ui.add(egui::Label::new(text).wrap());
            });
        }
        Tone::Plain => {
            ui.label(text);
        }
        Tone::Bad => {
            ui.label(text.color(theme::LOCAL));
        }
    }
}

fn small(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(theme::DIM));
}

/// The last step of every kind: something to ask that shows it works.
fn question(ui: &mut egui::Ui, step: &str) {
    ui.label(step);
    let question = tr("What is in my open design?");
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(question).italics());
        if ui.button(tr("Copy")).clicked() {
            ui.ctx().copy_text(question.to_string());
        }
    });
}

impl Ai {
    pub(super) fn connections(&mut self, ui: &mut egui::Ui) {
        let mut allow = self.connection.is_some();
        if crate::mirror::checkbox(ui, &mut allow, tr("Allow AI connections")).changed() {
            self.allow_connections(allow);
            // Turned off means off, next time as well.
            if !allow {
                self.prefs.saved.keep_connections = false;
                self.prefs.save();
            }
        }
        if let Some(problem) = &self.connection_problem {
            ui.colored_label(theme::LOCAL, problem);
        }
        let Some(connection) = self.connection.clone() else {
            small(
                ui,
                tr(
                    "Lets an assistant on this computer, such as Claude, read and edit the open \
                     design. Off each time Kinwell Design starts, unless you ask to keep it on.",
                ),
            );
            return;
        };
        let keep = &mut self.prefs.saved.keep_connections;
        if crate::mirror::checkbox(ui, keep, tr("Keep this on when Kinwell Design starts"))
            .changed()
        {
            self.prefs.save();
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for (kind, name) in [
                (Assistant::ClaudeDesktop, "Claude Desktop"),
                (Assistant::ClaudeCode, "Claude Code"),
                (Assistant::Other, tr("Another assistant")),
            ] {
                ui.selectable_value(&mut self.guide.assistant, kind, name);
            }
        });
        match self.guide.assistant {
            Assistant::ClaudeDesktop => self.desktop_steps(ui, &connection),
            Assistant::ClaudeCode => {
                if let Some(first) = setup_blocker(&connection) {
                    line(ui, Tone::Bad, first);
                } else {
                    ui.label(tr("1. Copy the command and run it in a terminal."));
                    if ui.button(tr("Copy command for Claude Code")).clicked() {
                        ui.ctx().copy_text(connection.claude_code.clone());
                    }
                    question(ui, tr("2. Start Claude Code and ask it:"));
                }
            }
            Assistant::Other => {
                ui.label(tr(
                    "1. Add Kinwell Design to the assistant with these settings.",
                ));
                if ui.button(tr("Copy settings")).clicked() {
                    ui.ctx().copy_text(connection.claude_desktop.clone());
                }
                small(ui, tr("If it connects to an address instead:"));
                if ui.button(tr("Copy address and token")).clicked() {
                    ui.ctx().copy_text(format!(
                        "{}\nAuthorization: Bearer {}",
                        connection.url, connection.token
                    ));
                }
                small(ui, &trf!("Listening on {url}", url = connection.url));
                question(ui, tr("2. Restart the assistant and ask it:"));
            }
        }

        ui.add_space(6.0);
        let seen = self.service.as_ref().map(|s| s.activity());
        for (tone, text) in news(&seen.unwrap_or_default(), Instant::now()) {
            line(ui, tone, text);
        }
        // So that "just now" does not stay on screen.
        ui.ctx().request_repaint_after(Duration::from_secs(30));
        ui.horizontal(|ui| {
            let button = egui::Button::new(tr("Check the connection"));
            if ui.add_enabled(!self.guide.checking, button).clicked()
                && let Some(service) = &self.service
            {
                service.check_connection();
                self.guide.checking = true;
                self.guide.check = None;
            }
            if self.guide.checking {
                ui.spinner();
            }
        });
        if let Some(probe) = self.guide.check {
            let (tone, text) = verdict(probe);
            line(ui, tone, text);
        }
        let mut new_token = false;
        let title = tr("If it still does not work");
        crate::mirror::folding(ui, title, title, (false, None, true), |ui| {
            small(ui, tr("Kinwell Design has to stay open."));
            match self.guide.assistant {
                Assistant::ClaudeDesktop => {
                    small(
                        ui,
                        tr(
                            "Closing its window is not enough: quit Claude Desktop from the \
                             menu bar or the system tray.",
                        ),
                    );
                    small(
                        ui,
                        tr(
                            "In Claude Desktop, Settings > Developer lists kinwell-design and \
                             shows what went wrong.",
                        ),
                    );
                }
                Assistant::ClaudeCode => {
                    small(
                        ui,
                        tr("Type /mcp in Claude Code to see whether kinwell-design is connected."),
                    );
                    small(
                        ui,
                        tr(
                            "If it was added before, run “claude mcp remove kinwell-design” \
                             first.",
                        ),
                    );
                }
                Assistant::Other => small(
                    ui,
                    tr(
                        "The assistant has to run on this computer: a website or a phone cannot \
                         reach Kinwell Design.",
                    ),
                ),
            }
            new_token = ui
                .button(tr("New access token"))
                .on_hover_text(tr("Assistants set up earlier can no longer connect"))
                .clicked();
        });
        if new_token {
            self.reset_token();
        }
    }

    fn desktop_steps(&mut self, ui: &mut egui::Ui, connection: &Connection) {
        let state = self.guide.desktop(connection);
        ui.ctx().request_repaint_after(FRESH);
        ui.label(tr("1. Add Kinwell Design to Claude Desktop."));
        if ui.button(tr("Add to Claude Desktop")).clicked() {
            self.add_to_claude_desktop();
            self.guide.desktop = None;
        }
        if let Some(Err(problem)) = &self.desktop_note {
            ui.colored_label(theme::LOCAL, problem);
        } else {
            match state {
                Desktop::NotAdded => {}
                Desktop::Added => {
                    line(ui, Tone::Good, tr("Added to Claude Desktop."));
                }
                Desktop::Missing => line(
                    ui,
                    Tone::Bad,
                    tr(
                        "Claude Desktop was not found on this computer. Install it, open it \
                        once and try again.",
                    ),
                ),
                Desktop::Outdated => line(
                    ui,
                    Tone::Bad,
                    tr(
                        "Claude Desktop is set up for another copy of Kinwell Design. Add it \
                        again.",
                    ),
                ),
                Desktop::Broken => line(
                    ui,
                    Tone::Bad,
                    tr(
                        "Claude Desktop's settings file has a mistake in it. Settings > \
                        Developer in Claude Desktop opens it.",
                    ),
                ),
            }
        }
        ui.label(tr("2. Quit Claude Desktop completely and open it again."));
        question(ui, tr("3. Ask it:"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_person_is_told_who_connected_and_when_one_is_turned_away() {
        let start = Instant::now();
        let later = start + Duration::from_secs(125);
        let waiting = news(&Seen::default(), later);
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0].0 == Tone::Plain && waiting[0].1.starts_with("Waiting"));
        let seen = Seen {
            client: Some("Claude Desktop".into()),
            connected: Some(start),
            used: Some(start),
            refused: Some(start),
        };
        let lines = news(&seen, later);
        assert_eq!(lines[0], (Tone::Good, "Claude Desktop connected.".into()));
        assert_eq!(lines[1].1, "It last used the design 2 min ago.");
        assert_eq!(lines[2].0, Tone::Bad);
        assert_eq!(news(&seen, start)[1].1, "It used the design just now.");
    }

    #[test]
    fn choosing_the_assistant_outlives_turning_connections_off() {
        let mut guide = Guide {
            assistant: Assistant::Other,
            checking: true,
            ..Guide::default()
        };
        guide.checked(Probe::Works);
        assert!(!guide.checking && guide.check == Some(Probe::Works));
        guide.reset();
        assert_eq!(guide.check, None);
        assert_eq!(guide.assistant, Assistant::Other);
    }
}
