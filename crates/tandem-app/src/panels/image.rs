//! The inspector's controls for pictures: crop and transform, then adjustments.

use std::sync::{Arc, Weak};
use tandem_i18n::{noop, tr};

use eframe::egui::{self, RichText};
use serde_json::json;
use tandem_core::adjustment::MASK_SIDE;
use tandem_core::raster_tools::{
    self, Adjustment, Combine, EditStack, Filter, Framing, Histogram, Image, Kind, MaskPart,
    MaskShape, MaskSpec, Op, Point, Retouch, Step, create_step, histogram,
};
use tandem_core::render::render_format;
use tandem_core::{Asset, Command, FormatId, LayerId, Prop, Props, Scope};

use crate::editor::{Editor, Tool};
use crate::image_edits::{
    ImageOp, black_and_white, edit_name, panel_step, settings, sharpen, starting_settings,
    straighten_of, with_setting,
};
use crate::looks::Looks;
use crate::theme;

use super::inspector::dot;
use super::tone;
use super::tone::{adjustment_editor, has_editor};
use super::*;

/// Adjustments that have no slider of their own in the panel.
pub(super) const MORE_ADJUSTMENTS: [(&str, &str); 7] = [
    (noop("Color Balance"), "color_balance"),
    (noop("Photo Filter"), "photo_filter"),
    (noop("Channel Mixer"), "channel_mixer"),
    (noop("Gradient Map"), "gradient_map"),
    (noop("Black & White mix"), "black_and_white"),
    (noop("Posterize"), "posterize"),
    (noop("Threshold"), "threshold"),
];

/// Every adjustment an adjustment layer can be made with.
pub(super) const ADJUSTMENT_LAYERS: [(&str, &str); 14] = [
    (noop("Brightness/Contrast"), "brightness_contrast"),
    (noop("Levels"), "levels"),
    (noop("Curves"), "curves"),
    (noop("Exposure"), "exposure"),
    (noop("Vibrance"), "vibrance"),
    (noop("Hue/Saturation"), "hue_saturation"),
    (noop("Color Balance"), "color_balance"),
    (noop("Black & White"), "black_and_white"),
    (noop("Photo Filter"), "photo_filter"),
    (noop("Channel Mixer"), "channel_mixer"),
    (noop("Invert"), "invert"),
    (noop("Posterize"), "posterize"),
    (noop("Threshold"), "threshold"),
    (noop("Gradient Map"), "gradient_map"),
];

/// The panel for an adjustment layer: where it applies and what it does.
pub(super) fn adjustment_layer_section(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    id: LayerId,
    props: &Props,
    overridden: impl Fn(Prop) -> bool,
    actions: &mut Vec<Action>,
) {
    ui.separator();
    heading(ui, "Adjustment");
    ui.label(RichText::new(tr("Changes everything below this layer, inside its box.")).small());
    ui.label(
        RichText::new(tr(
            "The eraser (E) keeps it off what you brush over, the brush (B) brings it back.",
        ))
        .small(),
    );
    let mut clipped = editor.doc.layer(id).is_some_and(|l| l.clipped);
    if ui
        .checkbox(&mut clipped, tr("Only the layer below"))
        .changed()
    {
        actions.push(if clipped {
            Action::ClipMask
        } else {
            Action::ReleaseMask
        });
    }
    ui.horizontal_wrapped(|ui| {
        for (label, to) in [(tr("Fade bottom"), 1.0), (tr("Fade top"), 0.0)] {
            if ui.button(label).clicked() {
                editor.set_mask(id, Some(fade_box(to)));
                editor.commit();
            }
        }
        if let Some(mask) = &props.mask {
            if ui.button(tr("Invert mask")).clicked() {
                let mut mask = (**mask).clone();
                mask.invert = !mask.invert;
                editor.set_mask(id, Some(mask));
                editor.commit();
            }
            let remove = ui.button(tr("No mask"));
            dot(ui, &remove, overridden(Prop::Mask));
            if remove.clicked() {
                editor.set_mask(id, None);
                editor.commit();
            }
        }
    });

    ui.separator();
    subheading(ui, "Adjustments", overridden(Prop::Edits));
    let tones = props.edits.steps.iter().any(|s| {
        matches!(
            s.op,
            Op::Adjust(Adjustment::Levels { .. } | Adjustment::Curves { .. })
        )
    });
    let below = tones.then(|| below_histogram(ui, editor, id));
    edit_list(ui, editor, id, props, &|_| {
        below
            .clone()
            .unwrap_or_else(|| Arc::new(histogram(&Image::new(1, 1))))
    });
    crate::mirror::menu_button(ui, tr("Add adjustment"), |ui| {
        for (label, tool) in ADJUSTMENT_LAYERS {
            if ui.button(tr(label)).clicked() {
                if let Ok(step) = create_step(tool, &starting_settings(tool)) {
                    let step = Box::new(step);
                    editor.run_step([Command::AddEdit { id, step }]);
                }
                ui.close();
            }
        }
    });
}

const HAIR: &str = noop("The edge follows hair, fur and other fine outlines of the picture");

fn refine_slider(value: &mut f32) -> egui::Slider<'_> {
    egui::Slider::new(value, 0.0..=60.0)
        .text(tr("Refine edge"))
        .max_decimals(0)
}

