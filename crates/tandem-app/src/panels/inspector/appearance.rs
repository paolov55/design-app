//! More fills and lines on one object, as in Illustrator's Appearance panel:
//! listed with the one on top first.

use tandem_core::appearance::MAX_EXTRAS;
use tandem_core::{ExtraPaint, PaintKind, Value};
use tandem_i18n::tr;

use super::*;
use crate::panels::widgets::called;

/// The line or fill that a button adds to what is there, on a layer filled with
/// `fill`.
fn added(kind: PaintKind, extras: &[ExtraPaint], fill: [u8; 4]) -> ExtraPaint {
    let under = extras.iter().filter(|e| e.behind && e.kind == kind);
    match kind {
        // Wide enough to show round the lines already under the layer, and in a
        // colour that stands apart from what is next to it.
        PaintKind::Line => {
            let widest = under.max_by(|a, b| a.width.total_cmp(&b.width));
            let [r, g, b, _] = widest.map_or(fill, |w| w.color);
            let dark = u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b) < 1280;
            ExtraPaint {
                color: if dark {
                    [255, 255, 255, 255]
                } else {
                    [0, 0, 0, 255]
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
    let used = !props.appearance.is_empty();
    fold(ui, "More fills and lines", used, |ui| {
        let mut extras = props.appearance.clone();
        let mut removed = None;
        for (i, extra) in extras.iter_mut().enumerate().rev() {
            ui.push_id(("extra", i), |ui| {
                ui.horizontal(|ui| {
                    ui.color_edit_button_srgba_unmultiplied(&mut extra.color);
                    ui.label(match extra.kind {
                        PaintKind::Line => tr("Line##stroke"),
                        PaintKind::Fill => tr("Fill"),
                    });
                    crate::mirror::checkbox(ui, &mut extra.behind, tr("Behind"));
                    let cross = called(ui.button("✖"), tr("Remove"));
                    if cross.on_hover_text(tr("Remove")).clicked() {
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
                    for (label, kind) in [
                        (tr("Add line"), PaintKind::Line),
                        (tr("Add fill"), PaintKind::Fill),
                    ] {
                        if ui.button(label).clicked() {
                            // Under the others, where a wider one still shows.
                            extras.insert(0, added(kind, &extras, props.fill));
                        }
                    }
                });
            })
            .response;
        dot(ui, &response, overridden);
        if extras != props.appearance {
            editor.set_selected(Value::Appearance(extras));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_extra_line_can_be_picked_and_its_colour_is_listed() {
        let mut editor = Editor::new(
            Document::new_social(),
            tandem_core::TextEngine::bundled_only(),
        );
        let rect = tandem_core::Rect::new(100.0, 100.0, 200.0, 200.0);
        let id = editor
            .add_layer(tandem_core::LayerKind::Rect, rect, Props::default())
            .unwrap();
        let format = editor.active;
        let outside = editor.rect(id, format).unwrap();
        let (x, y) = (outside.x - 5.0, outside.y + outside.h / 2.0);
        assert_eq!(editor.hit(format, x, y), None);
        editor.selection = vec![id];
        editor.set_selected(Value::Appearance(vec![ExtraPaint {
            color: [1, 2, 3, 255],
            width: 40.0,
            ..ExtraPaint::default()
        }]));
        assert_eq!(editor.hit(format, x, y), Some(id));
        assert!(editor.design_colors().contains(&[1, 2, 3, 255]));
    }

    #[test]
    fn each_added_line_is_wider_and_stands_apart_from_the_last() {
        let black = [0, 0, 0, 255];
        let first = added(PaintKind::Line, &[], black);
        assert_eq!(first.color, [255; 4]);
        let second = added(PaintKind::Line, &[first], black);
        assert!(second.width > first.width);
        assert_ne!(second.color, first.color);
        assert!(added(PaintKind::Fill, &[second, first], black).offset[0] > 0.0);
    }
}
