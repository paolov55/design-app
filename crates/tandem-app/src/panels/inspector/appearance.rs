//! More fills and lines on one object, as in Illustrator's Appearance panel:
//! listed with the one on top first.

use tandem_core::appearance::MAX_EXTRAS;
use tandem_core::{ExtraPaint, PaintKind, Value};

use super::*;

/// The line or fill that a button adds to what is there.
fn added(kind: PaintKind, extras: &[ExtraPaint]) -> ExtraPaint {
    let under = extras.iter().filter(|e| e.behind && e.kind == kind);
    match kind {
        // Wide enough to show round the lines already under the layer, and
        // not their colour.
        PaintKind::Line => {
            let widest = under.max_by(|a, b| a.width.total_cmp(&b.width));
            let black = [0, 0, 0, 255];
            ExtraPaint {
                color: match widest {
                    Some(w) if w.color == black => [255, 255, 255, 255],
                    _ => black,
                },
                width: widest.map_or(12.0, |w| w.width + 12.0),
                ..ExtraPaint::default()
            }
        }
        // A hard shadow: the shape again, down and to the right.
        PaintKind::Fill => {
            let step = 14.0 * (under.count() + 1) as f32;
            ExtraPaint {
                kind,
                offset: [step, step],
                ..ExtraPaint::default()
            }
        }
    }
}

/// Widths and offsets are shown in the pixels of the format being edited.
pub(super) fn section(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    props: &Props,
    scale: f32,
    overridden: bool,
) {
    ui.separator();
    heading(ui, "More fills and lines");
    let mut extras = props.appearance.clone();
    let mut removed = None;
    for (i, extra) in extras.iter_mut().enumerate().rev() {
        ui.push_id(("extra", i), |ui| {
            ui.horizontal(|ui| {
                ui.color_edit_button_srgba_unmultiplied(&mut extra.color);
                ui.label(match extra.kind {
                    PaintKind::Line => "Line",
                    PaintKind::Fill => "Fill",
                });
                ui.checkbox(&mut extra.behind, "Behind");
                if ui.button("✖").on_hover_text("Remove").clicked() {
                    removed = Some(i);
                }
            });
            if extra.kind == PaintKind::Line {
                let mut width = extra.width * scale;
                if field(ui, "Width", &mut width, 0.0..=500.0, false, "") {
                    extra.width = width / scale;
                }
            }
            let [mut x, mut y] = extra.offset.map(|v| v * scale);
            pair(ui, |a, b| {
                if field(a, "Right", &mut x, -500.0..=500.0, false, "") {
                    extra.offset[0] = x / scale;
                }
                if field(b, "Down", &mut y, -500.0..=500.0, false, "") {
                    extra.offset[1] = y / scale;
                }
            });
        });
    }
    if let Some(i) = removed {
        extras.remove(i);
    }
    let response = ui
        .horizontal(|ui| {
            ui.add_enabled_ui(extras.len() < MAX_EXTRAS, |ui| {
                for (label, kind) in [("Add line", PaintKind::Line), ("Add fill", PaintKind::Fill)]
                {
                    if ui.button(label).clicked() {
                        // Under the others, where a wider one still shows.
                        extras.insert(0, added(kind, &extras));
                    }
                }
            });
        })
        .response;
    dot(ui, &response, overridden);
    if extras != props.appearance {
        editor.set_selected(Value::Appearance(extras));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_added_line_is_wider_and_stands_apart_from_the_last() {
        let first = added(PaintKind::Line, &[]);
        let second = added(PaintKind::Line, &[first]);
        assert!(second.width > first.width);
        assert_ne!(second.color, first.color);
        assert!(added(PaintKind::Fill, &[second, first]).offset[0] > 0.0);
    }
}