/// A mask that fades a box out from its middle to the edge at `to` (0 top, 1 bottom).
fn fade_box(to: f32) -> MaskSpec {
    let side = MASK_SIDE as f32;
    let shape = MaskShape::LinearGradient {
        from: Point::new(side / 2.0, side / 2.0),
        to: Point::new(side / 2.0, side * to),
    };
    MaskSpec {
        parts: vec![MaskPart {
            combine: Combine::Replace,
            shape,
        }],
        ..MaskSpec::default()
    }
}

/// The tones of what is under an adjustment layer in the active format.
fn below_histogram(ui: &egui::Ui, editor: &mut Editor, id: LayerId) -> Arc<Histogram> {
    type Cached = (u64, FormatId, Arc<Histogram>);
    let key = egui::Id::unique(("tones below", id));
    let (revision, format) = (editor.revision, editor.active);
    if let Some((was, at, counts)) = ui.data(|d| d.get_temp::<Cached>(key))
        && (was, at) == (revision, format)
    {
        return counts;
    }
    let mut below = editor.doc.clone();
    let under = below.layers.iter().position(|l| l.id == id).unwrap_or(0);
    below.layers.truncate(under);
    // A quarter of the size counts the same tones.
    let mut image = Image::new(1, 1);
    if let Some(pixels) = render_format(&below, format, &mut editor.text, 0.25) {
        image = Image::new(pixels.width(), pixels.height());
        for (to, from) in image.data.chunks_exact_mut(4).zip(pixels.pixels()) {
            let c = from.demultiply();
            to.copy_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
    }
    let counts = Arc::new(histogram(&image));
    ui.data_mut(|d| d.insert_temp::<Cached>(key, (revision, format, counts.clone())));
    counts
}

pub(super) fn image_section(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    props: &Props,
    overridden: impl Fn(Prop) -> bool,
    actions: &mut Vec<Action>,
) {
    let images = editor.selected_images();
    let Some((id, _, _)) = images.into_iter().next() else {
        return;
    };

    if !selecting(editor, id) {
        selection_section(ui, editor, id, props, overridden(Prop::Mask));
    }

    ui.separator();
    subheading(
        ui,
        "Crop and rotate",
        overridden(Prop::Framing) || overridden(Prop::Focus),
    );
    ui.horizontal_wrapped(|ui| {
        let cropping = editor.tool == Tool::Crop;
        if ui
            .add(egui::Button::new(tr("Crop")).selected(cropping))
            .on_hover_text(tr("Drag over the picture (C)"))
            .clicked()
        {
            editor.tool = if cropping { Tool::Move } else { Tool::Crop };
        }
        for (label, tip, op) in [
            ("⟲", tr("Rotate 90° left"), ImageOp::RotateLeft),
            ("⟳", tr("Rotate 90° right"), ImageOp::RotateRight),
            (
                tr("Flip H"),
                tr("Flip horizontally"),
                ImageOp::FlipHorizontal,
            ),
            (tr("Flip V"), tr("Flip vertically"), ImageOp::FlipVertical),
            (
                tr("Reset"),
                tr("Show the whole picture again"),
                ImageOp::ResetCrop,
            ),
        ] {
            if ui.button(label).on_hover_text(tip).clicked() {
                actions.push(Action::Image(op));
            }
        }
    });

    let framing = props.framing;
    let shared = editor.doc.layer(id).map(|l| l.shared.clone());
    let every = editor.scope == Scope::All;
    let accent = |own: bool| match (own, every) {
        (false, true) => theme::SHARED,
        (false, false) => theme::SOFT,
        (true, _) => theme::LOCAL,
    };
    let mut straighten = straighten_of(framing.angle);
    let own = overridden(Prop::Framing)
        && shared
            .as_ref()
            .is_some_and(|s| straighten_of(s.framing.angle) != straighten);
    let slider = TrackSlider {
        label: tr("Straighten"),
        range: -45.0..=45.0,
        zero: 0.0,
        decimals: 1,
        suffix: "°",
        accent: accent(own),
        own,
        others: String::new(),
    };
    if slider.show(ui, &mut straighten) {
        let quarter = framing.angle - straighten_of(framing.angle);
        editor.set_framing(
            id,
            Framing {
                angle: quarter + straighten,
                ..framing
            },
        );
    }
    let mut focus = [props.focus[0] * 100.0, props.focus[1] * 100.0];
    let mut moved = false;
    for (axis, label) in [tr("Position X"), tr("Position Y")].into_iter().enumerate() {
        let own = overridden(Prop::Focus)
            && shared
                .as_ref()
                .is_some_and(|s| s.focus[axis] != props.focus[axis]);
        let slider = TrackSlider {
            label,
            range: 0.0..=100.0,
            zero: 50.0,
            decimals: 0,
            suffix: "%",
            accent: accent(own),
            own,
            others: String::new(),
        };
        moved |= slider.show(ui, &mut focus[axis]);
    }
    if moved {
        editor.set_focus(id, [focus[0] / 100.0, focus[1] / 100.0]);
    }
    if ui
        .button(tr("Centre on subject"))
        .on_hover_text(tr("Keep what looks like the subject in every format"))
        .clicked()
    {
        editor.focus_on_subject();
    }
    if ui
        .button(tr("Remove background"))
        .on_hover_text(tr(
            "For a picture on a plain background. The mask below fine-tunes it.",
        ))
        .clicked()
    {
        actions.push(Action::Image(ImageOp::RemoveBackground));
    }
}

/// What a picture's inspector opens with: its tones, then its adjustments.
pub(super) fn adjust_section(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    props: &Props,
    overridden: impl Fn(Prop) -> bool,
    actions: &mut Vec<Action>,
) {
    let Some((id, _, asset)) = editor.selected_images().into_iter().next() else {
        return;
    };
    ui.separator();
    subheading(ui, "Adjust", overridden(Prop::Edits));
    tone_box(ui, &tones(ui, id, &asset, &props.edits));
    if editor.area_of(id).is_some() {
        ui.label(RichText::new(tr("Adjustments and filters apply inside the selection.")).small());
    }
    sliders(ui, editor, id, props);
    ui.horizontal(|ui| {
        if ui.button(tr("Auto tone")).clicked() {
            actions.push(Action::Image(ImageOp::AutoTone));
        }
        if ui.button(tr("Auto contrast")).clicked() {
            actions.push(Action::Image(ImageOp::AutoContrast));
        }
    });
    ui.horizontal(|ui| {
        for (label, tool, tip) in [
            (tr("Levels"), "levels", "Ctrl+L"),
            (tr("Curves"), "curves", "Ctrl+M"),
        ] {
            if ui.button(label).on_hover_text(tip).clicked() {
                actions.push(Action::Filter(tool));
            }
        }
        crate::mirror::menu_button(ui, tr("More"), |ui| {
            for (label, tool) in MORE_ADJUSTMENTS {
                if ui.button(tr(label)).clicked() {
                    actions.push(Action::Filter(tool));
                    ui.close();
                }
            }
        });
        crate::mirror::menu_button(ui, tr("Looks"), |ui| {
            let mut choose = |ui: &mut egui::Ui, name: &str, at| {
                if ui.button(name).clicked() {
                    actions.push(Action::ApplyLook(at));
                    ui.close();
                }
            };
            for (at, name) in Looks::ready_names().enumerate() {
                choose(ui, tr(name), at);
            }
            if !editor.looks.saved.is_empty() {
                ui.separator();
            }
            for (at, look) in editor.looks.saved.iter().enumerate() {
                choose(ui, &look.name, Looks::READY + at);
            }
            ui.separator();
            let can_save = editor.look_source().is_some();
            let save = egui::Button::new(tr("Save as look…"));
            if ui.add_enabled(can_save, save).clicked() {
                actions.push(Action::SaveLook);
                ui.close();
            }
        });
    });
    ui.horizontal(|ui| {
        for (label, tool, op) in [
            (
                tr("Black & White"),
                Op::Adjust(black_and_white()),
                ImageOp::BlackAndWhite,
            ),
            (
                tr("Invert"),
                Op::Adjust(Adjustment::Invert),
                ImageOp::Invert,
            ),
        ] {
            let on = panel_step(&props.edits, &tool, editor.area_of(id)).is_some();
            if ui.add(egui::Button::new(label).selected(on)).clicked() {
                actions.push(Action::Image(op));
            }
        }
    });

    if !props.edits.is_empty() {
        ui.separator();
        subheading(ui, "Applied edits", overridden(Prop::Edits));
        edit_list(ui, editor, id, props, &|ui| tone::histogram_of(ui, &asset));
        if ui.button(tr("Remove all")).clicked() {
            actions.push(Action::Image(ImageOp::ResetAdjustments));
        }
    }
}

/// The tones of a picture as its edits leave it, counted on a small copy.
fn tones(ui: &egui::Ui, id: LayerId, asset: &Arc<Asset>, edits: &EditStack) -> Arc<Histogram> {
    type Cached = (Weak<Asset>, EditStack, Arc<Histogram>);
    if edits.is_empty() {
        return tone::histogram_of(ui, asset);
    }
    let key = egui::Id::unique(("edited tones", id));
    if let Some((owner, of, counts)) = ui.data(|d| d.get_temp::<Cached>(key))
        && owner.ptr_eq(&Arc::downgrade(asset))
        && of == *edits
    {
        return counts;
    }
    let source = tandem_core::photo::source(asset);
    let every = source.width.max(source.height).div_ceil(480).max(1);
    let mut small = Image::new(source.width.div_ceil(every), source.height.div_ceil(every));
    let wide = small.width;
    for (i, to) in small.data.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i as u32 % wide * every, i as u32 / wide * every);
        let from = (y * source.width + x) as usize * 4;
        to.copy_from_slice(&source.data[from..from + 4]);
    }
    let scale = small.width as f32 / source.width.max(1) as f32;
    let counts = Arc::new(histogram(&raster_tools::render(&small, edits, scale)));
    let cached = (Arc::downgrade(asset), edits.clone(), counts.clone());
    ui.data_mut(|d| d.insert_temp::<Cached>(key, cached));
    counts
}

