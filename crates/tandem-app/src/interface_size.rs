//! How large the words and controls of the app are drawn.

use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui;

/// The sizes offered, in percent. Past the largest, the panels no longer fit
/// the smallest window.
pub const SIZES: [(u16, &str); 5] = [
    (90, "90%"),
    (100, "100%"),
    (115, "115%"),
    (125, "125%"),
    (150, "150%"),
];

/// Where the choice is kept, next to the app's other files.
fn default_path() -> Option<PathBuf> {
    let recovery = crate::app::recovery_folder()?;
    Some(recovery.parent()?.join("interface-size"))
}

/// The size written in the file, if it is one that is offered.
fn read(path: &Path) -> Option<u16> {
    let percent: u16 = fs::read_to_string(path).ok()?.trim().parse().ok()?;
    SIZES.iter().any(|s| s.0 == percent).then_some(percent)
}

/// If the file cannot be written, the choice lasts until the app closes.
fn write(path: &Path, percent: u16) {
    if let Some(folder) = path.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let _ = fs::write(path, percent.to_string());
}

/// The room the panels need, in points. A size is not drawn so large that the
/// window holds less than this.
const ROOM: egui::Vec2 = egui::vec2(900.0, 560.0);

fn id() -> egui::Id {
    egui::Id::unique("interface-size")
}

/// The size chosen, in percent.
pub fn chosen(ctx: &egui::Context) -> u16 {
    ctx.data(|d| d.get_temp(id())).unwrap_or(100)
}

fn remember(ctx: &egui::Context, percent: u16) {
    ctx.data_mut(|d| d.insert_temp(id(), percent));
}

/// Reads the choice when the window opens.
pub fn start(ctx: &egui::Context) {
    let kept = default_path().and_then(|path| read(&path));
    remember(ctx, kept.unwrap_or(100));
}

pub fn choose(ctx: &egui::Context, percent: u16) {
    if let Some(path) = default_path() {
        write(&path, percent);
    }
    remember(ctx, percent);
}

/// How much to enlarge in a window of this size, so measured at 100%.
fn factor(percent: u16, window: egui::Vec2) -> f32 {
    let wanted = f32::from(percent) / 100.0;
    let fits = (window.x / ROOM.x).min(window.y / ROOM.y);
    wanted.min(fits.max(1.0))
}

/// Draws at the chosen size, or as near to it as the window allows. Call it
/// every frame. True once the panels have settled at another size than before,
/// which is when the canvas can be fitted to the room left.
pub fn apply(ctx: &egui::Context) -> bool {
    let now = ctx.zoom_factor();
    let window = ctx.content_rect().size() * now;
    let wanted = factor(chosen(ctx), window);
    if (wanted - now).abs() > 0.005 {
        ctx.set_zoom_factor(wanted);
    }
    let seen = id().with("drawn");
    let (last, mut waiting): (f32, u8) = ctx.data(|d| d.get_temp(seen)).unwrap_or((1.0, 0));
    let settled = waiting == 1;
    waiting = waiting.saturating_sub(1);
    if last != now {
        // Panels take a frame or two to lay themselves out again.
        waiting = 3;
    }
    if waiting > 0 {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(seen, (now, waiting)));
    settled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_offered_size_is_read_back() {
        let folder = std::env::temp_dir().join(format!("kinwell-size-{}", std::process::id()));
        let path = folder.join("interface-size");
        assert_eq!(read(&path), None);
        write(&path, 125);
        assert_eq!(read(&path), Some(125));
        fs::write(&path, "4000").unwrap();
        assert_eq!(read(&path), None);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_small_window_is_not_enlarged_past_what_it_holds() {
        let large = egui::vec2(1920.0, 1080.0);
        assert_eq!(factor(150, large), 1.5);
        let smallest = egui::vec2(1100.0, 700.0);
        assert_eq!(factor(150, smallest), 1100.0 / 900.0);
        // Making things smaller is never held back, nor is the usual size.
        assert_eq!(factor(90, smallest), 0.9);
        assert_eq!(factor(100, egui::vec2(800.0, 500.0)), 1.0);
    }
}
