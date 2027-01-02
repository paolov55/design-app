//! The first screen: say where a post will be published, and start it.
//!
//! It takes the whole window at launch and after File > New. Anything that
//! changes the design behind it, such as opening a file, closes it.

use eframe::egui::{self, Color32, FontId, Key, Modifiers, Rect, Stroke, StrokeKind, pos2, vec2};
use tandem_core::Document;

use crate::mirror;
use crate::panels::Action;
use crate::theme;
use tandem_i18n::{noop, tr, trf};

use super::*;

struct Choice {
    /// What the card says.
    card: &'static str,
    /// What the format is called in the design.
    format: &'static str,
    width: u32,
    height: u32,
}

const fn choice(card: &'static str, format: &'static str, width: u32, height: u32) -> Choice {
    Choice {
        card,
        format,
        width,
        height,
    }
}

const CHOICES: [Choice; 6] = [
    choice(noop("Feed"), noop("Feed"), 1080, 1350),
    choice(noop("Story & Reels"), noop("Story"), 1080, 1920),
    choice(noop("Square"), noop("Square"), 1080, 1080),
    choice(noop("LinkedIn"), noop("LinkedIn post"), 1200, 627),
    choice(noop("YouTube cover"), noop("YouTube cover"), 1280, 720),
    choice(noop("Pinterest"), noop("Pinterest pin"), 1000, 1500),
];

/// How many recent designs are listed.
const RECENT: usize = 4;
const CARD: f32 = 68.0;
const HEADER: f32 = 52.0;

pub(super) struct StartScreen {
    picked: [bool; CHOICES.len()],
    /// The design behind the screen as it was when the screen opened.
    seen: Option<(u64, u64)>,
    /// How tall the left side was when last drawn, to centre it.
    height: f32,
}

impl Default for StartScreen {
    fn default() -> Self {
        StartScreen {
            picked: [true, true, true, false, false, false],
            seen: None,
            height: 0.0,
        }
    }
}

impl StartScreen {
    fn count(&self) -> usize {
        self.picked.iter().filter(|p| **p).count()
    }

    /// Picks or leaves out a format. One always stays picked.
    fn toggle(&mut self, at: usize) {
        if !self.picked[at] || self.count() > 1 {
            self.picked[at] = !self.picked[at];
        }
    }

    fn chosen(&self) -> impl Iterator<Item = &'static Choice> + '_ {
        CHOICES
            .iter()
            .zip(self.picked)
            .filter(|(_, picked)| *picked)
            .map(|(choice, _)| choice)
    }

    fn document(&self) -> Document {
        let mut doc = Document::default();
        for c in self.chosen() {
            doc.add_format(tr(c.format), c.width, c.height);
        }
        doc
    }
}

/// What the screen asks for.
enum Asked {
    Create,
    Close,
    Do(Action),
}

impl TandemApp {
    /// Draws the start screen if it is up, and says whether it was.
    pub(super) fn start_screen(&mut self, root: &mut egui::Ui, actions: &mut Vec<Action>) -> bool {
        let now = (self.editor.generation, self.editor.revision);
        let Some(start) = &mut self.start else {
            return false;
        };
        if *start.seen.get_or_insert(now) != now {
            self.start = None;
            return false;
        }
        let ctx = root.ctx().clone();
        // A dialog over the screen keeps the keys for itself.
        let dialog = self.leaving.is_some()
            || self.autosave.has_orphans()
            || self.templates.is_some()
            || self.importing.is_some()
            || self.import_notes.is_some()
            || self.missing_fonts.is_some();
        let mut asked = None;
        if !dialog {
            if super::default_button::entered(&ctx, "start") {
                asked = Some(Asked::Create);
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                asked = Some(Asked::Close);
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::O)) {
                asked = Some(Asked::Do(Action::Open));
            }
        }

