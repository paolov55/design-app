//! Menu bar, context bar, tool rail, formats and layers, inspector, status bar.

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Key, Layout, Rect, RichText, Sense, Stroke,
    StrokeKind, pos2, vec2,
};
use tandem_core::presets::PRESETS;
use tandem_core::{
    Blend, Command, FormatId, LayerId, LayerKind, Prop, Rect as DocRect, Rgba, Scope, TextAlign,
    Value,
};

use crate::canvas::Canvas;
use crate::editor::{Align as AlignTo, Editor, Tool};
use crate::icons::{Icon, Icons};
use crate::theme;

/// Something a menu or button asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    New,
    Open,
    OpenSample,
    Save,
    SaveAs,
    PlaceImage,
    ReplaceImage,
    ExportAll,
    ExportFormat(FormatId),
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PasteInPlace,
    Duplicate,
    Delete,
    SelectAll,
    Deselect,
    Forward,
    Backward,
    Front,
    Back,
    Hide,
    Lock,
    ResetToShared,
    ApplyToAll,
    ToggleScope,
    ZoomIn,
    ZoomOut,
    Zoom100,
    FitAll,
    FitSelection,
    ToggleSafeZones,
    ToggleSnapping,
    TogglePanels,
    Shortcuts,
    CustomFormat,
}