/// The tones as a filled curve, dark to light.
fn tone_box(ui: &mut egui::Ui, counts: &Histogram) {
    egui::Frame::new()
        .fill(theme::FIELD)
        .corner_radius(12.0)
        .inner_margin(egui::Margin {
            left: 12,
            right: 12,
            top: 12,
            bottom: 0,
        })
        .show(ui, |ui| {
            let size = egui::vec2(ui.available_width(), 56.0);
            let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Image, true, tr("Histogram of the picture"))
            });
            // A square root keeps small counts visible next to a large flat area.
            let bins = &counts.luma;
            let peak = (bins.iter().copied().max().unwrap_or(0) as f32)
                .sqrt()
                .max(1.0);
            let step = rect.width() / bins.len().max(1) as f32;
            for (i, &count) in bins.iter().enumerate() {
                let height = (count as f32).sqrt() / peak * rect.height();
                let x = rect.left() + i as f32 * step;
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(x, rect.bottom() - height),
                        egui::pos2(x + step, rect.bottom()),
                    ),
                    0.0,
                    theme::DIM,
                );
            }
        });
}

/// The edits of a layer, each with a switch, a way to remove it and its settings.
/// `histogram` is of what they work on.
pub(super) fn edit_list(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    id: LayerId,
    props: &Props,
    histogram: &dyn Fn(&egui::Ui) -> Arc<Histogram>,
) {
    let newest = props.edits.steps.last().map(|s| s.id);
    // Strokes made one after another with the same tool share a row.
    let rows = props
        .edits
        .steps
        .chunk_by(|a, b| is_stroke(&a.op) && edit_name(&a.op) == edit_name(&b.op));
    for row in rows {
        let step = &row[0];
        let named = ui.horizontal(|ui| {
            let mut enabled = row.iter().any(|s| s.enabled);
            let part = if row.iter().all(|s| s.mask.is_some()) {
                " (part)"
            } else {
                ""
            };
            let count = match row.len() {
                1 => String::new(),
                n => format!(" × {n}"),
            };
            let name = format!("{}{count}{part}", edit_name(&step.op));
            if ui.checkbox(&mut enabled, name).changed() {
                let commands: Vec<_> = row
                    .iter()
                    .map(|step| {
                        let mut changed = (**step).clone();
                        changed.enabled = enabled;
                        Command::UpdateEdit {
                            id,
                            step: Box::new(changed),
                        }
                    })
                    .collect();
                editor.run_step(commands);
            }
            let cross = called(ui.add(theme::cross()), tr("Remove"));
            if cross.on_hover_text(tr("Remove")).clicked() {
                editor.run_step(row.iter().map(|s| Command::RemoveEdit { id, step: s.id }));
            }
        });
        let own = matches!(&step.op, Op::Adjust(a) if has_editor(a));
        if own || settings(&step.op).is_some() {
            // Open for what was just added from a menu, not for what a slider above made.
            let open = newest == Some(step.id) && (own || matches!(step.op, Op::Filter(_)));
            let reveal = editor.reveal == Some(step.id);
            let scrolling = egui::Id::unique(("reveal", step.id));
            if reveal {
                editor.reveal = None;
                ui.data_mut(|d| d.insert_temp(scrolling, true));
            }
            let section = egui::CollapsingHeader::new(tr("Settings"))
                .id_salt(("edit", step.id))
                .default_open(open)
                .open(reveal.then_some(true))
                .show(ui, |ui| {
                    // Short sliders leave room for long names without widening the panel.
                    ui.spacing_mut().slider_width = 80.0;
                    if let Some(changed) = edit_settings(ui, histogram, step) {
                        editor.run(Command::UpdateEdit {
                            id,
                            step: Box::new(changed),
                        });
                    }
                });
            // Followed until the section has opened, when the panel knows its full height.
            if ui.data(|d| d.get_temp(scrolling)) == Some(true) {
                ui.scroll_to_rect(
                    named.response.rect.union(section.header_response.rect),
                    Some(egui::Align::Min),
                );
                if section.openness >= 1.0 {
                    ui.data_mut(|d| d.remove::<bool>(scrolling));
                }
            }
        }
    }
}

