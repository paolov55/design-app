//! Drawing the formats and everything on top of them.

use std::time::Instant;
use tandem_i18n::{tr, trf};

use eframe::egui::{
    self, Align2, Color32, FontId, Rect, Shape, Stroke, StrokeKind, TextureOptions, pos2, vec2,
};
use tandem_core::photo;
use tandem_core::presets::story_safe_area;
use tandem_core::render::render;
use tandem_core::{FormatId, Scope};

use crate::editor::{Editor, Tool};
use crate::theme;

use super::*;

/// A format in view, and what its picture has to be drawn as.
struct Shown {
    format: FormatId,
    /// Where on screen the picture goes.
    at: Rect,
    key: (u64, u32, u32, u32, u32, u32),
    /// The board's corner from the picture's, in pixels.
    shift: (f32, f32),
}

impl Canvas {
    /// Draws the pictures that are out of date. The active format comes first,
    /// then the ones waiting longest; once `spare` has gone by, a format whose
    /// old picture still fits its place keeps it until a later frame.
    fn redraw(&mut self, ctx: &egui::Context, editor: &mut Editor, scale: f32, shown: &[Shown]) {
        let age = |s: &Shown| self.textures.get(&s.format).map(|c| c.key.0);
        let mut stale: Vec<_> = shown
            .iter()
            .filter(|s| self.textures.get(&s.format).is_none_or(|c| c.key != s.key))
            .collect();
        stale.sort_by_key(|s| (s.format != editor.active, age(s)));
        let start = Instant::now();
        // At least one besides the active format, so that each gets its turn.
        let mut others = false;
        for Shown {
            format, key, shift, ..
        } in stale
        {
            let fits = self.textures.get(format).is_some_and(|c| {
                (c.key.1, c.key.2, c.key.3, c.key.4, c.key.5) == (key.1, key.2, key.3, key.4, key.5)
            });
            let active = *format == editor.active;
            if fits && !active && others && start.elapsed() >= self.spare {
                ctx.request_repaint();
                continue;
            }
            others |= !active;
            let (w, h) = (key.1, key.2);
            let Some(mut pixmap) = tiny_skia::Pixmap::new(w, h) else {
                continue;
            };
            let view = tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, shift.0, shift.1);
            // A slow filter must not hold up the window.
            photo::deferred(|| {
                render(
                    &editor.doc,
                    *format,
                    &mut editor.text,
                    &mut pixmap.as_mut(),
                    view,
                )
            });
            let image =
                egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], pixmap.data());
            match self.textures.get_mut(format) {
                Some(cached) => {
                    cached.texture.set(image, TextureOptions::NEAREST);
                    cached.key = *key;
                }
                None => {
                    let texture = ctx.load_texture(
                        format!("format-{format}"),
                        image,
                        TextureOptions::NEAREST,
                    );
                    let key = *key;
                    self.textures.insert(*format, Cached { key, texture });
                }
            }
        }
    }

    pub(super) fn paint_formats(
        &mut self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        editor: &mut Editor,
    ) {
        let ppp = ctx.pixels_per_point();
        let scale = self.zoom * ppp;
        let mut shown = Vec::new();
        for (format, board) in self.boards(&editor.doc) {
            let screen = Rect::from_min_max(self.to_screen(board.min), self.to_screen(board.max));
            if !screen.intersects(self.area) {
                continue;
            }
            if self.outline_view {
                self.paint_outlines(painter, editor, format, board);
                continue;
            }
            // Whole pixels, so that panning reuses the drawn image.
            let origin = (screen.min.to_vec2() * ppp).round();
            let size = vec2(board.width(), board.height()) * scale;
            let clip_min = (self.area.min.to_vec2() * ppp).floor();
            let clip_max = (self.area.max.to_vec2() * ppp).ceil();
            let x0 = origin.x.max(clip_min.x);
            let y0 = origin.y.max(clip_min.y);
            let x1 = (origin.x + size.x).ceil().min(clip_max.x);
            let y1 = (origin.y + size.y).ceil().min(clip_max.y);
            let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let (tx, ty) = (origin.x - x0, origin.y - y0);
            let key = (
                // Also redrawn when a picture finishes in the background.
                editor.revision.wrapping_add(photo::generation() << 32),
                w,
                h,
                tx.to_bits(),
                ty.to_bits(),
                scale.to_bits(),
            );
            let at = Rect::from_min_size(
                pos2(x0 / ppp, y0 / ppp),
                vec2(w as f32 / ppp, h as f32 / ppp),
            );
            shown.push(Shown {
                format,
                at,
                key,
                shift: (tx, ty),
            });
        }
        self.redraw(ctx, editor, scale, &shown);
        for Shown { format, at, .. } in &shown {
            if let Some(cached) = self.textures.get(format) {
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.image(cached.texture.id(), *at, uv, Color32::WHITE);
            }
        }
        let alive: Vec<FormatId> = editor.doc.formats.iter().map(|f| f.id).collect();
        self.textures.retain(|id, _| alive.contains(id));
    }

    pub(super) fn paint_overlays(
        &mut self,
        painter: &egui::Painter,
        response: &egui::Response,
        editor: &mut Editor,
    ) {
        let accent = match editor.scope {
            Scope::All => theme::SHARED,
            Scope::Format => theme::LOCAL,
        };
        let formats: Vec<(FormatId, String, u32, u32, usize)> = editor
            .doc
            .formats
            .iter()
            .map(|f| {
                let custom = editor.doc.layers.iter().filter(|l| l.is_custom(f.id));
                (f.id, f.name.clone(), f.width, f.height, custom.count())
            })
            .collect();
        self.paint_guides(painter, editor);
        let boards = self.boards(&editor.doc);
        let lefts: Vec<f32> = boards.iter().map(|b| self.to_screen(b.1.min).x).collect();
        for (format, board) in boards {
            let Some((_, name, w, h, custom)) = formats.iter().find(|f| f.0 == format) else {
                continue;
            };
            let screen = Rect::from_min_max(self.to_screen(board.min), self.to_screen(board.max));
            let active = format == editor.active;
            let reached = active || editor.scope == Scope::All;
            // A format the edit will not reach steps back.
            if !reached {
                painter.rect_filled(screen, 0.0, theme::CANVAS.gamma_multiply(0.55));
            }
            let color = match (reached, editor.scope) {
                (false, _) => theme::DIM,
                (true, Scope::Format) => theme::LOCAL,
                (true, Scope::All) if active => theme::SHARED,
                (true, Scope::All) => theme::TEXT,
            };
            // The label stops short of the next format and of the canvas edge.
            let next = lefts.iter().copied().filter(|x| *x > screen.left() + 1.0);
            let room = next.fold(self.area.right(), f32::min) - screen.left() - 8.0;
            let title = painter.layout_no_wrap(name.clone(), theme::semibold(13.0), color);
            let size = painter.layout_no_wrap(
                trf!("{w} × {h}", w, h),
                FontId::monospace(11.0),
                theme::DIM,
            );
            let number = (*custom > 0).then(|| {
                painter.layout_no_wrap(custom.to_string(), FontId::monospace(11.0), theme::LOCAL)
            });
            let mark = number.as_ref().map_or(0.0, |n| n.size().x + 14.0);
            let (sized, name_width) = fit_label(room, title.size().x, size.size().x, mark);
            let title = if name_width < title.size().x {
                let mut job = egui::text::LayoutJob::simple_singleline(
                    name.clone(),
                    theme::semibold(13.0),
                    color,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(name_width);
                painter.layout_job(job)
            } else {
                title
            };
            let bottom = screen.top() - 8.0;
            let middle = bottom - title.size().y / 2.0;
            let mut end = screen.left() + title.size().x;
            let at = pos2(screen.left(), bottom - title.size().y);
            painter.galley(at, title, color);
            // In a carousel the size gives way to the first slide's number.
            let slides = tandem_core::carousel::slides_in(*w, *h);
            let first = screen.width() / slides as f32;
            let sized =
                sized && (slides == 1 || end - screen.left() + size.size().x + 32.0 < first);
            if sized {
                let at = pos2(end + 8.0, bottom - 1.0 - size.size().y);
                end += 8.0 + size.size().x;
                painter.galley(at, size, theme::DIM);
            }
            if let Some(number) = number {
                let x = (screen.right() - number.size().x).max(end + 14.0);
                let bar = Rect::from_center_size(pos2(x - 6.0, middle), vec2(4.0, 11.0));
                painter.rect_filled(bar, 2.0, theme::LOCAL);
                let y = middle - number.size().y / 2.0;
                painter.galley(pos2(x, y), number, theme::LOCAL);
            }
            if slides > 1 {
                for i in 0..slides {
                    let current = active && i == editor.current_slide();
                    let color = if current { accent } else { theme::DIM };
                    let number = (i + 1).to_string();
                    let number = painter.layout_no_wrap(number, FontId::monospace(11.0), color);
                    let along = (i as f32 + 0.5) / slides as f32;
                    let middle = screen.left() + screen.width() * along - number.size().x / 2.0;
                    // The format's name and size come first: the number moves
                    // aside for them while its slide has the room.
                    let x = middle.max(end + 12.0);
                    let right = screen.left() + screen.width() * (i + 1) as f32 / slides as f32;
                    if x + number.size().x < right - 4.0 {
                        painter.galley(pos2(x, bottom - number.size().y), number, color);
                    }
                }
            }
            if self.show_safe_zones
                && let Some((top, bottom)) = story_safe_area(*w, *h)
            {
                let mut upper = screen;
                upper.set_bottom(screen.top() + screen.height() * top);
                let mut lower = screen;
                lower.set_top(screen.bottom() - screen.height() * bottom);
                for zone in [upper, lower] {
                    hatch(&painter.with_clip_rect(zone.intersect(self.area)), zone);
                }
            }
            if self.show_safe_zones {
                let inside = painter.with_clip_rect(screen.intersect(self.area));
                for at in slide_cuts(*w, *h) {
                    let x = screen.left() + screen.width() * at;
                    cut_line(&inside, x, screen);
                }
            }
            if active && editor.scope == Scope::Format {
                painter.rect_stroke(screen, 0.0, Stroke::new(1.0, accent), StrokeKind::Outside);
            }
        }

        // Where the pointer would select.
        if editor.tool == Tool::Move && !self.is_dragging() && response.contains_pointer() {
            let hover = painter.ctx().input(|i| i.pointer.hover_pos());
            if let Some((format, x, y)) = hover.and_then(|p| self.format_at(&editor.doc, p))
                && let Some(id) = editor.hit(format, x, y)
                && !(editor.selection.contains(&id) && format == editor.active)
                && let (Some(r), Some(board)) =
                    (editor.rect(id, format), self.board(&editor.doc, format))
            {
                let outline = Self::quad(self.screen_rect(board, r), editor.rotation(id, format));
                painter.add(Shape::closed_line(
                    outline.to_vec(),
                    Stroke::new(1.0, accent),
                ));
            }
        }

        // Selection, and in All scope the same layers in the other formats.
        for (format, board) in self.boards(&editor.doc) {
            let active = format == editor.active;
            if !active && editor.scope != Scope::All {
                continue;
            }
            for id in editor.selection.clone() {
                let visible = editor
                    .doc
                    .layer(id)
                    .is_some_and(|l| l.props(format).visible);
                let Some(r) = visible.then(|| editor.rect(id, format)).flatten() else {
                    continue;
                };
                let r = self.screen_rect(board, r);
                // The shape that text flows in shows inside its box.
                if let Some(shape) = editor.area_outline(id, format) {
                    let line = Stroke::new(1.0, accent);
                    for segment in shape.to_bez().segments() {
                        self.paint_segment(painter, board, segment, line);
                    }
                }
                if editor.text_overflows(id, format) {
                    mark_overflow(painter, Self::quad(r, editor.rotation(id, format))[2]);
                }
                // The node and pen tools show the path itself instead of its box.
                if active
                    && (editor.tool == Tool::Node && editor.placed_path(id, format).is_some()
                        || editor.tool == Tool::Pen && self.pen_shows_path(editor, format))
                {
                    continue;
                }
                let [a, b, c, d] = Self::quad(r, editor.rotation(id, format));
                if active {
                    painter.add(Shape::closed_line(
                        vec![a, b, c, d],
                        Stroke::new(1.5, accent),
                    ));
                } else {
                    // Orange where the format has its own version, which a
                    // change to all of them leaves alone.
                    let own = editor.doc.layer(id).is_some_and(|l| l.is_custom(format));
                    let accent = if own { theme::LOCAL } else { accent };
                    let corners = [a, b, c, d, a];
                    painter.extend(Shape::dashed_line(
                        &corners,
                        Stroke::new(1.0, accent),
                        4.0,
                        4.0,
                    ));
                }
            }
        }
        if editor.tool == Tool::Move
            && !self.is_editing_text()
            && let Some((id, kind, r)) = self.resizable(editor)
            && let Some(board) = self.board(&editor.doc, editor.active)
        {
            let degrees = editor.rotation(id, editor.active);
            for (_, p) in Self::handle_points(self.screen_rect(board, r), degrees, kind) {
                let square = Rect::from_center_size(p, vec2(8.0, 8.0));
                painter.rect_filled(square, 1.0, Color32::WHITE);
                painter.rect_stroke(square, 1.0, Stroke::new(1.0, accent), StrokeKind::Middle);
            }
        }

        self.paint_corners(painter, editor, accent);
        self.paint_many(painter, editor, accent);
        let (next_point, hover_guides) = self.pen_hover(editor, painter).unzip();
        self.paint_vector(painter, editor, next_point, accent);
        if editor.tool == Tool::Gradient {
            self.paint_freeform(painter, editor, accent);
            self.paint_gradient(painter, editor, accent);
        }
        self.paint_tape(painter, editor, accent);
        self.paint_pivot(painter, editor, accent);

        for guide in self.guides.iter().chain(hover_guides.iter().flatten()) {
            let Some(board) = self.board(&editor.doc, guide.format) else {
                continue;
            };
            let stroke = Stroke::new(1.0, theme::GUIDE);
            if guide.vertical {
                let x = self.to_screen(board.min + vec2(guide.at, 0.0)).x;
                let span = [
                    pos2(x, self.to_screen(board.min).y),
                    pos2(x, self.to_screen(board.max).y),
                ];
                painter.line_segment(span, stroke);
            } else {
                let y = self.to_screen(board.min + vec2(0.0, guide.at)).y;
                let span = [
                    pos2(self.to_screen(board.min).x, y),
                    pos2(self.to_screen(board.max).x, y),
                ];
                painter.line_segment(span, stroke);
            }
        }

        self.paint_measures(painter, response, editor);
        self.paint_drop_line(painter, editor, accent);

        let pointer = painter.ctx().input(|i| i.pointer.interact_pos());
        if let Some(pos) = pointer {
            match &self.drag {
                Drag::Marquee { start, .. } | Drag::ZoomBox { start } => {
                    let r = Rect::from_two_pos(*start, pos);
                    painter.rect_filled(r, 0.0, theme::SHARED.linear_multiply(0.15));
                    painter.rect_stroke(
                        r,
                        0.0,
                        Stroke::new(1.0, theme::SHARED),
                        StrokeKind::Middle,
                    );
                }
                Drag::Create { start, .. } | Drag::NewFormat { start } => {
                    let (start, pos) = self.drawing.unwrap_or((*start, pos));
                    let shift_alt = painter.ctx().input(|i| i.modifiers);
                    let r = drawn(
                        (start.x, start.y),
                        (pos.x, pos.y),
                        shift_alt.shift,
                        shift_alt.alt,
                    );
                    let r = Rect::from_min_size(pos2(r.x, r.y), vec2(r.w, r.h));
                    if editor.tool == Tool::Ellipse {
                        painter.add(Shape::ellipse_stroke(
                            r.center(),
                            r.size() / 2.0,
                            Stroke::new(1.0, accent),
                        ));
                    } else {
                        painter.rect_stroke(r, 0.0, Stroke::new(1.0, accent), StrokeKind::Middle);
                    }
                    painter.text(
                        pos + vec2(12.0, 12.0),
                        Align2::LEFT_TOP,
                        format!(
                            "{:.0} × {:.0}",
                            r.width() / self.zoom,
                            r.height() / self.zoom
                        ),
                        FontId::proportional(11.0),
                        theme::TEXT,
                    );
                }
                Drag::Rotate { id, .. } => {
                    painter.text(
                        pos + vec2(14.0, 14.0),
                        Align2::LEFT_TOP,
                        format!("{:.0}°", editor.rotation(*id, editor.active)),
                        FontId::proportional(11.0),
                        theme::TEXT,
                    );
                }
                _ => {}
            }
        }

        if editor.doc.layers.is_empty() {
            let (at, words) = self.start_hint(painter.ctx());
            painter.galley(at, words, theme::DIM);
        }
    }

    /// The line under an empty design that says how to begin, and where it goes.
    pub(crate) fn start_hint(&self, ctx: &egui::Context) -> (Pos2, std::sync::Arc<egui::Galley>) {
        let text = if cfg!(target_os = "macos") {
            tr(
                "Press R, O or T to draw, drop an image on a format, or press Cmd+K to find anything.",
            )
        } else {
            tr(
                "Press R, O or T to draw, drop an image on a format, or press Ctrl+K to find anything.",
            )
        };
        // Longer in some languages than a narrow window, so it wraps.
        let mut job = egui::text::LayoutJob::simple(
            text.to_string(),
            FontId::proportional(12.0),
            theme::DIM,
            (self.area.width() - 32.0).max(1.0),
        );
        job.halign = egui::Align::Center;
        let words = ctx.fonts_mut(|fonts| fonts.layout_job(job));
        let bottom = self.area.bottom() - 16.0;
        (pos2(self.area.center().x, bottom - words.size().y), words)
    }

    /// While a member of an auto layout is dragged, where letting go puts it.
    fn paint_drop_line(&self, painter: &egui::Painter, editor: &mut Editor, accent: Color32) {
        let Drag::Move {
            format,
            moved: true,
            ..
        } = self.drag
        else {
            return;
        };
        if let Some(line) = editor.drop_line(format)
            && let Some(board) = self.board(&editor.doc, format)
        {
            let ends = line.map(|(x, y)| self.to_screen(board.min + vec2(x, y)));
            painter.line_segment(ends, Stroke::new(3.0, accent));
        }
    }
}

