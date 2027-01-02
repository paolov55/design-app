//! In Arabic and Urdu the interface reads from right to left: panels change
//! sides, rows start at the right and labels sit at the right of what they name.
//! What the person designs is never mirrored. The language can change while the
//! app runs, so the direction is asked for each time something is drawn.
//!
//! Only places are mirrored here. The order of the letters in a text is the
//! shaper's business.

use eframe::egui::{self, Align, Align2, Layout, Rect, pos2};

/// Whether the interface is read from right to left.
pub(crate) fn rtl() -> bool {
    tandem_i18n::current().is_right_to_left()
}

/// The layout of a panel, dialog or list, one thing under another.
pub(crate) fn column(rtl: bool) -> Layout {
    Layout::top_down(if rtl { Align::Max } else { Align::Min })
}

/// A row that starts where reading starts.
pub(crate) fn near(rtl: bool) -> Layout {
    if rtl {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    }
}

/// What sits at the far end of a row. The first thing added is the farthest.
pub(crate) fn far(rtl: bool) -> Layout {
    near(!rtl)
}

/// Draws the inside of a panel or window in the language's direction.
/// From left to right it adds nothing, so widgets keep the ids they had.
pub(crate) fn inside<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    // A window takes its size from a first pass that is not shown, and would
    // take all the room it was offered if measured from the right.
    if rtl() && !ui.is_sizing_pass() {
        ui.with_layout(column(true), add).inner
    } else {
        add(ui)
    }
}

/// The same for a popup menu, whose entries fill its width.
pub(crate) fn menu<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    // As for a window, its width comes from the first pass.
    if rtl() && !ui.is_sizing_pass() {
        let layout = Layout::top_down_justified(Align::Max);
        ui.with_layout(layout, add).inner
    } else {
        add(ui)
    }
}

/// `ui.vertical`, which in a row read from the right would start at the left.
pub(crate) fn vertical<R>(
    ui: &mut egui::Ui,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    if ui.layout().prefer_right_to_left() {
        ui.with_layout(column(true), add)
    } else {
        ui.vertical(add)
    }
}

/// egui's grids only run from the left, and one inside a column read from the
/// right has no place to be. This gives it one. Its rows put their columns in
/// the order they are to be seen, with `two`.
pub(crate) fn table<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if ui.layout().prefer_right_to_left() {
        ui.with_layout(column(false), add).inner
    } else {
        add(ui)
    }
}

/// Two parts of a grid's row, the first on the side where reading starts.
pub(crate) fn two(
    ui: &mut egui::Ui,
    first: impl FnOnce(&mut egui::Ui),
    second: impl FnOnce(&mut egui::Ui),
) {
    if rtl() {
        second(ui);
        first(ui);
    } else {
        first(ui);
        second(ui);
    }
}

/// A cell of a grid, `width` wide, its text starting where reading does.
pub(crate) fn cell(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    let size = egui::vec2(width, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, column(rtl()), |ui| {
        ui.set_width(width);
        add(ui);
    });
}

/// A button that opens a menu, or a menu inside a menu, that reads in the
/// language's direction. Use it rather than `ui.menu_button`.
pub(crate) fn menu_button(
    ui: &mut egui::Ui,
    text: impl Into<egui::WidgetText>,
    add: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let text: egui::WidgetText = text.into();
    if !rtl() {
        return ui.menu_button(text, add).response;
    }
    if egui::menu::is_in_menu(ui) {
        // The arrow points to where the list opens, at the left.
        let button = egui::Button::new(text).left_text(left_arrow());
        egui::menu::SubMenuButton::from_button(button)
            .ui(ui, |ui| menu(ui, add))
            .0
    } else {
        ui.menu_button(text, |ui| menu(ui, add)).response
    }
}

/// The mark of a menu inside a menu, pointing left.
fn left_arrow() -> egui::Atom<'static> {
    egui::Atom::from(egui::AtomKind::closure(|ui, _| {
        let size = egui::Vec2::splat(ui.spacing().icon_width);
        let paint = |ui: &egui::Ui, args: egui::AtomPaintArgs| {
            let half = args.rect.size() * egui::vec2(0.18, 0.28);
            let at = args.rect.center();
            let points = vec![
                at - egui::vec2(half.x, 0.0),
                at + egui::vec2(half.x, -half.y),
                at + egui::vec2(half.x, half.y),
            ];
            let mark =
                egui::Shape::convex_polygon(points, args.fallback_text_color, egui::Stroke::NONE);
            ui.painter().add(mark);
        };
        egui::IntoSizedResult {
            intrinsic_size: size,
            sized: egui::SizedAtomKind::Paint {
                paint: std::sync::Arc::new(paint),
                size,
            },
        }
    }))
}