        egui::Panel::top("start-header")
            .exact_size(HEADER)
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(18, 0)),
            )
            .show(root, |ui| {
                ui.with_layout(mirror::near(mirror::rtl()), |ui| {
                    self.icons.wordmark(ui, 22.0);
                    ui.with_layout(mirror::far(mirror::rtl()), |ui| {
                        let close = egui::Button::new(tr("Go to the editor"))
                            .fill(Color32::TRANSPARENT)
                            .corner_radius(99.0);
                        if ui.add(close).clicked() {
                            asked = Some(Asked::Close);
                        }
                        ui.add_space(12.0);
                        crate::updates::notice(ui);
                    });
                });
            });

        let width = root.available_width();
        let left = (width * 0.5).clamp(500.0, 640.0).min(width);
        // The formats are picked where reading starts.
        let side = if mirror::rtl() {
            egui::Panel::left("start-preview")
        } else {
            egui::Panel::right("start-preview")
        };
        side.exact_size(width - left)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(32))
            .show(root, |ui| preview(ui, start));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::CANVAS))
            .show(root, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        let above = ((ui.available_height() - start.height) * 0.5).max(24.0);
                        ui.add_space(above);
                        let top = ui.cursor().top();
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(40, 0))
                            .show(ui, |ui| {
                                let recent = self.recent.files();
                                if let Some(it) =
                                    mirror::inside(ui, |ui| choices(ui, start, recent))
                                {
                                    asked = Some(it);
                                }
                            });
                        let height = ui.cursor().top() - top + 48.0;
                        if (height - start.height).abs() > 0.5 {
                            start.height = height;
                            ui.ctx().request_repaint();
                        }
                    });
            });

        match asked {
            Some(Asked::Create) => {
                let doc = start.document();
                self.start = None;
                // A design with work in it keeps its tab.
                self.make_room();
                self.editor.replace_document(doc, None);
                self.editor.blank = true;
                self.canvas.reset();
                self.panels.forget_design();
            }
            Some(Asked::Close) => self.start = None,
            Some(Asked::Do(action)) => actions.push(action),
            None => {}
        }
        true
    }
}

/// The headline, the format cards and the ways in.
fn choices(
    ui: &mut egui::Ui,
    start: &mut StartScreen,
    recent: &[std::path::PathBuf],
) -> Option<Asked> {
    let mut asked = None;
    // A short window gets a smaller headline and less space between the parts.
    let short = ui.ctx().content_rect().height() < 820.0;
    let (size, gap) = if short { (48.0, 20.0) } else { (64.0, 32.0) };
    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);

    headline(ui, size);
    ui.add_space(gap - 8.0);
    ui.scope(|ui| {
        ui.set_max_width(440.0);
        let text = tr("Choose where it will be published. \
             What you edit in one shows up in all of them.");
        ui.label(egui::RichText::new(text).size(17.0).color(theme::SOFT));
    });
    ui.add_space(gap - 8.0);

    let room = ui.available_width();
    let columns = if room >= 420.0 { 2 } else { 1 };
    let wide = (room - (columns - 1) as f32 * 8.0) / columns as f32;
    for row in 0..CHOICES.len().div_ceil(columns) {
        ui.horizontal(|ui| {
            for at in (row * columns..(row + 1) * columns).take_while(|at| *at < CHOICES.len()) {
                if card(ui, &CHOICES[at], start.picked[at], wide) {
                    start.toggle(at);
                }
            }
        });
    }
    ui.add_space(gap - 8.0);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let count = start.count();
        let label = match count {
            1 => tr("Create with 1 format →").to_string(),
            _ => trf!("Create with {count} formats →", count),
        };
        let create = egui::Button::new(
            egui::RichText::new(label)
                .font(theme::semibold(17.0))
                .color(theme::ON_ACCENT),
        )
        .fill(theme::LOCAL)
        .stroke(Stroke::NONE)
        .corner_radius(99.0)
        .min_size(vec2(0.0, 52.0));
        if ui.add(create).clicked() {
            asked = Some(Asked::Create);
        }
        for (label, action) in [
            (noop("Open photo or vector"), Action::Open),
            (noop("Start from a template"), Action::NewFromTemplate),
        ] {
            let button =
                egui::Button::new(egui::RichText::new(tr(label)).font(theme::semibold(14.0)))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.5, theme::OUTLINE))
                    .corner_radius(99.0)
                    .min_size(vec2(0.0, 52.0));
            if ui.add(button).clicked() {
                asked = Some(Asked::Do(action));
            }
        }
    });

    if !recent.is_empty() {
        ui.add_space(gap - 8.0);
        ui.label(egui::RichText::new(tr("Recent")).color(theme::DIM));
        ui.horizontal_wrapped(|ui| {
            for (at, path) in recent.iter().take(RECENT).enumerate() {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let button = egui::Button::new(name.as_ref()).corner_radius(99.0);
                let shown = path.display().to_string();
                if ui.add(button).on_hover_text(shown).clicked() {
                    asked = Some(Asked::Do(Action::OpenRecent(at)));
                }
            }
        });
    }
    asked
}

