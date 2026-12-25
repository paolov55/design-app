//! What connected assistants have been doing, so the app can tell the person whether the
//! connection works.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use serde_json::Value;

use crate::tools::{ToolOutput, ToolRunner};

/// The name the app's own connection check gives, which is not an assistant.
pub(crate) const CHECK_NAME: &str = "kinwell-check";
const MAX_NAME: usize = 40;

/// The latest of each thing that has happened since connections were allowed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// What the last assistant to connect calls itself.
    pub client: Option<String>,
    pub connected: Option<Instant>,
    /// The last time one of its tools ran.
    pub used: Option<Instant>,
    /// The last time a request was turned away for a wrong or missing token.
    pub refused: Option<Instant>,
}

#[derive(Clone)]
pub(crate) struct Activity {
    seen: Arc<Mutex<Seen>>,
    /// Asks the UI thread to draw the news.
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Activity {
    pub(crate) fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            seen: Arc::default(),
            wake,
        }
    }

    pub(crate) fn seen(&self) -> Seen {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn clear(&self) {
        self.change(|seen| *seen = Seen::default());
    }

    fn change(&self, change: impl FnOnce(&mut Seen)) {
        change(&mut self.seen.lock().unwrap_or_else(PoisonError::into_inner));
        (self.wake)();
    }
}

/// The name to show for what a client calls itself.
fn shown_name(name: &str) -> String {
    match name {
        "claude-ai" => "Claude Desktop".into(),
        "claude-code" => "Claude Code".into(),
        // Whatever it sends ends up on screen: no line breaks, and not too much of it.
        other => other
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_NAME)
            .collect::<String>()
            .trim()
            .to_string(),
    }
}

/// Passes tool calls on, noting who connects and when.
pub(crate) struct Watched<R> {
    pub(crate) inner: R,
    pub(crate) activity: Activity,
}

impl<R: ToolRunner> ToolRunner for Watched<R> {
    async fn run(&self, name: &str, arguments: Value) -> ToolOutput {
        self.activity
            .change(|seen| seen.used = Some(Instant::now()));
        self.inner.run(name, arguments).await
    }

    async fn connected(&self, client: String) {
        if client == CHECK_NAME {
            return;
        }
        let name = shown_name(&client);
        self.activity.change(|seen| {
            seen.client = (!name.is_empty()).then_some(name);
            seen.connected = Some(Instant::now());
            // It got in, so an earlier refusal is put right.
            seen.refused = None;
        });
    }

    fn refused(&self) {
        self.activity
            .change(|seen| seen.refused = Some(Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Nothing;
    impl ToolRunner for Nothing {
        async fn run(&self, _: &str, _: Value) -> ToolOutput {
            ToolOutput::text("")
        }
    }

    #[tokio::test]
    async fn who_connected_and_when_is_noted() {
        let watched = Watched {
            inner: Nothing,
            activity: Activity::new(Arc::new(|| {})),
        };
        assert_eq!(watched.activity.seen(), Seen::default());
        watched.refused();
        assert!(watched.activity.seen().refused.is_some());
        watched.connected(CHECK_NAME.into()).await;
        assert_eq!(watched.activity.seen().connected, None);
        watched.connected("claude-ai".into()).await;
        let seen = watched.activity.seen();
        assert_eq!(seen.client.as_deref(), Some("Claude Desktop"));
        assert_eq!((seen.used, seen.refused), (None, None));
        watched.run("get_design", Value::Null).await;
        assert!(watched.activity.seen().used.is_some());
        let long = format!("Some\nTool {}", "x".repeat(100));
        watched.connected(long).await;
        let name = watched.activity.seen().client.unwrap();
        assert!(name.starts_with("SomeTool x") && name.chars().count() <= MAX_NAME);
        watched.activity.clear();
        assert_eq!(watched.activity.seen(), Seen::default());
    }
}
