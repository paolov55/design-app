//! The "AI assistant" window.

use ai_bridge::agent::MODELS;
use eframe::egui::{self, Align2, Key, Modifiers, RichText, vec2};
use tandem_i18n::{tr, trf};

use super::{Ai, Line, brands, ideas};
use crate::app::dialog;
use crate::mirror::folding;
use crate::theme;

const PROMPT: &str = "ai-prompt";
const KEYS_PAGE: &str = "https://platform.claude.com/keys/api-keys";

impl Ai {
    /// `format` is the name of the format being worked on.
    pub fn window(&mut self, ctx: &egui::Context, format: &str) {
        if !self.open {
            return;
        }
        let mut open = true;
        // The setup steps are taller than a small screen.
        let room = ctx.content_rect().height() - 140.0;
        let rtl = crate::mirror::rtl();
        let corner = crate::mirror::align(rtl, Align2::RIGHT_BOTTOM);
        let in_from = if rtl { 296.0 } else { -296.0 };
        egui::Window::new(tr("AI assistant"))
            .open(&mut open)
            .default_width(340.0)
            .resizable([true, false])
            // Beside the properties, whichever side they are on.
            .anchor(corner, vec2(in_from, -40.0))
            .show(ctx, |ui| {
                crate::mirror::inside(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(room)
                        .min_scrolled_height(room)
                        .show(ui, |ui| self.contents(ui, format));
                });
            });
        self.open = open;
        self.request_copied &= open;
    }

    fn has_key(&mut self) -> bool {
        *self
            .has_key
            .get_or_insert_with(|| self.service.as_ref().is_some_and(|s| s.has_api_key()))
    }

    /// Asks for the open comments to be worked through: put in the prompt box
    /// for a person with a key, or copied for a connected assistant.
    pub fn handle_comments(&mut self, ctx: &egui::Context) {
        self.open = true;
        if self.service.is_none() {
            return;
        }
        let request = ideas::comments_request();
        if self.has_key() {
            self.prompt = request.to_string();
            self.focus_prompt = true;
        } else {
            ctx.copy_text(request.to_string());
            self.request_copied = true;
            // Someone whose assistant has already got in needs no setup steps.
            let service = self.service.as_ref();
            self.show_connections = service.is_some_and(|s| s.activity().connected.is_none());
        }
    }

    fn contents(&mut self, ui: &mut egui::Ui, format: &str) {
        if self.service.is_none() {
            ui.label(tr("The AI features could not be started on this computer."));
            return;
        }
        let has_key = self.has_key();
        if self.request_copied {
            ui.label(tr(
                "Copied. Paste it to your connected assistant, and it will work through the \
                 comments.",
            ));
            ui.separator();
        }
        // Without a key, what a connected assistant did is the news: above the
        // steps for getting one, not under them.
        if has_key {
            self.conversation(ui, format);
        }
        if self.review_connected {
            self.connected_changes(ui);
        }
        if !has_key {
            if self.review_connected && self.review.is_some() {
                ui.separator();
            }
            self.key_entry(ui);
        }
        ui.separator();
        let title = match &self.design_brand {
            Some(name) => trf!("Brand: {name}", name),
            None => tr("Brand: none").into(),
        };
        let closed = (false, None, true);
        folding(ui, title, "ai-brand-section", closed, |ui| self.brand(ui));
        let title = tr("Pictures and export");
        folding(ui, title, title, closed, |ui| self.sharing(ui));
        let asked = std::mem::take(&mut self.show_connections).then_some(true);
        let title = tr("Connect an assistant (MCP)");
        folding(ui, title, title, (false, asked, true), |ui| {
            self.connections(ui);
        });
        if has_key {
            folding(ui, tr("Settings"), tr("Settings"), closed, |ui| {
                egui::ComboBox::from_id_salt("ai-model")
                    .selected_text(self.model_name())
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for (id, name) in MODELS {
                            let choice = &mut self.settings.model;
                            if ui
                                .selectable_value(choice, id.to_string(), tr(name))
                                .changed()
                            {
                                self.prefs.saved.model = Some(id.to_string());
                                self.prefs.save();
                            }
                        }
                    });
                if ui.button(tr("Remove API key")).clicked() {
                    self.set_key("");
                }
            });
        }
    }

    /// Shown with or without a key, as a connected assistant needs none.
    fn connected_changes(&mut self, ui: &mut egui::Ui) {
        let Some(review) = &mut self.review else {
            return;
        };
        ui.separator();
        ui.label(
            RichText::new(tr("Changed by your connected assistant")).font(theme::semibold(12.5)),
        );
        egui::ScrollArea::vertical()
            .id_salt("ai-connected-review")
            .max_height(280.0)
            .auto_shrink([false, true])
            .show(ui, |ui| review.show(ui));
        if ui.button(tr("Undo all of these changes")).clicked() {
            self.undo_review = true;
            ui.ctx().request_repaint();
        }
    }

    fn brand(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new(tr(
                "Each design can be made for one brand. What you write about it is sent \
                 with your requests and shown to assistants you connect. It stays on this \
                 computer; the design file only holds the brand's name.",
            ))
            .small()
            .color(theme::DIM),
        );
        let chosen = self.design_brand.clone();
        let mut picked = chosen.clone();
        egui::ComboBox::from_id_salt("ai-brand")
            .selected_text(chosen.as_deref().unwrap_or(tr("None##brand")))
            .width(260.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut picked, None, tr("None##brand"));
                for name in self.brands.names() {
                    ui.selectable_value(&mut picked, Some(name.to_string()), name);
                }
            });
        if picked != chosen {
            self.pick_brand = Some(picked);
            ui.ctx().request_repaint();
        }
        if let Some(name) = &chosen {
            match self.brands.get(name).map(|b| b.notes.clone()) {
                Some(mut notes) => self.brand_notes(ui, name, &mut notes),
                None => {
                    ui.colored_label(
                        theme::LOCAL,
                        trf!(
                            "“{name}” is not on this computer, so nothing about it is sent.",
                            name
                        ),
                    );
                    if ui.button(tr("Add it here")).clicked() {
                        self.brands.add(name);
                    }
                }
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.new_brand)
                    .desired_width(200.0)
                    .char_limit(brands::MAX_NAME_CHARS)
                    .hint_text(tr("New brand or client")),
            );
            crate::panels::field_name(ui, &field, tr("New brand or client"));
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (ui.button(tr("Add")).clicked() || entered)
                && let Some(name) = self.brands.add(&self.new_brand)
            {
                self.new_brand.clear();
                self.pick_brand = Some(Some(name));
                ui.ctx().request_repaint();
            }
        });
        if let Some(problem) = &self.brands.problem {
            ui.colored_label(theme::LOCAL, problem);
        }
    }

    fn brand_notes(&mut self, ui: &mut egui::Ui, name: &str, notes: &mut String) {
        let field = egui::TextEdit::multiline(notes)
            // Its own id, so one brand's typing history never reaches another's.
            .id(egui::Id::unique(("ai-brand-notes", name)))
            .desired_rows(4)
            .desired_width(f32::INFINITY)
            .char_limit(brands::MAX_CHARS)
            .hint_text(tr(
                "Colours, fonts, tone, language. Our green is #173C36. Write in Portuguese.",
            ));
        let field = ui.add(field);
        crate::panels::field_name(
            ui,
            &field,
            tr("Colours, fonts, tone, language. Our green is #173C36. Write in Portuguese."),
        );
        if field.changed() {
            self.brands.set_notes(name, notes);
        }
        ui.horizontal(|ui| {
            if !self.delete_asked {
                self.delete_asked = ui.button(tr("Delete this brand")).clicked();
                return;
            }
            if ui.button(tr("Delete it and its notes for good")).clicked() {
                self.brands.remove(name);
                self.pick_brand = Some(None);
                self.delete_asked = false;
                ui.ctx().request_repaint();
            }
            if ui.button(tr("Keep")).clicked() {
                self.delete_asked = false;
            }
        });
    }

    fn key_entry(&mut self, ui: &mut egui::Ui) {
        ui.label(tr(
            "To edit by writing what you want, Kinwell Design needs an Anthropic API key.",
        ));
        ui.label(tr("1. Open the keys page and sign in."));
        ui.hyperlink_to(tr("Get a key"), KEYS_PAGE);
        ui.label(tr("2. Choose Create key and copy it."));
        ui.label(tr("3. Paste it here."));
        ui.label(
            RichText::new(tr(
                "Use is billed to that account, separately from a claude.ai subscription. The \
                 key is kept in your system's password store. Your prompts and pictures of the \
                 design are sent to Anthropic.",
            ))
            .small()
            .color(theme::DIM),
        );
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.key_field)
                .password(true)
                .hint_text("sk-ant-…")
                .desired_width(f32::INFINITY),
        );
        crate::panels::field_name(ui, &field, tr("API key"));
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let save = dialog::primary(tr("Save key"));
        if (dialog::alone(ui, save).clicked() || entered) && !self.key_field.trim().is_empty() {
            let key = self.key_field.clone();
            self.set_key(&key);
        }
        if let Some(problem) = &self.key_problem {
            ui.colored_label(theme::LOCAL, problem);
        }
        ui.add_space(6.0);
        ui.label(tr(
            "Already use an assistant such as Claude Desktop? It can edit your designs without \
             a key.",
        ));
        let setup = dialog::secondary(tr("Set up an assistant"));
        if dialog::alone(ui, setup).clicked() {
            self.show_connections = true;
            ui.ctx().request_repaint();
        }
    }

    fn conversation(&mut self, ui: &mut egui::Ui, format: &str) {
        let comments = self.open_comments;
        let mut picked = None;
        let busy = self.service.as_ref().is_some_and(|s| s.is_busy());
        egui::ScrollArea::vertical()
            .max_height(if self.review.is_some() && !self.review_connected {
                360.0
            } else {
                280.0
            })
            .auto_shrink([false, true])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.lines.is_empty() {
                    ui.label(
                        RichText::new(tr(
                            "Say what to change, for example “Make the headline bigger in every \
                             format”. Each change can be undone.",
                        ))
                        .color(theme::DIM),
                    );
                    ui.horizontal_wrapped(|ui| {
                        picked = ideas::buttons(ui, format, comments);
                    });
                }
                for line in &self.lines {
                    match line {
                        Line::Person(text) => {
                            ui.add_space(6.0);
                            ui.label(RichText::new(text).font(theme::semibold(12.5)));
                        }
                        Line::Assistant(text) => {
                            ui.label(text);
                        }
                        Line::Step(text) => {
                            ui.label(RichText::new(trf!("• {text}", text)).color(theme::DIM));
                        }
                        Line::Problem(text) => {
                            ui.colored_label(theme::LOCAL, text);
                        }
                    }
                }
                if let Some(review) = &mut self.review
                    && !self.review_connected
                {
                    ui.add_space(6.0);
                    review.show(ui);
                }
            });
        // Outside the scrolling part, so it stays in sight however many formats changed.
        if self.review.is_some()
            && !self.review_connected
            && ui.button(tr("Undo all of these changes")).clicked()
        {
            self.undo_review = true;
            ui.ctx().request_repaint();
        }
        // The key can be right for the account and still be typed wrong here.
        let other = dialog::secondary(tr("Enter another key"));
        if self.key_refused && !busy && dialog::alone(ui, other).clicked() {
            self.set_key("");
            ui.ctx().request_repaint();
        }
        // Enter sends; Shift+Enter starts a new line.
        let id = egui::Id::unique(PROMPT);
        if std::mem::take(&mut self.focus_prompt) {
            ui.memory_mut(|m| m.request_focus(id));
        }
        let send_key = ui.memory(|m| m.has_focus(id))
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let field = ui.add(
            egui::TextEdit::multiline(&mut self.prompt)
                .id(id)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text(tr("Describe a change")),
        );
        crate::panels::field_name(ui, &field, tr("Describe a change"));
        ui.horizontal(|ui| {
            if busy {
                ui.spinner();
                if ui.add(dialog::secondary(tr("Stop"))).clicked()
                    && let Some(service) = &mut self.service
                {
                    service.cancel_prompt();
                }
            } else {
                if ui.add(dialog::primary(tr("Send"))).clicked() || send_key {
                    self.send();
                }
                if !self.lines.is_empty() {
                    if ui.add(dialog::secondary(tr("New conversation"))).clicked() {
                        if let Some(service) = &mut self.service {
                            service.new_conversation();
                        }
                        self.lines.clear();
                        self.review = None;
                    }
                    crate::mirror::menu_button(ui, tr("Ideas"), |ui| {
                        picked = ideas::buttons(ui, format, comments);
                    });
                }
            }
        });
        // Put in the box, not sent, so it can be read and changed first.
        if let Some(prompt) = picked {
            self.prompt = prompt;
            ui.memory_mut(|m| m.request_focus(id));
        }
    }

    fn sharing(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new(tr(
                "The AI can use the pictures already in the design and the ones you add here. \
                 It cannot open other files.",
            ))
            .small()
            .color(theme::DIM),
        );
        let mut removed = None;
        for (id, asset) in self.shares.pictures() {
            ui.horizontal(|ui| {
                if ui
                    .add(theme::cross())
                    .on_hover_text(tr("Stop sharing"))
                    .clicked()
                {
                    removed = Some(*id);
                }
                ui.add(egui::Label::new(&asset.name).truncate());
            });
        }
        if let Some(id) = removed {
            self.shares.remove_picture(id);
        }
        if ui.button(tr("Add pictures…")).clicked() {
            self.share_pictures();
        }
        if let Some(problem) = &self.share_problem {
            ui.colored_label(theme::LOCAL, problem);
        }
        ui.add_space(6.0);
        match &self.shares.export_folder {
            Some(folder) => {
                ui.add(
                    egui::Label::new(trf!("Exports go to {folder}", folder = folder.display()))
                        .wrap(),
                );
                ui.horizontal(|ui| {
                    if ui.button(tr("Change…")).clicked() {
                        self.choose_export_folder();
                    }
                    if ui.button(tr("Stop exporting")).clicked() {
                        self.shares.export_folder = None;
                    }
                });
            }
            None => {
                if ui.button(tr("Let the AI export to a folder…")).clicked() {
                    self.choose_export_folder();
                }
            }
        }
    }
}
