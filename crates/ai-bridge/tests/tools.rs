mod support;

use std::time::Duration;

use ai_bridge::stub::StubDocument;
use ai_bridge::tools::{Part, ToolOutput, ToolRunner, catalogue};
use ai_bridge::{DesignHost, HostError, Snapshot};
use serde_json::{Value, json};

fn text(output: &ToolOutput) -> &str {
    match &output.parts[0] {
        Part::Text { text } => text,
        Part::Png { .. } => panic!("expected text"),
    }
}

async fn design(app: &ai_bridge::HostHandle) -> Snapshot {
    serde_json::from_str(text(&app.run("get_design", Value::Null).await)).unwrap()
}

async fn edit(app: &ai_bridge::HostHandle, commands: Value) -> ToolOutput {
    app.run(
        "edit_design",
        json!({ "summary": "test", "commands": commands }),
    )
    .await
}

fn placement(s: &Snapshot, layer: &str, format: u64) -> ai_bridge::model::PlacementInfo {
    let layer = s.layers.iter().find(|l| l.name == layer).unwrap();
    layer
        .placements
        .iter()
        .find(|p| p.format == format)
        .unwrap()
        .clone()
}

#[tokio::test]
async fn an_all_formats_move_skips_formats_with_their_own_position() {
    let app = support::app();
    let start = design(&app).await;
    let headline = start
        .layers
        .iter()
        .find(|l| l.name == "Headline")
        .unwrap()
        .id;

    let out = edit(
        &app,
        json!([{ "op": "set_geometry", "layer": headline, "format": 2,
                                  "scope": "one", "y": 400 }]),
    )
    .await;
    assert!(!out.is_error, "{}", text(&out));
    let moved = design(&app).await;
    assert_eq!(placement(&moved, "Headline", 2).y, 400.0);
    assert_eq!(
        placement(&moved, "Headline", 1),
        placement(&start, "Headline", 1)
    );

    let out = edit(
        &app,
        json!([{ "op": "set_geometry", "layer": headline, "format": 1, "x": 140 }]),
    )
    .await;
    assert!(text(&out).contains("Story kept its own position."));
    let after = design(&app).await;
    assert_eq!(placement(&after, "Headline", 1).x, 140.0);
    assert_eq!(
        placement(&after, "Headline", 2).x,
        placement(&moved, "Headline", 2).x
    );
}

#[tokio::test]
async fn a_batch_is_one_undo_step_and_is_all_or_nothing() {
    let app = support::app();
    let start = design(&app).await;

    let out = edit(
        &app,
        json!([
            { "op": "add_layer", "kind": "text", "format": 1, "text": "50% off",
              "x": 90, "y": 820, "width": 600, "height": 90 },
            { "op": "set_background", "color": "#202020" },
        ]),
    )
    .await;
    assert!(!out.is_error, "{}", text(&out));
    assert_eq!(design(&app).await.layers.len(), start.layers.len() + 1);

    let out = edit(
        &app,
        json!([
            { "op": "set_background", "color": "#FF0000" },
            { "op": "delete_layer", "layer": 999 },
        ]),
    )
    .await;
    assert!(out.is_error);
    assert!(
        text(&out).contains("command 1: there is no layer 999"),
        "{}",
        text(&out)
    );
    assert_eq!(design(&app).await.formats[0].background.hex(), "#202020");

    assert!(!app.run("undo_ai_edit", json!({})).await.is_error);
    let undone = design(&app).await;
    assert_eq!(undone.layers, start.layers);
    assert_eq!(undone.formats, start.formats);
    assert!(!app.run("redo_ai_edit", json!({})).await.is_error);
    assert_eq!(design(&app).await.layers.len(), start.layers.len() + 1);
}

#[tokio::test]
async fn the_persons_own_steps_are_not_undone() {
    let app = support::app();
    app.call(|host| {
        host.apply(
            &[ai_bridge::EditCommand::RenameLayer {
                layer: 4,
                name: "Mine".into(),
            }],
            "Rename layer",
        )
    })
    .await
    .unwrap()
    .unwrap();
    let out = app.run("undo_ai_edit", Value::Null).await;
    assert!(out.is_error);
    assert!(design(&app).await.undo_label.is_some());
}

