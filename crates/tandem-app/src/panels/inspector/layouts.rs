//! Other ways of arranging the design in a format, shown as small pictures to
//! pick from.

use eframe::egui::{self, Color32, CursorIcon, Rect, Sense, TextureHandle, pos2, vec2};
use tandem_core::render::render_format;
use tandem_core::{Command, FormatId, LayoutOption, TextEngine, photo};
use tandem_i18n::{noop, tr};

use super::heading;
use crate::editor::Editor;
use crate::theme;

/// Pictures to a row.
const COLUMNS: usize = 3;
/// The most a picture may stand, so that a story does not fill the panel.
const TALLEST: f32 = 112.0;

#[derive(Default)]
pub struct Layouts {
    /// What the pictures were drawn from.
    key: Option<Key>,
    made: Vec<(LayoutOption, TextureHandle)>,
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    design: (u64, u64),
    format: FormatId,
    /// Also redrawn when a filter finishes in the background.
    photos: u64,
    width: u32,
}

fn name(option: LayoutOption) -> &'static str {
    match option {
        LayoutOption::Automatic => noop("Automatic"),
        LayoutOption::Swapped => noop("Swapped sides"),
        LayoutOption::OneColumn => noop("One column"),
        LayoutOption::PictureFirst => noop("Picture first"),
        LayoutOption::PictureLast => noop("Picture last"),
        LayoutOption::PictureBehind => noop("Photo behind"),
        LayoutOption::Larger => noop("Larger type"),
        LayoutOption::Airy => noop("More space"),
    }
}

/// The "Layout" part of the format's properties. Nothing is shown where there
/// is nothing to choose from, as in the format the design was made in.
pub(super) fn section(ui: &mut egui::Ui, editor: &mut Editor, state: &mut Layouts) {
    let id = editor.active;
    let cell = (ui.available_width() / COLUMNS as f32 - ui.spacing().item_spacing.x).floor();
    let key = Key {
        design: (editor.generation, editor.revision),
        format: id,
        photos: photo::generation(),
        width: (cell * ui.ctx().pixels_per_point()) as u32,
    };
    // Drawing them takes a moment, so not while a drag is changing the design.
    let dragging = ui.input(|i| i.pointer.any_down());
    let other = state
        .key
        .is_none_or(|k| k.format != id || k.design.0 != editor.generation);
    if state.key != Some(key) && (other || !dragging) {
        state.made = pictures(ui.ctx(), editor, id, cell);
        state.key = Some(key);
    }
    if state.made.len() < 2 {
        return;
    }
    let Some(current) = editor.doc.format(id).map(|f| f.arrangement) else {
        return;
    };

    ui.separator();
    heading(ui, "Layout");
    let mut picked = None;
    for row in state.made.chunks(COLUMNS) {
        ui.horizontal_top(|ui| {
            for (option, texture) in row {
                if tile(ui, cell, *option, texture, *option == current) {
                    picked = Some(*option);
                }
            }
        });
    }
    let by_hand = editor
        .doc
        .layers
        .iter()
        .any(|l| !l.locked && l.placements.get(&id).is_some_and(|p| p.custom));
    if by_hand {
        let note = tr("Choosing one replaces what was moved by hand in this format.");
        ui.label(egui::RichText::new(note).small().color(theme::DIM));
    }
    if let Some(option) = picked.filter(|&o| o != current) {
        editor.run_step([Command::ArrangeFormat { id, option }]);
    }
}

/// One picture with its name. Returns true when it is clicked.
fn tile(
    ui: &mut egui::Ui,
    width: f32,
    option: LayoutOption,
    texture: &TextureHandle,
    current: bool,
) -> bool {
    let label = tr(name(option));
    ui.vertical(|ui| {
        ui.set_width(width);
        let size = texture.resolution_vec2() / ui.ctx().pixels_per_point();
        let (area, response) = ui.allocate_exact_size(vec2(width, size.y + 8.0), Sense::click());
        response
            .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, current, label));
        let picture = Rect::from_center_size(area.center(), size);
        let painter = ui.painter();
        if current || response.hovered() {
            painter.rect_filled(area, 4.0, theme::ROW_ACTIVE);
        }
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), picture, whole, Color32::WHITE);
        let (line, color) = if current {
            (2.0, theme::SHARED)
        } else {
            (1.0, theme::OUTLINE)
        };
        painter.rect_stroke(
            picture,
            0.0,
            egui::Stroke::new(line, color),
            egui::StrokeKind::Outside,
        );
        let color = if current { theme::TEXT } else { theme::DIM };
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(label).small().color(color));
        });
        response.on_hover_cursor(CursorIcon::PointingHand).clicked()
    })
    .inner
}

/// Draws each layout the format can be given, `cell` points wide at most.
fn pictures(
    ctx: &egui::Context,
    editor: &mut Editor,
    id: FormatId,
    cell: f32,
) -> Vec<(LayoutOption, TextureHandle)> {
    let options = editor.doc.layout_options(id);
    if options.len() < 2 {
        return Vec::new();
    }
    let Some(format) = editor.doc.format(id) else {
        return Vec::new();
    };
    let current = format.arrangement;
    let fit = ((cell - 8.0) / format.width as f32).min(TALLEST / format.height as f32);
    let factor = fit * ctx.pixels_per_point();
    let text: &mut TextEngine = &mut editor.text;
    // A slow filter must not hold up the window.
    photo::deferred(|| {
        options
            .into_iter()
            .filter_map(|option| {
                // The one in use is shown as it is, with what was moved by hand.
                let pixmap = if option == current {
                    render_format(&editor.doc, id, text, factor)?
                } else {
                    let mut tried = editor.doc.clone();
                    tried.arrange_format(id, option);
                    render_format(&tried, id, text, factor)?
                };
                let image = egui::ColorImage::from_rgba_premultiplied(
                    [pixmap.width() as usize, pixmap.height() as usize],
                    pixmap.data(),
                );
                let texture = ctx.load_texture(
                    format!("layout-{option:?}"),
                    image,
                    egui::TextureOptions::LINEAR,
                );
                Some((option, texture))
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Document, LayerKind, Props, Rect as Area};

    fn draw(ctx: &egui::Context, editor: &mut Editor, state: &mut Layouts) {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_max_width(236.0);
            section(ui, editor, state);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn a_format_with_a_choice_shows_it_as_pictures() {
        let mut doc = Document::default();
        let feed = doc.add_format("Feed", 1080, 1350);
        let mut editor = Editor::new(doc, TextEngine::bundled_only());
        editor.add_layer(
            LayerKind::Rect,
            Area::new(0.0, 0.0, 1080.0, 720.0),
            Props::default(),
        );
        editor.add_layer(
            LayerKind::Text,
            Area::new(80.0, 800.0, 920.0, 240.0),
            Props {
                text: "Summer sale starts today".into(),
                font_size: 96.0,
                ..Props::default()
            },
        );
        editor.commit();
        let wide = editor.doc.add_format("Wide", 1280, 720);
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut state = Layouts::default();

        editor.active = feed;
        draw(&ctx, &mut editor, &mut state);
        assert!(state.made.is_empty());

        editor.active = wide;
        draw(&ctx, &mut editor, &mut state);
        assert!(state.made.len() >= 2, "{}", state.made.len());
        for (_, texture) in &state.made {
            let size = texture.resolution();
            assert!(size[0] <= 80 && size[1] <= TALLEST as usize, "{size:?}");
        }
    }
}