/// Whether an edit was drawn with a brush.
fn is_stroke(op: &Op) -> bool {
    // A removed object is a whole edit of its own, not one stroke of many.
    matches!(op, Op::Paint { .. } | Op::Erase { .. } | Op::Retouch(_))
        && !matches!(op, Op::Retouch(Retouch::Patch { .. }))
}

/// A slider for how far the edge of a selection or mask moves or softens, in the
/// picture's pixels.
fn edge_slider<'a>(value: &'a mut f32, from: f32, label: &'a str) -> egui::Slider<'a> {
    egui::Slider::new(value, from..=300.0)
        .text(label)
        .max_decimals(0)
}

/// Whether the selection is what the person is working on, so that its controls
/// come first in the panel rather than after everything about the layer.
fn selecting(editor: &Editor, id: LayerId) -> bool {
    editor.tool == Tool::Area || editor.area_of(id).is_some() || editor.painted_mask() == Some(id)
}

/// The selection and mask controls, at the top of the panel while selecting.
pub(super) fn selection_first(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    props: &Props,
    overridden: impl Fn(Prop) -> bool,
) {
    let images = editor.selected_images();
    let Some((id, _, _)) = images.into_iter().next() else {
        return;
    };
    if selecting(editor, id) {
        selection_section(ui, editor, id, props, overridden(Prop::Mask));
    }
}

