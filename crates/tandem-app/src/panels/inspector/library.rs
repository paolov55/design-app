//! The library of saved elements in the right panel.

use std::collections::HashMap;
use std::path::PathBuf;
use tandem_i18n::{tr, trf};

use eframe::egui::{self, Align, Layout, RichText, vec2};
use tandem_core::{
    Clip, Command, Document, Rect, Swatch, TextEngine, TextStyle, render::render_format,
};

use super::{heading, pick_swatches};
use crate::app::library::{Element, Library};
use crate::editor::Editor;
use crate::panels::widgets::called;
use crate::theme;

/// Side of an element's small picture, in points.
const THUMB: f32 = 36.0;

#[derive(Default)]
pub struct Shelf {
    library: Option<Library>,
    /// The small pictures drawn so far; none if one could not be drawn.
    thumbs: HashMap<PathBuf, Option<egui::TextureHandle>>,
    /// The element whose deletion waits for a second click.
    deleting: Option<PathBuf>,
}

impl Shelf {
    pub(crate) fn library(&mut self) -> &mut Library {
        self.library
            .get_or_insert_with(|| Library::load(Library::default_folder()))
    }

    /// Saves the selected layers, under the first one's name, for the brand of
    /// the design.
    pub fn save_selection(&mut self, editor: &mut Editor) {
        let ids = editor.selection.clone();
        let Some(first) = ids.first() else {
            editor.say("Select what to save first.");
            return;
        };
        let name = match editor.doc.group_path(*first).first() {
            Some(&group) => (editor.doc.groups.iter())
                .find(|g| g.id == group)
                .map(|g| g.name.clone()),
            None => editor.doc.layer(*first).map(|l| l.name.clone()),
        }
        .unwrap_or_default();
        let clip = editor.doc.copy(&ids);
        let brand = editor.doc.brand.clone();
        let library = self.library();
        library.add(&name, brand.as_deref(), &clip);
        let message = library
            .problem
            .clone()
            .unwrap_or_else(|| trf!("Saved \"{name}\" to the library.", name));
        editor.say(message);
    }
}

/// Buttons to keep this design's colours and styles for other designs, and to
/// bring in the ones kept from them.
pub(super) fn kit(ui: &mut egui::Ui, editor: &mut Editor, shelf: &mut Shelf) {
    let brand = editor.doc.brand.clone();
    let brand = brand.as_deref();
    let kit = shelf.library().kit(brand);

    let kept_colour =
        |s: &Swatch| (kit.swatches.iter()).any(|k| k.color == s.color && k.name == s.name);
    let kept_style = |s: &TextStyle| {
        (kit.text_styles.iter()).any(|k| k.name == s.name && k.values() == s.values())
    };
    let unkept = !editor.doc.swatches.iter().all(kept_colour)
        || !editor.doc.text_styles.iter().all(kept_style);
    if unkept
        && ui
            .button(tr("Keep for other designs"))
            .on_hover_text(match brand {
                Some(_) => tr("Offer these colours and text styles to this brand's designs"),
                None => tr("Offer these colours and text styles to every design"),
            })
            .clicked()
    {
        let (colours, styles) = (&editor.doc.swatches, &editor.doc.text_styles);
        shelf.library().keep(brand, colours, styles);
    }

    let new_colours: Vec<Swatch> = (kit.swatches.iter())
        .filter(|k| editor.doc.swatch_of(k.color).is_none())
        .cloned()
        .collect();
    let new_styles: Vec<TextStyle> = (kit.text_styles.iter())
        .filter(|k| !(editor.doc.text_styles.iter()).any(|s| s.name.eq_ignore_ascii_case(&k.name)))
        .cloned()
        .collect();
    if !new_colours.is_empty() {
        let colors: Vec<_> = new_colours.iter().map(|s| s.color).collect();
        let hint = tr("Click to add to this design, right-click to stop keeping it");
        let (added, forgotten) = pick_swatches(ui, tr("Kept colours"), &colors, hint);
        if let Some(swatch) = added.and_then(|c| new_colours.iter().find(|s| s.color == c)) {
            editor.run_step([Command::AddSwatch {
                name: swatch.name.clone(),
                color: swatch.color,
            }]);
        }
        if let Some(swatch) = forgotten.and_then(|c| new_colours.iter().find(|s| s.color == c)) {
            shelf.library().forget_swatch(brand, swatch);
        }
    }
    if !new_styles.is_empty() {
        ui.label(
            RichText::new(tr("Kept text styles"))
                .small()
                .color(theme::DIM),
        );
        ui.horizontal_wrapped(|ui| {
            for style in &new_styles {
                let button = ui.button(format!("+ {}", style.name)).on_hover_text(tr(
                    "Click to add to this design, right-click to stop keeping it",
                ));
                if button.clicked() {
                    add_style(editor, style);
                }
                if button.secondary_clicked() {
                    shelf.library().forget_style(brand, style);
                }
            }
        });
    }
}

/// A style comes in the way a pasted layer's would, with no layer.
fn add_style(editor: &mut Editor, style: &TextStyle) {
    let clip = Clip {
        layers: Vec::new(),
        assets: Vec::new(),
        formats: Vec::new(),
        groups: Vec::new(),
        text_styles: vec![style.clone()],
        symbols: Vec::new(),
    };
    editor.run_step([Command::Paste {
        clip: Box::new(clip),
        offset: 0.0,
    }]);
}

