//! Everything the app needs in one object, without any async code on its side.
//!
//! The UI thread owns an [`AiService`], calls [`AiService::pump`] every frame and shows the
//! events from [`AiService::poll`]. No method waits for the network.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;
use tandem_i18n::tr;

use anthropic::Client;
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

use crate::activity::{Activity, Seen, Watched};
use crate::agent::{PromptError, PromptEvent, PromptSession, PromptSettings};
use crate::check::{self, Probe};
use crate::host::{DesignHost, HostHandle, HostPump};
use crate::secrets::{API_KEY, SecretStore, SystemStore, access_token, new_access_token};
use crate::server::McpServer;

/// What an assistant needs to connect, ready to show with copy buttons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub url: String,
    pub token: String,
    /// A command for Claude Code. It starts the app's own bridge, so that the token stays in
    /// the password store instead of a terminal's history and Claude Code's settings.
    pub claude_code: String,
    /// The `mcpServers` entry for Claude Desktop's configuration file.
    pub claude_desktop: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceEvent {
    Progress(PromptEvent),
    /// The prompt ended; on failure the text says why, in words for the person.
    Finished(Result<(), String>),
    /// The saved API key was not accepted, so the person needs a way to give another.
    KeyRefused,
    /// The answer to [`AiService::check_connection`].
    Checked(Probe),
}

struct Running {
    task: JoinHandle<()>,
    /// Set by whoever reports the end first: the task, or a cancel.
    reported: Arc<AtomicBool>,
}

type Session = Arc<tokio::sync::Mutex<PromptSession>>;

pub struct AiService {
    runtime: Runtime,
    handle: HostHandle,
    pump: HostPump,
    wake: Arc<dyn Fn() + Send + Sync>,
    secrets: Arc<dyn SecretStore>,
    server: Option<McpServer>,
    activity: Activity,
    session: Option<(PromptSettings, Session)>,
    running: Option<Running>,
    events: (mpsc::Sender<ServiceEvent>, mpsc::Receiver<ServiceEvent>),
    test_client: Option<Client>,
}

impl AiService {
    /// `wake` asks the UI thread for another frame; for egui, `ctx.request_repaint()`.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> std::io::Result<Self> {
        Self::with_store(wake, Arc::new(SystemStore::default()))
    }

    pub fn with_store(
        wake: impl Fn() + Send + Sync + 'static,
        secrets: Arc<dyn SecretStore>,
    ) -> std::io::Result<Self> {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let for_host = wake.clone();
        let (handle, pump) = crate::host::channel(move || for_host());
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        Ok(Self {
            runtime,
            handle,
            pump,
            activity: Activity::new(wake.clone()),
            wake,
            secrets,
            server: None,
            session: None,
            running: None,
            events: mpsc::channel(),
            test_client: None,
        })
    }

    /// Sends prompts to this client, such as a mock, instead of building one from the key.
    #[doc(hidden)]
    pub fn use_client(&mut self, client: Client) {
        self.test_client = Some(client);
    }

    /// Carries out what the AI asked of the document. Call once per frame, also while the
    /// window is hidden (in eframe, from `App::logic`).
    pub fn pump(&mut self, host: &mut dyn DesignHost) {
        self.pump.pump(host);
    }

    pub fn poll(&mut self) -> Vec<ServiceEvent> {
        self.events.1.try_iter().collect()
    }

    /// Turns "Allow AI connections" on. It is off each time the service is created;
    /// the app decides whether to remember the person's choice.
    pub fn allow_connections(&mut self, port: u16) -> Result<Connection, String> {
        self.stop_connections();
        let token = access_token(self.secrets.as_ref()).map_err(|e| e.to_string())?;
        let server = self
            .runtime
            .block_on(McpServer::start(
                port,
                &token,
                Arc::new(Watched {
                    inner: self.handle.clone(),
                    activity: self.activity.clone(),
                }),
            ))
            .map_err(|e| e.to_string())?;
        let connection = connection(&server, token);
        self.server = Some(server);
        Ok(connection)
    }

    pub fn stop_connections(&mut self) {
        if let Some(server) = self.server.take() {
            self.runtime.block_on(server.stop());
        }
        self.activity.clear();
    }

    /// Who has connected since connections were allowed, and when.
    pub fn activity(&self) -> Seen {
        self.activity.seen()
    }

    /// Tries the connection the way an assistant makes it. The answer arrives through
    /// [`AiService::poll`] as [`ServiceEvent::Checked`].
    pub fn check_connection(&self) {
        let port = self.server.as_ref().map(|s| s.address().port());
        let events = self.events.0.clone();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let probe = match (port, std::env::current_exe()) {
                (None, _) => Probe::Unreachable,
                (_, Err(_)) => Probe::NotStarted,
                (Some(port), Ok(program)) => check::run(&program, port, Duration::from_secs(60)),
            };
            let _ = events.send(ServiceEvent::Checked(probe));
            wake();
        });
    }

    pub fn connections_allowed(&self) -> bool {
        self.server.is_some()
    }

    /// Makes a new token, so assistants set up earlier can no longer connect.
    pub fn reset_token(&mut self) -> Result<Option<Connection>, String> {
        let port = self.server.as_ref().map(|s| s.address().port());
        self.stop_connections();
        new_access_token(self.secrets.as_ref()).map_err(|e| e.to_string())?;
        port.map(|port| self.allow_connections(port)).transpose()
    }

    pub fn has_api_key(&self) -> bool {
        matches!(self.secrets.get(API_KEY), Ok(Some(_)))
    }

    pub fn set_api_key(&mut self, key: &str) -> Result<(), String> {
        self.new_conversation();
        let key = key.trim();
        if key.is_empty() {
            self.secrets.delete(API_KEY).map_err(|e| e.to_string())
        } else {
            self.secrets.set(API_KEY, key).map_err(|e| e.to_string())
        }
    }

    pub fn is_busy(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|r| !r.reported.load(Ordering::SeqCst))
    }

    /// Starts carrying out a prompt. Progress arrives through [`AiService::poll`].
    pub fn send_prompt(&mut self, prompt: &str, settings: &PromptSettings) -> Result<(), String> {
        if self.is_busy() {
            return Err(tr("The assistant is still working on the last request.").into());
        }
        let session = self.session_for(settings)?;
        let reported = Arc::new(AtomicBool::new(false));
        let prompt = prompt.to_owned();
        let handle = self.handle.clone();
        let events = self.events.0.clone();
        let wake = self.wake.clone();
        let done = reported.clone();
        let task = self.runtime.spawn(async move {
            let mut session = session.lock().await;
            let result = session
                .send(&prompt, &handle, |event| {
                    let _ = events.send(ServiceEvent::Progress(event));
                    wake();
                })
                .await;
            if !done.swap(true, Ordering::SeqCst) {
                if matches!(result, Err(PromptError::BadKey)) {
                    let _ = events.send(ServiceEvent::KeyRefused);
                }
                let result = result.map_err(|e| e.to_string());
                let _ = events.send(ServiceEvent::Finished(result));
                wake();
            }
        });
        self.running = Some(Running { task, reported });
        Ok(())
    }

    /// Stops the current prompt. Edits already made stay, and can be undone.
    pub fn cancel_prompt(&mut self) {
        let Some(running) = self.running.take() else {
            return;
        };
        running.task.abort();
        // Waits for the task to be dropped, so that an edit it had asked for but the UI
        // thread had not yet picked up can no longer run, for example on another document.
        let _ = self.runtime.block_on(running.task);
        if !running.reported.swap(true, Ordering::SeqCst) {
            let _ = self
                .events
                .0
                .send(ServiceEvent::Finished(Err(tr("Stopped.").into())));
            (self.wake)();
        }
    }

    /// Forgets earlier prompts. Call when another document is opened.
    pub fn new_conversation(&mut self) {
        self.cancel_prompt();
        self.session = None;
    }

    fn session_for(&mut self, settings: &PromptSettings) -> Result<Session, String> {
        if let Some((used, session)) = &self.session
            && used.model == settings.model
            && used.effort == settings.effort
        {
            return Ok(session.clone());
        }
        let session = match &self.test_client {
            Some(client) => PromptSession::with_client(client.clone(), settings),
            None => {
                let key = self
                    .secrets
                    .get(API_KEY)
                    .map_err(|e| e.to_string())?
                    .ok_or(tr("Add your API key in Settings to use prompts."))?;
                PromptSession::new(&key, settings).map_err(|e| e.to_string())?
            }
        };
        let session = Arc::new(tokio::sync::Mutex::new(session));
        self.session = Some((settings.clone(), session.clone()));
        Ok(session)
    }
}