/// What can be done with the selection, and the layer's mask.
fn selection_section(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    id: LayerId,
    props: &Props,
    overridden: bool,
) {
    ui.separator();
    subheading(ui, "Selection and mask", overridden);
    if editor.area_of(id).is_some() {
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(tr("Content-aware fill"))
                .on_hover_text(tr("Replace what is selected with what surrounds it"))
                .clicked()
            {
                editor.content_aware_fill();
            }
            #[cfg(feature = "ai-remove")]
            if ui
                .button(tr("Remove object (AI)"))
                .on_hover_text(tr("Draw the background where the selected object is"))
                .clicked()
            {
                editor.removal_asked = true;
            }
            if ui
                .button(tr("Mask to selection"))
                .on_hover_text(tr("Hide the rest of the picture, without deleting it"))
                .clicked()
            {
                editor.mask_to_area();
            }
            if ui
                .button(tr("Copy to new layer"))
                .on_hover_text("Ctrl+J")
                .clicked()
            {
                editor.copy_selection_to_layer();
            }
            if ui
                .button(tr("Cut to new layer"))
                .on_hover_text("Ctrl+Shift+J")
                .clicked()
            {
                editor.cut_selection_to_layer();
            }
            ui.color_edit_button_srgb(&mut editor.brush.color)
                .on_hover_text(tr("The brush's colour"));
            if ui
                .button(tr("Fill##do"))
                .on_hover_text("Alt+Delete")
                .clicked()
            {
                editor.fill_selection();
            }
            if ui
                .button(tr("Invert selection"))
                .on_hover_text("Ctrl+Shift+I")
                .clicked()
            {
                editor.invert_area();
            }
            if ui
                .button(tr("Deselect"))
                .on_hover_text(crate::keymap::shown(ui.ctx(), "Ctrl+D or Esc"))
                .clicked()
            {
                editor.deselect_area();
            }
        });
        #[cfg(feature = "ai-remove")]
        {
            use crate::app::remove_object::{delete_model, has_model, megabytes};
            let size = megabytes(inpaint_model::BYTES);
            if has_model()
                && ui
                    .button(tandem_i18n::trf!("Delete downloaded model ({size})", size))
                    .on_hover_text(tr("Remove object (AI) will ask to download it again"))
                    .clicked()
            {
                delete_model();
            }
        }
        if let Some(area) = editor.area.as_mut().filter(|a| a.layer == id) {
            let (mut grow, mut feather) = (area.mask.grow, area.mask.feather);
            let expanded = ui
                .add(edge_slider(&mut grow, -300.0, tr("Expand")))
                .on_hover_text(tr("Below zero contracts the selection"))
                .changed();
            let softened = ui
                .add(edge_slider(&mut feather, 0.0, tr("Soft edge")))
                .changed();
            let mut refine = area.mask.refine;
            let refined = ui.add(refine_slider(&mut refine)).on_hover_text(HAIR);
            if expanded || softened || refined.changed() {
                let mask = Arc::make_mut(&mut area.mask);
                (mask.grow, mask.feather, mask.refine) = (grow, feather, refine);
            }
        }
    } else if ui.button(tr("Select part…")).on_hover_text("W").clicked() {
        editor.tool = Tool::Area;
    }
    ui.horizontal(|ui| {
        if ui.button(tr("Fade bottom")).clicked() {
            editor.fade(true);
        }
        if ui.button(tr("Fade top")).clicked() {
            editor.fade(false);
        }
    });
    let Some(mask) = props.mask.as_deref() else {
        return;
    };
    let mut brushing = editor.masking == Some(id);
    if ui
        .add(egui::Button::new(tr("Brush the mask")).selected(brushing))
        .on_hover_text(tr("Fix by hand what the mask hides"))
        .clicked()
    {
        brushing = !brushing;
        editor.masking = brushing.then_some(id);
        if brushing && !matches!(editor.tool, Tool::Brush | Tool::Eraser) {
            editor.tool = Tool::Brush;
        }
    }
    if brushing {
        ui.label(
            RichText::new(tr(
                "The brush (B) shows what you paint over, the eraser (E) hides it.",
            ))
            .small(),
        );
    }
    let mut changed = None;
    let mut feather = mask.feather;
    let slider = egui::Slider::new(&mut feather, 0.0..=300.0)
        .text(tr("Feather"))
        .logarithmic(true)
        .max_decimals(0);
    if ui.add(slider).changed() {
        changed = Some(MaskSpec {
            feather,
            ..mask.clone()
        });
    }
    let mut grow = mask.grow;
    if ui
        .add(edge_slider(&mut grow, -300.0, tr("Expand")))
        .changed()
    {
        changed = Some(MaskSpec {
            grow,
            ..mask.clone()
        });
    }
    let mut refine = mask.refine;
    if ui
        .add(refine_slider(&mut refine))
        .on_hover_text(HAIR)
        .changed()
    {
        changed = Some(MaskSpec {
            refine,
            ..mask.clone()
        });
    }
    let mut clean_edges = mask.clean_edges;
    if ui
        .checkbox(&mut clean_edges, tr("Clean edge colours"))
        .on_hover_text(tr(
            "Take the old background's colour out of the rim of the cut-out",
        ))
        .changed()
    {
        changed = Some(MaskSpec {
            clean_edges,
            ..mask.clone()
        });
    }
    let mut density = mask.density * 100.0;
    let slider = egui::Slider::new(&mut density, 0.0..=100.0)
        .text(tr("Mask strength"))
        .suffix("%")
        .max_decimals(0);
    if ui.add(slider).changed() {
        changed = Some(MaskSpec {
            density: density / 100.0,
            ..mask.clone()
        });
    }
    let background = mask
        .parts
        .iter()
        .position(|p| matches!(p.shape, MaskShape::NotBackground { .. }));
    if let Some(index) = background
        && let MaskShape::NotBackground {
            mut tolerance,
            keep_subject,
        } = mask.parts[index].shape
        && ui
            .add(egui::Slider::new(&mut tolerance, 0..=128).text(tr("Background range")))
            .on_hover_text(tr(
                "Higher takes away more of what is close to the background's colour",
            ))
            .changed()
    {
        let mut with = mask.clone();
        with.parts[index].shape = MaskShape::NotBackground {
            tolerance,
            keep_subject,
        };
        changed = Some(with);
    }
    let mut invert = mask.invert;
    if ui.checkbox(&mut invert, tr("Invert mask")).changed() {
        changed = Some(MaskSpec {
            invert,
            ..mask.clone()
        });
    }
    if let Some(mask) = changed {
        editor.set_mask(id, Some(mask));
    }
    if ui.button(tr("Remove mask")).clicked() {
        editor.set_mask(id, None);
    }
}

