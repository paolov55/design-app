//! View > Preview in feed and story: the design inside a plain imitation of a
//! social app's screen, to see what the app's own buttons would cover. Nothing
//! of any real network's look is copied: the shapes only stand where buttons do.

use eframe::egui::{self, Color32, CornerRadius, Painter, Rect, RichText, Stroke, pos2, vec2};
use tandem_core::presets::story_safe_area;
use tandem_core::render::render_format;
use tandem_core::{FormatId, LayerKind};
use tandem_i18n::{tr, trf};

use super::TandemApp;
use crate::editor::Editor;
use crate::theme;

/// The tallest a feed shows a picture, as height over width; taller ones are
/// cut to this.
const FEED_TALLEST: f32 = 1.25;
/// The widest, a little under twice as wide as high.
const FEED_WIDEST: f32 = 1.0 / 1.91;
/// From this height over width a format fills a story.
const STORY: f32 = 1.7;

/// What the window holds while it is open.
pub(super) struct Preview {
    pub(super) open: bool,
    covered: bool,
    /// The formats picked by hand, over the ones chosen by their shape.
    feed: Option<FormatId>,
    story: Option<FormatId>,
    drawn: [Option<Drawn>; 2],
}

impl Default for Preview {
    fn default() -> Self {
        Preview {
            open: false,
            covered: true,
            feed: None,
            story: None,
            drawn: [None, None],
        }
    }
}

/// A format as a picture, and what it was drawn from.
struct Drawn {
    key: (u64, u64, FormatId, u32),
    texture: egui::TextureHandle,
}

fn ratio(editor: &Editor, format: FormatId) -> Option<f32> {
    let f = editor.doc.format(format)?;
    Some(f.height as f32 / f.width.max(1) as f32)
}

/// The format a feed would most likely be given: the one nearest its tallest
/// shape, leaving story-shaped ones out unless there is nothing else.
fn feed_format(editor: &Editor) -> Option<FormatId> {
    let far = |id: FormatId| {
        let r = ratio(editor, id).unwrap_or(1.0);
        let story = if r > STORY { 100.0 } else { 0.0 };
        story + (r - FEED_TALLEST).abs()
    };
    let ids = editor.doc.formats.iter().map(|f| f.id);
    ids.min_by(|a, b| far(*a).total_cmp(&far(*b)))
}

fn story_format(editor: &Editor) -> Option<FormatId> {
    let ids = editor.doc.formats.iter().map(|f| f.id);
    ids.into_iter()
        .find(|id| ratio(editor, *id).is_some_and(|r| r > STORY))
}

/// The names of the texts a story's buttons would be over, top of the stack
/// first.
fn covered_texts(editor: &mut Editor, format: FormatId) -> Vec<String> {
    let Some(f) = editor.doc.format(format) else {
        return Vec::new();
    };
    let height = f.height as f32;
    let Some((top, bottom)) = story_safe_area(f.width, f.height) else {
        return Vec::new();
    };
    let texts: Vec<_> = (editor.doc.layers.iter().rev())
        .filter(|l| l.kind == LayerKind::Text && l.props(format).visible)
        .map(|l| (l.id, l.name.clone()))
        .collect();
    texts
        .into_iter()
        .filter(|(id, _)| {
            editor
                .rect(*id, format)
                .is_some_and(|r| r.y < top * height || r.y + r.h > (1.0 - bottom) * height)
        })
        .map(|(_, name)| name)
        .collect()
}

/// The format's picture, `width` screen pixels wide.
fn picture(
    ctx: &egui::Context,
    editor: &mut Editor,
    drawn: &mut Option<Drawn>,
    format: FormatId,
    width: u32,
) -> Option<egui::TextureId> {
    let key = (editor.generation, editor.revision, format, width);
    if drawn.as_ref().is_none_or(|d| d.key != key) {
        let factor = width as f32 / editor.doc.format(format)?.width.max(1) as f32;
        let pixmap = render_format(&editor.doc, format, &mut editor.text, factor)?;
        let size = [pixmap.width() as usize, pixmap.height() as usize];
        let image = egui::ColorImage::from_rgba_premultiplied(size, pixmap.data());
        let texture = ctx.load_texture("preview", image, egui::TextureOptions::LINEAR);
        *drawn = Some(Drawn { key, texture });
    }
    drawn.as_ref().map(|d| d.texture.id())
}

/// Draws the picture to fill `frame`, cutting what does not fit its shape.
fn fill(painter: &Painter, texture: egui::TextureId, frame: Rect, shape: f32) {
    let own = frame.height() / frame.width();
    let cut = if shape > own {
        vec2(0.0, (1.0 - own / shape) / 2.0)
    } else {
        vec2((1.0 - shape / own) / 2.0, 0.0)
    };
    let uv = Rect::from_min_max(pos2(cut.x, cut.y), pos2(1.0 - cut.x, 1.0 - cut.y));
    painter.image(texture, frame, uv, Color32::WHITE);
}