/// Widget state that is not part of the document.
#[derive(Default)]
pub struct PanelState {
    renaming: Option<(Renamed, String, bool)>,
    dragged_layer: Option<LayerId>,
    font_filter: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Renamed {
    Layer(LayerId),
    Format(FormatId),
}

fn accent(scope: Scope) -> Color32 {
    match scope {
        Scope::All => theme::SHARED,
        Scope::Format => theme::LOCAL,
    }
}

// ----- menu bar ------------------------------------------------------------

fn item(ui: &mut egui::Ui, label: &str, keys: &str, enabled: bool) -> bool {
    let command = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    let button = egui::Button::new(label)
        .shortcut_text(keys.replace("Ctrl", command))
        .min_size(vec2(220.0, 0.0));
    let clicked = ui.add_enabled(enabled, button).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

pub fn menu_bar(ui: &mut egui::Ui, editor: &Editor, canvas: &Canvas, actions: &mut Vec<Action>) {
    let selected = !editor.selection.is_empty();
    ui.horizontal_centered(|ui| {
        ui.label(RichText::new("Tandem").font(theme::semibold(13.0)));
        ui.add_space(8.0);
        egui::MenuBar::new().ui(ui, |ui| {
            let mut act = |ui: &mut egui::Ui, label: &str, keys: &str, on: bool, action: Action| {
                if item(ui, label, keys, on) {
                    actions.push(action);
                }
            };
            ui.menu_button("File", |ui| {
                act(ui, "New", "Ctrl+N", true, Action::New);
                act(ui, "Open…", "Ctrl+O", true, Action::Open);
                act(ui, "Open sample", "", true, Action::OpenSample);
                ui.separator();
                act(ui, "Save", "Ctrl+S", true, Action::Save);
                act(ui, "Save as…", "Ctrl+Shift+S", true, Action::SaveAs);
                ui.separator();
                act(ui, "Place image…", "Ctrl+Shift+K", true, Action::PlaceImage);
                act(
                    ui,
                    "Export all formats…",
                    "Ctrl+Shift+E",
                    true,
                    Action::ExportAll,
                );
                ui.separator();
                act(ui, "Quit", "", true, Action::Quit);
            });
            ui.menu_button("Edit", |ui| {
                act(ui, "Undo", "Ctrl+Z", editor.can_undo(), Action::Undo);
                act(ui, "Redo", "Ctrl+Shift+Z", editor.can_redo(), Action::Redo);
                ui.separator();
                act(ui, "Cut", "Ctrl+X", selected, Action::Cut);
                act(ui, "Copy", "Ctrl+C", selected, Action::Copy);
                act(ui, "Paste", "Ctrl+V", true, Action::Paste);
                act(
                    ui,
                    "Paste in place",
                    "Ctrl+Shift+V",
                    true,
                    Action::PasteInPlace,
                );
                act(ui, "Duplicate", "Ctrl+D", selected, Action::Duplicate);
                act(ui, "Delete", "Del", selected, Action::Delete);
                ui.separator();
                act(ui, "Select all", "Ctrl+A", true, Action::SelectAll);
                act(ui, "Deselect", "Esc", selected, Action::Deselect);
            });
            ui.menu_button("Object", |ui| {
                act(ui, "Bring forward", "Ctrl+]", selected, Action::Forward);
                act(ui, "Send backward", "Ctrl+[", selected, Action::Backward);
                act(ui, "Bring to front", "]", selected, Action::Front);
                act(ui, "Send to back", "[", selected, Action::Back);
                ui.separator();
                act(ui, "Hide or show", "Ctrl+Shift+H", selected, Action::Hide);
                act(ui, "Lock or unlock", "Ctrl+Shift+L", selected, Action::Lock);
                ui.separator();
                act(ui, "Reset to shared", "", selected, Action::ResetToShared);
                act(ui, "Apply to all formats", "", selected, Action::ApplyToAll);
            });
            ui.menu_button("View", |ui| {
                act(ui, "Zoom in", "Ctrl+=", true, Action::ZoomIn);
                act(ui, "Zoom out", "Ctrl+-", true, Action::ZoomOut);
                act(ui, "Actual size", "Ctrl+1", true, Action::Zoom100);
                act(ui, "Fit all formats", "Ctrl+0", true, Action::FitAll);
                act(
                    ui,
                    "Fit selection",
                    "Shift+2",
                    selected,
                    Action::FitSelection,
                );
                ui.separator();
                let safe = if canvas.show_safe_zones {
                    "Hide safe zones"
                } else {
                    "Show safe zones"
                };
                act(ui, safe, "", true, Action::ToggleSafeZones);
                let snap = if canvas.snapping {
                    "Turn snapping off"
                } else {
                    "Turn snapping on"
                };
                act(ui, snap, "", true, Action::ToggleSnapping);
                act(ui, "Show or hide panels", "Tab", true, Action::TogglePanels);
            });
            ui.menu_button("Help", |ui| {
                act(ui, "Keyboard shortcuts", "", true, Action::Shortcuts);
            });
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let export = egui::Button::new(
                RichText::new("Export all")
                    .color(theme::ON_ACCENT)
                    .font(theme::semibold(12.5)),
            )
            .fill(theme::TEXT)
            .min_size(vec2(92.0, 28.0));
            if ui.add(export).clicked() {
                actions.push(Action::ExportAll);
            }
            let mark = if editor.dirty { "  •" } else { "" };
            let space = ui.available_width();
            ui.add_space((space / 2.0 - 80.0).max(8.0));
            ui.label(RichText::new(format!("{}{mark}", editor.title())).color(theme::DIM));
        });
    });
}

// ----- context bar ---------------------------------------------------------

pub fn context_bar(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    actions: &mut Vec<Action>,
) {
    ui.horizontal_centered(|ui| {
        // The scope switch comes first and never moves.
        let (rect, _) = ui.allocate_exact_size(vec2(272.0, 30.0), Sense::hover());
        ui.painter().rect_stroke(
            rect,
            7.0,
            Stroke::new(1.0, accent(editor.scope)),
            StrokeKind::Inside,
        );
        let half = vec2((rect.width() - 6.0) / 2.0, rect.height() - 6.0);
        for (i, (scope, icon, label)) in [
            (Scope::All, Icon::ScopeAll, "All formats"),
            (Scope::Format, Icon::ScopeOne, "This format"),
        ]
        .into_iter()
        .enumerate()
        {
            let at = Rect::from_min_size(rect.min + vec2(3.0 + i as f32 * half.x, 3.0), half);
            let response = ui.interact(at, ui.scope_id().with(("scope", i)), Sense::click());
            let on = editor.scope == scope;
            if on {
                ui.painter().rect_filled(at, 5.0, accent(scope));
            } else if response.hovered() {
                ui.painter().rect_filled(at, 5.0, theme::ROW_ACTIVE);
            }
            let color = if on { theme::ON_ACCENT } else { theme::DIM };
            let galley = ui
                .painter()
                .layout_no_wrap(label.into(), theme::semibold(12.0), color);
            let width = 16.0 + 6.0 + galley.size().x;
            let left = at.center().x - width / 2.0;
            let icon_at = Rect::from_min_size(pos2(left, at.center().y - 8.0), vec2(16.0, 16.0));
            icons.paint(ui.painter(), icon_at, icon, 16.0, color);
            ui.painter().galley(
                pos2(left + 22.0, at.center().y - galley.size().y / 2.0),
                galley,
                color,
            );
            if response.clicked() && !on {
                actions.push(Action::ToggleScope);
            }
        }
        ui.label(RichText::new("Q").small().color(theme::DIM))
            .on_hover_text("Tap Q to switch, or hold it to switch while held");
        ui.separator();

        // The most used properties of the selection.
        let format = editor.active;
        let Some(layer) = editor
            .selection
            .first()
            .and_then(|id| editor.doc.layer(*id))
        else {
            let hint = match editor.tool {
                Tool::Rect => "Drag to draw a rectangle. Shift for a square, Alt from the centre.",
                Tool::Ellipse => {
                    "Drag to draw an ellipse. Shift for a circle, Alt from the centre."
                }
                Tool::Text => "Click or drag inside a format to add text.",
                Tool::Format => "Drag on the canvas to make a new format.",
                Tool::Hand => "Drag to move the view.",
                Tool::Zoom => "Click to zoom in, Alt+click to zoom out, or drag an area.",
                _ => "Nothing selected",
            };
            ui.label(RichText::new(hint).color(theme::DIM));
            return;
        };
        let props = layer.props(format);
        let scale = layer.placements.get(&format).map_or(1.0, |p| p.scale);
        let kind = layer.kind;
        if kind != LayerKind::Image {
            ui.label(RichText::new("Fill").color(theme::DIM));
            let mut fill = props.fill;
            if ui.color_edit_button_srgba_unmultiplied(&mut fill).changed() {
                editor.set_selected(Value::Fill(fill));
            }
        }
        if kind == LayerKind::Text {
            let mut size = props.font_size * scale;
            if number(ui, "Size", &mut size, 1.0..=2000.0, 1.0, "") {
                editor.set_selected(Value::FontSize(size / scale));
            }
        }
        if matches!(kind, LayerKind::Rect | LayerKind::Image) {
            let mut radius = props.corner_radius * scale;
            if number(ui, "Radius", &mut radius, 0.0..=4000.0, 1.0, "") {
                editor.set_selected(Value::CornerRadius(radius / scale));
            }
        }
        let mut opacity = props.opacity * 100.0;
        if number(ui, "Opacity", &mut opacity, 0.0..=100.0, 1.0, "%") {
            editor.set_selected(Value::Opacity(opacity / 100.0));
        }
    });
}

/// A labelled number that can be typed or dragged.
fn number(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
    suffix: &str,
) -> bool {
    ui.add(
        egui::DragValue::new(value)
            .range(range)
            .speed(speed)
            .max_decimals(1)
            .prefix(format!("{label}  "))
            .suffix(suffix),
    )
    .changed()
}

// ----- tool rail -----------------------------------------------------------

pub fn tool_rail(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    actions: &mut Vec<Action>,
) {
    let tools = [
        Some((Tool::Move, Icon::Move, "Move (V)")),
        Some((Tool::Format, Icon::Format, "Format (F)")),
        None,
        Some((Tool::Text, Icon::Text, "Text (T)")),
        Some((Tool::Rect, Icon::Rectangle, "Rectangle (R or M)")),
        Some((Tool::Ellipse, Icon::Ellipse, "Ellipse (O)")),
        Some((Tool::Image, Icon::Image, "Place image (Ctrl+Shift+K)")),
        None,
        Some((Tool::Hand, Icon::Hand, "Hand (H, or hold Space)")),
        Some((Tool::Zoom, Icon::Zoom, "Zoom (Z)")),
    ];
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(4.0);
        for tool in tools {
            let Some((tool, icon, tip)) = tool else {
                ui.separator();
                continue;
            };
            if icons
                .button(ui, icon, 32.0, editor.tool == tool, tip)
                .clicked()
            {
                if tool == Tool::Image {
                    actions.push(Action::PlaceImage);
                } else {
                    editor.tool = tool;
                }
            }
        }
    });
}

