//! The list under Help > Keyboard shortcuts.

use super::dialog;
use super::tabs::STEP_KEYS;
use eframe::egui;
use tandem_i18n::{noop, tr};

use crate::theme;

type Section = (&'static str, &'static [(&'static str, &'static str)]);

const SECTIONS: &[Section] = &[
    (
        noop("Formats"),
        &[
            (
                "Q",
                noop("All formats / this format (hold to switch briefly)"),
            ),
            ("N, Shift+N", noop("Next, previous format")),
            ("F or Shift+O", noop("Format tool")),
            ("Ctrl+Shift+E", noop("Export all formats")),
            ("Ctrl+Alt+E", noop("Export again, as last time")),
        ],
    ),
    (
        noop("Tools"),
        &[
            ("V, A", noop("Move, edit points")),
            ("T", noop("Text")),
            ("P, Shift+P, L, K", noop("Pen, Pencil, Line, Knife")),
            ("R, M or U", noop("Rectangle")),
            ("O", noop("Ellipse")),
            ("C, W", noop("Crop a picture, select part of it")),
            ("B, E, S, J", noop("Brush, Eraser, Clone stamp, Healing")),
            (
                noop("Shift+B, Alt+click"),
                noop("Blob Brush, pick up its colour"),
            ),
            ("[, ]", noop("Smaller, larger brush")),
            ("Shift+[, Shift+]", noop("Softer, harder brush")),
            (noop("Alt+click with the Brush"), noop("Pick up a colour")),
            (
                noop("I, Alt+click"),
                noop("Eyedropper, copy the whole style"),
            ),
            ("Shift+I", noop("Measure")),
            ("Shift+C", noop("Comment")),
            ("Shift+K", noop("Scissors")),
            ("Shift+R", noop("Rotate about a centre")),
            ("Shift+G", noop("Paint bucket")),
            ("Y", noop("Magic wand")),
            ("Shift+S", noop("Scale about a centre")),
            (
                noop("Arrows while drawing"),
                noop("Sides, rows, columns, turns"),
            ),
            ("Shift+`", noop("Curvature")),
            ("Shift+W", noop("Width")),
            ("H or Space, Z", noop("Pan, Zoom")),
            (
                noop("Space while drawing a box"),
                noop("Move where it began"),
            ),
            (noop("Hold Ctrl"), noop("Move layers, from most tools")),
            (noop("Hold a tool button"), noop("The other tools under it")),
        ],
    ),
    (
        noop("Edit"),
        &[
            ("Ctrl+K", noop("Search tools and commands")),
            ("Ctrl+Z, Ctrl+Shift+Z", noop("Undo, redo")),
            ("Ctrl+C, X, V", noop("Copy, cut, paste")),
            ("Ctrl+Shift+V", noop("Paste in place")),
            ("Ctrl+Alt+C, Ctrl+Alt+V", noop("Copy, paste style")),
            ("Alt+A, D, W, S", noop("Align left, right, top, bottom")),
            ("Alt+H, Alt+V", noop("Align to the centre line")),
            ("Shift+H, Shift+V", noop("Flip")),
            (
                "Ctrl+F, Ctrl+B",
                noop("Paste in front of, behind the selection"),
            ),
            (
                "Ctrl+D or Ctrl+J",
                noop("Duplicate; repeats a moved copy's step"),
            ),
            ("Ctrl+Alt+Shift+D", noop("Transform each")),
            (
                noop("Delete with a selection"),
                noop("Clear what is selected"),
            ),
            (
                noop("Alt+Delete with a selection"),
                noop("Fill it with the brush's colour"),
            ),
            (
                noop("Ctrl+J with a selection"),
                noop("Copy it to a new layer"),
            ),
            (
                noop("Ctrl+Shift+J with a selection"),
                noop("Cut it to a new layer"),
            ),
            (
                noop("Ctrl+D with a selection, Ctrl+Shift+D"),
                noop("Deselect, reselect"),
            ),
            (
                noop("Ctrl+Shift+I with a selection"),
                noop("Select the rest instead"),
            ),
            ("Ctrl+Shift+C", noop("Copy the format as a picture")),
            (noop("Alt+drag"), noop("Drag a copy")),
            (
                noop("Ctrl+drag a corner handle"),
                noop("Distort a shape by that corner"),
            ),
            ("Ctrl+A, Ctrl+Shift+A", noop("Select all, deselect")),
            (noop("Arrows, Shift+arrows"), noop("Move 1 px, 10 px")),
            (noop("A sum in a number field"), "1080/2, 90+15*3"),
            (noop("1 to 9, 0"), noop("Opacity 10% to 100%")),
            ("X or Shift+X", noop("Swap fill and line colours")),
            ("D", noop("Default colours")),
            (noop("Alt+click an eye"), noop("Show only that layer")),
            ("Shift+A", noop("Auto layout")),
            ("Ctrl+L, Ctrl+M, Ctrl+U", noop("Levels, curves, hue")),
            (
                "Ctrl+I, Ctrl+Shift+U",
                noop("Invert, black and white a picture"),
            ),
            (
                noop("Right click"),
                noop("Commands for what is under the pointer"),
            ),
        ],
    ),
    (
        noop("Text"),
        &[
            (noop("Enter"), noop("Type in the selected text")),
            ("Esc or Ctrl+Enter", noop("Finish typing")),
            (
                "Ctrl+B, Ctrl+I",
                noop("Bold, italic, also for selected words"),
            ),
            (
                "Ctrl+Shift+U, Ctrl+Shift+/",
                noop("Underline, strikethrough"),
            ),
            ("Ctrl+Shift+>, <", noop("Larger, smaller")),
            ("Ctrl+Shift+L, C, R", noop("Align, while typing")),
            (
                noop("Alt+Left, Right"),
                noop("Letter spacing, while typing"),
            ),
            (noop("Alt+Up, Down"), noop("Line spacing, while typing")),
            ("Ctrl+Shift+O", noop("Create outlines from text or shapes")),
        ],
    ),
    (
        noop("Arrange"),
        &[
            ("Ctrl+], Ctrl+[", noop("Forward, backward")),
            ("], [", noop("To front, to back")),
            ("Alt+], Alt+[", noop("Select the layer above, below")),
            ("Ctrl+G, Ctrl+Shift+G", noop("Group, ungroup")),
            ("Enter, Shift+Enter", noop("Go into or out of a group")),
            ("Ctrl+Shift+H or Ctrl+3", noop("Hide or show")),
            ("Ctrl+Shift+L or Ctrl+2", noop("Lock or unlock")),
            ("Ctrl+Alt+3, Ctrl+Alt+2", noop("Show all, unlock all")),
            (
                "Ctrl+7, Ctrl+Alt+7",
                noop("Make or release a clipping mask"),
            ),
            (
                "Ctrl+8, Ctrl+Alt+8",
                noop("Make or release a compound path"),
            ),
        ],
    ),
    (
        noop("View"),
        &[
            ("Ctrl +, Ctrl -", noop("Zoom in, out")),
            (
                noop("Ctrl+Space click or drag"),
                noop("Zoom in; with Alt, out"),
            ),
            (noop("Ctrl or Alt + wheel"), noop("Zoom at the pointer")),
            ("Ctrl+0, Ctrl+1", noop("Fit all, actual size")),
            (
                noop("Double-click Hand, Zoom"),
                noop("Fit all, actual size"),
            ),
            ("Shift+2", noop("Fit selection")),
            ("Ctrl+R, Ctrl+;, Ctrl+'", noop("Rulers, guides, grid")),
            ("Ctrl+Shift+Y", noop("Outline view")),
            (noop("Alt over a layer"), noop("Show distances")),
            (noop("Tab"), noop("Show or hide panels")),
            ("F6, Shift+F6", noop("Move the keyboard between panels")),
            (STEP_KEYS, noop("Next, previous design")),
            ("Ctrl+W", noop("Close the design")),
        ],
    ),
    (
        noop("French keyboard"),
        &[
            (noop("^ and $"), noop("In place of [ and ]")),
            ("Ctrl+<, Ctrl+Shift+<", noop("Smaller, larger text")),
        ],
    ),
    (
        noop("File"),
        &[
            ("Ctrl+N, Ctrl+Shift+N", noop("New, new from template")),
            ("Ctrl+O, Ctrl+S, Ctrl+Shift+S", noop("Open, save, save as")),
            ("Ctrl+Shift+K or P", noop("Place an image or design")),
        ],
    ),
];

