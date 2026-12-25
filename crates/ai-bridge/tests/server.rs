//! The server as a real MCP client and as a hostile caller see it.

mod support;

use std::sync::{Arc, Mutex};

use ai_bridge::Probe;
use ai_bridge::secrets::{MemoryStore, access_token};
use ai_bridge::server::{McpServer, StartError};
use ai_bridge::stdio::probe;
use ai_bridge::tools::{ToolOutput, ToolRunner};
use rmcp::ServiceExt as _;
use rmcp::model::CallToolRequestParams;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use serde_json::json;

async fn start() -> (McpServer, String) {
    let token = access_token(&MemoryStore::default()).unwrap();
    let server = McpServer::start(0, &token, Arc::new(support::app()))
        .await
        .unwrap();
    (server, token)
}

#[tokio::test]
async fn an_mcp_client_reads_edits_and_sees_the_design() {
    let (server, token) = start().await;
    let config = StreamableHttpClientTransportConfig::with_uri(server.url()).auth_header(token);
    let client = ().serve(StreamableHttpClientTransport::from_config(config)).await.unwrap();

    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<_> = tools.iter().map(|t| t.name.to_string()).collect();
    assert_eq!(
        names,
        [
            "get_design",
            "render_design",
            "edit_design",
            "undo_ai_edit",
            "redo_ai_edit",
            "list_app_commands",
            "get_layer",
            "view_picture",
            "export_design",
            "make_versions",
            "list_templates",
            "start_from_template"
        ]
    );

    let edit = json!({ "summary": "darker", "commands": [
        { "op": "set_background", "color": "#000000" }] });
    let result = client
        .call_tool(
            CallToolRequestParams::new("edit_design")
                .with_arguments(edit.as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));

    let result = client
        .call_tool(CallToolRequestParams::new("render_design"))
        .await
        .unwrap();
    let images = result
        .content
        .iter()
        .filter(|c| c.as_image().is_some())
        .count();
    assert_eq!(images, 2);

    assert!(
        client
            .call_tool(CallToolRequestParams::new("format_disk"))
            .await
            .is_err()
    );
    client.cancel().await.unwrap();
    server.stop().await;
}

#[tokio::test]
async fn a_client_of_the_previous_protocol_version_can_connect() {
    let (server, token) = start().await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let post = |body: serde_json::Value| {
        http.post(server.url())
            .bearer_auth(&token)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-11-25")
            .json(&body)
            .send()
    };
    let reply = post(
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": { "name": "old", "version": "1" } } }),
    )
    .await
    .unwrap();
    assert!(reply.status().is_success());
    assert!(reply.text().await.unwrap().contains("\"2025-11-25\""));
    let reply = post(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await
        .unwrap();
    assert!(reply.text().await.unwrap().contains("edit_design"));
}

#[tokio::test]
async fn strangers_are_turned_away() {
    let (server, token) = start().await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let tool = format!("http://{}/tool", server.address());
    let body = json!({ "name": "get_design" });
    for url in [server.url(), tool.clone()] {
        let status = |request: reqwest::RequestBuilder| {
            let request = request.json(&body);
            async move { request.send().await.unwrap().status().as_u16() }
        };
        assert_eq!(status(http.post(&url)).await, 401);
        assert_eq!(
            status(http.post(&url).bearer_auth("0".repeat(64))).await,
            401
        );
        let web_page = http
            .post(&url)
            .bearer_auth(&token)
            .header("Origin", "https://evil.example");
        assert_eq!(status(web_page).await, 403);
        let rebound = http
            .post(&url)
            .bearer_auth(&token)
            .header("Host", "evil.example");
        assert_eq!(status(rebound).await, 403);
    }
    let reply = http
        .post(&tool)
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status().as_u16(), 200);
}

#[tokio::test]
async fn stopping_frees_the_port_and_a_busy_port_is_reported() {
    let (server, token) = start().await;
    let port = server.address().port();
    let second = McpServer::start(port, &token, Arc::new(support::app())).await;
    assert!(matches!(second, Err(StartError::PortInUse(p)) if p == port));
    server.stop().await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    assert!(
        http.post(format!("http://127.0.0.1:{port}/tool"))
            .send()
            .await
            .is_err()
    );
    let again = McpServer::start(port, &token, Arc::new(support::app())).await;
    assert!(again.is_ok());
    assert!(
        McpServer::start(0, "short", Arc::new(support::app()))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn an_assistant_that_uses_stdio_reaches_the_open_app() {
    let (server, token) = start().await;
    // cargo test builds the examples next to the test programs.
    let demo = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples")
        .join(format!("demo{}", std::env::consts::EXE_SUFFIX));
    let mut command = tokio::process::Command::new(demo);
    command.args(["stdio", &server.address().port().to_string(), &token]);
    let child = rmcp::transport::TokioChildProcess::new(command).unwrap();
    let client = ().serve(child).await.unwrap();
    let result = client
        .call_tool(CallToolRequestParams::new("get_design"))
        .await
        .unwrap();
    assert!(
        result.content[0]
            .as_text()
            .unwrap()
            .text
            .contains("Headline")
    );

    server.stop().await;
    let result = client
        .call_tool(CallToolRequestParams::new("get_design"))
        .await
        .unwrap();
    assert!(
        result.content[0]
            .as_text()
            .unwrap()
            .text
            .contains("Kinwell Design is not reachable")
    );
}

/// Notes who the server says has connected and how often someone was turned away.
struct Listening {
    app: ai_bridge::HostHandle,
    heard: Arc<Mutex<Vec<String>>>,
}

impl ToolRunner for Listening {
    async fn run(&self, name: &str, arguments: serde_json::Value) -> ToolOutput {
        self.app.run(name, arguments).await
    }

    async fn connected(&self, client: String) {
        self.heard.lock().unwrap().push(client);
    }

    fn refused(&self) {
        self.heard.lock().unwrap().push("refused".into());
    }
}

#[tokio::test]
async fn the_app_hears_who_connects_and_the_check_gets_through() {
    let token = access_token(&MemoryStore::default()).unwrap();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let runner = Listening {
        app: support::app(),
        heard: heard.clone(),
    };
    let server = McpServer::start(0, &token, Arc::new(runner)).await.unwrap();
    let port = server.address().port();
    let taken = || std::mem::take(&mut *heard.lock().unwrap());

    let config =
        StreamableHttpClientTransportConfig::with_uri(server.url()).auth_header(token.clone());
    let client = ().serve(StreamableHttpClientTransport::from_config(config)).await.unwrap();
    let said = taken();
    assert!(
        !said.is_empty() && !said.contains(&"refused".to_string()),
        "{said:?}"
    );
    client.cancel().await.unwrap();
    taken();

    assert_eq!(probe(port, token.clone()).await, Probe::Works);
    assert_eq!(taken(), ["kinwell-check"]);
    assert_eq!(probe(port, "0".repeat(64)).await, Probe::Refused);
    assert_eq!(taken(), ["refused"]);
    server.stop().await;
    assert_eq!(probe(port, token).await, Probe::Unreachable);
}
