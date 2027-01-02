//! Ready-made designs that a new document can start from.
//!
//! A template is code, not a saved file: each one is authored once in the Feed
//! format and laid out in the others when it is opened, so it never goes stale
//! when the file format or the layout engine changes.
//!
//! ```
//! let library = tandem_templates::Library::new();
//! let first = library.list().next().unwrap();
//! let document = library.document(first.slug).unwrap();
//! assert_eq!(document.formats.len(), 5);
//! ```

mod adapt;
mod carousels;
mod document;
mod model;
mod occasions;
mod photos;
mod posts;
mod templates;
mod text;
mod words;

use tandem_core::Document;

/// What a picker shows about a template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    /// Stable key, such as `"otter-weekend"`.
    pub slug: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    /// How many slides it has; 1 for all but carousels.
    pub slides: u32,
}

pub struct Library {
    shaper: text::Shaper,
    photos: photos::Photos,
    templates: Vec<model::Template>,
}

impl Library {
    /// Loads the bundled fonts, so make one and keep it.
    pub fn new() -> Self {
        Self::in_language("en")
    }

    /// The same with the sample words in the language of `code`, such as
    /// `pt-BR`, where there are words for it. Layer names stay in English.
    pub fn in_language(code: &str) -> Self {
        let shaper = text::Shaper::new();
        let mut templates = templates::all(&shaper);
        words::put(code, &mut templates, &shaper);
        Library {
            shaper,
            photos: photos::Photos::default(),
            templates,
        }
    }

    /// Every template, in the order a picker should show them.
    pub fn list(&self) -> impl Iterator<Item = Info> + '_ {
        self.templates.iter().map(|t| Info {
            slug: t.slug,
            title: t.title,
            about: t.about,
            slides: t.slides.max(1),
        })
    }

    /// A new, unsaved document made from a template, in all its formats.
    pub fn document(&self, slug: &str) -> Option<Document> {
        self.build(slug, adapt::formats(), true)
    }

    /// The same without the template's hand corrections, and in more extreme
    /// formats too. For finding problems in the layout engine.
    #[doc(hidden)]
    pub fn document_engine_only(&self, slug: &str) -> Option<Document> {
        let mut formats = adapt::formats();
        formats.extend(adapt::stress_formats());
        self.build(slug, formats, false)
    }

    fn build(
        &self,
        slug: &str,
        formats: Vec<layout_adapt::Format>,
        tweaked: bool,
    ) -> Option<Document> {
        let t = self.templates.iter().find(|t| t.slug == slug)?;
        if t.slides > 1 {
            return Some(document::carousel(t, &formats, &self.photos));
        }
        let design = adapt::design(t, &self.photos);
        let laid: Vec<_> = formats
            .iter()
            .map(|f| adapt::lay_out(t, &design, f, &self.shaper, tweaked))
            .collect();
        Some(document::build(t, &formats, &laid, &self.photos))
    }
}

impl Default for Library {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{LayerKind, io, presets::safe_insets, render::layer_rect};

    #[test]
    fn documents_keep_the_positions_the_template_was_laid_out_at() {
        let library = Library::new();
        for t in library.templates.iter().filter(|t| t.slides == 1) {
            let design = adapt::design(t, &library.photos);
            let doc = library.document(t.slug).unwrap();
            for (f, format) in adapt::formats().iter().zip(&doc.formats) {
                let laid = adapt::lay_out(t, &design, f, &library.shaper, true);
                for (l, p) in doc.layers.iter().zip(&laid.placed) {
                    let r = l.placements[&format.id].rect;
                    assert!(
                        (r.x - p.x).abs() < 0.1 && (r.h - p.h).abs() < 0.1,
                        "{} {} {}: {r:?}",
                        t.slug,
                        format.name,
                        l.name
                    );
                }
            }
        }
    }

    #[test]
    fn templates_survive_saving_and_keep_text_on_canvas() {
        let library = Library::new();
        let slugs: Vec<_> = library.list().map(|i| i.slug).collect();
        for slug in slugs {
            let doc = library.document(slug).unwrap();
            let doc = io::from_json(&io::to_json(&doc).unwrap()).unwrap();
            assert_eq!(doc.formats.len(), 5, "{slug}");
            // An override would stop an edit in "All formats" from reaching a format.
            for l in &doc.layers {
                assert!(
                    l.placements.values().all(|p| p.overrides.is_empty()),
                    "{slug}: {} differs in some format",
                    l.name
                );
            }
            for f in &doc.formats {
                for l in doc.layers.iter().filter(|l| l.kind == LayerKind::Text) {
                    let r = layer_rect(&mut library.shaper.engine(), l, f.id).unwrap();
                    assert!(
                        r.x >= -1.0
                            && r.y >= -1.0
                            && r.right() <= f.width as f32 + 1.0
                            && r.bottom() <= f.height as f32 + 1.0,
                        "{slug} / {}: {} leaves the canvas ({r:?})",
                        f.name,
                        l.name
                    );
                }
            }
        }
    }