/// A bar standing for a line of words.
fn words(painter: &Painter, at: egui::Pos2, length: f32, color: Color32) {
    let bar = Rect::from_min_size(at, vec2(length, 6.0));
    painter.rect_filled(bar, 3.0, color);
}

/// A feed: who posted, the picture, the buttons under it and the caption.
fn feed_screen(ui: &mut egui::Ui, texture: egui::TextureId, width: f32, shape: f32, name: &str) {
    let height = width * shape.clamp(FEED_WIDEST, FEED_TALLEST);
    let size = vec2(width, height + 96.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(10), theme::CANVAS);
    let grey = theme::DIM.gamma_multiply(0.6);
    painter.circle_filled(rect.min + vec2(18.0, 20.0), 10.0, grey);
    words(&painter, rect.min + vec2(36.0, 17.0), width * 0.3, grey);
    let frame = Rect::from_min_size(rect.min + vec2(0.0, 40.0), vec2(width, height));
    fill(&painter, texture, frame, shape);
    let y = frame.bottom() + 16.0;
    for x in [18.0, 44.0, 70.0] {
        let line = Stroke::new(1.5, theme::DIM);
        painter.circle_stroke(pos2(rect.left() + x, y), 7.0, line);
    }
    let left = rect.left() + 10.0;
    words(&painter, pos2(left, y + 17.0), width * 0.8, grey);
    words(&painter, pos2(left, y + 29.0), width * 0.55, grey);
    response.widget_info(|| {
        let label = trf!("Feed preview of {name}", name);
        egui::WidgetInfo::labeled(egui::Role::Image, true, label)
    });
}

/// A story: the whole screen, with the bars and buttons an app lays over it.
fn story_screen(
    ui: &mut egui::Ui,
    texture: egui::TextureId,
    width: f32,
    (w, h): (u32, u32),
    covered: bool,
    name: &str,
) {
    let size = vec2(width, width * 16.0 / 9.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(10), theme::CANVAS);
    let shape = h as f32 / w.max(1) as f32;
    fill(&painter, texture, rect, shape);
    if covered && let Some((top, bottom)) = story_safe_area(w, h) {
        let shade = Color32::from_black_alpha(90);
        let edge = Stroke::new(1.0, theme::LOCAL);
        let upper = rect.top() + rect.height() * top;
        let lower = rect.bottom() - rect.height() * bottom;
        for (zone, line) in [
            (
                Rect::from_min_max(rect.min, pos2(rect.right(), upper)),
                upper,
            ),
            (
                Rect::from_min_max(pos2(rect.left(), lower), rect.max),
                lower,
            ),
        ] {
            painter.rect_filled(zone, 0.0, shade);
            painter.line_segment([pos2(rect.left(), line), pos2(rect.right(), line)], edge);
        }
    }
    let white = Color32::from_white_alpha(210);
    let faint = Color32::from_white_alpha(90);
    // How far along the stories are.
    let part = (width - 16.0 - 8.0) / 3.0;
    for i in 0..3 {
        let from = rect.min + vec2(8.0 + i as f32 * (part + 4.0), 8.0);
        let bar = Rect::from_min_size(from, vec2(part, 2.5));
        painter.rect_filled(bar, 1.0, if i == 0 { white } else { faint });
    }
    painter.circle_filled(rect.min + vec2(20.0, 28.0), 10.0, white);
    words(&painter, rect.min + vec2(36.0, 25.0), width * 0.3, white);
    let cross = pos2(rect.right() - 18.0, rect.top() + 28.0);
    for turn in [1.0, -1.0] {
        let arm = vec2(5.0, 5.0 * turn);
        painter.line_segment([cross - arm, cross + arm], Stroke::new(1.5, white));
    }
    let reply = Rect::from_min_max(
        pos2(rect.left() + 10.0, rect.bottom() - 40.0),
        pos2(rect.right() - 74.0, rect.bottom() - 10.0),
    );
    painter.rect_stroke(
        reply,
        15.0,
        Stroke::new(1.5, white),
        egui::StrokeKind::Inside,
    );
    for x in [52.0, 22.0] {
        let at = pos2(rect.right() - x, reply.center().y);
        painter.circle_stroke(at, 9.0, Stroke::new(1.5, white));
    }
    response.widget_info(|| {
        let label = trf!("Story preview of {name}", name);
        egui::WidgetInfo::labeled(egui::Role::Image, true, label)
    });
}

/// The list of formats a screen can be shown with.
fn picker(ui: &mut egui::Ui, editor: &Editor, id: &str, label: &str, picked: &mut FormatId) {
    let name = |id: FormatId| editor.doc.format(id).map_or("", |f| f.name.as_str());
    ui.horizontal(|ui| {
        let label = ui.label(RichText::new(label).font(theme::semibold(12.0)));
        egui::ComboBox::from_id_salt(id)
            .selected_text(name(*picked))
            .show_ui(ui, |ui| {
                for f in &editor.doc.formats {
                    ui.selectable_value(picked, f.id, &f.name);
                }
            })
            .response
            .labelled_by(label.id);
    });
}