/// The elements offered to this design, each with a picture, to place in it.
pub(super) fn section(ui: &mut egui::Ui, editor: &mut Editor, shelf: &mut Shelf) {
    ui.separator();
    heading(ui, "Library");
    let brand = editor.doc.brand.clone();
    let elements: Vec<Element> = (shelf.library().elements().iter())
        .filter(|e| e.suits(brand.as_deref()))
        .cloned()
        .collect();
    let note = if elements.is_empty() {
        tr(
            "Keep logos and other elements here to use in any design: select them, \
         then Object > Save to library.",
        )
    } else {
        tr("Click a picture to place it in this design.")
    };
    ui.label(RichText::new(note).small().color(theme::DIM));
    for element in elements {
        ui.push_id(&element.file, |ui| row(ui, editor, shelf, &element));
    }
    if let Some(problem) = shelf.library().problem.clone() {
        ui.label(RichText::new(problem).small().color(theme::LOCAL));
    }
}

fn row(ui: &mut egui::Ui, editor: &mut Editor, shelf: &mut Shelf, element: &Element) {
    let thumb = match shelf.thumbs.get(&element.file) {
        Some(thumb) => thumb.clone(),
        None => {
            let thumb = shelf.library().open(element).and_then(|clip| {
                let picture = thumbnail(&clip, &mut editor.text, ui.pixels_per_point())?;
                Some(
                    ui.ctx()
                        .load_texture("element", picture, egui::TextureOptions::LINEAR),
                )
            });
            shelf.thumbs.insert(element.file.clone(), thumb.clone());
            thumb
        }
    };
    ui.horizontal(|ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(THUMB, THUMB), egui::Sense::click());
        ui.painter()
            .rect_filled(rect, 3.0, egui::Color32::from_gray(96));
        if let Some(thumb) = &thumb {
            let size = thumb.resolution_vec2();
            let size = size * (THUMB / size.x.max(size.y)).min(1.0 / ui.pixels_per_point());
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            let at = egui::Rect::from_center_size(rect.center(), size);
            ui.painter().image(thumb.id(), at, uv, egui::Color32::WHITE);
        }
        if response.on_hover_text(tr("Place in this design")).clicked()
            && let Some(clip) = shelf.library().open(element)
        {
            editor.selection = editor.run_step([Command::Paste {
                clip: Box::new(clip),
                offset: 0.0,
            }]);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let asked = shelf.deleting.as_ref() == Some(&element.file);
            let label = if asked { tr("Delete?") } else { "✖" };
            let what = tr("Delete from the library. Designs that use it keep it.");
            let size = egui::vec2(24.0, 24.0);
            let button = ui.add(egui::Button::new(label).small().min_size(size));
            // The cross alone would be read out as its shape.
            let button = if asked { button } else { called(button, what) };
            if button.on_hover_text(what).clicked() {
                if asked {
                    shelf.library().remove(element);
                    shelf.thumbs.remove(&element.file);
                    shelf.deleting = None;
                } else {
                    shelf.deleting = Some(element.file.clone());
                }
            }
            let id = ui.scope_id().with("name");
            let mut name = ui
                .data(|d| d.get_temp::<String>(id))
                .unwrap_or_else(|| element.name.clone());
            let response = ui.add(
                egui::TextEdit::singleline(&mut name)
                    .id(id)
                    .desired_width(ui.available_width()),
            );
            if response.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, name));
            } else {
                if response.lost_focus() && name != element.name {
                    shelf.library().rename(element, &name);
                }
                ui.data_mut(|d| d.remove::<String>(id));
            }
        });
    });
}

/// A picture of an element by itself, as large as the panel shows it.
fn thumbnail(
    clip: &Clip,
    text: &mut TextEngine,
    pixels_per_point: f32,
) -> Option<egui::ColorImage> {
    let format = clip.formats.first()?;
    let mut doc = Document::default();
    let id = doc.add_format("thumbnail", format.width, format.height);
    doc.background = [0; 4];
    let placed = doc.paste(clip, 0.0);
    // Cut the format down to what the element covers.
    let covered = (placed.iter())
        .filter_map(|&layer| doc.layer(layer)?.placements.get(&id).map(|p| p.rect))
        .reduce(|a, b| {
            let (x, y) = (a.x.min(b.x), a.y.min(b.y));
            let right = (a.x + a.w).max(b.x + b.w);
            let bottom = (a.y + a.h).max(b.y + b.h);
            Rect::new(x, y, right - x, bottom - y)
        })?;
    for layer in &mut doc.layers {
        if let Some(placement) = layer.placements.get_mut(&id) {
            placement.rect.x -= covered.x;
            placement.rect.y -= covered.y;
        }
    }
    let (w, h) = (covered.w.ceil().max(1.0), covered.h.ceil().max(1.0));
    let format = doc.format_mut(id)?;
    (format.width, format.height) = (w as u32, h as u32);
    let scale = (THUMB * pixels_per_point / w.max(h)).min(1.0);
    let pixels = render_format(&doc, id, text, scale)?;
    Some(egui::ColorImage::from_rgba_premultiplied(
        [pixels.width() as usize, pixels.height() as usize],
        pixels.data(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{LayerKind, Props};

    #[test]
    fn a_picture_of_an_element_is_cut_to_what_it_covers() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let props = Props {
            fill: [255, 0, 0, 255],
            ..Props::default()
        };
        let at = Rect::new(500.0, 700.0, 200.0, 100.0);
        let square = doc.add_layer(LayerKind::Rect, feed, at, props);
        let clip = doc.copy(&[square]);
        let picture = thumbnail(&clip, &mut TextEngine::bundled_only(), 1.0).unwrap();
        assert_eq!(picture.resolution(), [36, 18]);
        assert_eq!(picture.pixels()[18 * 9 + 18], egui::Color32::RED);
    }
}