// ----- formats and layers --------------------------------------------------

fn heading(ui: &mut egui::Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .font(theme::semibold(11.0))
            .color(theme::DIM),
    );
}

fn row(ui: &mut egui::Ui, fill: Color32) -> (Rect, egui::Response) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click_and_drag());
    let fill = if fill == Color32::TRANSPARENT && response.hovered() {
        theme::ROW_ACTIVE.linear_multiply(0.5)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
    (rect, response)
}

/// Draws the name of a row, or the field that renames it. Returns a new name.
fn name_field(
    ui: &mut egui::Ui,
    state: &mut PanelState,
    what: Renamed,
    rect: Rect,
    name: &str,
    color: Color32,
) -> Option<String> {
    if let Some((target, text, first)) = &mut state.renaming
        && *target == what
    {
        let response = ui.put(rect, egui::TextEdit::singleline(text));
        if std::mem::take(first) {
            response.request_focus();
            return None;
        }
        if response.lost_focus() {
            let new = text.trim().to_string();
            let cancelled = ui.input(|i| i.key_pressed(Key::Escape));
            state.renaming = None;
            return (!cancelled && !new.is_empty() && new != name).then_some(new);
        }
        return None;
    }
    ui.painter().with_clip_rect(rect).text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        name,
        FontId::proportional(12.5),
        color,
    );
    None
}

