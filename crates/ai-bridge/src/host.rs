//! The interface the app implements, and the channel that carries calls to its UI thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::commands::EditCommand;
use crate::model::{FormatId, LayerId, Snapshot};

/// A rendered format.
pub struct Rendered {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ApplyReport {
    pub revision: u64,
    pub created_layers: Vec<LayerId>,
    pub created_formats: Vec<FormatId>,
    /// Things worth knowing, such as "Story kept its own position."
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HostError {
    #[error("{0}")]
    Rejected(String),
    #[error("the app did not respond; it may be busy or showing a dialog. Nothing was changed")]
    Busy,
    #[error("the app is closing")]
    Closed,
}

/// Implemented by the app over its document and undo history.
pub trait DesignHost {
    fn snapshot(&mut self) -> Snapshot;

    /// Draws one format as PNG, scaled down so that neither side exceeds `max_side`.
    fn render(&mut self, format: FormatId, max_side: u32) -> Result<Rendered, HostError>;

    /// Applies an already validated batch as ONE undo step named `label`.
    /// On error the document must be left as it was.
    fn apply(&mut self, commands: &[EditCommand], label: &str) -> Result<ApplyReport, HostError>;

    fn undo(&mut self) -> Result<(), HostError>;
    fn redo(&mut self) -> Result<(), HostError>;

    // The rest is optional: a host offers what its app can do.

    /// The assistant is being given the whole design: the ids it has are now this one's.
    fn design_read(&mut self) {}

    /// Fails when another design was opened after the assistant last read one, as
    /// the ids it holds could mean other things in this one.
    fn same_design(&mut self) -> Result<(), HostError> {
        Ok(())
    }

    /// Draws one slide of a carousel, counted from 0, as PNG.
    fn render_slide(
        &mut self,
        _format: FormatId,
        _slide: u32,
        _max_side: u32,
    ) -> Result<Rendered, HostError> {
        Err(unavailable())
    }

    /// The JSON schema of the commands accepted by `EditCommand::App`.
    fn app_commands(&mut self) -> Option<serde_json::Value> {
        None
    }

    /// Everything about one layer that the snapshot leaves out.
    fn layer_details(&mut self, _layer: LayerId) -> Result<serde_json::Value, HostError> {
        Err(unavailable())
    }

    /// Draws one of the snapshot's pictures as PNG.
    fn picture(&mut self, _picture: u64, _max_side: u32) -> Result<Rendered, HostError> {
        Err(unavailable())
    }

    /// Writes the formats (all of them if none are named) to the folder the person
    /// chose for the AI.
    /// `settings` are the app's own export settings; none means its usual ones.
    fn export(
        &mut self,
        _formats: &[FormatId],
        _settings: Option<&serde_json::Value>,
    ) -> Result<Exported, HostError> {
        Err(unavailable())
    }

    /// Writes one version of the design for each row, changing nothing in the design.
    fn make_versions(&mut self, _versions: &Versions) -> Result<Exported, HostError> {
        Err(unavailable())
    }

    fn templates(&mut self) -> Result<Vec<TemplateInfo>, HostError> {
        Err(unavailable())
    }

    /// Fills an empty design from a template, as one undo step named `label`.
    fn start_from_template(&mut self, _template: &str, _label: &str) -> Result<(), HostError> {
        Err(unavailable())
    }
}

fn unavailable() -> HostError {
    HostError::Rejected("this app cannot do that".into())
}

/// The rows that `make_versions` fills the design with.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Versions {
    /// The names of the columns: each fills every {{name}} written in a text, and
    /// every layer of that name.
    pub columns: Vec<String>,
    /// One version each, its cells in the order of `columns`.
    pub rows: Vec<Vec<String>>,
    /// Format ids. Leave out to make every format.
    #[serde(default)]
    pub formats: Vec<u64>,
    /// File types, sizes and quality, as for export_design.
    #[serde(default)]
    pub settings: Option<serde_json::Value>,
    /// Make a text smaller where its words outgrow the room they had. On unless
    /// set to false.
    #[serde(default)]
    pub shrink: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exported {
    pub files: Vec<String>,
    /// Such as what a file type could not keep.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateInfo {
    pub name: String,
    pub title: String,
    pub about: String,
    /// How many slides, for a carousel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slides: Option<u32>,
}

type Job = Box<dyn FnOnce(&mut dyn DesignHost) + Send>;

const WAITING: u8 = 0;
const RUNNING: u8 = 1;
const ABANDONED: u8 = 2;

/// Used from the server and prompt threads. Cheap to clone.
#[derive(Clone)]
pub struct HostHandle {
    jobs: mpsc::Sender<Job>,
    wake: Arc<dyn Fn() + Send + Sync>,
    timeout: Duration,
}

/// Held by the UI thread.
pub struct HostPump {
    jobs: mpsc::Receiver<Job>,
}

/// `wake` must make the UI thread call [`HostPump::pump`] soon,
/// for egui `ctx.request_repaint()`.
pub fn channel(wake: impl Fn() + Send + Sync + 'static) -> (HostHandle, HostPump) {
    let (sender, receiver) = mpsc::channel();
    let handle = HostHandle {
        jobs: sender,
        wake: Arc::new(wake),
        timeout: Duration::from_secs(15),
    };
    (handle, HostPump { jobs: receiver })
}

impl HostPump {
    /// Runs every waiting call. Returns how many ran.
    pub fn pump(&mut self, host: &mut dyn DesignHost) -> usize {
        let mut ran = 0;
        while let Ok(job) = self.jobs.try_recv() {
            job(host);
            ran += 1;
        }
        ran
    }
}

impl HostHandle {
    /// How long to wait for the UI thread to pick a call up.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Runs `work` on the UI thread. A call that times out is never run afterwards.
    pub async fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut dyn DesignHost) -> T + Send + 'static,
    ) -> Result<T, HostError> {
        let state = Arc::new(AtomicU8::new(WAITING));
        let (reply, mut answer) = oneshot::channel();
        let claimed = state.clone();
        let job: Job = Box::new(move |host| {
            if claimed
                .compare_exchange(WAITING, RUNNING, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                let _ = reply.send(work(host));
            }
        });
        self.jobs.send(job).map_err(|_| HostError::Closed)?;
        (self.wake)();

        // If the caller gives up (the request is cancelled), a job still waiting must not run.
        let _guard = AbandonOnDrop(state.clone());
        match tokio::time::timeout(self.timeout, &mut answer).await {
            Ok(result) => result.map_err(|_| HostError::Closed),
            Err(_) => {
                if state
                    .compare_exchange(WAITING, ABANDONED, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    Err(HostError::Busy)
                } else {
                    // Already running: wait, so the outcome reported is the real one.
                    answer.await.map_err(|_| HostError::Closed)
                }
            }
        }
    }
}

struct AbandonOnDrop(Arc<AtomicU8>);

impl Drop for AbandonOnDrop {
    fn drop(&mut self) {
        let _ = self
            .0
            .compare_exchange(WAITING, ABANDONED, Ordering::SeqCst, Ordering::SeqCst);
    }
}
