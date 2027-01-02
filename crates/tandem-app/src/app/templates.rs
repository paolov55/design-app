//! The "New from template" screen.
//!
//! Templates are laid out and drawn on a background thread, so the window stays
//! responsive while the cards appear one by one.

use super::dialog;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;
use tandem_i18n::tr;

use eframe::egui::{self, RichText, vec2};
use tandem_core::{Document, TextEngine, render::render_format};
use tandem_templates::{Info, Library};

use crate::theme;

use super::*;

const PICTURE: egui::Vec2 = vec2(176.0, 220.0);
const COLUMNS: usize = 4;

struct Made {
    info: Info,
    picture: egui::ColorImage,
    document: Document,
}

struct Card {
    info: Info,
    picture: egui::TextureHandle,
    document: Document,
}

/// Exists while the screen is open; closing it frees the documents.
pub(super) struct Picker {
    incoming: Receiver<Made>,
    cards: Vec<Card>,
    loading: bool,
}

impl Picker {
    pub(super) fn open(ctx: &egui::Context) -> Self {
        let (send, incoming) = channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let library = Library::in_language(tandem_i18n::current().code());
            let mut text = TextEngine::bundled_only();
            for info in library.list() {
                let Some(document) = library.document(info.slug) else {
                    continue;
                };
                let Some(picture) = picture(&document, &mut text) else {
                    continue;
                };
                let made = Made {
                    info,
                    picture,
                    document,
                };
                // The screen was closed.
                if send.send(made).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            drop(send);
            ctx.request_repaint();
        });
        Picker {
            incoming,
            cards: Vec::new(),
            loading: true,
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        loop {
            match self.incoming.try_recv() {
                Ok(made) => self.cards.push(Card {
                    picture: ctx.load_texture(made.info.slug, made.picture, Default::default()),
                    info: made.info,
                    document: made.document,
                }),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.loading = false;
                    break;
                }
            }
        }
    }
}

/// The first format of a document, or the cover of a carousel, at twice the card
/// size for sharp screens.
fn picture(document: &Document, text: &mut TextEngine) -> Option<egui::ColorImage> {
    let format = document.formats.first()?;
    let factor = PICTURE.y * 2.0 / format.height as f32;
    let pixmap = render_format(document, format.id, text, factor)?;
    let image = egui::ColorImage::from_rgba_premultiplied(
        [pixmap.width() as usize, pixmap.height() as usize],
        pixmap.data(),
    );
    let cover = image.width() / format.slides() as usize;
    Some(image.region_by_pixels([0, 0], [cover, image.height()]))
}

enum Choice {
    Start(Box<Document>),
    Close,
}

impl TandemApp {
    pub(super) fn template_picker(&mut self, ctx: &egui::Context) {
        let Some(picker) = &mut self.templates else {
            return;
        };
        picker.receive(ctx);
        let mut choice = None;
        let modal = dialog::modal("templates").show(ctx, |ui| {
            let gap = ui.spacing().item_spacing.x;
            // The extra width keeps the scroll bar off the last column.
            ui.set_width(PICTURE.x * COLUMNS as f32 + gap * (COLUMNS - 1) as f32 + 12.0);
            dialog::title(ui, tr("New from template"));
            ui.label(
                RichText::new(tr(
                    "Each one comes in Feed, Story, Square, Link preview and Pin.",
                ))
                .color(theme::DIM),
            );
            ui.add_space(8.0);
            // Leave room for the heading and the button on small windows.
            let height = (ui.ctx().content_rect().height() - 240.0).max(200.0);
            egui::ScrollArea::vertical()
                .max_height(height)
                .show(ui, |ui| {
                    for row in picker.cards.chunks(COLUMNS) {
                        ui.horizontal_top(|ui| {
                            for card in row {
                                if card_button(ui, card) {
                                    choice = Some(Choice::Start(Box::new(card.document.clone())));
                                }
                            }
                        });
                        ui.add_space(8.0);
                    }
                    if picker.loading {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new(tr("Loading templates…")).color(theme::DIM));
                        });
                    }
                });
            ui.add_space(4.0);
            if dialog::alone(ui, dialog::secondary(tr("Cancel"))).clicked() {
                choice = Some(Choice::Close);
            }
        });
        if choice.is_none() && modal.should_close() {
            choice = Some(Choice::Close);
        }
        match choice {
            Some(Choice::Start(mut document)) => {
                crate::editor::name_formats(&mut document);
                self.templates = None;
                self.chosen_template = Some(*document);
                self.request_leave(ctx, Leaving::Template);
            }
            Some(Choice::Close) => self.templates = None,
            None => {}
        }
    }
}

/// A picture with its name and description. True when clicked.
fn card_button(ui: &mut egui::Ui, card: &Card) -> bool {
    crate::mirror::vertical(ui, |ui| {
        ui.set_width(PICTURE.x);
        let image = egui::Image::new(&card.picture).fit_to_exact_size(PICTURE);
        let picture = ui
            .add(egui::Button::image(image).frame(false))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        picture.widget_info(|| {
            let role = egui::Role::Button;
            egui::WidgetInfo::labeled(role, true, tr(card.info.title))
        });
        if picture.hovered() || picture.has_focus() {
            ui.painter().rect_stroke(
                picture.rect,
                0.0,
                egui::Stroke::new(2.0, theme::SHARED),
                egui::StrokeKind::Outside,
            );
        }
        ui.label(RichText::new(tr(card.info.title)).font(theme::semibold(12.5)));
        ui.add(
            egui::Label::new(
                RichText::new(tr(card.info.about))
                    .color(theme::DIM)
                    .size(11.0),
            )
            .wrap(),
        );
        picture.clicked()
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_i18n::Lang;

    /// Template names come from another crate, so the translation check of the
    /// app's own source does not see them.
    #[test]
    fn every_template_name_is_translated() {
        let library = Library::new();
        for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::English) {
            let texts = lang.texts();
            for info in library.list() {
                for text in [info.title, info.about] {
                    assert!(texts.contains_key(text), "{}: no {text:?}", lang.code());
                }
            }
        }
    }

    #[test]
    fn a_carousel_shows_its_cover() {
        let document = Library::new().document("product-range").unwrap();
        let image = picture(&document, &mut TextEngine::bundled_only()).unwrap();
        let shape = image.width() as f32 / image.height() as f32;
        assert!((shape - PICTURE.x / PICTURE.y).abs() < 0.01, "{shape}");
    }
}