    #[test]
    fn carousels_keep_each_slide_to_itself() {
        let library = Library::new();
        for t in library.templates.iter().filter(|t| t.slides > 1) {
            let doc = library.document(t.slug).unwrap();
            let home = &doc.formats[0];
            assert_eq!(home.slides(), t.slides, "{}", t.slug);
            for f in &doc.formats {
                // A size that cannot hold slides shows the cover alone.
                let slides = f.slides();
                assert!(slides == t.slides || slides == 1, "{}: {}", t.slug, f.name);
                for l in &doc.layers {
                    let seat = doc.slide_holding(home.id, l.id).expect("on one slide");
                    if seat >= slides {
                        assert!(
                            !l.props(f.id).visible,
                            "{} {}: {} shows on the cover",
                            t.slug,
                            f.name,
                            l.name
                        );
                        continue;
                    }
                    assert!(l.props(f.id).visible, "{} {}: {}", t.slug, f.name, l.name);
                    if l.kind == LayerKind::Text {
                        let r = layer_rect(&mut library.shaper.engine(), l, f.id).unwrap();
                        let start = seat as f32 * f.slide_size().0;
                        assert!(
                            r.x >= start - 1.0 && r.right() <= start + f.slide_size().0 + 1.0,
                            "{} {}: {} crosses slides ({r:?})",
                            t.slug,
                            f.name,
                            l.name
                        );
                    }
                }
            }
        }
    }

    /// The sample words as the templates write them in English.
    fn english() -> Vec<String> {
        let mut found: Vec<String> = Library::new()
            .templates
            .iter()
            .flat_map(|t| &t.layers)
            .filter_map(|l| match &l.kind {
                model::Kind::Text(words) => Some(words.clone()),
                _ => None,
            })
            .collect();
        found.sort();
        found.dedup();
        found
    }

    /// Texts no language changes: brands, people, handles, prices and figures.
    fn stays(text: &str) -> bool {
        const NAMES: [&str; 10] = [
            "ATHENA",
            "FIELD NOTES",
            "HARBOUR KITCHEN",
            "Harbour Kitchen",
            "KILN STREET STUDIO",
            "Priya N.",
            "ROSA & FERN",
            "RUSTY",
            "Rosa & Fern",
            "WILDWOOD",
        ];
        NAMES.contains(&text)
            || text.starts_with('@')
            || text.contains(".example")
            || !text.chars().any(char::is_alphabetic)
    }

    #[test]
    fn every_language_has_the_words_of_every_template() {
        let english = english();
        for code in words::codes() {
            let table = words::table(code);
            let mut missing = Vec::new();
            for text in &english {
                match table.get(text) {
                    None if !stays(text) => missing.push(text),
                    Some(words) => assert_eq!(
                        words.matches('\n').count(),
                        text.matches('\n').count(),
                        "{code}: {text:?} has other line breaks in {words:?}"
                    ),
                    None => {}
                }
            }
            assert!(missing.is_empty(), "{code}: no words for {missing:#?}");
        }
    }