/// The controls of one edit. Returns the step as changed, if it was.
fn edit_settings(
    ui: &mut egui::Ui,
    histogram: &dyn Fn(&egui::Ui) -> Arc<Histogram>,
    step: &Step,
) -> Option<Step> {
    let mut changed = None;
    let mut settings = settings(&step.op).map(|s| s.1).unwrap_or_default();
    if let Op::Adjust(adjustment) = &step.op
        && has_editor(adjustment)
    {
        let id = egui::Id::unique(("adjustment", step.id));
        changed = adjustment_editor(ui, id, histogram, adjustment).map(|a| Step {
            op: Op::Adjust(a),
            ..step.clone()
        });
        settings.clear();
    }
    for (param, value) in settings {
        let new = match param.kind {
            Kind::Number { min, max, default } => {
                let mut v = value.as_f64().unwrap_or(f64::from(default)) as f32;
                let slider = egui::Slider::new(&mut v, min..=max)
                    .text(tr(param.label))
                    .logarithmic(min >= 0.0 && max > 150.0)
                    .max_decimals(if max <= 20.0 { 1 } else { 0 });
                ui.add(slider).changed().then(|| json!(v))
            }
            Kind::Toggle { default } => {
                let mut on = value.as_bool().unwrap_or(default);
                ui.checkbox(&mut on, tr(param.label))
                    .changed()
                    .then(|| json!(on))
            }
            Kind::Color { default } => {
                let mut color = serde_json::from_value(value).unwrap_or(default);
                ui.horizontal(|ui| {
                    let response = ui.color_edit_button_srgb(&mut color);
                    ui.label(tr(param.label));
                    response.changed()
                })
                .inner
                .then(|| json!(color))
            }
            Kind::Data => None,
        };
        if let Some(new) = new {
            changed = with_setting(step, param.name, new);
        }
    }
    let mut opacity = step.opacity * 100.0;
    let slider = egui::Slider::new(&mut opacity, 0.0..=100.0)
        .text(tr("Strength"))
        .suffix("%")
        .max_decimals(0);
    if ui.add(slider).changed() {
        changed = Some(Step {
            opacity: opacity / 100.0,
            ..changed.unwrap_or_else(|| step.clone())
        });
    }
    changed
}

fn subheading(ui: &mut egui::Ui, title: &str, overridden: bool) {
    ui.horizontal(|ui| {
        heading(ui, title);
        if overridden {
            ui.label(RichText::new("●").small().color(theme::LOCAL));
        }
    });
}

/// One slider. Returns true when the value changed.
/// One slider of the Adjust panel: the edit it belongs to and its number in it.
struct Knob {
    label: &'static str,
    min: f32,
    max: f32,
    /// The edit with every number at rest.
    rest: fn() -> Op,
    number: fn(&mut Op) -> Option<&mut f32>,
}

fn exposure_at_rest() -> Op {
    Op::Adjust(Adjustment::Exposure {
        exposure: 0.0,
        offset: 0.0,
        gamma: 1.0,
    })
}

fn tone_at_rest() -> Op {
    Op::Adjust(Adjustment::BrightnessContrast {
        brightness: 0.0,
        contrast: 0.0,
    })
}

fn vibrance_at_rest() -> Op {
    Op::Adjust(Adjustment::Vibrance {
        vibrance: 0.0,
        saturation: 0.0,
    })
}

fn temperature_at_rest() -> Op {
    Op::Adjust(Adjustment::Temperature {
        temperature: 0.0,
        tint: 0.0,
    })
}

fn hue_at_rest() -> Op {
    Op::Adjust(Adjustment::HueSaturation {
        hue: 0.0,
        saturation: 0.0,
        lightness: 0.0,
        colorize: false,
        ranges: Default::default(),
    })
}

