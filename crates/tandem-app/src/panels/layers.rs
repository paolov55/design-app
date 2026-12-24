//! The list of layers.

use eframe::egui::{self, Color32, Rect, RichText, Sense, Stroke, pos2, vec2};
use tandem_core::{Command, LayerId, LayerKind, Scope, Value};

use crate::editor::Editor;
use crate::icons::{Icon, Icons};
use crate::theme;

use super::*;

fn kind_icon(kind: LayerKind) -> Icon {
    match kind {
        LayerKind::Rect => Icon::Rectangle,
        LayerKind::Ellipse => Icon::Ellipse,
        LayerKind::Text => Icon::Text,
        LayerKind::Path => Icon::Pen,
        LayerKind::Image => Icon::Image,
    }
}

pub(super) fn layers(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    state: &mut PanelState,
) {
    heading(ui, "Layers");
    let format = editor.active;
    // Top layer first.
    let list: Vec<(LayerId, String, LayerKind, bool, bool, bool, bool)> = editor
        .doc
        .layers
        .iter()
        .rev()
        .map(|l| {
            (
                l.id,
                l.name.clone(),
                l.kind,
                l.props(format).visible,
                l.locked,
                l.is_custom(format),
                l.clipped,
            )
        })
        .collect();
    if list.is_empty() {
        ui.label(RichText::new("No layers yet").color(theme::DIM));
        return;
    }
    let mut rows: Vec<(LayerId, Rect)> = Vec::new();
    egui::ScrollArea::vertical()
        .id_salt("layers")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (id, name, kind, visible, locked, custom, clipped) in list {
                let selected = editor.selection.contains(&id);
                let fill = match (selected, editor.scope) {
                    (false, _) => Color32::TRANSPARENT,
                    (true, Scope::All) => theme::SELECTED_ALL,
                    (true, Scope::Format) => theme::SELECTED_THIS,
                };
                let (rect, response) = row(ui, fill);
                rows.push((id, rect));
                let cell = |from_right: f32| {
                    Rect::from_center_size(
                        pos2(rect.right() - from_right, rect.center().y),
                        vec2(20.0, 20.0),
                    )
                };
                let eye = ui.interact(cell(14.0), response.id.with("eye"), Sense::click());
                let lock = ui.interact(cell(36.0), response.id.with("lock"), Sense::click());
                let color = if visible { theme::TEXT } else { theme::DIM };
                // Clipped layers sit indented, with an arrow down to their mask.
                let indent = if clipped { 14.0 } else { 0.0 };
                if clipped {
                    let at = pos2(rect.left() + 9.0, rect.center().y);
                    let line = Stroke::new(1.0, theme::DIM);
                    for from in [vec2(0.0, -6.0), vec2(-3.0, 0.0), vec2(3.0, 0.0)] {
                        ui.painter()
                            .line_segment([at + from, at + vec2(0.0, 3.0)], line);
                    }
                }
                let icon_at = Rect::from_center_size(
                    pos2(rect.left() + 14.0 + indent, rect.center().y),
                    vec2(16.0, 16.0),
                );
                icons.paint(ui.painter(), icon_at, kind_icon(kind), 15.0, theme::DIM);
                let eye_icon = if visible { Icon::Eye } else { Icon::EyeOff };
                icons.paint(ui.painter(), eye.rect, eye_icon, 15.0, theme::DIM);
                if locked || response.hovered() || lock.hovered() {
                    let lock_icon = if locked { Icon::Lock } else { Icon::Unlock };
                    icons.paint(ui.painter(), lock.rect, lock_icon, 14.0, theme::DIM);
                }
                if custom {
                    ui.painter().circle_filled(
                        pos2(rect.right() - 54.0, rect.center().y),
                        3.5,
                        theme::LOCAL,
                    );
                }
                let name_rect = Rect::from_min_max(
                    pos2(rect.left() + 28.0 + indent, rect.top() + 3.0),
                    pos2(rect.right() - 62.0, rect.bottom() - 3.0),
                );
                if let Some(new) =
                    name_field(ui, state, Renamed::Layer(id), name_rect, &name, color)
                {
                    editor.run_step([Command::Rename { id, name: new }]);
                }

                if eye.clicked() {
                    let target = editor.target();
                    editor.change(|doc, _| {
                        let _ = Command::Set {
                            id,
                            value: Value::Visible(!visible),
                        }
                        .apply(doc, target);
                    });
                    editor.commit();
                } else if lock.clicked() {
                    editor.run_step([Command::SetLocked {
                        id,
                        locked: !locked,
                    }]);
                } else if response.clicked() {
                    let additive = ui.input(|i| i.modifiers.shift || i.modifiers.command);
                    if additive {
                        match editor.selection.iter().position(|s| *s == id) {
                            Some(i) => {
                                editor.selection.remove(i);
                            }
                            None => editor.selection.push(id),
                        }
                    } else {
                        editor.selection = vec![id];
                    }
                }
                if response.double_clicked() {
                    state.renaming = Some((Renamed::Layer(id), name.clone(), true));
                }
                if response.drag_started() {
                    state.dragged_layer = Some(id);
                }
            }
        });

    // Dragging a row changes the stacking order.
    let Some(dragged) = state.dragged_layer else {
        return;
    };
    let (pointer, down) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.primary_down()));
    let slot = pointer.map(|p| rows.iter().filter(|(_, r)| r.center().y < p.y).count());
    if let (Some(slot), Some((_, first))) = (slot, rows.first()) {
        let y = match rows.get(slot) {
            Some((_, r)) => r.top(),
            None => rows[rows.len() - 1].1.bottom(),
        };
        ui.painter()
            .hline(first.x_range(), y, Stroke::new(2.0, theme::SHARED));
        if !down {
            let from = rows.iter().position(|(id, _)| *id == dragged);
            if let Some(from) = from {
                // The list runs from the top of the stack to the bottom.
                let row_index = if slot > from { slot - 1 } else { slot };
                if row_index != from {
                    let to = rows.len() - 1 - row_index;
                    editor.run_step([Command::MoveLayer { id: dragged, to }]);
                }
            }
        }
    }
    if !down {
        state.dragged_layer = None;
    }
}