#[tokio::test]
async fn bad_input_is_explained_and_changes_nothing() {
    let app = support::app();
    let start = design(&app).await;
    let layer = start.layers[0].id;
    for commands in [
        json!([]),
        json!([{ "op": "set_style", "layer": layer, "style": { "fill": "red" } }]),
        json!([{ "op": "set_style", "layer": layer, "style": { "colour": "#ff0000" } }]),
        json!([{ "op": "set_style", "layer": layer, "style": { "opacity": 40 } }]),
        json!([{ "op": "set_style", "layer": layer, "scope": "one", "style": { "opacity": 0.5 } }]),
        json!([{ "op": "set_text", "layer": layer, "text": "not a text layer" }]),
        json!([{ "op": "add_format", "name": "Huge", "width": 100000, "height": 10 }]),
        json!([{ "op": "delete_format", "format": 1 }, { "op": "delete_format", "format": 2 }]),
        json!([{ "op": "delete_layer", "layer": layer },
               { "op": "rename_layer", "layer": layer, "name": "gone" }]),
    ] {
        let out = edit(&app, commands.clone()).await;
        assert!(out.is_error, "accepted {commands}");
    }
    assert_eq!(design(&app).await, start);
}

#[tokio::test]
async fn render_returns_a_picture_of_every_format() {
    let app = support::app();
    let out = app.run("render_design", json!({ "max_side": 480 })).await;
    let pictures: Vec<_> = out
        .parts
        .iter()
        .filter_map(|p| match p {
            Part::Png { data } => Some(data),
            Part::Text { .. } => None,
        })
        .collect();
    assert_eq!(pictures.len(), 2);
    assert!(pictures[0].starts_with("iVBOR"), "not a PNG");
}

#[tokio::test]
async fn a_call_the_app_never_picks_up_does_not_run_later() {
    let (handle, mut pump) = ai_bridge::host::channel(|| {});
    let handle = handle.with_timeout(Duration::from_millis(20));
    let result = handle.call(|host| host.undo()).await;
    assert_eq!(result, Err(HostError::Busy));
    let mut document = StubDocument::new();
    let before = document.snapshot();
    assert_eq!(pump.pump(&mut document), 1);
    assert_eq!(document.snapshot(), before);
}

#[test]
fn every_tool_has_an_object_schema() {
    for tool in catalogue() {
        assert_eq!(tool.input_schema["type"], "object", "{}", tool.name);
        let schema = tool.input_schema.to_string();
        assert!(!schema.contains("$ref"), "{} has references", tool.name);
    }
}

#[tokio::test]
async fn app_commands_and_pictures_are_checked_before_the_app_sees_them() {
    let app = support::app();
    for bad in [
        json!({ "op": "app", "format": 1, "command": "delete" }),
        json!({ "op": "app", "format": 1,
                "command": { "command": "scale_lengths", "id": 3, "factor": 1e30 } }),
        json!({ "op": "app", "format": 99, "command": { "command": "rename" } }),
        json!({ "op": "add_image", "picture": 1, "format": 1 }),
        // Layer 3 of the stand-in is not a photo, and is checked before the values.
        json!({ "op": "adjust_photo", "layer": 3, "photo": { "brightness": 10 } }),
    ] {
        let out = edit(&app, json!([bad])).await;
        assert!(out.is_error, "{}", text(&out));
        assert!(text(&out).starts_with("Nothing was changed. command 0"));
    }
    // A host that offers none of the optional abilities says so.
    for (tool, arguments) in [
        ("list_app_commands", json!({})),
        ("list_templates", json!({})),
        ("export_design", json!({})),
        ("view_picture", json!({ "picture": 1 })),
    ] {
        assert!(app.run(tool, arguments).await.is_error, "{tool}");
    }
}