/// Where a format that holds several carousel slides side by side would be cut
/// apart, as fractions of its width. Taller ones than a story are left alone,
/// as those are more likely print sizes than carousels.
/// The boxed plus at the corner of a shape whose words do not all fit.
fn mark_overflow(painter: &egui::Painter, corner: Pos2) {
    let square = Rect::from_center_size(corner - vec2(12.0, 0.0), vec2(11.0, 11.0));
    painter.rect_filled(square, 1.0, theme::LOCAL);
    let stroke = Stroke::new(1.5, theme::ON_ACCENT);
    let (x, y) = (square.center().x, square.center().y);
    painter.line_segment([pos2(x - 3.0, y), pos2(x + 3.0, y)], stroke);
    painter.line_segment([pos2(x, y - 3.0), pos2(x, y + 3.0)], stroke);
}

fn slide_cuts(width: u32, height: u32) -> impl Iterator<Item = f32> {
    let slides = tandem_core::carousel::slides_in(width, height);
    (1..slides).map(move |i| i as f32 / slides as f32)
}

/// What of a format's label fits in `room`, from the widths of its name, its
/// size and its count of own changes: whether the size is shown, and how wide
/// the name may be. The size goes first, then the end of the name.
fn fit_label(room: f32, name: f32, size: f32, mark: f32) -> (bool, f32) {
    if name + 8.0 + size + mark <= room {
        (true, name)
    } else {
        (false, name.min((room - mark).max(0.0)))
    }
}