/// Draws the window. Returns true when it should close.
pub(super) fn window(ctx: &egui::Context) -> bool {
    let enter = super::default_button::entered(ctx, "shortcuts");
    let modal = dialog::modal("shortcuts").show(ctx, |ui| {
        ui.set_width(440.0);
        dialog::title(ui, tr("Keyboard shortcuts"));
        ui.label(tr("Ctrl means Cmd on macOS."));
        let height = (ctx.content_rect().height() - 220.0).max(200.0);
        egui::ScrollArea::vertical()
            .max_height(height)
            .show(ui, |ui| {
                for (title, keys) in SECTIONS {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(tr(title)).font(theme::semibold(12.0)));
                    crate::mirror::table(ui, |ui| {
                        egui::Grid::new(title)
                            .striped(true)
                            .min_col_width(190.0)
                            .show(ui, |ui| {
                                for (key, what) in *keys {
                                    let key = crate::keymap::shown(ui.ctx(), key);
                                    crate::mirror::two(
                                        ui,
                                        |ui| crate::mirror::cell(ui, 190.0, |ui| _ = ui.label(key)),
                                        |ui| {
                                            crate::mirror::cell(ui, 190.0, |ui| {
                                                ui.label(tr(what));
                                            })
                                        },
                                    );
                                    ui.end_row();
                                }
                            });
                    });
                }
            });
        ui.add_space(8.0);
        dialog::alone(ui, dialog::primary(tr("Close"))).clicked()
    });
    modal.inner || enter || modal.should_close()
}
