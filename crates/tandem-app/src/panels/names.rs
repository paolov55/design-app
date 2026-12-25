//! Every control has a name a screen reader can say.

use eframe::egui::{self, Pos2, Rect, accesskit, vec2};
use tandem_core::{LayerKind, TextEngine};

use super::*;

/// The controls drawn by `draw` that would be read out as nothing.
fn unnamed(editor: &mut Editor) -> Vec<String> {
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