pub fn left_panel(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    formats(ui, editor, canvas, icons, state, actions);
    ui.separator();
    layers(ui, editor, icons, state);
}

fn formats(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        heading(ui, "Formats");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let plus = icons.button(ui, Icon::Plus, 22.0, false, "Add a format");
            egui::Popup::menu(&plus).show(|ui| {
                for (name, w, h) in PRESETS {
                    if ui.button(format!("{name}   {w} × {h}")).clicked() {
                        let made = editor.run_step([Command::AddFormat {
                            name: (*name).into(),
                            width: *w,
                            height: *h,
                        }]);
                        if let Some(id) = made.first() {
                            editor.active = *id;
                            canvas.fit_requested = true;
                        }
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Custom size…").clicked() {
                    actions.push(Action::CustomFormat);
                    ui.close();
                }
            });
        });
    });

    let list: Vec<(FormatId, String, u32, u32, usize)> = editor
        .doc
        .formats
        .iter()
        .map(|f| {
            let custom = editor
                .doc
                .layers
                .iter()
                .filter(|l| l.is_custom(f.id))
                .count();
            (f.id, f.name.clone(), f.width, f.height, custom)
        })
        .collect();
    let only = list.len() == 1;
    egui::ScrollArea::vertical()
        .id_salt("formats")
        .max_height(190.0)
        .show(ui, |ui| {
            for (id, name, w, h, custom) in list {
                let active = editor.active == id;
                let (rect, response) = row(
                    ui,
                    if active {
                        theme::ROW_ACTIVE
                    } else {
                        Color32::TRANSPARENT
                    },
                );
                if active {
                    let bar = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
                    ui.painter().rect_filled(bar, 1.0, accent(editor.scope));
                }
                // A thumbnail with the proportions of the format.
                let long = 16.0 / w.max(h) as f32;
                let thumb = Rect::from_center_size(
                    pos2(rect.left() + 16.0, rect.center().y),
                    vec2(w as f32 * long, h as f32 * long),
                );
                ui.painter().rect_stroke(
                    thumb,
                    2.0,
                    Stroke::new(1.0, theme::DIM),
                    StrokeKind::Inside,
                );
                let size = ui.painter().layout_no_wrap(
                    format!("{w}×{h}"),
                    FontId::proportional(11.0),
                    theme::DIM,
                );
                let right = rect.right() - 6.0;
                let pill_width = if custom > 0 { 24.0 } else { 0.0 };
                let size_at = pos2(
                    right - pill_width - size.size().x,
                    rect.center().y - size.size().y / 2.0,
                );
                let name_rect = Rect::from_min_max(
                    pos2(rect.left() + 32.0, rect.top() + 3.0),
                    pos2(size_at.x - 6.0, rect.bottom() - 3.0),
                );
                ui.painter().galley(size_at, size, theme::DIM);
                if custom > 0 {
                    let pill = Rect::from_center_size(
                        pos2(right - 9.0, rect.center().y),
                        vec2(18.0, 14.0),
                    );
                    ui.painter().rect_filled(pill, 7.0, theme::LOCAL);
                    ui.painter().text(
                        pill.center(),
                        egui::Align2::CENTER_CENTER,
                        custom.to_string(),
                        theme::semibold(10.0),
                        theme::ON_ACCENT,
                    );
                }
                if let Some(new) = name_field(
                    ui,
                    state,
                    Renamed::Format(id),
                    name_rect,
                    &name,
                    theme::TEXT,
                ) {
                    editor.run_step([Command::RenameFormat { id, name: new }]);
                }
                if response.clicked() {
                    editor.active = id;
                }
                if response.double_clicked() {
                    state.renaming = Some((Renamed::Format(id), name.clone(), true));
                }
                response.context_menu(|ui| {
                    if ui.button("Rename").clicked() {
                        state.renaming = Some((Renamed::Format(id), name.clone(), true));
                        ui.close();
                    }
                    if ui.button("Duplicate").clicked() {
                        editor.run_step([Command::DuplicateFormat { id }]);
                        canvas.fit_requested = true;
                        ui.close();
                    }
                    ui.menu_button("Change size", |ui| {
                        for (preset, w, h) in PRESETS {
                            if ui.button(format!("{preset}   {w} × {h}")).clicked() {
                                editor.run_step([Command::ResizeFormat {
                                    id,
                                    width: *w,
                                    height: *h,
                                }]);
                                canvas.fit_requested = true;
                                ui.close();
                            }
                        }
                    });
                    if ui.button("Export this format…").clicked() {
                        actions.push(Action::ExportFormat(id));
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(!only, egui::Button::new("Delete format"))
                        .clicked()
                    {
                        editor.run_step([Command::RemoveFormat { id }]);
                        canvas.fit_requested = true;
                        ui.close();
                    }
                });
            }
        });
}

