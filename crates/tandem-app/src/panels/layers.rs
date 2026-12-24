//! The list of layers.

use eframe::egui::{self, Color32, Rect, RichText, Sense, Stroke, pos2, vec2};
use tandem_core::{Command, GroupId, LayerId, LayerKind, Scope, Value};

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
        LayerKind::Adjustment => Icon::Opacity,
    }
}

/// One line of the list: a layer, or the header of a group.
#[derive(Clone)]
enum Item {
    Layer {
        id: LayerId,
        name: String,
        kind: LayerKind,
        visible: bool,
        locked: bool,
        custom: bool,
        clipped: bool,
    },
    Group {
        id: GroupId,
        name: String,
        members: Vec<LayerId>,
        open: bool,
    },
}

struct Line {
    item: Item,
    /// The groups around it, outermost first.
    path: Vec<GroupId>,
}

/// The list from the top of the stack down, leaving out what closed groups hold.
fn lines(editor: &Editor, state: &PanelState) -> Vec<Line> {
    let doc = &editor.doc;
    let format = editor.active;
    let mut out = Vec::new();
    let mut inside: Vec<GroupId> = Vec::new();
    for l in doc.layers.iter().rev() {
        let path = doc.group_chain(l.group);
        let shared = inside.iter().zip(&path).take_while(|(a, b)| a == b).count();
        let hidden = |depth: usize| path[..depth].iter().any(|g| state.collapsed.contains(g));
        for depth in shared..path.len() {
            let Some(group) = doc.group(path[depth]) else {
                continue;
            };
            if !hidden(depth) {
                out.push(Line {
                    item: Item::Group {
                        id: group.id,
                        name: group.name.clone(),
                        members: doc.group_members(group.id),
                        open: !state.collapsed.contains(&group.id),
                    },
                    path: path[..depth].to_vec(),
                });
            }
        }
        if !hidden(path.len()) {
            out.push(Line {
                item: Item::Layer {
                    id: l.id,
                    name: l.name.clone(),
                    kind: l.kind,
                    visible: l.props(format).visible,
                    locked: l.locked,
                    custom: l.is_custom(format),
                    clipped: l.clipped,
                },
                path: path.clone(),
            });
        }
        inside = path;
    }
    out
}

/// How far each level of grouping is indented.
const INDENT: f32 = 14.0;

fn fill_of(editor: &Editor, selected: bool) -> Color32 {
    match (selected, editor.scope) {
        (false, _) => Color32::TRANSPARENT,
        (true, Scope::All) => theme::SELECTED_ALL,
        (true, Scope::Format) => theme::SELECTED_THIS,
    }
}

/// A click on a row, adding to the selection with Shift or Ctrl.
fn select(ui: &egui::Ui, editor: &mut Editor, ids: &[LayerId]) {
    let additive = ui.input(|i| i.modifiers.shift || i.modifiers.command);
    if !additive {
        editor.selection = ids.to_vec();
        return;
    }
    let held = ids.iter().all(|id| editor.selection.contains(id));
    editor.selection.retain(|s| !ids.contains(s));
    if !held {
        editor.selection.extend_from_slice(ids);
    }
}