/// "One post. All formats.", with the last word in teal.
fn headline(ui: &mut egui::Ui, size: f32) {
    let first = tr("One post.");
    let second = tr("All formats.");
    let (lead, last) = match second.rfind(' ') {
        Some(at) => second.split_at(at + 1),
        None => ("", second),
    };
    let mut job = egui::text::LayoutJob::default();
    let parts = [
        (first, theme::TEXT),
        ("\n", theme::TEXT),
        (lead, theme::TEXT),
        (last, theme::SHARED),
    ];
    for (text, color) in parts {
        let format = egui::TextFormat {
            font_id: theme::semibold(size),
            line_height: Some(size * 1.02),
            color,
            ..Default::default()
        };
        job.append(text, 0.0, format);
    }
    job.wrap.max_width = ui.available_width();
    ui.label(job);
}

/// One format to pick. Says whether it was clicked.
fn card(ui: &mut egui::Ui, choice: &Choice, on: bool, width: f32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(width, CARD), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, tr(choice.card))
    });
    let painter = ui.painter();
    let fill = if on {
        theme::PANEL
    } else if response.hovered() {
        theme::PANEL.gamma_multiply(0.6)
    } else {
        Color32::TRANSPARENT
    };
    let edge = if response.has_focus() {
        theme::TEXT
    } else if on {
        theme::SHARED.gamma_multiply(0.75)
    } else {
        theme::BORDER
    };
    painter.rect(rect, 20.0, fill, Stroke::new(1.5, edge), StrokeKind::Inside);

    // Laid out from left to right, and turned where reading starts at the right.
    let rtl = mirror::rtl();
    let x = |at: f32| mirror::flip_x(rtl, rect, at);
    let (w, h) = (choice.width as f32, choice.height as f32);
    let shape = vec2(w, h) * (30.0 / w.max(h));
    let at = pos2(x(rect.left() + 32.0), rect.center().y);
    let ink = if on { theme::TEXT } else { theme::DIM };
    painter.rect_stroke(
        Rect::from_center_size(at, shape),
        4.0,
        Stroke::new(2.0, ink),
        StrokeKind::Inside,
    );
    let text = rect.left() + 64.0;
    let clip = rect.shrink2(vec2(36.0, 0.0)).translate(vec2(-4.0, 0.0));
    let painter = painter.with_clip_rect(mirror::flipped(rtl, rect, clip));
    // A name longer in some language than the card is written smaller.
    let room = clip.right() - text;
    let name = |size| {
        let font = theme::semibold(size);
        painter.layout_no_wrap(tr(choice.card).to_string(), font, theme::TEXT)
    };
    let mut words = name(16.0);
    if words.size().x > room {
        words = name((16.0 * room / words.size().x).max(11.0));
    }
    let at = pos2(text, rect.center().y - 9.0 - words.size().y / 2.0);
    let at = mirror::flipped(rtl, rect, Rect::from_min_size(at, words.size())).min;
    painter.galley(at, words, theme::TEXT);
    painter.text(
        pos2(x(text), rect.center().y + 12.0),
        mirror::align(rtl, egui::Align2::LEFT_CENTER),
        format!("{} × {}", choice.width, choice.height),
        FontId::monospace(12.0),
        theme::DIM,
    );

    let at = pos2(x(rect.right() - 24.0), rect.center().y);
    if on {
        pill(ui.painter(), at, 8.0, 22.0, theme::SHARED);
    } else {
        // Only the edge of the same shape.
        pill(ui.painter(), at, 8.0, 22.0, theme::DIM.gamma_multiply(0.6));
        let under = if response.hovered() {
            theme::PANEL
        } else {
            theme::CANVAS
        };
        pill(ui.painter(), at, 5.0, 19.0, under);
    }
    response.clicked()
}

/// A rounded stroke slanted 30 degrees, the shape of the logo's letters.
fn pill(painter: &egui::Painter, at: egui::Pos2, width: f32, height: f32, color: Color32) {
    let reach = (height - width).max(0.0) * 0.5;
    let half = vec2(0.5, -0.866) * reach;
    painter.line_segment([at - half, at + half], Stroke::new(width, color));
    painter.circle_filled(at - half, width * 0.5, color);
    painter.circle_filled(at + half, width * 0.5, color);
}