fn connection(server: &McpServer, token: String) -> Connection {
    let url = server.url();
    let program = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "kinwell-design".into());
    let port = server.address().port();
    let desktop = serde_json::json!({ "mcpServers": { "kinwell-design": {
        "command": program,
        "args": ["mcp-stdio", "--port", port.to_string()],
    } } });
    Connection {
        claude_code: format!(
            "claude mcp add --transport stdio kinwell-design -- {} mcp-stdio --port {port}",
            quoted(&program, cfg!(windows))
        ),
        claude_desktop: serde_json::to_string_pretty(&desktop).unwrap_or_default(),
        url,
        token,
    }
}

/// `path` as one argument of a command line: in double quotes, and on macOS and Linux with
/// what a shell still reads inside them escaped. Windows paths cannot hold a quote, and
/// their backslashes are meant as they are.
fn quoted(path: &str, windows: bool) -> String {
    let mut out = String::from("\"");
    for c in path.chars() {
        if !windows && matches!(c, '"' | '\\' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// For `kinwell-design mcp-stdio [--port N]`: call this from `main` before opening any window,
/// and exit when it returns. Writes nothing but protocol messages to stdout.
pub fn run_stdio(arguments: &[String]) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let (arguments, check_only) = match arguments {
        [rest @ .., last] if last == "--check" => (rest, true),
        all => (all, false),
    };
    let port = match arguments {
        [] => crate::server::DEFAULT_PORT,
        [flag, port] if flag == "--port" => port.parse()?,
        _ => return Err("usage: kinwell-design mcp-stdio [--port N] [--check]".into()),
    };
    let token = access_token(&SystemStore::default());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    if check_only {
        let probe = match token {
            Ok(token) => runtime.block_on(crate::stdio::probe(port, token)),
            Err(_) => Probe::NoToken,
        };
        println!("{}", probe.word());
        return Ok(());
    }
    runtime.block_on(crate::stdio::run(port, token?))
}

#[cfg(test)]
mod tests {
    use super::quoted;

    #[test]
    fn a_program_path_stays_one_argument() {
        let windows = r"C:\Program Files\Kinwell Design\kinwell-design.exe";
        assert_eq!(quoted(windows, true), format!("\"{windows}\""));
        assert_eq!(
            quoted("/Users/a $b/`c`/\"d\"", false),
            r#""/Users/a \$b/\`c\`/\"d\"""#
        );
    }
}
