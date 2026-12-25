//! For assistants that start MCP servers as a child process (stdio), such as Claude Desktop.
//!
//! The app runs itself as `kinwell-design mcp-stdio --port N`; this forwards each tool call to the
//! already open app over the local port. Nothing but protocol messages may go to stdout.

use std::sync::Arc;
use std::time::Duration;

use rmcp::ServiceExt as _;
use serde_json::Value;

use crate::activity::CHECK_NAME;
use crate::check::Probe;
use crate::mcp::DesignServer;
use crate::server::{Hello, ToolCall};
use crate::tools::{ToolOutput, ToolRunner};

struct OpenApp {
    http: reqwest::Client,
    url: String,
    hello: String,
    token: String,
}

impl ToolRunner for OpenApp {
    async fn run(&self, name: &str, arguments: Value) -> ToolOutput {
        let call = ToolCall {
            name: name.to_owned(),
            arguments,
        };
        let sent = self
            .http
            .post(&self.url)
            .bearer_auth(&self.token)
            .json(&call)
            .send()
            .await;
        match sent {
            Ok(response) if response.status().is_success() => {
                response.json().await.unwrap_or_else(|e| {
                    ToolOutput::error(format!("unreadable reply from Kinwell Design: {e}"))
                })
            }
            Ok(response) => ToolOutput::error(format!(
                "Kinwell Design refused the request ({}). Copy the connection settings from it again.",
                response.status()
            )),
            Err(_) => ToolOutput::error(
                "Kinwell Design is not reachable. Open it and turn on \"Allow AI connections\".",
            ),
        }
    }

    async fn connected(&self, client: String) {
        // Only the app wants to know; the assistant carries on either way.
        let _ = self.hello(client).await;
    }
}

impl OpenApp {
    fn new(port: u16, token: String) -> Result<Self, reqwest::Error> {
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self {
            http,
            url: format!("http://127.0.0.1:{port}/tool"),
            hello: format!("http://127.0.0.1:{port}/hello"),
            token,
        })
    }

    async fn hello(&self, client: String) -> Result<reqwest::StatusCode, reqwest::Error> {
        let sent = self
            .http
            .post(&self.hello)
            .timeout(Duration::from_secs(5))
            .bearer_auth(&self.token)
            .json(&Hello { client })
            .send()
            .await?;
        Ok(sent.status())
    }
}

/// Whether the open app answers on `port` and accepts the token.
pub async fn probe(port: u16, token: String) -> Probe {
    let Ok(app) = OpenApp::new(port, token) else {
        return Probe::Unreachable;
    };
    match app.hello(CHECK_NAME.into()).await {
        Ok(status) if status.is_success() => Probe::Works,
        Ok(_) => Probe::Refused,
        Err(_) => Probe::Unreachable,
    }
}

/// Serves MCP on stdin and stdout until the assistant disconnects.
pub async fn run(port: u16, token: String) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let app = OpenApp::new(port, token)?;
    let service = DesignServer::new(Arc::new(app))
        .serve(rmcp::transport::stdio())
        .await?;
    service.waiting().await?;
    Ok(())
}