fn kind_icon(kind: LayerKind) -> Icon {
    match kind {
        LayerKind::Rect => Icon::Rectangle,
        LayerKind::Ellipse => Icon::Ellipse,
        LayerKind::Text => Icon::Text,
        LayerKind::Image => Icon::Image,
    }
}

fn layers(ui: &mut egui::Ui, editor: &mut Editor, icons: &mut Icons, state: &mut PanelState) {
    heading(ui, "Layers");
    let format = editor.active;
    // Top layer first.
    let list: Vec<(LayerId, String, LayerKind, bool, bool, bool)> = editor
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
            for (id, name, kind, visible, locked, custom) in list {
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
                let icon_at = Rect::from_center_size(
                    pos2(rect.left() + 14.0, rect.center().y),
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
                    pos2(rect.left() + 28.0, rect.top() + 3.0),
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

// ----- inspector -----------------------------------------------------------

/// Marks a field whose value differs in this format.
fn dot(ui: &egui::Ui, response: &egui::Response, on: bool) {
    if on {
        ui.painter().circle_filled(
            response.rect.right_top() + vec2(-3.0, 3.0),
            3.5,
            theme::LOCAL,
        );
    }
}

fn field(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    overridden: bool,
    suffix: &str,
) -> bool {
    let response = ui.add_sized(
        vec2((ui.available_width()).min(120.0), 26.0),
        egui::DragValue::new(value)
            .range(range)
            .speed(1.0)
            .max_decimals(1)
            .prefix(format!("{label}  "))
            .suffix(suffix),
    );
    dot(ui, &response, overridden);
    response.changed()
}

/// Two number fields side by side.
fn pair(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui, &mut egui::Ui)) {
    ui.columns(2, |columns| {
        let (a, b) = columns.split_at_mut(1);
        add(&mut a[0], &mut b[0]);
    });
}

fn hex(c: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

pub fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let digits = text.trim().trim_start_matches('#');
    if !digits.is_ascii() {
        return None;
    }
    let full: String = match digits.len() {
        3 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 => digits.into(),
        _ => return None,
    };
    let byte = |i: usize| u8::from_str_radix(&full[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// Swatch and hex code for one color.
fn color_row(ui: &mut egui::Ui, label: &str, color: Rgba, overridden: bool) -> Option<Rgba> {
    let mut out = None;
    ui.horizontal(|ui| {
        let mut picked = color;
        if ui
            .color_edit_button_srgba_unmultiplied(&mut picked)
            .changed()
        {
            out = Some(picked);
        }
        let name = ui.label(label);
        dot(ui, &name, overridden);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let id = ui.scope_id().with((label, "hex"));
            let shown = if color[3] == 0 {
                "None".to_string()
            } else {
                hex(color)
            };
            let mut text = ui
                .data(|d| d.get_temp::<String>(id))
                .unwrap_or_else(|| shown.clone());
            let response = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .id(id)
                    .desired_width(64.0),
            );
            if response.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, text.clone()));
            } else {
                if response.lost_focus()
                    && let Some([r, g, b]) = parse_hex(&text)
                {
                    let alpha = if color[3] == 0 { 255 } else { color[3] };
                    out = Some([r, g, b, alpha]);
                }
                ui.data_mut(|d| d.remove::<String>(id));
            }
            if color[3] > 0 && ui.small_button("✖").on_hover_text("No color").clicked() {
                out = Some([color[0], color[1], color[2], 0]);
            }
        });
    });
    out
}

pub fn inspector(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            if editor.selection.is_empty() {
                format_inspector(ui, editor, canvas);
            } else {
                layer_inspector(ui, editor, icons, state, actions);
            }
        });
}