/// A row that scrolls sideways when it is too long for its place.
pub(crate) fn scrolling_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    if !rtl() {
        egui::ScrollArea::horizontal().show(ui, add);
        return;
    }
    // egui cannot scroll to what runs past the left edge, so the row is given
    // the width it took last time and the view starts at its right end.
    let id = ui.make_persistent_id("rtl-row");
    let view = ui.available_width();
    let needed: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
    egui::ScrollArea::horizontal()
        .stick_to_right(true)
        .show(ui, |ui| {
            let size = egui::vec2(view.max(needed), ui.available_height());
            let used = ui
                .allocate_ui_with_layout(size, near(true), |ui| {
                    add(ui);
                    ui.min_rect().width()
                })
                .inner;
            if (used.max(view) - needed.max(view)).abs() > 0.5 {
                ui.ctx().request_repaint();
            }
            ui.data_mut(|d| d.insert_temp(id, used));
        });
}

/// `rect` as it stands in `within` when the row is read the other way.
pub(crate) fn flipped(rtl: bool, within: Rect, rect: Rect) -> Rect {
    if !rtl {
        return rect;
    }
    Rect::from_min_size(
        pos2(flip_x(rtl, within, rect.right()), rect.top()),
        rect.size(),
    )
}

/// The same for a place along the row.
pub(crate) fn flip_x(rtl: bool, within: Rect, x: f32) -> f32 {
    if rtl {
        within.left() + within.right() - x
    } else {
        x
    }
}

/// Buttons whose order means left and right on the design, such as the three
/// alignments, keep their places: a row read from the right takes them last
/// first.
pub(crate) fn as_placed<T, const N: usize>(rtl: bool, mut items: [T; N]) -> [T; N] {
    if rtl {
        items.reverse();
    }
    items
}

/// `align` as it is written from left to right, turned for the direction.
pub(crate) fn align(rtl: bool, align: Align2) -> Align2 {
    match (rtl, align.x()) {
        (false, _) | (_, Align::Center) => align,
        (true, Align::Min) => Align2([Align::Max, align.y()]),
        (true, Align::Max) => Align2([Align::Min, align.y()]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Vec2, vec2};

    /// Runs one frame of a panel 400 wide and gives back where its parts went.
    fn places(layout: Layout, add: impl Fn(&mut egui::Ui) -> Vec<Rect> + Copy) -> Vec<Rect> {
        let ctx = egui::Context::default();
        let mut out = Vec::new();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))),
            ..Default::default()
        };
        let mut frame = |ui: &mut egui::Ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::new())
                .show(ui, |ui| {
                    out = ui.with_layout(layout, add).inner;
                });
        };
        ctx.run_ui(input, &mut frame).textures_delta.clear();
        out
    }

    fn part(ui: &mut egui::Ui) -> Rect {
        ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover())
            .0
    }

    #[test]
    fn a_row_in_a_mirrored_column_runs_from_the_right() {
        let row = |ui: &mut egui::Ui| ui.horizontal(|ui| vec![part(ui), part(ui)]).inner;
        let plain = places(column(false), row);
        assert!(plain[0].left() < plain[1].left() && plain[0].left() < 50.0);
        let mirrored = places(column(true), row);
        assert!(mirrored[0].left() > mirrored[1].left() && mirrored[0].right() > 350.0);
    }

    #[test]
    fn the_far_end_of_a_mirrored_row_is_its_left() {
        let row = |ui: &mut egui::Ui| {
            ui.horizontal(|ui| {
                let first = part(ui);
                let last = ui.with_layout(far(true), part).inner;
                vec![first, last]
            })
            .inner
        };
        let placed = places(column(true), row);
        assert!(placed[0].right() > 350.0 && placed[1].left() < 50.0);
    }

    #[test]
    fn buttons_that_mean_left_and_right_keep_their_places() {
        assert_eq!(as_placed(false, [1, 2, 3]), [1, 2, 3]);
        assert_eq!(as_placed(true, [1, 2, 3]), [3, 2, 1]);
    }

    #[test]
    fn places_and_anchors_are_turned_only_from_right_to_left() {
        let row = Rect::from_min_size(pos2(100.0, 0.0), vec2(200.0, 20.0));
        let mark = Rect::from_min_size(pos2(108.0, 2.0), vec2(16.0, 16.0));
        assert_eq!(flipped(false, row, mark), mark);
        assert_eq!(flipped(true, row, mark).right(), 292.0);
        assert_eq!(flip_x(false, row, 110.0), 110.0);
        assert_eq!(flip_x(true, row, 110.0), 290.0);
        assert_eq!(align(false, Align2::LEFT_TOP), Align2::LEFT_TOP);
        assert_eq!(align(true, Align2::LEFT_CENTER), Align2::RIGHT_CENTER);
        assert_eq!(align(true, Align2::RIGHT_BOTTOM), Align2::LEFT_BOTTOM);
        assert_eq!(align(true, Align2::CENTER_TOP), Align2::CENTER_TOP);
    }
}
