//! Other ways of arranging the design in a format, shown as small pictures to
//! pick from.

use eframe::egui::{self, Color32, CursorIcon, Rect, Sense, TextureHandle, pos2, vec2};
use tandem_core::render::render_format;
use tandem_core::{Command, FormatId, LayoutOption, TextEngine, photo};
use tandem_i18n::{noop, tr, trf};

use super::heading;
use crate::editor::Editor;
use crate::theme;

/// Pictures to a row, where their names fit under them.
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

/// Every layout there is a name for.
const OPTIONS: [LayoutOption; 8] = [
    LayoutOption::Automatic,
    LayoutOption::Swapped,
    LayoutOption::OneColumn,
    LayoutOption::PictureFirst,
    LayoutOption::PictureLast,
    LayoutOption::PictureBehind,
    LayoutOption::Larger,
    LayoutOption::Airy,
];

/// How wide a picture's place is with this many to a row.
fn cell(ui: &egui::Ui, columns: usize) -> f32 {
    (ui.available_width() / columns as f32 - ui.spacing().item_spacing.x).floor()
}

/// One picture fewer to a row where a name has a word too long to go under one,
/// which would break the word. All names count, so that the row does not change
/// from one format to the next.
fn columns(ui: &egui::Ui, names: impl IntoIterator<Item = &'static str>) -> usize {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let widest = cell(ui, COLUMNS);
    let fits = (names.into_iter().flat_map(str::split_whitespace)).all(|word| {
        let word = word.to_owned();
        let laid = ui
            .painter()
            .layout_no_wrap(word, font.clone(), Color32::WHITE);
        laid.size().x <= widest
    });
    if fits { COLUMNS } else { COLUMNS - 1 }
}

/// The "Layout" part of the format's properties. Nothing is shown where there
/// is nothing to choose from, as in the format the design was made in.
pub(super) fn section(ui: &mut egui::Ui, editor: &mut Editor, state: &mut Layouts) {
    let id = editor.active;
    let columns = columns(ui, OPTIONS.map(|o| tr(name(o))));
    let cell = cell(ui, columns);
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
    for row in state.made.chunks(columns) {
        ui.horizontal_top(|ui| {
            for (option, texture) in row {
                if tile(ui, cell, *option, texture, *option == current) {
                    picked = Some(*option);
                }
            }
        });
    }
    if editor.doc.moved_by_hand(id) {
        let note = tr("Choosing one replaces what was moved by hand in this format.");
        ui.label(egui::RichText::new(note).small().color(theme::DIM));
    }
    if let Some(option) = picked.filter(|&o| o != current) {
        editor.run_step([Command::ArrangeFormat { id, option }]);
    } else if !editor.doc.unlike_layout(id).is_empty() {
        let hint = tr("Formats it does not suit, or that you adjusted by hand, keep their layout.");
        if ui
            .button(tr("Use in other formats"))
            .on_hover_text(hint)
            .clicked()
        {
            use_everywhere(editor, id);
        }
    }
}

/// Gives every other format that can take it the arrangement of `from`, as one
/// step to undo, and says how many that was.
fn use_everywhere(editor: &mut Editor, from: FormatId) {
    let Some(option) = editor.doc.format(from).map(|f| f.arrangement) else {
        return;
    };
    let unlike = editor.doc.unlike_layout(from);
    let (taking, left): (Vec<_>, Vec<_>) = unlike
        .into_iter()
        .partition(|&id| editor.doc.takes_layout(id, option));
    let count = taking.len();
    editor.run_step(
        taking
            .into_iter()
            .map(|id| Command::ArrangeFormat { id, option }),
    );
    editor.say(if left.is_empty() {
        trf!("Formats changed: {count}.", count)
    } else {
        trf!(
            "Formats changed: {count}. Left as they are: {left}.",
            count,
            left = left.len()
        )
    });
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
    crate::mirror::vertical(ui, |ui| {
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

    #[test]
    fn no_language_breaks_a_word_of_a_layout_s_name() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut broken = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_max_width(236.0);
            let font = egui::TextStyle::Small.resolve(ui.style());
            for lang in tandem_i18n::Lang::ALL {
                let names = OPTIONS.map(|o| lang.translate(name(o)));
                let width = cell(ui, columns(ui, names));
                for word in names.into_iter().flat_map(str::split_whitespace) {
                    let laid =
                        ui.painter()
                            .layout_no_wrap(word.into(), font.clone(), Color32::WHITE);
                    if laid.size().x > width {
                        broken.push((lang.code(), word));
                    }
                }
            }
            assert_eq!(columns(ui, ["Photo behind"]), COLUMNS);
            let russian = OPTIONS.map(|o| tandem_i18n::Lang::Russian.translate(name(o)));
            assert_eq!(columns(ui, russian), 2);
        });
        output.textures_delta.clear();
        assert!(broken.is_empty(), "{broken:?}");
    }

    #[test]
    fn a_layout_is_used_in_the_other_formats_that_can_take_it() {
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
        let link = editor.doc.add_format("Link", 1200, 628);
        let tall = editor.doc.add_format("Story", 1080, 1920);
        editor.run_step([Command::ArrangeFormat {
            id: wide,
            option: LayoutOption::Swapped,
        }]);
        assert!(editor.doc.takes_layout(link, LayoutOption::Swapped));
        let takes_tall = editor.doc.takes_layout(tall, LayoutOption::Swapped);

        use_everywhere(&mut editor, wide);
        let of = |doc: &Document, id| doc.format(id).expect("format").arrangement;
        assert_eq!(of(&editor.doc, link), LayoutOption::Swapped);
        assert_eq!(of(&editor.doc, feed), LayoutOption::Automatic);
        assert_eq!(of(&editor.doc, tall) == LayoutOption::Swapped, takes_tall);

        editor.undo();
        assert_eq!(of(&editor.doc, link), LayoutOption::Automatic);
        assert_eq!(of(&editor.doc, wide), LayoutOption::Swapped);
    }
}