impl TandemApp {
    pub(super) fn preview_dialog(&mut self, ctx: &egui::Context) {
        if !self.preview.open {
            return;
        }
        let form = &mut self.preview;
        let editor = &mut self.editor;
        let there = |id: &FormatId| editor.doc.format(*id).is_some();
        let feed = form.feed.filter(there).or_else(|| feed_format(editor));
        let story = form.story.filter(there).or_else(|| story_format(editor));
        // Both screens and the lines around them fit the window.
        let tall = (ctx.content_rect().height() - 190.0).clamp(280.0, 480.0);
        let width = tall * 9.0 / 16.0;
        let pixels = (width * ctx.pixels_per_point()).ceil() as u32;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("preview")).show(ctx, |ui| {
            ui.set_width(2.0 * width + 24.0);
            ui.label(RichText::new(tr("Preview in feed and story")).font(theme::semibold(14.0)));
            ui.add_space(8.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 24.0;
                crate::mirror::vertical(ui, |ui| {
                    ui.set_width(width);
                    let Some(mut id) = feed else {
                        return;
                    };
                    picker(ui, editor, "preview-feed", tr("Feed"), &mut id);
                    if Some(id) != feed {
                        form.feed = Some(id);
                    }
                    let shape = ratio(editor, id).unwrap_or(1.0);
                    let drawn = &mut form.drawn[0];
                    if let Some(texture) = picture(ui.ctx(), editor, drawn, id, pixels) {
                        let name = editor.doc.format(id).map_or("", |f| f.name.as_str());
                        feed_screen(ui, texture, width, shape, name);
                    }
                    if shape > FEED_TALLEST + 0.01 {
                        note(ui, tr("The feed cuts this format to 4:5."));
                    } else if shape < FEED_WIDEST - 0.01 {
                        note(ui, tr("The feed cuts this format at the sides."));
                    }
                });
                crate::mirror::vertical(ui, |ui| {
                    ui.set_width(width);
                    let Some(mut id) = story else {
                        note(
                            ui,
                            tr("No format has the shape of a story (9:16). Add one under Formats."),
                        );
                        return;
                    };
                    picker(ui, editor, "preview-story", tr("Story"), &mut id);
                    if Some(id) != story {
                        form.story = Some(id);
                    }
                    let Some(f) = editor.doc.format(id) else {
                        return;
                    };
                    let (size, name) = ((f.width, f.height), f.name.clone());
                    let drawn = &mut form.drawn[1];
                    // Cut from the sides of a wider format, so drawn larger.
                    let shape = size.1 as f32 / size.0.max(1) as f32;
                    let need = (pixels as f32 * (16.0 / 9.0 / shape).max(1.0)).ceil() as u32;
                    if let Some(texture) = picture(ui.ctx(), editor, drawn, id, need) {
                        story_screen(ui, texture, width, size, form.covered, &name);
                    }
                    if story_safe_area(size.0, size.1).is_none() {
                        note(ui, tr("A story cuts this format at the sides."));
                    }
                    let under = covered_texts(editor, id);
                    if !under.is_empty() {
                        let list = under.join(", ");
                        let line = trf!("Text under the app's buttons: {list}", list);
                        ui.label(RichText::new(line).small().color(theme::LOCAL));
                    }
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                crate::mirror::checkbox(ui, &mut form.covered, tr("Shade what the app covers"));
                ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
                    close = ui.button(tr("Close")).clicked();
                });
            });
        });
        if close || modal.should_close() {
            form.open = false;
            form.drawn = [None, None];
        }
    }
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(theme::DIM));
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Document, TextEngine};

    #[test]
    fn a_text_under_the_story_buttons_is_named() {
        let doc = crate::sample::document();
        let mut editor = Editor::new(doc, TextEngine::bundled_only());
        let story = story_format(&editor).unwrap();
        assert!(covered_texts(&mut editor, story).is_empty());
        let headline = (editor.doc.layers.iter())
            .find(|l| l.name == "Headline")
            .unwrap()
            .id;
        editor.active = story;
        editor.scope = tandem_core::Scope::Format;
        let mut rect = editor.rect(headline, story).unwrap();
        rect.y = 0.0;
        editor.run(tandem_core::Command::SetRect { id: headline, rect });
        assert_eq!(covered_texts(&mut editor, story), ["Headline"]);
    }

    #[test]
    fn each_screen_picks_the_format_of_its_shape() {
        let mut doc = Document::default();
        let story = doc.add_format("Story", 1080, 1920);
        let square = doc.add_format("Square", 1080, 1080);
        let feed = doc.add_format("Feed", 1080, 1350);
        let mut editor = Editor::new(doc, TextEngine::bundled_only());
        assert_eq!(feed_format(&editor), Some(feed));
        assert_eq!(story_format(&editor), Some(story));
        editor.doc.remove_format(feed);
        assert_eq!(feed_format(&editor), Some(square));
        editor.doc.remove_format(story);
        assert_eq!(story_format(&editor), None);
    }
}