/// Where each preview sits, from the sizes of the formats: rows that fit
/// `room`, centred, at the largest scale up to `most`.
fn layout(sizes: &[(f32, f32)], room: egui::Vec2, most: f32) -> (f32, Vec<Rect>) {
    const GAP: egui::Vec2 = vec2(24.0, 32.0);
    /// Under each preview, for its name.
    const NAME: f32 = 30.0;
    let mut scale = most;
    loop {
        let mut rows: Vec<Vec<egui::Vec2>> = vec![Vec::new()];
        let mut used = 0.0;
        for (w, h) in sizes {
            let size = vec2(*w, *h) * scale;
            let row = rows.last_mut().expect("there is always a row");
            if !row.is_empty() && used + GAP.x + size.x > room.x {
                rows.push(vec![size]);
                used = size.x;
            } else {
                used += if row.is_empty() { 0.0 } else { GAP.x } + size.x;
                row.push(size);
            }
        }
        let tall = |row: &[egui::Vec2]| row.iter().map(|s| s.y).fold(0.0, f32::max) + NAME;
        let height: f32 =
            rows.iter().map(|r| tall(r)).sum::<f32>() + GAP.y * (rows.len() - 1) as f32;
        let widest = sizes.iter().map(|s| s.0 * scale).fold(0.0, f32::max);
        if (height <= room.y && widest <= room.x) || scale < 0.03 {
            let mut out = Vec::new();
            let mut y = ((room.y - height) * 0.5).max(0.0);
            for row in &rows {
                let wide: f32 =
                    row.iter().map(|s| s.x).sum::<f32>() + GAP.x * (row.len() - 1) as f32;
                let mut x = (room.x - wide) * 0.5;
                let line = tall(row) - NAME;
                for size in row {
                    let at = pos2(x, y + (line - size.y) * 0.5);
                    out.push(Rect::from_min_size(at, *size));
                    x += size.x + GAP.x;
                }
                y += tall(row) + GAP.y;
            }
            return (scale, out);
        }
        scale *= 0.92;
    }
}

/// The picked formats, drawn to the same scale.
fn preview(ui: &mut egui::Ui, start: &StartScreen) {
    let area = ui.available_rect_before_wrap();
    let chosen: Vec<&Choice> = start.chosen().collect();
    let sizes: Vec<(f32, f32)> = chosen
        .iter()
        .map(|c| (c.width as f32, c.height as f32))
        .collect();
    let most = if chosen.len() <= 3 { 0.21 } else { 0.15 };
    let (_, places) = layout(&sizes, area.size(), most);
    let painter = ui.painter();
    let rtl = mirror::rtl();
    for (choice, place) in chosen.iter().zip(places) {
        let place = mirror::flipped(rtl, area, place.translate(area.min.to_vec2()));
        painter.rect_filled(place, 0.0, theme::TEXT);
        let (w, h) = (place.width(), place.height());
        let tall = (w * 1.15).min(h * 0.82);
        pill(painter, place.center(), tall * 0.42, tall, theme::SHARED);
        painter.text(
            pos2(
                mirror::flip_x(rtl, place, place.left()),
                place.bottom() + 12.0,
            ),
            mirror::align(rtl, egui::Align2::LEFT_TOP),
            tr(choice.card),
            theme::semibold(14.0),
            theme::TEXT,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picked_formats_make_the_design_and_one_always_stays() {
        let mut start = StartScreen::default();
        let names = |start: &StartScreen| -> Vec<String> {
            let formats = start.document().formats;
            formats.iter().map(|f| f.name.clone()).collect()
        };
        assert_eq!(names(&start), ["Feed", "Story", "Square"]);
        start.toggle(0);
        start.toggle(1);
        start.toggle(2);
        assert_eq!(names(&start), ["Square"]);
        start.toggle(3);
        assert_eq!(names(&start), ["Square", "LinkedIn post"]);
    }

    #[test]
    fn every_preview_stays_inside_the_room() {
        let sizes: Vec<(f32, f32)> = CHOICES
            .iter()
            .map(|c| (c.width as f32, c.height as f32))
            .collect();
        for room in [vec2(700.0, 800.0), vec2(520.0, 580.0), vec2(300.0, 300.0)] {
            let (_, places) = layout(&sizes, room, 0.21);
            assert_eq!(places.len(), sizes.len());
            let bounds = Rect::from_min_size(pos2(0.0, 0.0), room).expand(0.5);
            for (at, place) in places.iter().enumerate() {
                assert!(bounds.contains_rect(*place), "{place:?} in {room:?}");
                for other in &places[at + 1..] {
                    assert!(!place.intersects(*other), "{place:?} over {other:?}");
                }
            }
        }
    }
}
