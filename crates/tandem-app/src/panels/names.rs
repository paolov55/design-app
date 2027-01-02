//! Every control has a name a screen reader can say.

use eframe::egui::{self, Pos2, Rect, accesskit, vec2};
use tandem_core::{LayerKind, TextEngine};

use super::*;

/// Everything on the editor's screen, as a screen reader gets it.
fn nodes(editor: &mut Editor) -> Vec<(accesskit::NodeId, accesskit::Node)> {
    let ctx = egui::Context::default();
    crate::theme::apply(&ctx);
    ctx.enable_accesskit();
    let mut icons = Icons::default();
    let mut canvas = Canvas::default();
    let mut state = PanelState::default();
    let mut actions = Vec::new();
    let mut found = Vec::new();
    // The first pass only lays things out.
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 1400.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            egui::Panel::top("header").show(ui, |ui| {
                header(ui, editor, &mut icons, &mut actions);
            });
            egui::Panel::top("context").show(ui, |ui| {
                context_bar(ui, editor, &mut icons, &mut state);
            });
            egui::Panel::bottom("status").show(ui, |ui| {
                status_bar(ui, editor, &mut canvas, &mut actions);
            });
            egui::Panel::left("tools").show(ui, |ui| {
                tool_rail(ui, editor, &mut icons, &mut actions);
            });
            egui::Panel::left("layers")
                .default_size(264.0)
                .show(ui, |ui| {
                    left_panel(
                        ui,
                        editor,
                        &mut canvas,
                        &mut icons,
                        &mut state,
                        &mut actions,
                    );
                });
            egui::Panel::right("inspector")
                .default_size(280.0)
                .show(ui, |ui| {
                    inspector(
                        ui,
                        editor,
                        &mut canvas,
                        &mut icons,
                        &mut state,
                        &mut actions,
                    );
                });
            egui::CentralPanel::default().show(ui, |ui| {
                scope_bar(
                    ui,
                    editor,
                    &mut canvas,
                    &mut icons,
                    &mut state,
                    &mut actions,
                );
            });
        });
        output.textures_delta.clear();
        if let Some(update) = output.platform_output.accesskit_update {
            found = update.nodes;
        }
    }
    found
}

/// The controls that would be read out as nothing.
fn unnamed(editor: &mut Editor) -> Vec<String> {
    nodes(editor)
        .iter()
        .filter(|(_, node)| node.supports_action(accesskit::Action::Focus))
        .filter(|(_, node)| {
            let silent = node.label().is_none_or(str::is_empty)
                && node.value().is_none_or(str::is_empty)
                && node.labelled_by().is_empty();
            // Without a role it is not said what can be done with it, and a
            // lone sign is read out as its shape.
            silent || node.role() == accesskit::Role::Unknown || node.label() == Some("✖")
        })
        .map(|(_, node)| format!("{:?}", (node.role(), node.label(), node.bounds())))
        .collect()
}

#[test]
fn every_control_of_the_editor_has_a_name() {
    let mut editor = Editor::new(crate::sample::document(), TextEngine::bundled_only());
    assert_eq!(
        unnamed(&mut editor),
        Vec::<String>::new(),
        "with nothing selected"
    );
    for kind in [LayerKind::Text, LayerKind::Rect] {
        let layers = editor.doc.layers.iter();
        let id = layers.rev().find(|l| l.kind == kind).map(|l| l.id);
        editor.selection = id.into_iter().collect();
        assert_eq!(
            unnamed(&mut editor),
            Vec::<String>::new(),
            "with a {kind:?}"
        );
    }
}

#[test]
fn the_comments_list_and_its_crosses_have_names() {
    let mut editor = Editor::new(crate::sample::document(), TextEngine::bundled_only());
    let format = editor.doc.formats[0].id;
    editor.run_step([tandem_core::Command::AddComment {
        format,
        x: 10.0,
        y: 10.0,
        text: "Bigger".into(),
    }]);
    editor.tool = crate::editor::Tool::Comment;
    assert_eq!(unnamed(&mut editor), Vec::<String>::new());
}

#[test]
fn a_difference_is_marked_when_the_formats_have_no_room_for_columns() {
    use tandem_core::{Command, Rect as DocRect, Scope};
    let mut editor = Editor::new(crate::sample::document(), TextEngine::bundled_only());
    while editor.doc.formats.len() < 6 {
        let name = format!("Extra {}", editor.doc.formats.len());
        editor.run_step([Command::AddFormat {
            name,
            width: 1200,
            height: 628,
        }]);
    }
    let layer = editor.doc.layers.last().unwrap();
    let (id, name) = (layer.id, layer.name.clone());
    let story = editor.doc.formats[1].id;
    let at = editor.rect(id, story).unwrap();
    editor.active = story;
    editor.scope = Scope::Format;
    editor.run_step([Command::SetRect {
        id,
        rect: DocRect::new(at.x + 20.0, at.y, at.w, at.h),
    }]);
    editor.scope = Scope::All;
    editor.active = editor.doc.formats[0].id;
    let said = format!("{name} in Story: own change");
    let nodes = nodes(&mut editor);
    assert!(
        nodes.iter().any(|(_, n)| n.label() == Some(said.as_str())),
        "{said}"
    );
}

#[test]
fn going_through_the_panel_with_tab_changes_nothing() {
    let ctx = egui::Context::default();
    crate::theme::apply(&ctx);
    let mut editor = Editor::new(crate::sample::document(), TextEngine::bundled_only());
    let mut icons = Icons::default();
    let mut canvas = Canvas::default();
    let mut state = PanelState::default();
    let mut actions = Vec::new();
    let mut focused_on = Vec::new();
    for turn in 0..80 {
        let events = (turn % 2 == 1).then_some(egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 1400.0))),
            events: events.into_iter().collect(),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            egui::Panel::right("inspector")
                .default_size(280.0)
                .show(ui, |ui| {
                    inspector(
                        ui,
                        &mut editor,
                        &mut canvas,
                        &mut icons,
                        &mut state,
                        &mut actions,
                    );
                });
        });
        output.textures_delta.clear();
        // As the app does at the end of a frame.
        if !ctx.text_edit_focused() {
            editor.commit();
        }
        focused_on.push((turn, editor.history_position()));
        if editor.history_position() > 0 {
            break;
        }
    }
    let said = ctx
        .memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id));
    assert_eq!(
        editor.history_position(),
        0,
        "a step after {focused_on:?}, now on {:?}",
        said.map(|r| r.rect)
    );
}
