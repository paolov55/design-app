//! The object the app holds, driven the way a UI loop would drive it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ai_bridge::agent::PromptSettings;
use ai_bridge::secrets::MemoryStore;
use ai_bridge::stub::StubDocument;
use ai_bridge::{AiService, DesignHost, ServiceEvent};
use anthropic::transport::mock::MockHttpClient;
use anthropic::types::beta::messages::{BetaMessage, BetaMessageContentParam};
use serde_json::json;

fn frames_until_finished(
    service: &mut AiService,
    document: &mut StubDocument,
) -> Vec<ServiceEvent> {
    let started = Instant::now();
    let mut events = Vec::new();
    while !events
        .iter()
        .any(|e| matches!(e, ServiceEvent::Finished(_)))
    {
        service.pump(document);
        events.extend(service.poll());
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "no end: {events:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    events
}

#[test]
fn a_prompt_runs_without_blocking_the_ui_thread() {
    let api = MockHttpClient::new();
    let block = json!({ "type": "tool_use", "id": "t1", "name": "edit_design", "input": {
        "summary": "black", "commands": [{ "op": "set_background", "color": "#000000" }] } });
    let content: BetaMessageContentParam = serde_json::from_value(json!([block])).unwrap();
    api.push_message(BetaMessage::mock(content));
    api.push_message(BetaMessage::mock("Done."));

    let mut service = AiService::with_store(|| {}, Arc::new(MemoryStore::default())).unwrap();
    let mut document = StubDocument::new();
    let settings = PromptSettings::default();
    assert!(
        service
            .send_prompt("x", &settings)
            .unwrap_err()
            .contains("API key")
    );

    service.use_client(api.client());
    service.send_prompt("make it black", &settings).unwrap();
    let events = frames_until_finished(&mut service, &mut document);
    assert_eq!(events.last(), Some(&ServiceEvent::Finished(Ok(()))));
    assert_eq!(document.snapshot().formats[0].background.hex(), "#000000");
    assert_eq!(document.snapshot().undo_label.as_deref(), Some("AI: black"));
    assert!(!service.is_busy());
}

/// A model API that never answers the first request and answers the second.
fn slow_then_fine() -> anthropic::Client {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (_held, _) = listener.accept().unwrap();
        let (mut second, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(second.try_clone().unwrap());
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            if line == "\r\n" {
                break;
            }
        }
        reader.read_exact(&mut vec![0; length]).unwrap();
        let body = serde_json::to_string(&BetaMessage::mock("Hi.")).unwrap();
        write!(
            second,
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
             connection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    anthropic::ClientBuilder::from_env()
        .api_key("test-key")
        .base_url(format!("http://{address}"))
        .max_retries(0)
        .build()
        .unwrap()
}

#[test]
fn a_prompt_can_be_stopped() {
    let mut service = AiService::with_store(|| {}, Arc::new(MemoryStore::default())).unwrap();
    service.use_client(slow_then_fine());
    let mut document = StubDocument::new();
    let settings = PromptSettings::default();

    service.send_prompt("first", &settings).unwrap();
    assert!(service.send_prompt("too soon", &settings).is_err());
    std::thread::sleep(Duration::from_millis(200)); // let the request reach the server
    service.cancel_prompt();
    assert_eq!(
        service.poll().last(),
        Some(&ServiceEvent::Finished(Err("Stopped.".into())))
    );

    service.send_prompt("second", &settings).unwrap();
    let events = frames_until_finished(&mut service, &mut document);
    assert_eq!(events.last(), Some(&ServiceEvent::Finished(Ok(()))));
}

#[test]
fn connections_are_off_until_allowed_and_the_token_is_kept() {
    let store = Arc::new(MemoryStore::default());
    let mut service = AiService::with_store(|| {}, store.clone()).unwrap();
    assert!(!service.connections_allowed());
    let first = service.allow_connections(0).unwrap();
    // Neither way of setting an assistant up writes the token anywhere.
    assert!(
        first.claude_code.contains("mcp-stdio --port "),
        "{}",
        first.claude_code
    );
    assert!(!first.claude_code.contains(&first.token));
    assert!(!first.claude_desktop.contains(&first.token));
    service.stop_connections();
    assert!(!service.connections_allowed());
    assert_eq!(service.allow_connections(0).unwrap().token, first.token);
    let renewed = service.reset_token().unwrap().unwrap();
    assert_ne!(renewed.token, first.token);
}
