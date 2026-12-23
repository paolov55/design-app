//! The interface the app implements, and the channel that carries calls to its UI thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc;
use std::time::Duration;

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