/// A dashed line down the board, light and dark so it shows on any color.
fn cut_line(painter: &egui::Painter, x: f32, board: Rect) {
    for (dx, color) in [
        (0.0, Color32::from_white_alpha(170)),
        (1.0, Color32::from_black_alpha(140)),
    ] {
        let ends = [pos2(x + dx, board.top()), pos2(x + dx, board.bottom())];
        painter.extend(Shape::dashed_line(&ends, Stroke::new(1.0, color), 6.0, 4.0));
    }
}

pub(super) fn hatch(painter: &egui::Painter, zone: Rect) {
    painter.rect_filled(zone, 0.0, Color32::from_black_alpha(28));
    let stroke = Stroke::new(1.0, Color32::from_white_alpha(45));
    let visible = zone.intersect(painter.clip_rect());
    if !visible.is_positive() {
        return;
    }
    let step = 10.0;
    let mut x = visible.left() - visible.height();
    // Aligned to the zone, so the lines move with the artboard.
    x -= (x - zone.left()).rem_euclid(step);
    while x < visible.right() {
        painter.line_segment(
            [
                pos2(x, visible.bottom()),
                pos2(x + visible.height(), visible.top()),
            ],
            stroke,
        );
        x += step;
    }
}

#[cfg(test)]
mod slide_tests {
    use super::slide_cuts;