pub(super) fn layers(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    heading(ui, "Layers");
    let list = lines(editor, state);
    if list.is_empty() {
        ui.label(RichText::new("No layers yet").color(theme::DIM));
        return;
    }
    let mut rows: Vec<Rect> = Vec::new();
    egui::ScrollArea::vertical()
        .id_salt("layers")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for line in &list {
                let inset = line.path.len() as f32 * INDENT;
                let rect = match line.item.clone() {
                    Item::Layer {
                        id,
                        name,
                        kind,
                        visible,
                        locked,
                        custom,
                        clipped,
                    } => {
                        let fill = fill_of(editor, editor.selection.contains(&id));
                        let (rect, response) = row(ui, fill);
                        let cell = |from_right: f32| {
                            Rect::from_center_size(
                                pos2(rect.right() - from_right, rect.center().y),
                                vec2(20.0, 20.0),
                            )
                        };
                        let eye = ui.interact(cell(14.0), response.id.with("eye"), Sense::click());
                        let lock =
                            ui.interact(cell(36.0), response.id.with("lock"), Sense::click());
                        let color = if visible { theme::TEXT } else { theme::DIM };
                        // Clipped layers sit indented, with an arrow down to their mask.
                        let indent = inset + if clipped { 14.0 } else { 0.0 };
                        if clipped {
                            let at = pos2(rect.left() + 9.0 + inset, rect.center().y);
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
                            editor.entered = line.path.last().copied();
                            select(ui, editor, &[id]);
                        }
                        if response.double_clicked() {
                            state.renaming = Some((Renamed::Layer(id), name.clone(), true));
                        }
                        if response.secondary_clicked() && !editor.selection.contains(&id) {
                            editor.entered = line.path.last().copied();
                            editor.selection = vec![id];
                        }
                        response.context_menu(|ui| {
                            if ui.button("Rename").clicked() {
                                state.renaming = Some((Renamed::Layer(id), name.clone(), true));
                                ui.close();
                            }
                            ui.separator();
                            context_menu(ui, editor, actions);
                        });
                        if response.drag_started() {
                            state.dragged_layer = Some(id);
                        }
                        rect
                    }
                    Item::Group {
                        id,
                        name,
                        members,
                        open,
                    } => {
                        let selected = members.iter().all(|m| editor.selection.contains(m));
                        let (rect, response) = row(ui, fill_of(editor, selected));
                        let cell = |x: f32| {
                            Rect::from_center_size(pos2(x, rect.center().y), vec2(20.0, 20.0))
                        };
                        let arrow = ui.interact(
                            cell(rect.left() + 8.0 + inset),
                            response.id.with("open"),
                            Sense::click(),
                        );
                        let eye = ui.interact(
                            cell(rect.right() - 14.0),
                            response.id.with("eye"),
                            Sense::click(),
                        );
                        let lock = ui.interact(
                            cell(rect.right() - 36.0),
                            response.id.with("lock"),
                            Sense::click(),
                        );
                        let format = editor.active;
                        let all = |test: &dyn Fn(&tandem_core::Layer) -> bool| {
                            members
                                .iter()
                                .filter_map(|m| editor.doc.layer(*m))
                                .all(test)
                        };
                        let visible = !all(&|l| !l.props(format).visible);
                        let locked = all(&|l| l.locked);
                        let color = if visible { theme::TEXT } else { theme::DIM };
                        let chevron = if open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        };
                        icons.paint(ui.painter(), arrow.rect, chevron, 14.0, theme::DIM);
                        let eye_icon = if visible { Icon::Eye } else { Icon::EyeOff };
                        icons.paint(ui.painter(), eye.rect, eye_icon, 15.0, theme::DIM);
                        if locked || response.hovered() || lock.hovered() {
                            let lock_icon = if locked { Icon::Lock } else { Icon::Unlock };
                            icons.paint(ui.painter(), lock.rect, lock_icon, 14.0, theme::DIM);
                        }
                        let name_rect = Rect::from_min_max(
                            pos2(rect.left() + 22.0 + inset, rect.top() + 3.0),
                            pos2(rect.right() - 62.0, rect.bottom() - 3.0),
                        );
                        if let Some(new) =
                            name_field(ui, state, Renamed::Group(id), name_rect, &name, color)
                        {
                            editor.run_step([Command::RenameGroup { id, name: new }]);
                        }

                        if arrow.clicked() {
                            if !state.collapsed.remove(&id) {
                                state.collapsed.insert(id);
                            }
                        } else if eye.clicked() {
                            editor.run_step(members.iter().map(|m| Command::Set {
                                id: *m,
                                value: Value::Visible(!visible),
                            }));
                        } else if lock.clicked() {
                            editor.run_step(members.iter().map(|m| Command::SetLocked {
                                id: *m,
                                locked: !locked,
                            }));
                        } else if response.clicked() {
                            editor.entered = line.path.last().copied();
                            select(ui, editor, &members);
                        }
                        if response.double_clicked() {
                            state.renaming = Some((Renamed::Group(id), name.clone(), true));
                        }
                        if response.secondary_clicked() && !selected {
                            editor.entered = line.path.last().copied();
                            editor.selection = members.clone();
                        }
                        response.context_menu(|ui| {
                            if ui.button("Rename").clicked() {
                                state.renaming = Some((Renamed::Group(id), name.clone(), true));
                                ui.close();
                            }
                            ui.separator();
                            context_menu(ui, editor, actions);
                        });
                        if response.drag_started() {
                            state.dragged_group = Some(id);
                        }
                        rect
                    }
                };
                rows.push(rect);
            }
        });
    drop_row(ui, editor, state, &list, &rows);
}

