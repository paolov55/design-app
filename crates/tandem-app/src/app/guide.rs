//! A short guide shown with the first design: editing every format at once, or
//! one alone. Help > Getting started shows it again.

use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, Align2, Layout, RichText, vec2};
use tandem_i18n::{fill, noop, tr, trf};

use crate::theme;

const STEPS: [(&str, &str); 3] = [
    (
        noop("One design, every format"),
        noop("With {all} on, a change shows in every format at once."),
    ),
    (
        noop("Change just one format"),
        noop("Pick a format here, or press {key}. Changes then stay in it, marked in orange."),
    ),
    (
        noop("Share it again"),
        noop("{link}, in the panel on the right, gives a layer the shared version back."),
    ),
];

pub(super) struct Guide {
    step: Option<usize>,
    /// Exists once the guide has been closed.
    seen: Option<PathBuf>,
}

fn default_path() -> Option<PathBuf> {
    let recovery = super::recovery_folder()?;
    Some(recovery.parent()?.join("guide-seen"))
}

impl Guide {
    pub(super) fn start() -> Guide {
        Guide::load(default_path())
    }

    /// With nowhere to note that it was seen, it would come back every time,
    /// so it stays away.
    fn load(seen: Option<PathBuf>) -> Guide {
        let step = (!seen.as_deref().is_none_or(Path::exists)).then_some(0);
        Guide { step, seen }
    }

    pub(super) fn show_again(&mut self) {
        self.step = Some(0);
    }

    fn next(&mut self) {
        match self.step {
            Some(step) if step + 1 < STEPS.len() => self.step = Some(step + 1),
            _ => self.close(),
        }
    }

    fn close(&mut self) {
        self.step = None;
        if let Some(file) = &self.seen {
            if let Some(folder) = file.parent() {
                let _ = fs::create_dir_all(folder);
            }
            let _ = fs::write(file, "");
        }
    }

    /// Draws the card under the bar that chooses what is edited.
    pub(super) fn show(&mut self, ctx: &egui::Context, bar: egui::Rect) {
        let Some(step) = self.step else {
            return;
        };
        let (title, body) = STEPS[step];
        let last = step + 1 == STEPS.len();
        let body = fill(
            tr(body),
            &[
                ("all", tr("All formats").to_string()),
                ("key", crate::keymap::shown(ctx, "Q")),
                ("link", tr("Link").to_string()),
            ],
        );
        egui::Area::new(egui::Id::unique("guide"))
            .order(egui::Order::Middle)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(bar.center_bottom() + vec2(0.0, 4.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(16)
                    .show(ui, |ui| {
                        ui.set_width(320.0);
                        let title = RichText::new(tr(title)).font(theme::semibold(15.0));
                        ui.label(title.color(theme::TEXT));
                        ui.add_space(4.0);
                        ui.label(RichText::new(body).color(theme::SOFT));
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            let at =
                                trf!("{step} of {count}", step = step + 1, count = STEPS.len());
                            ui.label(RichText::new(at).color(theme::DIM));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let label = if last { tr("Done") } else { tr("Next") };
                                let label = RichText::new(label).color(theme::ON_ACCENT);
                                let next = egui::Button::new(label)
                                    .fill(theme::SHARED)
                                    .corner_radius(99.0);
                                if ui.add(next).clicked() {
                                    self.next();
                                }
                                if !last && ui.button(tr("Skip")).clicked() {
                                    self.close();
                                }
                            });
                        });
                    });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_shows_until_it_is_closed_and_again_when_asked() {
        let folder = std::env::temp_dir().join(format!("kinwell-guide-{}", std::process::id()));
        let seen = folder.join("guide-seen");
        let mut guide = Guide::load(Some(seen.clone()));
        for step in 0..STEPS.len() {
            assert_eq!(guide.step, Some(step));
            // Closing the app part of the way through brings it back.
            assert!(!seen.exists());
            guide.next();
        }
        assert_eq!(guide.step, None);
        assert_eq!(Guide::load(Some(seen)).step, None);
        guide.show_again();
        assert_eq!(guide.step, Some(0));
        assert_eq!(Guide::load(None).step, None);
        let _ = fs::remove_dir_all(folder);
    }
}