fn format_inspector(ui: &mut egui::Ui, editor: &mut Editor, canvas: &mut Canvas) {
    let id = editor.active;
    let Some(format) = editor.doc.format(id).cloned() else {
        return;
    };
    ui.label(RichText::new(&format.name).font(theme::semibold(13.0)));
    ui.separator();
    heading(ui, "Size");
    let mut width = format.width as f32;
    let mut height = format.height as f32;
    let mut changed = false;
    pair(ui, |a, b| {
        changed |= field(a, "W", &mut width, 16.0..=8192.0, false, "");
        changed |= field(b, "H", &mut height, 16.0..=8192.0, false, "");
    });
    if changed {
        editor.run(Command::ResizeFormat {
            id,
            width: width as u32,
            height: height as u32,
        });
    }
    egui::ComboBox::from_id_salt("preset")
        .selected_text("Presets")
        .width(ui.available_width() - 8.0)
        .show_ui(ui, |ui| {
            for (name, w, h) in PRESETS {
                if ui.button(format!("{name}   {w} × {h}")).clicked() {
                    editor.run_step([Command::ResizeFormat {
                        id,
                        width: *w,
                        height: *h,
                    }]);
                    canvas.fit_requested = true;
                }
            }
        });
    ui.separator();
    heading(ui, "Background");
    let color = editor.doc.background_of(id);
    if let Some(color) = color_row(ui, "Color", color, format.background.is_some()) {
        editor.run(Command::SetBackground { color });
    }
    ui.add_space(12.0);
    let note = match editor.scope {
        Scope::All => "Background changes apply to every format.",
        Scope::Format => "Background changes apply to this format only.",
    };
    ui.label(RichText::new(note).small().color(theme::DIM));
}

fn prop_name(prop: Prop) -> &'static str {
    match prop {
        Prop::Visible => "Visibility",
        Prop::Text => "Text",
        Prop::Asset => "Image",
        Prop::Fill => "Fill",
        Prop::Stroke | Prop::StrokeWidth => "Stroke",
        Prop::CornerRadius => "Radius",
        Prop::Opacity => "Opacity",
        Prop::BlendMode => "Blend mode",
        Prop::FontFamily => "Font",
        Prop::FontSize => "Font size",
        Prop::Bold => "Bold",
        Prop::Italic => "Italic",
        Prop::Align => "Alignment",
        Prop::LineHeight => "Line height",
    }
}

