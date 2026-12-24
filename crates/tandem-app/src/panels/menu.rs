//! The menu bar.

use std::path::PathBuf;

use eframe::egui::{self, Align, Layout, RichText, vec2};
use tandem_core::PathOp;
use tandem_core::raster_tools::catalog;
use tandem_core::vector_tools::arrange::Axis;
use tandem_core::vector_tools::boolean::BooleanOp;

use crate::canvas::Canvas;
use crate::editor::{Editor, Same};
use crate::image_edits::ImageOp;
use crate::theme;

use super::image::{ADJUSTMENT_LAYERS, MORE_ADJUSTMENTS};
use super::*;

pub(super) fn item(ui: &mut egui::Ui, label: &str, keys: &str, enabled: bool) -> bool {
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

pub fn menu_bar(
    ui: &mut egui::Ui,
    editor: &Editor,
    canvas: &Canvas,
    presets: &[&str],
    recent: &[PathBuf],
    actions: &mut Vec<Action>,
) {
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
                act(
                    ui,
                    "New from template…",
                    "Ctrl+Shift+N",
                    true,
                    Action::NewFromTemplate,
                );
                act(ui, "Open…", "Ctrl+O", true, Action::Open);
                ui.add_enabled_ui(!recent.is_empty(), |ui| {
                    ui.menu_button("Open recent", |ui| {
                        for (at, path) in recent.iter().enumerate() {
                            let name = path.file_name().unwrap_or(path.as_os_str());
                            // The folder tells two files of one name apart.
                            let folder = path.parent().and_then(|p| p.file_name());
                            act(
                                ui,
                                &name.to_string_lossy(),
                                &folder.unwrap_or_default().to_string_lossy(),
                                true,
                                Action::OpenRecent(at),
                            );
                        }
                        ui.separator();
                        act(ui, "Clear list", "", true, Action::ClearRecent);
                    });
                });
                act(ui, "Open sample", "", true, Action::OpenSample);
                ui.separator();
                act(ui, "Save", "Ctrl+S", true, Action::Save);
                act(ui, "Save as…", "Ctrl+Shift+S", true, Action::SaveAs);
                ui.separator();
                act(
                    ui,
                    "Place image or design…",
                    "Ctrl+Shift+K",
                    true,
                    Action::PlaceImage,
                );
                act(
                    ui,
                    "Export all formats…",
                    "Ctrl+Shift+E",
                    true,
                    Action::ExportAll,
                );
                ui.add_enabled_ui(!presets.is_empty(), |ui| {
                    ui.menu_button("Export with preset", |ui| {
                        for (at, name) in presets.iter().enumerate() {
                            act(ui, name, "", true, Action::ExportPreset(at));
                        }
                    });
                });
                ui.add_enabled_ui(!editor.selection.is_empty(), |ui| {
                    ui.menu_button("Export selection", |ui| {
                        for (label, file) in [
                            ("PNG…", SelectionFile::Png(1)),
                            ("PNG at 2x…", SelectionFile::Png(2)),
                            ("SVG…", SelectionFile::Svg),
                        ] {
                            act(ui, label, "", true, Action::ExportSelection(file));
                        }
                    });
                });
                ui.separator();
                act(ui, "Quit", "", true, Action::Quit);
            });
            ui.menu_button("Edit", |ui| {
                act(ui, "Undo", "Ctrl+Z", editor.can_undo(), Action::Undo);
                act(ui, "Redo", "Ctrl+Shift+Z", editor.can_redo(), Action::Redo);
                ui.separator();
                act(ui, "Cut", "Ctrl+X", selected, Action::Cut);
                act(ui, "Copy", "Ctrl+C", selected, Action::Copy);
                act(
                    ui,
                    "Copy format as picture",
                    "Ctrl+Shift+C",
                    true,
                    Action::CopyPicture,
                );
                act(ui, "Paste", "Ctrl+V", true, Action::PasteClipboard);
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
                ui.menu_button("Select same", |ui| {
                    for (label, what) in [
                        ("Fill", Same::Fill),
                        ("Line colour", Same::LineColour),
                        ("Line width", Same::LineWidth),
                        ("Appearance", Same::Appearance),
                        ("Font", Same::Font),
                    ] {
                        act(ui, label, "", selected, Action::SelectSame(what));
                    }
                });
            });
            ui.menu_button("Object", |ui| {
                act(
                    ui,
                    "New paint layer",
                    "Ctrl+Alt+Shift+N",
                    true,
                    Action::NewPaintLayer,
                );
                ui.separator();
                act(ui, "Bring forward", "Ctrl+]", selected, Action::Forward);
                act(ui, "Send backward", "Ctrl+[", selected, Action::Backward);
                act(ui, "Bring to front", "]", selected, Action::Front);
                act(ui, "Send to back", "[", selected, Action::Back);
                ui.separator();
                act(ui, "Hide or show", "Ctrl+Shift+H", selected, Action::Hide);
                act(ui, "Lock or unlock", "Ctrl+Shift+L", selected, Action::Lock);
                let (locked, hidden) = (editor.any_locked(), editor.any_hidden());
                act(ui, "Unlock all", "Ctrl+Alt+2", locked, Action::UnlockAll);
                act(ui, "Show all", "Ctrl+Alt+3", hidden, Action::ShowAll);
                ui.separator();
                act(ui, "Group", "Ctrl+G", selected, Action::Group);
                let grouped = !editor.doc.whole_groups(&editor.selection).is_empty();
                act(ui, "Ungroup", "Ctrl+Shift+G", grouped, Action::Ungroup);
                ui.separator();
                let pair = editor.text_and_path().is_some();
                act(ui, "Put text on path", "", pair, Action::TextOnPath);
                act(
                    ui,
                    "Release text from path",
                    "",
                    selected,
                    Action::ReleaseTextPath,
                );
                act(
                    ui,
                    "Make clipping mask",
                    "Ctrl+7",
                    selected,
                    Action::ClipMask,
                );
                act(
                    ui,
                    "Release clipping mask",
                    "Ctrl+Alt+7",
                    selected,
                    Action::ReleaseMask,
                );
                let several = editor.selection.len() > 1;
                act(
                    ui,
                    "Make compound path",
                    "Ctrl+8",
                    several,
                    Action::CompoundPath,
                );
                act(
                    ui,
                    "Release compound path",
                    "Ctrl+Alt+8",
                    selected,
                    Action::ReleaseCompoundPath,
                );
                // Designers know the text version of this by its own name.
                let label = if editor.has_text_selected() {
                    "Create outlines"
                } else {
                    "Convert to path"
                };
                act(ui, label, "Ctrl+Shift+O", selected, Action::ConvertToPath);
                let combine = editor.can_combine();
                ui.menu_button("Pathfinder", |ui| {
                    for (label, op) in [
                        ("Unite", BooleanOp::Unite),
                        ("Subtract front", BooleanOp::Subtract),
                        ("Intersect", BooleanOp::Intersect),
                        ("Exclude overlap", BooleanOp::Exclude),
                    ] {
                        act(ui, label, "", combine, Action::Combine(op));
                    }
                });
                let blend = editor.blend_ends().is_some();
                act(ui, "Blend", "", blend, Action::Blend);
                ui.menu_button("Image trace", |ui| {
                    let on = !editor.selected_images().is_empty();
                    let count = editor.trace_colors;
                    let colors = Action::Trace(Trace::Colors { count });
                    act(ui, "Colours", "", on, colors);
                    let trace = Trace::BlackAndWhite { threshold: 128 };
                    act(ui, "Black and white", "", on, Action::Trace(trace));
                });
                ui.menu_button("Repeat", |ui| {
                    let (columns, rows, gap) = editor.repeat_grid;
                    let grid = Pattern::Grid { columns, rows, gap };
                    act(ui, "Grid", "", selected, Action::Repeat(grid));
                    let (count, radius) = editor.repeat_radial;
                    let ring = Pattern::Radial { count, radius };
                    act(ui, "Radial", "", selected, Action::Repeat(ring));
                });
                ui.menu_button("Path", |ui| {
                    act(ui, "Join ends", "", selected, Action::Join);
                    let points = editor.tool == crate::editor::Tool::Node;
                    act(ui, "Cut at selected points", "", points, Action::CutPoints);
                    ui.separator();
                    let offset = editor.offset;
                    for (label, op) in [
                        ("Offset outward", PathOp::Offset { distance: offset }),
                        ("Offset inward", PathOp::Offset { distance: -offset }),
                        ("Outline stroke", PathOp::OutlineStroke),
                        ("Simplify", PathOp::Simplify { tolerance: 2.0 }),
                        ("Smooth", PathOp::Smooth),
                        ("Add points", PathOp::AddPoints),
                        (
                            "Round corners",
                            PathOp::RoundCorners {
                                radius: editor.round,
                            },
                        ),
                    ] {
                        act(ui, label, "", selected, Action::Reshape(op));
                    }
                });
                ui.menu_button("Distort", |ui| {
                    let zig = |smooth| PathOp::ZigZag {
                        size: 12.0,
                        ridges: 4,
                        smooth,
                    };
                    let rough = PathOp::Roughen {
                        size: 6.0,
                        detail: 8.0,
                        seed: 1,
                    };
                    for (label, op) in [
                        ("Zig-zag…", zig(false)),
                        ("Wave…", zig(true)),
                        ("Roughen…", rough),
                        ("Pucker…", PathOp::PuckerBloat { amount: -0.3 }),
                        ("Bloat…", PathOp::PuckerBloat { amount: 0.3 }),
                        ("Twirl…", PathOp::Twirl { degrees: 45.0 }),
                        (
                            "Skew…",
                            PathOp::Skew {
                                horizontal: 15.0,
                                vertical: 0.0,
                            },
                        ),
                        (
                            "Perspective…",
                            PathOp::Perspective {
                                horizontal: 0.0,
                                vertical: 0.3,
                            },
                        ),
                    ] {
                        act(ui, label, "", selected, Action::Distort(op));
                    }
                });
                ui.menu_button("Warp", |ui| {
                    let bend = editor.warp.1;
                    for (shape, label) in WARPS {
                        let op = PathOp::Warp { shape, bend };
                        act(ui, label, "", selected, Action::Reshape(op));
                    }
                });
                for (label, horizontal) in [("Flip horizontal", true), ("Flip vertical", false)] {
                    act(ui, label, "", selected, Action::Flip { horizontal });
                }
                let several = editor.selection.len() > 2;
                for (label, axis) in [
                    ("Distribute horizontally", Axis::Horizontal),
                    ("Distribute vertically", Axis::Vertical),
                ] {
                    act(ui, label, "", several, Action::Distribute(axis));
                }
                ui.separator();
                act(ui, "Reset to shared", "", selected, Action::ResetToShared);
                act(ui, "Apply to all formats", "", selected, Action::ApplyToAll);
            });
            ui.menu_button("Image", |ui| {
                let on = !editor.selected_images().is_empty();
                for (label, op) in [
                    ("Rotate 90° left", ImageOp::RotateLeft),
                    ("Rotate 90° right", ImageOp::RotateRight),
                    ("Flip horizontally", ImageOp::FlipHorizontal),
                    ("Flip vertically", ImageOp::FlipVertical),
                    ("Reset crop", ImageOp::ResetCrop),
                ] {
                    act(ui, label, "", on, Action::Image(op));
                }
                ui.separator();
                for (label, op) in [
                    ("Auto tone", ImageOp::AutoTone),
                    ("Auto contrast", ImageOp::AutoContrast),
                    ("Black & White", ImageOp::BlackAndWhite),
                    ("Invert", ImageOp::Invert),
                    ("Remove all adjustments", ImageOp::ResetAdjustments),
                ] {
                    act(ui, label, "", on, Action::Image(op));
                }
                ui.separator();
                ui.menu_button("Adjustments", |ui| {
                    act(ui, "Levels", "Ctrl+L", on, Action::Filter("levels"));
                    act(ui, "Curves", "Ctrl+M", on, Action::Filter("curves"));
                    for (label, tool) in MORE_ADJUSTMENTS {
                        act(ui, label, "", on, Action::Filter(tool));
                    }
                });
                ui.menu_button("New adjustment layer", |ui| {
                    for (label, tool) in ADJUSTMENT_LAYERS {
                        act(ui, label, "", true, Action::NewAdjustmentLayer(tool));
                    }
                });
            });
            ui.menu_button("Filter", |ui| {
                let on = !editor.selected_images().is_empty();
                let filters: Vec<_> = catalog().into_iter().filter(|t| t.op == "filter").collect();
                for category in ["Blur", "Sharpen", "Noise", "Light", "Stylize"] {
                    ui.menu_button(category, |ui| {
                        for tool in filters.iter().filter(|t| t.category == category) {
                            act(ui, tool.label, "", on, Action::Filter(tool.id));
                        }
                    });
                }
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
                ui.separator();
                let pick = |on: bool, hide, show| if on { hide } else { show };
                let rulers = pick(canvas.show_rulers, "Hide rulers", "Show rulers");
                act(ui, rulers, "Ctrl+R", true, Action::ToggleRulers);
                let guides = pick(canvas.show_guides, "Hide guides", "Show guides");
                act(ui, guides, "Ctrl+;", true, Action::ToggleGuides);
                let lock = pick(canvas.lock_guides, "Unlock guides", "Lock guides");
                act(ui, lock, "", true, Action::LockGuides);
                let any = !editor.doc.guides.is_empty();
                act(ui, "Clear guides", "", any, Action::ClearGuides);
                let gridded = canvas.show_grid && editor.doc.grid.is_some();
                let grid = pick(gridded, "Hide grid", "Show grid");
                act(ui, grid, "Ctrl+'", true, Action::ToggleGrid);
                act(ui, "Layout grid...", "", true, Action::GridSettings);
                ui.separator();
                act(ui, "Show or hide panels", "Tab", true, Action::TogglePanels);
                act(ui, "AI assistant", "", true, Action::Assistant);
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
            if ui.button("Ask AI").clicked() {
                actions.push(Action::Assistant);
            }
            let mark = if editor.dirty { "  •" } else { "" };
            let space = ui.available_width();
            ui.add_space((space / 2.0 - 80.0).max(8.0));
            ui.label(RichText::new(format!("{}{mark}", editor.title())).color(theme::DIM));
        });
    });
}
