//! The menu bar.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tandem_i18n::{noop, tr, trf};

use eframe::egui::{self, vec2};
use tandem_core::raster_tools::catalog;
use tandem_core::vector_tools::arrange::Axis;
use tandem_core::vector_tools::boolean::BooleanOp;
use tandem_core::{LetterCase, ListStyle, PathOp, TextAlign};

use crate::app::workspace::Part;
use crate::app::{NEXT_KEYS, PREVIOUS_KEYS};
use crate::canvas::Canvas;
use crate::editor::{Align as AlignTo, Editor, Same};
use crate::image_edits::ImageOp;
use crate::looks::Looks;
use crate::slides::SlideStep;

use super::image::{ADJUSTMENT_LAYERS, MORE_ADJUSTMENTS};
use super::layers::{LABELS, label_tick};
use super::*;

pub(super) fn item(ui: &mut egui::Ui, label: &str, keys: &str, enabled: bool) -> bool {
    let command = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    let keys = keys.replace("Ctrl", command);
    let button = egui::Button::new(tr(label)).min_size(vec2(220.0, 0.0));
    // The keys sit at the end of the line, whichever side that is.
    let button = if crate::mirror::rtl() {
        button.left_text(egui::RichText::new(keys).weak())
    } else {
        button.shortcut_text(keys)
    };
    let clicked = ui.add_enabled(enabled, button).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// The menu bar and the gap left under a menu, in points.
const AROUND_A_MENU: f32 = 56.0;

/// A command as the menus hold it, for the search.
pub(super) struct Command {
    /// The menus it is under, such as "Object › Pathfinder".
    pub menu: String,
    pub name: String,
    pub keys: String,
    pub enabled: bool,
    pub action: Action,
    /// A line stands between it and what is above it. Only a menu bar the
    /// system draws is built from this.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub after_line: bool,
}

/// What `commands` gathers in place of drawing the menus.
#[derive(Default)]
struct Gathered {
    trail: Vec<String>,
    commands: Vec<Command>,
    /// A line was drawn since the last command.
    line: bool,
}

fn gathering(ui: &egui::Ui) -> Option<Arc<Mutex<Gathered>>> {
    ui.data(|d| d.get_temp(egui::Id::unique("gathering-commands")))
}

/// Everything in the menus, read from the menu bar itself so that nothing
/// added there is left out of the search.
pub(super) fn commands(
    ui: &mut egui::Ui,
    editor: &Editor,
    canvas: &Canvas,
    presets: &[&str],
    recent: &[PathBuf],
) -> Vec<Command> {
    let id = egui::Id::unique("gathering-commands");
    let gathered = Arc::<Mutex<Gathered>>::default();
    ui.data_mut(|d| d.insert_temp(id, gathered.clone()));
    // Off screen and clipped, so that nothing of it shows or can be clicked.
    let away = egui::Rect::from_min_size(egui::pos2(-1e4, -1e4), vec2(2000.0, 40.0));
    let mut hidden = ui.new_child(egui::UiBuilder::new().max_rect(away));
    hidden.set_clip_rect(egui::Rect::NOTHING);
    menu_bar(
        &mut hidden,
        editor,
        canvas,
        presets,
        recent,
        &mut Vec::new(),
    );
    ui.data_mut(|d| d.remove::<Arc<Mutex<Gathered>>>(id));
    let commands = gathered.lock().map(|mut g| std::mem::take(&mut g.commands));
    commands.unwrap_or_default()
}

/// Runs the inside of a menu without opening it, noting where it is.
fn read_through(
    ui: &mut egui::Ui,
    found: &Mutex<Gathered>,
    title: &str,
    content: impl FnOnce(&mut egui::Ui),
) {
    if let Ok(mut found) = found.lock() {
        found.trail.push(title.to_string());
    }
    content(ui);
    if let Ok(mut found) = found.lock() {
        found.trail.pop();
    }
}

/// A line between groups of commands. Use this rather than `ui.separator`, so
/// that a menu bar the system draws has it too.
fn separator(ui: &mut egui::Ui) {
    match gathering(ui) {
        Some(found) => {
            if let Ok(mut found) = found.lock() {
                found.line = true;
            }
        }
        None => {
            ui.separator();
        }
    }
}

/// The kinds of list, as the menu and the text panel name them.
pub(super) const LISTS_MENU: [(ListStyle, &str); 5] = [
    (ListStyle::Off, noop("No list")),
    (ListStyle::Bullets, noop("Bulleted list")),
    (ListStyle::Dashes, noop("Dashed list")),
    (ListStyle::Numbers, noop("Numbered list")),
    (ListStyle::Letters, noop("Lettered list")),
];

/// A menu inside a menu. Use this rather than `menu_button`, so that the
/// search finds what is in it.
fn submenu(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    match gathering(ui) {
        Some(found) => read_through(ui, &found, title, content),
        None => {
            crate::mirror::menu_button(ui, tr(title), content);
        }
    }
}

/// A menu of the bar. A short window cannot show all of a long one, so it
/// scrolls instead of leaving its last commands out of reach.
fn menu(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    if let Some(found) = gathering(ui) {
        read_through(ui, &found, title, content);
        return;
    }
    crate::mirror::menu_button(ui, tr(title), |ui| {
        let room = ui.ctx().content_rect().height() - AROUND_A_MENU;
        ui.spacing_mut().scroll.floating_allocated_width = 10.0;
        // A popup offers its first pass little height; ask for all there is.
        ui.set_max_height(room);
        egui::ScrollArea::vertical()
            .max_height(room)
            .min_scrolled_height(room)
            .show(ui, content);
    });
}

pub fn menu_bar(
    ui: &mut egui::Ui,
    editor: &Editor,
    canvas: &Canvas,
    presets: &[&str],
    recent: &[PathBuf],
    actions: &mut Vec<Action>,
) -> f32 {
    let selected = !editor.selection.is_empty();
    // Where the last menu ends, so that the rest of the bar can follow it.
    let mut end = ui.cursor().left();
    ui.horizontal_centered(|ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            // The bar of egui only runs from left to right.
            let rtl = crate::mirror::rtl();
            let mut turned;
            let ui = if rtl {
                let row = egui::UiBuilder::new().layout(crate::mirror::near(true));
                turned = ui.new_child(row.max_rect(ui.available_rect_before_wrap()));
                &mut turned
            } else {
                ui
            };
            let mut act = |ui: &mut egui::Ui, label: &str, keys: &str, on: bool, action: Action| {
                if let Some(found) = gathering(ui) {
                    if let Ok(mut found) = found.lock() {
                        let command = Command {
                            menu: found.trail.join(" › "),
                            name: label.to_string(),
                            keys: keys.to_string(),
                            enabled: on && ui.is_enabled(),
                            action,
                            after_line: std::mem::take(&mut found.line),
                        };
                        found.commands.push(command);
                    }
                } else if item(
                    ui,
                    label,
                    &crate::keymap::shown_for(ui.ctx(), keys, &Found::Run(action)),
                    on,
                ) {
                    actions.push(action);
                }
            };
            menu(ui, "File", |ui| {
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
                    submenu(ui, "Open recent", |ui| {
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
                        separator(ui);
                        act(ui, "Clear list", "", true, Action::ClearRecent);
                    });
                });
                act(ui, "Open sample", "", true, Action::OpenSample);
                separator(ui);
                act(ui, "Save", "Ctrl+S", true, Action::Save);
                act(ui, "Save as…", "Ctrl+Shift+S", true, Action::SaveAs);
                act(ui, "Versions…", "", true, Action::Versions);
                separator(ui);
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
                act(ui, "Export again", "Ctrl+Alt+E", true, Action::ExportAgain);
                ui.add_enabled_ui(!editor.selection.is_empty(), |ui| {
                    submenu(ui, "Export selection", |ui| {
                        for (label, file) in [
                            ("PNG…", SelectionFile::Png(1)),
                            (noop("PNG at 2x…"), SelectionFile::Png(2)),
                            ("SVG…", SelectionFile::Svg),
                        ] {
                            act(ui, label, "", true, Action::ExportSelection(file));
                        }
                    });
                });
                submenu(ui, "More ways to export", |ui| {
                    submenu(ui, "Export with preset", |ui| {
                        for (at, name) in presets.iter().enumerate() {
                            act(ui, name, "", true, Action::ExportPreset(at));
                        }
                    });
                    act(
                        ui,
                        "Export from spreadsheet…",
                        "",
                        true,
                        Action::ExportSpreadsheet,
                    );
                    act(ui, "Package…", "", true, Action::Package);
                });
                separator(ui);
                submenu(ui, "Brand", |ui| {
                    act(ui, "Save brand…", "", true, Action::SaveBrand);
                    act(ui, "Open brand…", "", true, Action::OpenBrand);
                });
                separator(ui);
                act(ui, "Close tab", "Ctrl+W", true, Action::CloseTab);
                act(ui, "Quit", "", true, Action::Quit);
            });
            menu(ui, "Edit", |ui| {
                act(ui, "Undo", "Ctrl+Z", editor.can_undo(), Action::Undo);
                act(ui, "Redo", "Ctrl+Shift+Z", editor.can_redo(), Action::Redo);
                separator(ui);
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
                act(ui, "Paste in front", "Ctrl+F", true, Action::PasteFront);
                act(ui, "Paste in back", "Ctrl+B", true, Action::PasteBack);
                let keys = "Ctrl+Alt+C";
                act(ui, "Copy style", keys, selected, Action::CopyStyle);
                let styled = editor.has_style() && selected;
                let keys = "Ctrl+Alt+V";
                act(ui, "Paste style", keys, styled, Action::PasteStyle);
                act(ui, "Duplicate", "Ctrl+D", selected, Action::Duplicate);
                act(ui, "Delete", noop("Del"), selected, Action::Delete);
                let area = editor.area.is_some();
                act(ui, "Fill selection", "Alt+Del", area, Action::FillSelection);
                separator(ui);
                let find = Action::FindReplace;
                act(ui, "Find and replace text…", "", true, find);
                let change = Action::ChangeShortcuts;
                act(ui, "Change shortcuts…", "", true, change);
                submenu(ui, "Preferences", |ui| {
                    submenu(ui, "Interface size", |ui| {
                        let chosen = crate::interface_size::chosen(ui.ctx());
                        for (percent, name) in crate::interface_size::SIZES {
                            let mark = if percent == chosen { "✔" } else { "" };
                            act(ui, name, mark, true, Action::InterfaceSize(percent));
                        }
                    });
                    submenu(ui, "Language", |ui| {
                        let chosen = crate::language::chosen();
                        for (choice, name) in crate::language::choices() {
                            let mark = if choice == chosen { "✔" } else { "" };
                            act(ui, name, mark, true, Action::Language(choice));
                        }
                    });
                });
            });
            menu(ui, "Object", |ui| {
                act(
                    ui,
                    "New paint layer",
                    "Ctrl+Alt+Shift+N",
                    true,
                    Action::NewPaintLayer,
                );
                submenu(ui, "Insert", |ui| {
                    act(ui, "Chart…", "", true, Action::Chart);
                    act(ui, "Table…", "", true, Action::Table);
                    act(ui, "QR code…", "", true, Action::Qr);
                    separator(ui);
                    let chart = editor.selected_chart().is_some();
                    act(ui, "Edit chart…", "", chart, Action::EditChart);
                    let table = editor.selected_table().is_some();
                    act(ui, "Edit table…", "", table, Action::EditTable);
                    let code = editor.selected_qr().is_some();
                    act(ui, "Edit QR code…", "", code, Action::EditQr);
                });
                separator(ui);
                act(ui, "Group", "Ctrl+G", selected, Action::Group);
                let grouped = !editor.doc.whole_groups(&editor.selection).is_empty();
                act(ui, "Ungroup", "Ctrl+Shift+G", grouped, Action::Ungroup);
                submenu(ui, "Arrange", |ui| {
                    act(ui, "Bring to front", "]", selected, Action::Front);
                    act(ui, "Bring forward", "Ctrl+]", selected, Action::Forward);
                    act(ui, "Send backward", "Ctrl+[", selected, Action::Backward);
                    act(ui, "Send to back", "[", selected, Action::Back);
                });
                submenu(ui, "Align", |ui| {
                    for (label, keys, how) in [
                        (noop("Align left"), "Alt+A", AlignTo::Left),
                        (noop("Align horizontal centres"), "Alt+H", AlignTo::HCenter),
                        (noop("Align right"), "Alt+D", AlignTo::Right),
                        (noop("Align top"), "Alt+W", AlignTo::Top),
                        (noop("Align vertical centres"), "Alt+V", AlignTo::VCenter),
                        (noop("Align bottom"), "Alt+S", AlignTo::Bottom),
                    ] {
                        act(ui, label, keys, selected, Action::Align(how));
                    }
                    separator(ui);
                    let several = editor.selection.len() > 2;
                    for (label, axis) in [
                        (noop("Distribute horizontally"), Axis::Horizontal),
                        (noop("Distribute vertically"), Axis::Vertical),
                    ] {
                        act(ui, label, "", several, Action::Distribute(axis));
                    }
                });
                submenu(ui, "Transform", |ui| {
                    for (label, keys, horizontal) in [
                        (noop("Flip horizontal"), "Shift+H", true),
                        (noop("Flip vertical"), "Shift+V", false),
                    ] {
                        act(ui, label, keys, selected, Action::Flip { horizontal });
                    }
                    let keys = "Ctrl+Alt+Shift+D";
                    act(ui, "Transform each…", keys, selected, Action::TransformEach);
                });
                submenu(ui, "Lock and hide", |ui| {
                    act(ui, "Lock or unlock", "Ctrl+Shift+L", selected, Action::Lock);
                    let (locked, hidden) = (editor.any_locked(), editor.any_hidden());
                    act(ui, "Unlock all", "Ctrl+Alt+2", locked, Action::UnlockAll);
                    separator(ui);
                    act(ui, "Hide or show", "Ctrl+Shift+H", selected, Action::Hide);
                    act(ui, "Show all", "Ctrl+Alt+3", hidden, Action::ShowAll);
                });
                submenu(ui, "Layers", |ui| {
                    let rename = Action::RenameLayers;
                    act(ui, "Rename layers…", "", selected, rename);
                    submenu(ui, "Layer colour", |ui| {
                        let tick = label_tick(editor, None);
                        act(ui, "No colour", tick, selected, Action::LabelColor(None));
                        for (label, name, _) in LABELS {
                            let tick = label_tick(editor, Some(label));
                            act(ui, name, tick, selected, Action::LabelColor(Some(label)));
                        }
                    });
                });
                separator(ui);
                submenu(ui, "Layer style", |ui| {
                    for (which, name) in EFFECTS.into_iter().enumerate() {
                        let off = trf!(
                            "Remove {to_lowercase}",
                            to_lowercase = tr(name).to_lowercase()
                        );
                        let has = has_effect(editor, which);
                        let label = if has { off.as_str() } else { name };
                        act(ui, label, "", selected, Action::Effect(which));
                    }
                });
                submenu(ui, "Clipping mask", |ui| {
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
                });
                submenu(ui, "Path", |ui| {
                    // Designers know the text version of this by its own name.
                    let label = if editor.has_text_selected() {
                        noop("Create outlines")
                    } else {
                        noop("Convert to path")
                    };
                    act(ui, label, "Ctrl+Shift+O", selected, Action::ConvertToPath);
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
                        !editor.compound().is_empty(),
                        Action::ReleaseCompoundPath,
                    );
                    // Designers know the text version of this by its own name.
                    let label = if editor.has_text_selected() {
                        noop("Create outlines")
                    } else {
                        noop("Convert to path")
                    };
                    act(ui, label, "Ctrl+Shift+O", selected, Action::ConvertToPath);
                    separator(ui);
                    act(ui, "Join ends", "", selected, Action::Join);
                    let points = editor.tool == crate::editor::Tool::Node;
                    act(ui, "Cut at selected points", "", points, Action::CutPoints);
                    separator(ui);
                    let offset = editor.offset;
                    for (label, op) in [
                        (noop("Offset outward"), PathOp::Offset { distance: offset }),
                        (noop("Offset inward"), PathOp::Offset { distance: -offset }),
                        (noop("Outline stroke"), PathOp::OutlineStroke),
                        (noop("Simplify"), PathOp::Simplify { tolerance: 2.0 }),
                        (noop("Smooth"), PathOp::Smooth),
                        (noop("Add points"), PathOp::AddPoints),
                        (
                            noop("Round corners"),
                            PathOp::RoundCorners {
                                radius: editor.round,
                            },
                        ),
                    ] {
                        act(ui, label, "", selected, Action::Reshape(op));
                    }
                });
                let combine = editor.can_combine();
                submenu(ui, "Pathfinder", |ui| {
                    for (label, op) in [
                        (noop("Unite"), BooleanOp::Unite),
                        (noop("Subtract front"), BooleanOp::Subtract),
                        (noop("Intersect"), BooleanOp::Intersect),
                        (noop("Exclude overlap"), BooleanOp::Exclude),
                    ] {
                        act(ui, label, "", combine, Action::Combine(op));
                    }
                });
                submenu(ui, "Shape effects", |ui| {
                    submenu(ui, "Warp", |ui| {
                        let can = !editor.bendable().is_empty();
                        for (shape, label) in WARPS {
                            act(ui, label, "", can, Action::Warp(Some(shape)));
                        }
                        separator(ui);
                        let bent = editor.is_bent();
                        act(ui, "Remove warp", "", bent, Action::Warp(None));
                    });
                    submenu(ui, "Distort", |ui| {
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
                            (noop("Zig-zag…"), zig(false)),
                            (noop("Wave…"), zig(true)),
                            (noop("Roughen…"), rough),
                            (noop("Pucker…"), PathOp::PuckerBloat { amount: -0.3 }),
                            (noop("Bloat…"), PathOp::PuckerBloat { amount: 0.3 }),
                            (noop("Twirl…"), PathOp::Twirl { degrees: 45.0 }),
                            (
                                noop("Skew…"),
                                PathOp::Skew {
                                    horizontal: 15.0,
                                    vertical: 0.0,
                                },
                            ),
                            (
                                noop("Perspective…"),
                                PathOp::Perspective {
                                    horizontal: 0.0,
                                    vertical: 0.3,
                                },
                            ),
                        ] {
                            act(ui, label, "", selected, Action::Distort(op));
                        }
                        separator(ui);
                        let pair = editor.selection.len() > 1;
                        act(ui, "Fit into top shape", "", pair, Action::FitIntoShape);
                    });
                    submenu(ui, "3D", |ui| {
                        act(ui, "Make 3D", "", selected, Action::ThreeD(true));
                        act(ui, "Flatten 3D", "", selected, Action::ThreeD(false));
                    });
                    submenu(ui, "Repeat", |ui| {
                        let (columns, rows, gap) = editor.repeat_grid;
                        let grid = Pattern::Grid { columns, rows, gap };
                        act(ui, "Grid", "", selected, Action::Repeat(grid));
                        let (count, radius) = editor.repeat_radial;
                        let ring = Pattern::Radial { count, radius };
                        act(ui, "Radial", "", selected, Action::Repeat(ring));
                    });
                    let blend = editor.blend_ends().is_some();
                    act(ui, "Blend", "", blend, Action::Blend);
                });
                submenu(ui, "Image trace", |ui| {
                    let on = !editor.selected_images().is_empty();
                    let count = editor.trace_colors;
                    let colors = Action::Trace(Trace::Colors { count });
                    act(ui, "Colours", "", on, colors);
                    let trace = Trace::BlackAndWhite { threshold: 128 };
                    act(ui, "Black and white", "", on, Action::Trace(trace));
                });
                submenu(ui, "Text wrap", |ui| {
                    act(ui, "Make text wrap", "", selected, Action::TextWrap(true));
                    let release = Action::TextWrap(false);
                    act(ui, "Release text wrap", "", selected, release);
                });
                separator(ui);
                let can = editor.can_auto_layout();
                act(ui, "Auto layout", "Shift+A", can, Action::AutoLayout);
                let stacked = editor.selected_stack();
                let stacked = stacked.and_then(|g| editor.doc.group(g));
                let stacked = stacked.is_some_and(|g| g.auto.is_some());
                act(
                    ui,
                    "Remove auto layout",
                    "",
                    stacked,
                    Action::RemoveAutoLayout,
                );
                submenu(ui, "Carousel", |ui| {
                    for step in SlideStep::ALL {
                        let can = editor.can_change_slide(step);
                        act(ui, step.label(), "", can, Action::Slide(step));
                    }
                });
                act(ui, "Make symbol", "", selected, Action::MakeSymbol);
                act(ui, "Save to library", "", selected, Action::SaveToLibrary);
                separator(ui);
                let reset = Action::ResetToShared;
                act(ui, "Reset own changes", "", editor.can_reset(), reset);
                let own = editor.own_formats().contains(&editor.active);
                act(ui, "Apply to all formats", "", own, Action::ApplyToAll);
            });
            menu(ui, "Type", |ui| {
                let text = editor.has_text_selected();
                for (label, keys, style) in [
                    (noop("Bold"), "Ctrl+B", TextStyle::Bold),
                    (noop("Italic"), "Ctrl+I", TextStyle::Italic),
                    (noop("Underline"), "Ctrl+Shift+U", TextStyle::Underline),
                    (
                        noop("Strikethrough"),
                        "Ctrl+Shift+/",
                        TextStyle::Strikethrough,
                    ),
                ] {
                    act(ui, label, keys, text, Action::TextStyle(style));
                }
                submenu(ui, noop("Bullets and numbering"), |ui| {
                    for (list, label) in LISTS_MENU {
                        act(ui, label, "", text, Action::TextList(list));
                    }
                });
                submenu(ui, "OpenType", |ui| {
                    for (label, feature) in [
                        (noop("Small caps"), Feature::SmallCaps),
                        (noop("Stylistic alternates"), Feature::Alternates),
                        (noop("Ligatures on or off"), Feature::Ligatures),
                    ] {
                        act(ui, label, "", text, Action::ToggleFeature(feature));
                    }
                });
                submenu(ui, noop("Change case"), |ui| {
                    for (label, case) in [
                        (noop("UPPERCASE"), LetterCase::Upper),
                        (noop("lowercase"), LetterCase::Lower),
                        (noop("Title Case"), LetterCase::Title),
                        (noop("Sentence case"), LetterCase::Sentence),
                    ] {
                        act(ui, label, "", text, Action::ChangeCase(case));
                    }
                });
                separator(ui);
                let bigger = Action::TextSize(2.0);
                act(ui, "Increase size", "Ctrl+Shift+>", text, bigger);
                let smaller = Action::TextSize(-2.0);
                act(ui, "Decrease size", "Ctrl+Shift+<", text, smaller);
                submenu(ui, "Align text", |ui| {
                    for (label, align) in [
                        (noop("Align text left"), TextAlign::Left),
                        (noop("Centre text"), TextAlign::Center),
                        (noop("Align text right"), TextAlign::Right),
                    ] {
                        act(ui, label, "", text, Action::TextAlign(align));
                    }
                    separator(ui);
                    for (valign, _, label) in super::inspector::VALIGNS {
                        act(ui, label, "", text, Action::TextValign(valign));
                    }
                });
                separator(ui);
                submenu(ui, "Text on paths and in shapes", |ui| {
                    let pair = editor.text_and_path().is_some();
                    act(ui, "Put text on path", "", pair, Action::TextOnPath);
                    let release = Action::ReleaseTextPath;
                    let on = !editor.on_a_path().is_empty();
                    act(ui, "Release text from path", "", on, release);
                    act(ui, "Flow text inside shape", "", pair, Action::TextInShape);
                    let release = Action::ReleaseTextShape;
                    let inside = !editor.in_a_shape().is_empty();
                    act(ui, "Release text from shape", "", inside, release);
                });
                let outlines = Action::ConvertToPath;
                act(ui, "Create outlines", "Ctrl+Shift+O", text, outlines);
            });
            menu(ui, "Select", |ui| {
                act(ui, "Select all", "Ctrl+A", true, Action::SelectAll);
                let picture = !editor.selected_images().is_empty();
                act(ui, "Subject", "", picture, Action::SelectSubject);
                act(ui, "Deselect", noop("Esc"), selected, Action::Deselect);
                let gone = editor.area.is_none() && editor.last_area.is_some();
                act(ui, "Reselect", "Ctrl+Shift+D", gone, Action::Reselect);
                let part = editor.area.as_ref();
                let part = part.is_some_and(|a| editor.selection.contains(&a.layer));
                act(ui, "Inverse", "Ctrl+Shift+I", part, Action::SelectInverse);
                separator(ui);
                let layers = !editor.doc.layers.is_empty();
                let above = Action::SelectStep { up: true };
                act(ui, "Layer above", "Alt+]", layers, above);
                let below = Action::SelectStep { up: false };
                act(ui, "Layer below", "Alt+[", layers, below);
                separator(ui);
                submenu(ui, "Select same", |ui| {
                    for (label, what) in [
                        (noop("Fill"), Same::Fill),
                        (noop("Line colour"), Same::LineColour),
                        (noop("Line width"), Same::LineWidth),
                        (noop("Appearance"), Same::Appearance),
                        (noop("Font"), Same::Font),
                    ] {
                        act(ui, label, "", selected, Action::SelectSame(what));
                    }
                });
                separator(ui);
                let area = editor.area.is_some();
                let copy = Action::LayerViaCopy;
                act(ui, "Copy to new layer", "Ctrl+J", area, copy);
                let cut = Action::LayerViaCut;
                act(ui, "Cut to new layer", "Ctrl+Shift+J", area, cut);
            });
            menu(ui, "Image", |ui| {
                let on = !editor.selected_images().is_empty();
                let part = editor.area.as_ref();
                let part = part.is_some_and(|a| editor.selection.contains(&a.layer));
                submenu(ui, "Adjustments", |ui| {
                    act(ui, "Levels", "Ctrl+L", on, Action::Filter("levels"));
                    act(ui, "Curves", "Ctrl+M", on, Action::Filter("curves"));
                    let hue = Action::Filter("hue_saturation");
                    act(ui, "Hue/Saturation", "Ctrl+U", on, hue);
                    let light = Action::Filter("brightness_contrast");
                    act(ui, "Brightness/Contrast", "", on, light);
                    for (label, tool) in MORE_ADJUSTMENTS {
                        act(ui, label, "", on, Action::Filter(tool));
                    }
                });
                let can_copy = editor.can_copy_adjustments();
                let copy = Action::CopyAdjustments;
                act(ui, "Copy adjustments", "", can_copy, copy);
                let can_paste = on && editor.copied_adjustments.is_some();
                let paste = Action::PasteAdjustments;
                act(ui, "Paste adjustments", "", can_paste, paste);
                submenu(ui, "Looks", |ui| {
                    for (at, name) in Looks::ready_names().enumerate() {
                        act(ui, name, "", on, Action::ApplyLook(at));
                    }
                    let saved = &editor.looks.saved;
                    if !saved.is_empty() {
                        separator(ui);
                    }
                    for (at, look) in saved.iter().enumerate() {
                        let apply = Action::ApplyLook(Looks::READY + at);
                        act(ui, &look.name, "", on, apply);
                    }
                    separator(ui);
                    let can_save = editor.look_source().is_some();
                    act(ui, "Save as look…", "", can_save, Action::SaveLook);
                    ui.add_enabled_ui(!saved.is_empty(), |ui| {
                        submenu(ui, "Delete look", |ui| {
                            for (at, look) in saved.iter().enumerate() {
                                let delete = Action::DeleteLook(Looks::READY + at);
                                act(ui, &look.name, "", true, delete);
                            }
                        });
                    });
                });
                submenu(ui, "New adjustment layer", |ui| {
                    for (label, tool) in ADJUSTMENT_LAYERS {
                        act(ui, label, "", true, Action::NewAdjustmentLayer(tool));
                    }
                });
                separator(ui);
                for (label, keys, op) in [
                    (noop("Auto tone"), "", ImageOp::AutoTone),
                    (noop("Auto contrast"), "", ImageOp::AutoContrast),
                    (
                        noop("Black & White"),
                        "Ctrl+Shift+U",
                        ImageOp::BlackAndWhite,
                    ),
                    (noop("Invert"), "Ctrl+I", ImageOp::Invert),
                    (
                        noop("Remove all adjustments"),
                        "",
                        ImageOp::ResetAdjustments,
                    ),
                ] {
                    act(ui, label, keys, on, Action::Image(op));
                }
                separator(ui);
                let background = Action::Image(ImageOp::RemoveBackground);
                act(ui, "Remove background", "", on, background);
                #[cfg(feature = "ai-remove")]
                act(ui, "Remove object (AI)", "", part, Action::RemoveObject);
                let fill = Action::ContentAwareFill;
                act(ui, "Content-aware fill", "", part, fill);
                act(ui, "Mask to selection", "", part, Action::MaskToSelection);
                separator(ui);
                submenu(ui, "Rotate and flip", |ui| {
                    for (label, op) in [
                        (noop("Rotate 90° left"), ImageOp::RotateLeft),
                        (noop("Rotate 90° right"), ImageOp::RotateRight),
                        (noop("Flip horizontally"), ImageOp::FlipHorizontal),
                        (noop("Flip vertically"), ImageOp::FlipVertical),
                    ] {
                        act(ui, label, "", on, Action::Image(op));
                    }
                });
                act(ui, "Crop to selection", "", part, Action::CropToSelection);
                let reset = Action::Image(ImageOp::ResetCrop);
                act(ui, "Reset crop", "", on, reset);
                act(ui, "Distort corners", "", on, Action::DistortPicture);
                act(ui, "Replace image…", "", on, Action::ReplaceImage);
            });
            menu(ui, "Filter", |ui| {
                let on = !editor.selected_images().is_empty();
                let filters: Vec<_> = catalog().into_iter().filter(|t| t.op == "filter").collect();
                for category in [
                    noop("Blur"),
                    noop("Sharpen"),
                    noop("Noise"),
                    noop("Light"),
                    noop("Stylize"),
                ] {
                    submenu(ui, category, |ui| {
                        for tool in filters.iter().filter(|t| t.category == category) {
                            act(ui, tool.label, "", on, Action::Filter(tool.id));
                        }
                    });
                }
            });
            menu(ui, "View", |ui| {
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
                separator(ui);
                act(ui, "Preview in feed and story…", "", true, Action::Preview);
                let safe = if canvas.show_safe_zones {
                    noop("Hide safe zones")
                } else {
                    noop("Show safe zones")
                };
                act(ui, safe, "", true, Action::ToggleSafeZones);
                let comments = if canvas.show_comments {
                    noop("Hide comments")
                } else {
                    noop("Show comments")
                };
                act(ui, comments, "", true, Action::ToggleComments);
                let snap = if canvas.snapping {
                    noop("Turn snapping off")
                } else {
                    noop("Turn snapping on")
                };
                act(ui, snap, "", true, Action::ToggleSnapping);
                let pick = |on: bool, hide, show| if on { hide } else { show };
                let outlines = pick(
                    canvas.outline_view,
                    noop("Leave outline view"),
                    noop("Outline view"),
                );
                act(
                    ui,
                    outlines,
                    "Ctrl+Shift+Y",
                    true,
                    Action::ToggleOutlineView,
                );
                separator(ui);
                submenu(ui, "Guides and grid", |ui| {
                    let rulers = pick(canvas.show_rulers, noop("Hide rulers"), noop("Show rulers"));
                    act(ui, rulers, "Ctrl+R", true, Action::ToggleRulers);
                    let guides = pick(canvas.show_guides, noop("Hide guides"), noop("Show guides"));
                    act(ui, guides, "Ctrl+;", true, Action::ToggleGuides);
                    let lock = pick(
                        canvas.lock_guides,
                        noop("Unlock guides"),
                        noop("Lock guides"),
                    );
                    act(ui, lock, "", true, Action::LockGuides);
                    let any = !editor.doc.guides.is_empty();
                    act(ui, "Clear guides", "", any, Action::ClearGuides);
                    separator(ui);
                    let gridded = canvas.show_grid && editor.doc.grid.is_some();
                    let grid = pick(gridded, noop("Hide grid"), noop("Show grid"));
                    act(ui, grid, "Ctrl+'", true, Action::ToggleGrid);
                    act(ui, "Layout grid…", "", true, Action::GridSettings);
                });
                submenu(ui, "Panels", |ui| {
                    act(
                        ui,
                        "Show or hide panels",
                        noop("Tab"),
                        true,
                        Action::TogglePanels,
                    );
                    let shown = crate::app::workspace::shown(ui.ctx());
                    for (part, on, hide, show) in [
                        (
                            Part::Tools,
                            shown.tools,
                            noop("Hide tools"),
                            noop("Show tools"),
                        ),
                        (
                            Part::Layers,
                            shown.layers,
                            noop("Hide layers panel"),
                            noop("Show layers panel"),
                        ),
                        (
                            Part::Properties,
                            shown.properties,
                            noop("Hide properties panel"),
                            noop("Show properties panel"),
                        ),
                    ] {
                        act(ui, pick(on, hide, show), "", true, Action::TogglePart(part));
                    }
                    act(ui, "History", "", true, Action::ToggleHistory);
                    separator(ui);
                    submenu(ui, "Workspace", |ui| {
                        let mark = |on: bool| if on { "✔" } else { "" };
                        let usual = mark(shown.usual);
                        act(ui, "Default", usual, true, Action::Workspace(None));
                        for (at, name) in shown.saved.iter().enumerate() {
                            let chosen = mark(shown.chosen == Some(at));
                            act(ui, name, chosen, true, Action::Workspace(Some(at)));
                        }
                        separator(ui);
                        act(ui, "Save workspace…", "", true, Action::SaveWorkspace);
                        ui.add_enabled_ui(!shown.saved.is_empty(), |ui| {
                            submenu(ui, "Delete workspace", |ui| {
                                for (at, name) in shown.saved.iter().enumerate() {
                                    act(ui, name, "", true, Action::DeleteWorkspace(at));
                                }
                            });
                        });
                    });
                });
                act(ui, "AI assistant", "", true, Action::Assistant);
                separator(ui);
                act(ui, "Next design", NEXT_KEYS, true, Action::NextTab);
                let back = Action::PreviousTab;
                act(ui, "Previous design", PREVIOUS_KEYS, true, back);
            });
            menu(ui, "Help", |ui| {
                let search = Action::SearchCommands;
                act(ui, "Search commands…", "Ctrl+K", true, search);
                act(ui, "Keyboard shortcuts", "", true, Action::Shortcuts);
                act(ui, "How to use Kinwell", "", true, Action::HowTo);
                act(ui, "Getting started", "", true, Action::Guide);
                separator(ui);
                let mark = if crate::updates::enabled() { "✔" } else { "" };
                act(
                    ui,
                    "Check for new versions when the app starts",
                    mark,
                    true,
                    Action::ToggleUpdateCheck,
                );
            });
            let next = ui.cursor();
            end = if rtl { next.right() } else { next.left() };
        });
    });
    end
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect};
    use tandem_core::{Document, TextEngine};

    /// The smallest window allowed.
    const WINDOW: egui::Vec2 = vec2(1100.0, 700.0);

    #[test]
    fn long_menus_stay_inside_the_smallest_window() {
        let editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let canvas = Canvas::default();
        for title in ["File", "Edit", "Object", "Type", "Select", "View"] {
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx);
            let frame = |events: Vec<Event>| {
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                    events,
                    ..RawInput::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    menu_bar(ui, &editor, &canvas, &[], &[], &mut Vec::new());
                });
                output.textures_delta.clear();
                output
            };
            let click = |at: Pos2, pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::default(),
            };
            let at = frame(Vec::new())
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == title => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .expect("the menu is on the bar");
            frame(vec![Event::PointerMoved(at), click(at, true)]);
            frame(vec![click(at, false)]);
            for _ in 0..4 {
                frame(Vec::new());
            }
            let lowest = ctx.memory(|memory| {
                memory
                    .areas()
                    .visible_layer_ids()
                    .iter()
                    .filter_map(|layer| memory.area_rect(layer.id))
                    .map(|rect| rect.bottom())
                    .fold(0.0, f32::max)
            });
            assert!(lowest > 100.0, "{title} did not open");
            assert!(lowest <= WINDOW.y, "{title} reaches {lowest}");
            // The long one takes the height there is before it scrolls.
            if title == "Object" {
                let tall = ctx.memory(|memory| {
                    memory
                        .areas()
                        .visible_layer_ids()
                        .iter()
                        .filter(|layer| layer.order == egui::Order::Foreground)
                        .filter_map(|layer| memory.area_rect(layer.id))
                        .map(|rect| rect.height())
                        .fold(0.0, f32::max)
                });
                assert!(tall > 600.0, "{title} is only {tall} tall");
            }
        }
    }
}