fn layer_inspector(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    let format = editor.active;
    let id = editor.selection[0];
    let count = editor.selection.len();
    let Some(layer) = editor.doc.layer(id).cloned() else {
        return;
    };
    let Some(placement) = layer.placements.get(&format).cloned() else {
        return;
    };
    let props = layer.props(format);
    let over = |p: Prop| placement.overrides.has(p);
    let scale = placement.scale.max(0.001);

    let title = if count > 1 {
        format!("{count} layers")
    } else {
        layer.name.clone()
    };
    ui.label(RichText::new(title).font(theme::semibold(13.0)));

    if count == 1 && layer.is_custom(format) {
        let mut what: Vec<&str> = Vec::new();
        if placement.custom {
            what.push("Position or size");
        }
        for p in Prop::ALL {
            if over(*p) && !what.contains(&prop_name(*p)) {
                what.push(prop_name(*p));
            }
        }
        egui::Frame::new()
            .fill(theme::SELECTED_THIS)
            .corner_radius(6.0)
            .inner_margin(8.0)
            .show(ui, |ui| {
                ui.label(format!(
                    "{} only for {}.",
                    what.join(", "),
                    editor.format_name(format)
                ));
                ui.horizontal(|ui| {
                    if ui
                        .link(RichText::new("Reset to shared").color(theme::LOCAL))
                        .clicked()
                    {
                        actions.push(Action::ResetToShared);
                    }
                    if ui
                        .link(RichText::new("Apply to all").color(theme::LOCAL))
                        .clicked()
                    {
                        actions.push(Action::ApplyToAll);
                    }
                });
            });
    }

    ui.separator();
    heading(ui, "Align");
    ui.horizontal(|ui| {
        for (how, icon, tip) in [
            (AlignTo::Left, Icon::AlignLeft, "Align left"),
            (AlignTo::HCenter, Icon::AlignHcenter, "Centre horizontally"),
            (AlignTo::Right, Icon::AlignRight, "Align right"),
            (AlignTo::Top, Icon::AlignTop, "Align top"),
            (AlignTo::VCenter, Icon::AlignVcenter, "Centre vertically"),
            (AlignTo::Bottom, Icon::AlignBottom, "Align bottom"),
        ] {
            if icons.button(ui, icon, 30.0, false, tip).clicked() {
                editor.align(how);
            }
        }
    });

    ui.separator();
    ui.horizontal(|ui| {
        heading(ui, "Layout");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let name = editor.format_name(format);
            ui.label(RichText::new(name).small().color(accent(editor.scope)));
        });
    });
    if let Some(shown) = editor.rect(id, format) {
        let placed = placement.rect;
        let (mut x, mut y, mut w, mut h) = (shown.x, shown.y, shown.w, shown.h);
        let mut moved = false;
        pair(ui, |a, b| {
            moved |= field(a, "X", &mut x, -20000.0..=20000.0, placement.custom, "");
            moved |= field(b, "Y", &mut y, -20000.0..=20000.0, placement.custom, "");
        });
        pair(ui, |a, b| {
            moved |= field(a, "W", &mut w, 1.0..=20000.0, false, "");
            if layer.kind == LayerKind::Text {
                b.add_enabled_ui(false, |b| field(b, "H", &mut h, 1.0..=20000.0, false, ""));
            } else {
                moved |= field(b, "H", &mut h, 1.0..=20000.0, false, "");
            }
        });
        if moved {
            let height = if layer.kind == LayerKind::Text {
                placed.h
            } else {
                h
            };
            editor.run(Command::SetRect {
                id,
                rect: DocRect::new(placed.x + x - shown.x, placed.y + y - shown.y, w, height),
            });
        }
        let unit = editor
            .doc
            .format(format)
            .map_or(1.0, |f| tandem_core::adapt::unit(f.size()));
        let mut percent = scale / unit * 100.0;
        let before = percent;
        if field(ui, "Scale", &mut percent, 5.0..=2000.0, false, "%") && before > 0.0 {
            editor.run(Command::ScaleLengths {
                id,
                factor: percent / before,
            });
        }
    }

    ui.separator();
    heading(ui, "Appearance");
    let mut opacity = props.opacity * 100.0;
    let mut radius = props.corner_radius * scale;
    let round = matches!(layer.kind, LayerKind::Rect | LayerKind::Image);
    let (mut set_opacity, mut set_radius) = (false, false);
    pair(ui, |a, b| {
        set_opacity = field(
            a,
            "Opacity",
            &mut opacity,
            0.0..=100.0,
            over(Prop::Opacity),
            "%",
        );
        if round {
            set_radius = field(
                b,
                "Radius",
                &mut radius,
                0.0..=4000.0,
                over(Prop::CornerRadius),
                "",
            );
        }
    });
    if set_opacity {
        editor.set_selected(Value::Opacity(opacity / 100.0));
    }
    if set_radius {
        editor.set_selected(Value::CornerRadius(radius / scale));
    }
    let mut blend = props.blend;
    ui.horizontal(|ui| {
        let label = ui.label("Blend");
        dot(ui, &label, over(Prop::BlendMode));
        egui::ComboBox::from_id_salt("blend")
            .selected_text(blend.label())
            .show_ui(ui, |ui| {
                for mode in Blend::ALL {
                    ui.selectable_value(&mut blend, mode, mode.label());
                }
            });
    });
    if blend != props.blend {
        editor.set_selected(Value::BlendMode(blend));
    }
    if layer.kind != LayerKind::Image
        && let Some(c) = color_row(ui, "Fill", props.fill, over(Prop::Fill))
    {
        editor.set_selected(Value::Fill(c));
    }
    let stroke_shown = if props.stroke_width > 0.0 {
        props.stroke
    } else {
        [props.stroke[0], props.stroke[1], props.stroke[2], 0]
    };
    if let Some(c) = color_row(ui, "Stroke", stroke_shown, over(Prop::Stroke)) {
        editor.set_selected(Value::Stroke(c));
        if c[3] > 0 && props.stroke_width <= 0.0 {
            editor.set_selected(Value::StrokeWidth(4.0));
        }
        if c[3] == 0 {
            editor.set_selected(Value::StrokeWidth(0.0));
        }
    }
    if props.stroke_width > 0.0 {
        let mut width = props.stroke_width * scale;
        if field(
            ui,
            "Width",
            &mut width,
            0.0..=500.0,
            over(Prop::StrokeWidth),
            "",
        ) {
            editor.set_selected(Value::StrokeWidth(width / scale));
        }
    }

    if layer.kind == LayerKind::Text {
        text_section(
            ui,
            editor,
            icons,
            state,
            &props,
            scale,
            &placement.overrides,
        );
    }
    if layer.kind == LayerKind::Image {
        ui.separator();
        heading(ui, "Image");
        if let Some(asset) = props.asset.and_then(|a| editor.doc.asset(a)) {
            ui.label(format!(
                "{}  {}×{}",
                asset.name,
                asset.width(),
                asset.height()
            ));
        }
        let button = ui.button("Replace image…");
        dot(ui, &button, over(Prop::Asset));
        if button.clicked() {
            actions.push(Action::ReplaceImage);
        }
    }
}

