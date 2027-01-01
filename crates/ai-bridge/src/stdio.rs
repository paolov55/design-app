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
use crate::server::{Challenge, Hello, ToolCall, proof};
use crate::tools::{ToolOutput, ToolRunner};

struct OpenApp {
    http: reqwest::Client,
    port: u16,
    token: String,
}

const NOT_REACHABLE: &str =
    "Kinwell Design is not reachable. Open it and turn on \"Allow AI connections\".";
const NOT_THE_APP: &str = "Nothing was sent: what answers on Kinwell Design's port did not show \
     that it knows the access token. Ask the person to quit and reopen this assistant, as the \
     token may have been renewed, and if that does not help to restart Kinwell Design.";

impl ToolRunner for OpenApp {
    async fn run(&self, name: &str, arguments: Value) -> ToolOutput {
        let call = ToolCall {
            name: name.to_owned(),
            arguments,
        };
        match self.is_the_app().await {
            Ok(true) => {}
            Ok(false) => return ToolOutput::error(NOT_THE_APP),
            Err(_) => return ToolOutput::error(NOT_REACHABLE),
        }
        let sent = self
            .http
            .post(self.address("tool"))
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
            Err(_) => ToolOutput::error(NOT_REACHABLE),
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
        Ok(Self { http, port, token })
    }

    fn address(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}/{path}", self.port)
    }

    /// Whether what listens on the port already knows the token, as the app does. Asked
    /// before every request that carries it.
    async fn is_the_app(&self) -> Result<bool, reqwest::Error> {
        let mut bytes = [0u8; 16];
        if getrandom::fill(&mut bytes).is_err() {
            return Ok(false);
        }
        let nonce: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let expected = proof(&self.token, self.port, &nonce);
        let answer = self
            .http
            .post(self.address("prove"))
            .timeout(Duration::from_secs(5))
            .json(&Challenge { nonce })
            .send()
            .await?;
        let proved = answer.status().is_success() && answer.text().await? == expected;
        if !proved {
            // Knocks without the token, so that the app, if it is the one with another
            // token, can tell the person an assistant was turned away.
            let _ = self.http.post(self.address("hello")).send().await;
        }
        Ok(proved)
    }

    /// `None` when what answers is not the app.
    async fn hello(&self, client: String) -> Result<Option<reqwest::StatusCode>, reqwest::Error> {
        if !self.is_the_app().await? {
            return Ok(None);
        }
        let sent = self
            .http
            .post(self.address("hello"))
            .timeout(Duration::from_secs(5))
            .bearer_auth(&self.token)
            .json(&Hello { client })
            .send()
            .await?;
        Ok(Some(sent.status()))
    }
}

/// Whether the open app answers on `port` and accepts the token.
pub async fn probe(port: u16, token: String) -> Probe {
    let Ok(app) = OpenApp::new(port, token) else {
        return Probe::Unreachable;
    };
    match app.hello(CHECK_NAME.into()).await {
        Ok(Some(status)) if status.is_success() => Probe::Works,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::McpServer;
    use std::sync::Mutex;

    /// Something on the port that answers every request, and keeps what it was sent.
    async fn impostor(seen: Arc<Mutex<Vec<String>>>) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
            let headers = format!("{} {:?}", request.uri().path(), request.headers());
            seen.lock().unwrap().push(headers);
            async { "0".repeat(64) }
        });
        tokio::spawn(async move { axum::serve(listener, app).await });
        port
    }

    struct Nothing;

    impl ToolRunner for Nothing {
        async fn run(&self, _: &str, _: Value) -> ToolOutput {
            ToolOutput::text("ran")
        }
    }

    #[tokio::test]
    async fn the_token_goes_only_to_what_already_knows_it() {
        let token = "t".repeat(64);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let port = impostor(seen.clone()).await;
        let other = OpenApp::new(port, token.clone()).unwrap();
        let output = other.run("get_design", Value::Null).await;
        assert!(output.is_error);
        assert_eq!(probe(port, token.clone()).await, Probe::Refused);
        {
            let seen = seen.lock().unwrap();
            assert!(!seen.is_empty());
            // Not under any header.
            let clean = |r: &String| !r.contains(&token) && !r.contains("authorization");
            assert!(seen.iter().all(clean), "{seen:?}");
        }

        let server = McpServer::start(0, &token, Arc::new(Nothing))
            .await
            .unwrap();
        let port = server.address().port();
        let app = OpenApp::new(port, token.clone()).unwrap();
        assert!(!app.run("get_design", Value::Null).await.is_error);
        assert_eq!(probe(port, token).await, Probe::Works);
        // Renewed since this helper started.
        let stale = OpenApp::new(port, "s".repeat(64)).unwrap();
        assert!(stale.run("get_design", Value::Null).await.is_error);
    }

    #[test]
    fn a_proof_is_only_good_for_its_own_port_and_question() {
        let one = proof("token", 1, "nonce");
        assert_eq!(one.len(), 64);
        assert_ne!(one, proof("token", 2, "nonce"));
        assert_ne!(one, proof("token", 1, "other"));
        assert_ne!(one, proof("other", 1, "nonce"));
    }
}
