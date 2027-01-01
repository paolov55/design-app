//! The local server. It only exists while the person has turned it on.
//!
//! Protection: bound to 127.0.0.1; every request needs the secret token; requests from web
//! pages (which carry an `Origin` header) and with a foreign `Host` are refused. While the
//! app is closed another program could listen on its port, so the app's own bridge sends the
//! token only after `/prove` has shown that what answers already knows it.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tandem_i18n::{tr, trf};

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use hmac::{Hmac, KeyInit as _, Mac as _};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::mcp::DesignServer;
use crate::tools::{ToolOutput, ToolRunner};

pub const DEFAULT_PORT: u16 = 47615;
const MAX_BODY: usize = 4 * 1024 * 1024;
const MIN_TOKEN_LEN: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(
        "{}",
        trf!(
            "port {port} is already in use, possibly by another Kinwell Design window",
            port = .0
        )
    )]
    PortInUse(u16),
    #[error("{}", tr("the access token is too short"))]
    WeakToken,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Body of the private `/tool` endpoint used by the stdio bridge.
#[derive(Serialize, Deserialize)]
pub(crate) struct ToolCall {
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

/// Body of `/prove`: the one request without the token. It asks the app to show that it
/// knows it.
#[derive(Serialize, Deserialize)]
pub(crate) struct Challenge {
    pub nonce: String,
}

const MAX_NONCE: usize = 128;

/// What only someone who knows `token` can answer to `nonce`. The port is part of it, so
/// that the answer of an app on another port cannot be passed on.
pub(crate) fn proof(token: &str, port: u16, nonce: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(token.as_bytes()).expect("any length of key");
    mac.update(format!("kinwell-design {port} {nonce}").as_bytes());
    let bytes = mac.finalize().into_bytes();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct Guard {
    token: String,
    port: u16,
    bearer: String,
    hosts: [String; 2],
    /// Told of requests with a wrong or missing token.
    refused: Box<dyn Fn() + Send + Sync>,
}

/// Body of the private `/hello` endpoint: an assistant has connected to the stdio bridge,
/// or the app is checking that the bridge can reach it.
#[derive(Serialize, Deserialize)]
pub(crate) struct Hello {
    pub client: String,
}

/// A running server. Dropping it stops it.
pub struct McpServer {
    address: SocketAddr,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

impl McpServer {
    /// Starts listening. `port` 0 picks a free one. Must be called inside a tokio runtime.
    pub async fn start<R: ToolRunner>(
        port: u16,
        token: &str,
        runner: Arc<R>,
    ) -> Result<Self, StartError> {
        if token.len() < MIN_TOKEN_LEN {
            return Err(StartError::WeakToken);
        }
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .await
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::AddrInUse => StartError::PortInUse(port),
                _ => StartError::Io(e),
            })?;
        let address = listener.local_addr()?;
        let stop = CancellationToken::new();

        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .enforce_origin_validation()
            .with_max_request_body_bytes(MAX_BODY)
            .with_cancellation_token(stop.child_token());
        let handler_runner = runner.clone();
        let mcp = StreamableHttpService::new(
            move || Ok(DesignServer::new(handler_runner.clone())),
            Arc::new(LocalSessionManager::default()),
            config,
        );

        let for_guard = runner.clone();
        let guard = Arc::new(Guard {
            refused: Box::new(move || for_guard.refused()),
            token: token.to_owned(),
            port: address.port(),
            bearer: format!("Bearer {token}"),
            hosts: [
                format!("127.0.0.1:{}", address.port()),
                format!("localhost:{}", address.port()),
            ],
        });
        let app = Router::new()
            .route("/tool", post(tool::<R>))
            .route("/hello", post(hello::<R>))
            .with_state(runner)
            .nest_service("/mcp", mcp)
            .merge(
                Router::new()
                    .route("/prove", post(prove))
                    .with_state(guard.clone()),
            )
            .layer(DefaultBodyLimit::max(MAX_BODY))
            .layer(middleware::from_fn_with_state(guard, protect));

        let shutdown = stop.clone();
        let task = tokio::spawn(async move {
            // Returning drops the listener, and `select!` also cuts open connections.
            tokio::select! {
                _ = axum::serve(listener, app) => {}
                _ = shutdown.cancelled() => {}
            }
        });
        Ok(Self {
            address,
            stop,
            task,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The address an MCP client connects to.
    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.address)
    }

    /// Stops and waits until the port is free.
    pub async fn stop(mut self) {
        self.stop.cancel();
        let _ = (&mut self.task).await;
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn same_secret(a: &[u8], b: &[u8]) -> bool {
    // Compares every byte so that timing does not reveal how much matched.
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

async fn protect(State(guard): State<Arc<Guard>>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    if headers.contains_key(header::ORIGIN) {
        return (
            StatusCode::FORBIDDEN,
            "requests from web pages are not accepted",
        )
            .into_response();
    }
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    if !host.is_some_and(|host| guard.hosts.iter().any(|h| h == host)) {
        return (StatusCode::FORBIDDEN, "unexpected Host header").into_response();
    }
    let authorization = headers.get(header::AUTHORIZATION).map(|v| v.as_bytes());
    if request.uri().path() != "/prove"
        && !authorization.is_some_and(|a| same_secret(a, guard.bearer.as_bytes()))
    {
        (guard.refused)();
        return (StatusCode::UNAUTHORIZED, "missing or wrong access token").into_response();
    }
    next.run(request).await
}

async fn prove(State(guard): State<Arc<Guard>>, Json(challenge): Json<Challenge>) -> Response {
    if challenge.nonce.len() > MAX_NONCE {
        return StatusCode::BAD_REQUEST.into_response();
    }
    proof(&guard.token, guard.port, &challenge.nonce).into_response()
}

async fn tool<R: ToolRunner>(
    State(runner): State<Arc<R>>,
    Json(call): Json<ToolCall>,
) -> Json<ToolOutput> {
    Json(runner.run(&call.name, call.arguments).await)
}

async fn hello<R: ToolRunner>(
    State(runner): State<Arc<R>>,
    Json(hello): Json<Hello>,
) -> StatusCode {
    runner.connected(hello.client).await;
    StatusCode::NO_CONTENT
}