fn text_section(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    state: &mut PanelState,
    props: &tandem_core::Props,
    scale: f32,
    overrides: &tandem_core::props::Overrides,
) {
    let over = |p: Prop| overrides.has(p);
    ui.separator();
    heading(ui, "Text");
    let mut text = props.text.clone();
    let response = ui.add(
        egui::TextEdit::multiline(&mut text)
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    );
    dot(ui, &response, over(Prop::Text));
    if response.changed() {
        editor.set_selected(Value::Text(text));
    }

    let combo = egui::ComboBox::from_id_salt("font")
        .selected_text(&props.font_family)
        .width(ui.available_width() - 8.0)
        .height(360.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut state.font_filter).hint_text("Search fonts"));
            let wanted = state.font_filter.to_lowercase();
            let matches: Vec<String> = editor
                .text
                .families()
                .iter()
                .filter(|f| f.to_lowercase().contains(&wanted))
                .cloned()
                .collect();
            for family in matches {
                if ui
                    .selectable_label(family == props.font_family, &family)
                    .clicked()
                {
                    editor.set_selected(Value::FontFamily(family));
                    ui.close();
                }
            }
        });
    dot(ui, &combo.response, over(Prop::FontFamily));

    let mut size = props.font_size * scale;
    let mut leading = props.line_height;
    let (mut set_size, mut set_leading) = (false, false);
    pair(ui, |a, b| {
        set_size = field(a, "Size", &mut size, 1.0..=2000.0, over(Prop::FontSize), "");
        let response = b.add_sized(
            vec2(b.available_width().min(120.0), 26.0),
            egui::DragValue::new(&mut leading)
                .range(0.5..=4.0)
                .speed(0.01)
                .max_decimals(2)
                .prefix("Line  "),
        );
        dot(b, &response, over(Prop::LineHeight));
        set_leading = response.changed();
    });
    if set_size {
        editor.set_selected(Value::FontSize(size / scale));
    }
    if set_leading {
        editor.set_selected(Value::LineHeight(leading));
    }
    ui.horizontal(|ui| {
        let bold = icons.button(ui, Icon::Bold, 28.0, props.bold, "Bold (Ctrl+B)");
        dot(ui, &bold, over(Prop::Bold));
        if bold.clicked() {
            editor.set_selected(Value::Bold(!props.bold));
        }
        let italic = icons.button(ui, Icon::Italic, 28.0, props.italic, "Italic (Ctrl+I)");
        dot(ui, &italic, over(Prop::Italic));
        if italic.clicked() {
            editor.set_selected(Value::Italic(!props.italic));
        }
        ui.separator();
        for (align, icon, tip) in [
            (TextAlign::Left, Icon::TextAlignLeft, "Align text left"),
            (TextAlign::Center, Icon::TextAlignCenter, "Centre text"),
            (TextAlign::Right, Icon::TextAlignRight, "Align text right"),
        ] {
            let button = icons.button(ui, icon, 28.0, props.align == align, tip);
            dot(ui, &button, over(Prop::Align) && props.align == align);
            if button.clicked() {
                editor.set_selected(Value::Align(align));
            }
        }
    });
}

// ----- status bar ----------------------------------------------------------

pub fn status_bar(
    ui: &mut egui::Ui,
    editor: &Editor,
    canvas: &mut Canvas,
    actions: &mut Vec<Action>,
) {
    ui.horizontal_centered(|ui| {
        ui.menu_button(format!("{:.0}%", canvas.zoom * 100.0), |ui| {
            for (label, action) in [
                ("Zoom in", Action::ZoomIn),
                ("Zoom out", Action::ZoomOut),
                ("Actual size", Action::Zoom100),
                ("Fit all formats", Action::FitAll),
                ("Fit selection", Action::FitSelection),
            ] {
                if ui.button(label).clicked() {
                    actions.push(action);
                    ui.close();
                }
            }
        });
        ui.add_space(8.0);
        let recent = editor
            .status
            .as_ref()
            .filter(|(_, at)| at.elapsed().as_secs() < 5);
        let sentence = match recent {
            Some((message, _)) => message.clone(),
            None => match editor.scope {
                Scope::All => format!(
                    "Editing all {} formats. Press Q to edit one.",
                    editor.doc.formats.len()
                ),
                Scope::Format => format!(
                    "Editing {} only. Press Q to edit all formats.",
                    editor.format_name(editor.active)
                ),
            },
        };
        ui.label(RichText::new(sentence).color(theme::DIM));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let zones = if canvas.show_safe_zones { "on" } else { "off" };
            if ui.button(format!("Safe zones {zones}")).clicked() {
                actions.push(Action::ToggleSafeZones);
            }
            let snapping = if canvas.snapping { "on" } else { "off" };
            if ui.button(format!("Snapping {snapping}")).clicked() {
                actions.push(Action::ToggleSnapping);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::parse_hex;

    #[test]
    fn hex_codes() {
        assert_eq!(parse_hex("#E8A34B"), Some([232, 163, 75]));
        assert_eq!(parse_hex("fff"), Some([255, 255, 255]));
        assert_eq!(parse_hex("nope"), None);
        assert_eq!(parse_hex("ação12"), None);
    }
}
