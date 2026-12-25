//! AI access to a Kinwell design.
//!
//! Two ways in, one set of tools:
//! - an MCP server on 127.0.0.1 ([`server::McpServer`]), so an AI assistant can connect;
//! - an in-app prompt box that uses the person's own API key ([`agent::PromptSession`]).
//!
//! The app implements [`host::DesignHost`] and pumps a [`host::HostPump`] on its UI thread.
//! See README.md for the integration steps.

mod activity;
pub mod agent;
mod check;
pub mod commands;
pub mod host;
mod index;
pub mod mcp;
pub mod model;
pub mod secrets;
pub mod server;
pub mod service;
pub mod setup;
pub mod stdio;
#[cfg(feature = "stub")]
pub mod stub;
pub mod tools;

pub use activity::Seen;
pub use check::Probe;
pub use commands::{EditCommand, Scope};
pub use host::{
    ApplyReport, DesignHost, Exported, HostError, HostHandle, HostPump, Rendered, TemplateInfo,
    Versions,
};
pub use model::{Color, CommentInfo, FormatId, FormatInfo, LayerId, LayerInfo, Paint, Snapshot};
pub use service::{AiService, Connection, ServiceEvent};