/// Dragging a row changes the stacking order. Where the pointer is across the
/// row says how many groups deep a layer lands.
fn drop_row(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    state: &mut PanelState,
    list: &[Line],
    rows: &[Rect],
) {
    if state.dragged_layer.is_none() && state.dragged_group.is_none() {
        return;
    }
    let (pointer, down) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.primary_down()));
    // What is being moved.
    let moving: Vec<LayerId> = match (state.dragged_group, state.dragged_layer) {
        (Some(group), _) => editor.doc.group_members(group),
        (None, Some(layer)) => vec![layer],
        (None, None) => Vec::new(),
    };
    if let (Some(p), Some(first)) = (pointer, rows.first()) {
        let slot = rows.iter().filter(|r| r.center().y < p.y).count();
        let y = match rows.get(slot) {
            Some(r) => r.top(),
            None => rows[rows.len() - 1].bottom(),
        };
        // The deepest a drop here can go: into the open group or beside the
        // row above. The shallowest: beside the row below.
        let above = slot.checked_sub(1).map(|i| &list[i]);
        let deepest: Vec<GroupId> = match above {
            Some(Line {
                item: Item::Group { id, open: true, .. },
                path,
            }) => path.iter().copied().chain([*id]).collect(),
            Some(line) => line.path.clone(),
            None => Vec::new(),
        };
        let shallowest = list.get(slot).map_or(0, |l| l.path.len());
        let across = ((p.x - first.left()) / INDENT).floor().max(0.0) as usize;
        let depth = across.clamp(shallowest.min(deepest.len()), deepest.len());
        let inset = depth as f32 * INDENT;
        let line = egui::Rangef::new(first.left() + inset, first.right());
        ui.painter().hline(line, y, Stroke::new(2.0, theme::SHARED));

        if !down {
            // Land just above the topmost layer of the rows below the line.
            let others: Vec<LayerId> = editor
                .doc
                .layers
                .iter()
                .map(|l| l.id)
                .filter(|id| !moving.contains(id))
                .collect();
            let under = list[slot..].iter().find_map(|line| match &line.item {
                Item::Layer { id, .. } => others.iter().position(|o| o == id),
                Item::Group { members, .. } => members
                    .iter()
                    .rev()
                    .find_map(|m| others.iter().position(|o| o == m)),
            });
            let to = under.map_or(0, |i| i + 1);
            if let Some(id) = state.dragged_group {
                editor.run_step([Command::MoveGroup { id, to }]);
            } else if let Some(id) = state.dragged_layer {
                let group = depth.checked_sub(1).map(|i| deepest[i]);
                let mut after = editor.doc.clone();
                let was = after.layer(id).and_then(|l| l.group);
                after.move_layer(id, to);
                // Dropping a row where it was is not an edit.
                let moved = !after.layers.iter().map(|l| l.id).eq(editor
                    .doc
                    .layers
                    .iter()
                    .map(|l| l.id));
                if moved || was != group {
                    editor.run_step([
                        Command::SetLayerGroup { id, group },
                        Command::MoveLayer { id, to },
                    ]);
                }
            }
        }
    }
    if !down {
        state.dragged_layer = None;
        state.dragged_group = None;
    }
}