    /// Longer words must not run into each other where the English does not.
    #[test]
    fn translated_words_keep_apart_and_on_the_canvas() {
        let crossing = |library: &Library, slug: &str| {
            let doc = library.document(slug).unwrap();
            let mut engine = library.shaper.engine();
            let mut found = Vec::new();
            for f in &doc.formats {
                let texts: Vec<_> = doc
                    .layers
                    .iter()
                    .filter(|l| l.kind == LayerKind::Text && l.props(f.id).visible)
                    .map(|l| (&l.name, layer_rect(&mut engine, l, f.id).unwrap()))
                    .collect();
                for (i, (name, a)) in texts.iter().enumerate() {
                    if a.x < -1.0
                        || a.y < -1.0
                        || a.right() > f.width as f32 + 1.0
                        || a.bottom() > f.height as f32 + 1.0
                    {
                        found.push(format!("{}: {name} leaves the canvas", f.name));
                    }
                    for (other, b) in &texts[i + 1..] {
                        let wide = a.right().min(b.right()) - a.x.max(b.x);
                        let tall = a.bottom().min(b.bottom()) - a.y.max(b.y);
                        // A few pixels of two boxes meeting is not seen.
                        if wide > 6.0 && tall > 6.0 {
                            found.push(format!("{}: {name} over {other}", f.name));
                        }
                    }
                }
            }
            found
        };
        let english = Library::new();
        let mut problems = Vec::new();
        for code in words::codes() {
            let library = Library::in_language(code);
            for info in english.list() {
                let before = crossing(&english, info.slug);
                for problem in crossing(&library, info.slug) {
                    if !before.contains(&problem) {
                        problems.push(format!("{code} {}: {problem}", info.slug));
                    }
                }
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }

    /// The same rule the app and its assistant use for the letters themselves.
    #[test]
    fn no_text_sits_under_the_platforms_buttons() {
        let mut engine = tandem_core::TextEngine::bundled_only();
        for (code, info) in ["en"].into_iter().chain(words::codes()).flat_map(|code| {
            let infos: Vec<Info> = Library::new().list().collect();
            infos.into_iter().map(move |info| (code, info))
        }) {
            let library = Library::in_language(code);
            let doc = library.document(info.slug).unwrap();
            for f in &doc.formats {
                let safe = safe_insets(&f.name, f.width, f.height);
                let (width, height) = f.size();
                for l in doc.layers.iter().filter(|l| l.kind == LayerKind::Text) {
                    let props = l.props(f.id);
                    if !props.visible {
                        continue;
                    }
                    let area = layer_rect(&mut engine, l, f.id).unwrap();
                    let size = props.font_size * l.placements[&f.id].scale;
                    let ink = engine.ink(&props, size, area.w).unwrap();
                    let (x, y) = (area.x + ink.left(), area.y + ink.top());
                    assert!(
                        x >= safe.left - 1.0
                            && y >= safe.top - 1.0
                            && x + ink.width() <= width - safe.right + 1.0
                            && y + ink.height() <= height - safe.bottom + 1.0,
                        "{code} {} / {}: {} is covered ({x}, {y}, {} x {})",
                        info.slug,
                        f.name,
                        l.name,
                        ink.width(),
                        ink.height()
                    );
                }
            }
        }
    }

    /// The export check calls a picture drawn past 125% of its pixels blurry,
    /// so an untouched template must stay under that.
    #[test]
    fn photos_have_enough_pixels_for_every_format() {
        let library = Library::new();
        let mut engine = tandem_core::TextEngine::bundled_only();
        for info in library.list() {
            let doc = library.document(info.slug).unwrap();
            for f in &doc.formats {
                for l in doc.layers.iter().filter(|l| l.kind == LayerKind::Image) {
                    let props = l.props(f.id);
                    if !props.visible || !l.placements.contains_key(&f.id) {
                        continue;
                    }
                    let asset = doc.asset(props.asset.unwrap()).unwrap();
                    let area = layer_rect(&mut engine, l, f.id).unwrap();
                    let shown = tandem_core::photo::shown(
                        asset.width(),
                        asset.height(),
                        &props.framing,
                        props.focus,
                        area.w / area.h,
                    );
                    let enlarged = area.w / shown.crop.unwrap().w;
                    assert!(
                        enlarged <= 1.25,
                        "{} / {}: {} is enlarged to {:.0}%",
                        info.slug,
                        f.name,
                        l.name,
                        enlarged * 100.0
                    );
                }
            }
        }
    }

    /// A renamed layer or format would silently drop a hand correction.
    #[test]
    fn corrections_name_things_that_exist() {
        let formats = adapt::formats();
        for t in &Library::new().templates {
            for tweak in &t.tweaks {
                assert!(
                    t.layers.iter().any(|l| l.name == tweak.layer),
                    "{}: no layer {}",
                    t.slug,
                    tweak.layer
                );
                assert!(
                    formats.iter().any(|f| f.id == tweak.format),
                    "{}: no format {}",
                    t.slug,
                    tweak.format
                );
            }
        }
    }

    #[test]
    fn corner_circles_keep_off_the_agenda_in_every_size() {
        let mut doc = Library::new().document("workshop").unwrap();
        // The first format alone, so that every size is laid out from it.
        let home = doc.formats[0].id;
        doc.formats.retain(|f| f.id == home);
        for layer in &mut doc.layers {
            layer.placements.retain(|&f, _| f == home);
        }
        let named = |doc: &tandem_core::Document, name: &str| {
            doc.layers.iter().find(|l| l.name == name).unwrap().id
        };
        let circle = named(&doc, "Blue circle");
        let rows = [1, 2, 3].map(|n| named(&doc, &format!("Slot {n} name")));
        for (name, w, h) in tandem_core::presets::PRESETS {
            let format = doc.add_format(name, *w, *h);
            let rect = |id| doc.layer(id).unwrap().placements[&format].rect;
            let c = rect(circle);
            for row in rows {
                let r = rect(row);
                let wide = c.right().min(r.right()) - c.x.max(r.x);
                let tall = c.bottom().min(r.bottom()) - c.y.max(r.y);
                assert!(wide <= 1.0 || tall <= 1.0, "{name}: {c:?} on {r:?}");
            }
            assert!(c.y <= 1.0 && c.right() >= *w as f32 - 1.0, "{name}: {c:?}");
        }
    }

    fn widescreen(slug: &str) -> impl Fn(&str) -> tandem_core::Rect {
        laid_out(slug, "Widescreen", 1920, 1080)
    }

    /// A starter design's first format laid out at another size, with where
    /// each named layer went.
    fn laid_out(
        slug: &str,
        preset: &str,
        width: u32,
        height: u32,
    ) -> impl Fn(&str) -> tandem_core::Rect {
        let mut doc = Library::new().document(slug).unwrap();
        let home = doc.formats[0].id;
        doc.formats.retain(|f| f.id == home);
        for layer in &mut doc.layers {
            layer.placements.retain(|&f, _| f == home);
        }
        let wide = doc.add_format(preset, width, height);
        move |name| {
            let layer = doc.layers.iter().find(|l| l.name == name).unwrap();
            layer.placements[&wide].rect
        }
    }

    #[test]
    fn a_menu_takes_two_columns_on_a_wide_canvas() {
        let rect = widescreen("brunch-menu");
        let [one, two, three, four] = [1, 2, 3, 4].map(|n| rect(&format!("Dish {n}")));
        assert!(
            (one.y - three.y).abs() < 1.0 && (two.y - four.y).abs() < 1.0,
            "{one:?} {three:?}"
        );
        assert!(one.right() < three.x, "{one:?} {three:?}");
        assert!(one.bottom() < two.y);
        // What follows the list is under both columns, in the middle.
        let (x, _) = rect("Footer pill").center();
        assert!((x - 960.0).abs() < 20.0, "{x}");
    }

    #[test]
    fn overlapping_prints_stay_together_at_every_size() {
        for (preset, width, height) in [
            ("Story", 1080, 1920),
            ("Square", 1080, 1080),
            ("Widescreen", 1920, 1080),
            ("Pinterest pin", 1000, 1500),
        ] {
            let rect = laid_out("week-recap", preset, width, height);
            let prints = [1, 2, 3].map(|n| rect(&format!("Print {n}")));
            // As drawn: the second lies a little over the first, and the third
            // sits just under it. Neither drifts off or covers it.
            let [one, two, three] = prints;
            let over = (one.right() - two.x) / one.w;
            assert!(two.y < one.bottom() && over > 0.0, "{preset}: {prints:?}");
            assert!(over < 0.3, "{preset}: {prints:?}");
            let gap = (three.y - one.bottom()) / one.h;
            assert!((-0.05..0.05).contains(&gap), "{preset}: {prints:?}");
            assert!(three.x < one.right(), "{preset}: {prints:?}");
        }
    }

    #[test]
    fn a_page_number_stays_at_the_end_of_its_line() {
        for (preset, width, height) in [
            ("Widescreen", 1920, 1080),
            ("Link preview", 1200, 628),
            ("Pinterest pin", 1000, 1500),
        ] {
            let rect = laid_out("night-owl", preset, width, height);
            let (more, page) = (rect("Read more"), rect("Page"));
            let (a, b) = (more.center().1, page.center().1);
            assert!((a - b).abs() < more.h / 2.0, "{preset}: {more:?} {page:?}");
        }
    }

    #[test]
    fn a_logo_does_not_land_on_the_face_in_a_photo() {
        let rect = laid_out("new-arrival", "YouTube banner", 2560, 1440);
        let (logo, badge) = (rect("Wordmark"), rect("Badge"));
        // The cub's face fills the left two thirds: the logo goes beside the
        // badge, clear of it and of the card below.
        assert!(logo.x > 0.66 * 2560.0, "{logo:?}");
        assert!(logo.x < badge.x, "{logo:?} {badge:?}");
        assert!(logo.bottom() < rect("Card").y, "{logo:?}");
    }

    #[test]
    fn a_menu_header_goes_beside_the_list_on_a_banner() {
        let rect = laid_out("brunch-menu", "YouTube banner", 2560, 1440);
        let (header, dish) = (rect("Header"), rect("Dish 1"));
        assert!(header.h > 1439.0 && header.w < 1280.0, "{header:?}");
        assert!(dish.x > header.right(), "{dish:?}");
        // Twice the 17 points high it was under the header.
        assert!(dish.h > 34.0, "{dish:?}");
    }

    #[test]
    fn prints_move_beside_a_counter_rather_than_shrink_above_it() {
        for (preset, width, height, least) in [
            ("YouTube banner", 2560, 1440, 170.0),
            ("LinkedIn cover", 1584, 396, 160.0),
        ] {
            let rect = laid_out("week-recap", preset, width, height);
            let (print, count) = (rect("Print 2"), rect("Count"));
            assert!(print.w > least, "{preset}: {print:?}");
            assert!(print.right() < count.x, "{preset}: {print:?} {count:?}");
        }
    }
}