    #[test]
    fn only_formats_holding_several_slides_get_cut_lines() {
        let cuts = |w, h| slide_cuts(w, h).collect::<Vec<_>>();
        assert_eq!(cuts(3240, 1350), [1.0 / 3.0, 2.0 / 3.0]);
        assert_eq!(cuts(2160, 1080), [0.5]);
        for (w, h) in [(1080, 1350), (1920, 1080), (2160, 3840), (0, 0)] {
            assert!(cuts(w, h).is_empty(), "{w} x {h}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tandem_core::{Document, TextEngine};

    use super::*;

    #[test]
    fn a_narrow_format_drops_its_size_and_then_shortens_its_name() {
        assert_eq!(fit_label(200.0, 80.0, 70.0, 20.0), (true, 80.0));
        assert_eq!(fit_label(120.0, 80.0, 70.0, 20.0), (false, 80.0));
        assert_eq!(fit_label(70.0, 80.0, 70.0, 20.0), (false, 50.0));
        assert_eq!(fit_label(-5.0, 80.0, 70.0, 0.0), (false, 0.0));
    }

    #[test]
    fn a_change_redraws_the_active_format_first_and_the_others_in_turn() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        editor.doc.add_format("Wide", 1920, 1080);
        let formats: Vec<FormatId> = editor.doc.formats.iter().map(|f| f.id).collect();
        assert!(formats.len() >= 3);
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut canvas = Canvas {
            spare: Duration::ZERO,
            ..Canvas::default()
        };
        let frame = |canvas: &mut Canvas, editor: &mut Editor| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 900.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                canvas.show(ui, editor);
            });
            output.textures_delta.clear();
        };
        frame(&mut canvas, &mut editor);
        frame(&mut canvas, &mut editor);
        let up_to_date = |canvas: &Canvas, editor: &Editor| -> Vec<FormatId> {
            formats
                .iter()
                .copied()
                // The upper half of the key counts pictures finished in the
                // background, which other tests running alongside add to.
                .filter(|f| canvas.textures[f].key.0 as u32 == editor.revision as u32)
                .collect()
        };
        // The first pictures are all drawn at once.
        assert_eq!(up_to_date(&canvas, &editor), formats);

        editor.active = formats[formats.len() - 1];
        editor.revision += 1;
        frame(&mut canvas, &mut editor);
        let drawn = up_to_date(&canvas, &editor);
        assert_eq!(drawn.len(), 2, "{drawn:?}");
        assert!(drawn.contains(&editor.active));
        // The others follow without anything else changing.
        for _ in 2..formats.len() {
            frame(&mut canvas, &mut editor);
        }
        assert_eq!(up_to_date(&canvas, &editor), formats);
    }
}
