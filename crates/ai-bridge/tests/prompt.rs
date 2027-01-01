//! The prompt box against a mock of the model API. No key, no network.

mod support;

use ai_bridge::agent::{PromptError, PromptEvent, PromptSession, PromptSettings};
use ai_bridge::tools::ToolRunner;
use anthropic::transport::mock::MockHttpClient;
use anthropic::types::beta::messages::BetaMessage;
use serde_json::{Value, json};

fn call(id: &str, name: &str, input: Value) -> BetaMessage {
    let block = json!({ "type": "tool_use", "id": id, "name": name, "input": input });
    BetaMessage::mock(
        serde_json::from_value::<anthropic::types::beta::messages::BetaMessageContentParam>(json!(
            [block]
        ))
        .unwrap(),
    )
}

#[tokio::test]
async fn a_prompt_edits_the_design_and_shows_the_model_the_result() {
    let api = MockHttpClient::new();
    api.push_message(call(
        "t1",
        "edit_design",
        json!({ "summary": "Black background", "commands": [
            { "op": "set_background", "color": "#000000" }] }),
    ));
    api.push_message(call("t2", "render_design", json!({ "format": 1 })));
    api.push_message(BetaMessage::mock("Done."));
    api.push_message(BetaMessage::mock("Still here."));
    let app = support::app();
    let mut session = PromptSession::with_client(api.client(), &PromptSettings::default());

    let mut events = Vec::new();
    session
        .send("make it black", &app, |e| events.push(e))
        .await
        .unwrap();
    assert!(events.contains(&PromptEvent::Working("Black background".into())));
    assert!(events.contains(&PromptEvent::Said("Done.".into())));
    assert!(
        app.run("get_design", Value::Null)
            .await
            .parts
            .iter()
            .any(|p| matches!(
        p, ai_bridge::tools::Part::Text { text } if text.contains("#000000")))
    );

    session.send("thanks", &app, |_| {}).await.unwrap();
    let requests = api.requests();
    let first = requests[0].json();
    assert_eq!(first["model"], "claude-opus-5-6");
    assert_eq!(first["output_config"]["effort"], "medium");
    assert_eq!(first["fallbacks"], "default");
    assert_eq!(first["tools"].as_array().unwrap().len(), 12);
    assert!(
        requests[0]
            .header("anthropic-beta")
            .unwrap()
            .contains("server-side-fallback")
    );

    let shown = requests[2].json();
    let last = shown["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["content"][0]["type"], "tool_result");
    assert_eq!(last["content"][0]["content"][1]["type"], "image");
    assert_eq!(
        last["content"][0]["content"][1]["source"]["media_type"],
        "image/png"
    );

    // History is only ever added to.
    let follow_up = requests[3].json();
    let earlier = shown["messages"].as_array().unwrap();
    assert_eq!(
        &follow_up["messages"].as_array().unwrap()[..earlier.len()],
        &earlier[..]
    );
}

#[tokio::test]
async fn service_errors_are_told_in_words_the_person_can_act_on() {
    let app = support::app();
    let cases = [
        (403, "permission_error", "no", "may not use this model"),
        (404, "not_found_error", "model: x", "not available"),
        (402, "billing_error", "pay", "out of credit"),
        (
            400,
            "invalid_request_error",
            "Your credit balance is too low",
            "out of credit",
        ),
        (
            400,
            "invalid_request_error",
            "prompt is too long: 9 tokens",
            "new conversation",
        ),
        (413, "request_too_large", "too big", "new conversation"),
        (429, "rate_limit_error", "slow down", "Wait a minute"),
        (529, "overloaded_error", "busy", "Wait a moment"),
        (500, "api_error", "fault", "Wait a moment"),
        (
            400,
            "invalid_request_error",
            "something else",
            "something else",
        ),
    ];
    for (status, kind, message, told) in cases {
        let api = MockHttpClient::new();
        let body = json!({ "type": "error", "error": { "type": kind, "message": message } });
        // More than once, as the client tries again by itself.
        for _ in 0..4 {
            api.push_json(status, body.to_string());
        }
        let mut session = PromptSession::with_client(api.client(), &PromptSettings::default());
        let error = session.send("hi", &app, |_| {}).await.unwrap_err();
        assert!(
            error.to_string().contains(told),
            "{status} {message}: {error}"
        );
    }
}

#[tokio::test]
async fn a_rejected_key_is_reported_and_the_conversation_is_unchanged() {
    let api = MockHttpClient::new();
    api.push_json(
        401,
        r#"{"type":"error","error":{"type":"authentication_error","message":"bad key"}}"#,
    );
    api.push_message(BetaMessage::mock("Hi."));
    let app = support::app();
    let mut session = PromptSession::with_client(api.client(), &PromptSettings::default());

    let error = session.send("first", &app, |_| {}).await.unwrap_err();
    assert!(matches!(error, PromptError::BadKey), "{error}");
    session.send("second", &app, |_| {}).await.unwrap();
    let messages = api.last_request().json()["messages"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(messages, 1);
}