const KNOBS: [Knob; 9] = [
    Knob {
        label: noop("Exposure"),
        min: -3.0,
        max: 3.0,
        rest: exposure_at_rest,
        number: |op| match op {
            Op::Adjust(Adjustment::Exposure { exposure, .. }) => Some(exposure),
            _ => None,
        },
    },
    Knob {
        label: noop("Contrast"),
        min: -100.0,
        max: 100.0,
        rest: tone_at_rest,
        number: |op| match op {
            Op::Adjust(Adjustment::BrightnessContrast { contrast, .. }) => Some(contrast),
            _ => None,
        },
    },
    Knob {
        label: noop("Saturation"),
        min: -100.0,
        max: 100.0,
        rest: vibrance_at_rest,
        number: |op| match op {
            Op::Adjust(Adjustment::Vibrance { saturation, .. }) => Some(saturation),
            _ => None,
        },
    },
    Knob {
        label: noop("Temperature"),
        min: -100.0,
        max: 100.0,
        rest: temperature_at_rest,
        number: |op| match op {
            Op::Adjust(Adjustment::Temperature { temperature, .. }) => Some(temperature),
            _ => None,
        },
    },
    Knob {
        label: noop("Brightness"),
        min: -100.0,
        max: 100.0,
        rest: tone_at_rest,
        number: |op| match op {
            Op::Adjust(Adjustment::BrightnessContrast { brightness, .. }) => Some(brightness),
            _ => None,
        },
    },
    Knob {
        label: noop("Vibrance"),
        min: -100.0,
        max: 100.0,
        rest: vibrance_at_rest,
        number: |op| match op {
            Op::Adjust(Adjustment::Vibrance { vibrance, .. }) => Some(vibrance),
            _ => None,
        },
    },
    Knob {
        label: noop("Tint"),
        min: -100.0,
        max: 100.0,
        rest: temperature_at_rest,
        number: |op| match op {
            Op::Adjust(Adjustment::Temperature { tint, .. }) => Some(tint),
            _ => None,
        },
    },
    Knob {
        label: noop("Hue"),
        min: -180.0,
        max: 180.0,
        rest: hue_at_rest,
        number: |op| match op {
            Op::Adjust(Adjustment::HueSaturation { hue, .. }) => Some(hue),
            _ => None,
        },
    },
    Knob {
        label: noop("Sharpen"),
        min: 0.0,
        max: 100.0,
        rest: || sharpen(0.0),
        number: |op| match op {
            Op::Filter(Filter::Sharpen { amount }) => Some(amount),
            _ => None,
        },
    },
];

