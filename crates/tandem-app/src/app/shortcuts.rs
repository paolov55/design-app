//! The list under Help > Keyboard shortcuts.

use eframe::egui;

use crate::theme;

type Section = (&'static str, &'static [(&'static str, &'static str)]);

const SECTIONS: &[Section] = &[
    (
        "Formats",
        &[
            ("Q", "All formats / this format (hold to switch briefly)"),
            ("N, Shift+N", "Next, previous format"),
            ("F or Shift+O", "Format tool"),
            ("Ctrl+Shift+E", "Export all formats"),
            ("Ctrl+Alt+E", "Export again, as last time"),
        ],
    ),
    (
        "Tools",
        &[
            ("V, A", "Move, edit points"),
            ("T", "Text"),
            ("P, Shift+P, L, K", "Pen, Pencil, Line, Knife"),
            ("R, M or U", "Rectangle"),
            ("O", "Ellipse"),
            ("C, W", "Crop a picture, select part of it"),
            ("B, E, S, J", "Brush, Eraser, Clone stamp, Healing"),
            ("Shift+B, Alt+click", "Blob Brush, pick up its colour"),
            ("[, ]", "Smaller, larger brush"),
            ("Shift+[, Shift+]", "Softer, harder brush"),
            ("Alt+click with the Brush", "Pick up a colour"),
            ("I, Alt+click", "Eyedropper, copy the whole style"),
            ("Shift+I", "Measure"),
            ("Shift+K", "Scissors"),
            ("Shift+R", "Rotate about a centre"),
            ("Shift+G", "Paint bucket"),
            ("Y", "Magic wand"),
            ("Shift+S", "Scale about a centre"),
            ("Arrows while drawing", "Sides, rows, columns, turns"),
            ("Shift+`", "Curvature"),
            ("Shift+W", "Width"),
            ("H or Space, Z", "Pan, Zoom"),
            ("Space while drawing a box", "Move where it began"),
            ("Hold Ctrl", "Move layers, from most tools"),
            ("Hold a tool button", "The other tools under it"),
        ],
    ),
    (
        "Edit",
        &[
            ("Ctrl+K", "Search tools and commands"),
            ("Ctrl+Z, Ctrl+Shift+Z", "Undo, redo"),
            ("Ctrl+C, X, V", "Copy, cut, paste"),
            ("Ctrl+Shift+V", "Paste in place"),
            ("Ctrl+F, Ctrl+B", "Paste in front of, behind the selection"),
            ("Ctrl+D or Ctrl+J", "Duplicate; repeats a moved copy's step"),
            ("Ctrl+Alt+Shift+D", "Transform each"),
            ("Delete with a selection", "Clear what is selected"),
            (
                "Alt+Delete with a selection",
                "Fill it with the brush's colour",
            ),
            ("Ctrl+J with a selection", "Copy it to a new layer"),
            ("Ctrl+Shift+J with a selection", "Cut it to a new layer"),
            (
                "Ctrl+D with a selection, Ctrl+Shift+D",
                "Deselect, reselect",
            ),
            ("Ctrl+Shift+I with a selection", "Select the rest instead"),
            ("Ctrl+Shift+C", "Copy the format as a picture"),
            ("Alt+drag", "Drag a copy"),
            (
                "Ctrl+drag a corner handle",
                "Distort a shape by that corner",
            ),
            ("Ctrl+A, Ctrl+Shift+A", "Select all, deselect"),
            ("Arrows, Shift+arrows", "Move 1 px, 10 px"),
            ("A sum in a number field", "1080/2, 90+15*3"),
            ("1 to 9, 0", "Opacity 10% to 100%"),
            ("X or Shift+X", "Swap fill and line colours"),
            ("D", "Default colours"),
            ("Alt+click an eye", "Show only that layer"),
            ("Ctrl+L, Ctrl+M, Ctrl+U", "Levels, curves, hue"),
            ("Ctrl+I, Ctrl+Shift+U", "Invert, black and white a picture"),
            ("Right click", "Commands for what is under the pointer"),
        ],
    ),
    (
        "Text",
        &[
            ("Enter", "Type in the selected text"),
            ("Esc or Ctrl+Enter", "Finish typing"),
            ("Ctrl+B, Ctrl+I", "Bold, italic, also for selected words"),
            ("Ctrl+Shift+U, Ctrl+Shift+/", "Underline, strikethrough"),
            ("Ctrl+Shift+>, <", "Larger, smaller"),
            ("Ctrl+Shift+L, C, R", "Align, while typing"),
            ("Alt+Left, Right", "Letter spacing, while typing"),
            ("Alt+Up, Down", "Line spacing, while typing"),
            ("Ctrl+Shift+O", "Create outlines from text or shapes"),
        ],
    ),
    (
        "Arrange",
        &[
            ("Ctrl+], Ctrl+[", "Forward, backward"),
            ("], [", "To front, to back"),
            ("Alt+], Alt+[", "Select the layer above, below"),
            ("Ctrl+G, Ctrl+Shift+G", "Group, ungroup"),
            ("Enter, Shift+Enter", "Go into or out of a group"),
            ("Ctrl+Shift+H or Ctrl+3", "Hide or show"),
            ("Ctrl+Shift+L or Ctrl+2", "Lock or unlock"),
            ("Ctrl+Alt+3, Ctrl+Alt+2", "Show all, unlock all"),
            ("Ctrl+7, Ctrl+Alt+7", "Make or release a clipping mask"),
            ("Ctrl+8, Ctrl+Alt+8", "Make or release a compound path"),
        ],
    ),
    (
        "View",
        &[
            ("Ctrl +, Ctrl -", "Zoom in, out"),
            ("Ctrl+Space click or drag", "Zoom in; with Alt, out"),
            ("Ctrl or Alt + wheel", "Zoom at the pointer"),
            ("Ctrl+0, Ctrl+1", "Fit all, actual size"),
            ("Double-click Hand, Zoom", "Fit all, actual size"),
            ("Shift+2", "Fit selection"),
            ("Ctrl+R, Ctrl+;, Ctrl+'", "Rulers, guides, grid"),
            ("Ctrl+Shift+Y", "Outline view"),
            ("Alt over a layer", "Show distances"),
            ("Tab", "Show or hide panels"),
            ("Ctrl+Tab, Ctrl+Shift+Tab", "Next, previous design"),
            ("Ctrl+W", "Close the design"),
        ],
    ),
    (
        "French keyboard",
        &[
            ("^ and $", "In place of [ and ]"),
            ("Ctrl+<, Ctrl+Shift+<", "Smaller, larger text"),
        ],
    ),
    (
        "File",
        &[
            ("Ctrl+N, Ctrl+Shift+N", "New, new from template"),
            ("Ctrl+O, Ctrl+S, Ctrl+Shift+S", "Open, save, save as"),
            ("Ctrl+Shift+K or P", "Place an image or design"),
        ],
    ),
];

/// Draws the window. Returns true when it should close.
pub(super) fn window(ctx: &egui::Context) -> bool {
    let enter = super::default_button::entered(ctx, "shortcuts");
    let modal = egui::Modal::new(egui::Id::unique("shortcuts")).show(ctx, |ui| {
        ui.set_width(440.0);
        ui.label(egui::RichText::new("Keyboard shortcuts").font(theme::semibold(14.0)));
        ui.label("Ctrl means Cmd on macOS.");
        let height = (ctx.content_rect().height() - 160.0).max(200.0);
        egui::ScrollArea::vertical()
            .max_height(height)
            .show(ui, |ui| {
                for (title, keys) in SECTIONS {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(*title).font(theme::semibold(12.0)));
                    egui::Grid::new(title)
                        .striped(true)
                        .min_col_width(190.0)
                        .show(ui, |ui| {
                            for (key, what) in *keys {
                                ui.label(crate::keymap::shown(ui.ctx(), key));
                                ui.label(*what);
                                ui.end_row();
                            }
                        });
                }
            });
        ui.button("Close").clicked()
    });
    modal.inner || enter || modal.should_close()
}