fn sliders(ui: &mut egui::Ui, editor: &mut Editor, id: LayerId, props: &Props) {
    let Some(layer) = editor.doc.layer(id) else {
        return;
    };
    let area = editor.area_of(id).cloned();
    let step_of = |edits: &EditStack, knob: &Knob| {
        panel_step(edits, &(knob.rest)(), area.as_ref()).map(|s| s.op.clone())
    };
    let value_of = |edits: &EditStack, knob: &Knob| {
        let mut op = step_of(edits, knob)?;
        (knob.number)(&mut op).map(|v| *v)
    };
    let shared = layer.shared.edits.clone();
    let others: Vec<_> = (editor.doc.formats.iter())
        .filter(|f| f.id != editor.active)
        .map(|f| (f.name.clone(), layer.props(f.id).edits))
        .collect();
    let every = editor.scope == Scope::All;

    let mut changed = None;
    for knob in &KNOBS {
        let at_shared = value_of(&shared, knob).unwrap_or(0.0);
        let mut value = value_of(&props.edits, knob).unwrap_or(0.0);
        let decimals = if knob.max <= 5.0 { 2 } else { 0 };
        let own = value != at_shared;
        let elsewhere: Vec<String> = others
            .iter()
            .filter_map(|(name, edits)| {
                let there = value_of(edits, knob).unwrap_or(0.0);
                let shown = signed_number(there.into(), decimals, knob.min < 0.0);
                (there != at_shared).then(|| [name.as_str(), &shown].join(" "))
            })
            .collect();
        let slider = TrackSlider {
            label: tr(knob.label),
            range: knob.min..=knob.max,
            zero: 0.0,
            decimals,
            suffix: "",
            accent: match (own, every) {
                (true, _) => theme::LOCAL,
                (false, true) => theme::SHARED,
                (false, false) => theme::SOFT,
            },
            own,
            others: if every {
                elsewhere.join(", ")
            } else {
                String::new()
            },
        };
        if slider.show(ui, &mut value) {
            changed = Some((knob, value));
        }
    }
    if let Some((knob, value)) = changed {
        let mut op = step_of(&props.edits, knob).unwrap_or_else(|| (knob.rest)());
        if let Some(number) = (knob.number)(&mut op) {
            *number = value;
        }
        editor.set_adjustment(&(knob.rest)(), (op != (knob.rest)()).then_some(op));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use crate::icons::Icons;
    use tandem_core::{Document, TextEngine};

    /// The inspector draws every image control and, left alone, changes nothing.
    #[test]
    fn showing_the_controls_leaves_the_document_alone() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 8, 4);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[128u8; 8 * 4 * 4])
                .unwrap();
        }
        let id = editor.add_image("photo.png", png, None).unwrap();
        editor.image_op(ImageOp::AutoContrast);
        editor.image_op(ImageOp::Invert);
        editor.commit();
        let before = editor.doc.layer(id).unwrap().clone();

        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let (mut canvas, mut icons) = (Canvas::default(), Icons::default());
        let (mut state, mut actions) = (PanelState::default(), Vec::new());
        let mut texts = String::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(280.0, 3200.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                inspector(
                    ui,
                    &mut editor,
                    &mut canvas,
                    &mut icons,
                    &mut state,
                    &mut actions,
                );
            });
            texts = format!("{:?}", output.shapes);
            output.textures_delta.clear();
        }
        for label in [
            "Crop and rotate",
            "Straighten",
            "Sharpen",
            "Applied edits",
            "Levels",
        ] {
            assert!(texts.contains(label), "{label} is missing");
        }
        assert!(actions.is_empty());
        assert_eq!(*editor.doc.layer(id).unwrap(), before);
    }

    /// A click on a slider's track adjusts the picture.
    #[test]
    fn a_click_on_a_track_adjusts_the_picture() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 8, 4);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[128u8; 8 * 4 * 4])
                .unwrap();
        }
        let id = editor.add_image("photo.png", png, None).unwrap();

        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let (mut canvas, mut icons) = (Canvas::default(), Icons::default());
        let (mut state, mut actions) = (PanelState::default(), Vec::new());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(280.0, 1200.0));
        let mut frame = |editor: &mut Editor, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut label = None;
            let mut output = ctx.run_ui(input, |ui| {
                inspector(
                    ui,
                    editor,
                    &mut canvas,
                    &mut icons,
                    &mut state,
                    &mut actions,
                );
            });
            for clipped in &output.shapes {
                if let egui::Shape::Text(text) = &clipped.shape
                    && text.galley.text() == "Contrast"
                {
                    label = Some(text.visual_bounding_rect());
                }
            }
            output.textures_delta.clear();
            label
        };
        frame(&mut editor, Vec::new());
        let label = frame(&mut editor, Vec::new()).unwrap();
        let at = egui::pos2(230.0, label.bottom() + 12.0);
        frame(&mut editor, vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            let press = egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(&mut editor, vec![press]);
        }
        // Left focused, the slider would hold back the undo step and the shortcuts.
        assert!(!ctx.egui_wants_keyboard_input());
        assert!(!editor.doc.layer(id).unwrap().shared.edits.is_empty());
    }

    /// Opening an adjustment's settings must not push the side panel wider.
    #[test]
    fn adjustment_settings_fit_the_side_panel() {
        // The default 280 point panel less its margins.
        const WIDTH: f32 = 256.0;
        for tool in [
            "levels",
            "curves",
            "color_balance",
            "black_and_white",
            "gradient_map",
            "channel_mixer",
        ] {
            let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
            let mut png = Vec::new();
            {
                let mut encoder = png::Encoder::new(&mut png, 8, 4);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                encoder
                    .write_header()
                    .unwrap()
                    .write_image_data(&[128u8; 8 * 4 * 4])
                    .unwrap();
            }
            editor.add_image("photo.png", png, None).unwrap();
            editor.add_filter(tool);
            editor.commit();

            let ctx = egui::Context::default();
            crate::theme::apply(&ctx);
            let (mut canvas, mut icons) = (Canvas::default(), Icons::default());
            let (mut state, mut actions) = (PanelState::default(), Vec::new());
            let mut width = 0.0;
            // Enough frames for the section to finish opening.
            for _ in 0..30 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(WIDTH, 3000.0),
                    )),
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    inspector(
                        ui,
                        &mut editor,
                        &mut canvas,
                        &mut icons,
                        &mut state,
                        &mut actions,
                    );
                    width = ui.min_rect().width();
                });
                output.textures_delta.clear();
            }
            assert!(width <= WIDTH, "{tool} needs {width}");
        }
    }

    /// An adjustment added from a menu lands at the bottom of a long panel.
    #[test]
    fn a_new_adjustment_is_scrolled_into_view() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 8, 4);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[128u8; 8 * 4 * 4])
                .unwrap();
        }
        editor.add_image("photo.png", png, None).unwrap();

        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let (mut canvas, mut icons) = (Canvas::default(), Icons::default());
        let (mut state, mut actions) = (PanelState::default(), Vec::new());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(256.0, 600.0));
        let mut frames = |editor: &mut Editor, count: usize| {
            let mut shown = String::new();
            for _ in 0..count {
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    inspector(
                        ui,
                        editor,
                        &mut canvas,
                        &mut icons,
                        &mut state,
                        &mut actions,
                    );
                });
                shown = visible_text(&output.shapes, screen);
                output.textures_delta.clear();
            }
            shown
        };
        assert!(!frames(&mut editor, 4).contains("Applied edits"));
        editor.add_filter("curves");
        editor.commit();
        let shown = frames(&mut editor, 60);
        assert!(shown.contains("Curves"), "{shown}");
        assert!(shown.contains("Settings"), "{shown}");
    }

    /// The text drawn inside the screen and not clipped away.
    fn visible_text(shapes: &[egui::epaint::ClippedShape], screen: egui::Rect) -> String {
        let mut text = String::new();
        for clipped in shapes {
            if let egui::Shape::Text(shape) = &clipped.shape {
                let at = shape.pos + egui::vec2(1.0, 1.0);
                if screen.contains(at) && clipped.clip_rect.contains(at) {
                    text.push_str(shape.galley.text());
                    text.push('\n');
                }
            }
        }
        text
    }
}
