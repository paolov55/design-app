//! Making text flow inside a shape, and letting it out again.
//!
//! The shape is stored on the text layer in its box's units, like a text path,
//! so it adapts to every format and can differ per format like any property.

use crate::model::{Document, LayerId, LayerKind};
use crate::outline::{differs, split};
use crate::props::{AreaText, OnPath, Prop, Value, WarpStyle};
use tandem_i18n::tr;

impl Document {
    /// Flows the words of `text` inside the outline of `shape`, in every format,
    /// and removes the shape's own layer.
    pub fn text_in_shape(&mut self, text: LayerId, shape: LayerId) -> Result<(), String> {
        let layer = self.layer(text).ok_or(tr("The layer disappeared"))?;
        if layer.kind != LayerKind::Text {
            return Err(tr("Pick a text layer and a shape or path.").into());
        }
        let around = self.layer(shape).ok_or(tr("The layer disappeared"))?;
        if matches!(around.kind, LayerKind::Text | LayerKind::Image) {
            return Err(tr("Text can only flow inside a shape or closed path.").into());
        }
        if layer.locked || around.locked {
            return Err(tr("Unlock both layers first.").into());
        }
        let home = around.home;
        let outlines: Vec<_> = self
            .formats
            .iter()
            .filter_map(|f| {
                let outline = self.outline_in(shape, f.id)?;
                if !outline.subpaths.iter().any(|s| s.closed) {
                    return None;
                }
                let turned = around.placements.get(&f.id)?.rotation;
                Some((f.id, split(&outline)?, turned))
            })
            .collect();
        let shared = outlines
            .iter()
            .find(|o| o.0 == home)
            .or_else(|| outlines.first())
            .map(|o| o.1.0.clone())
            .ok_or(tr("Text can only flow inside a shape or closed path."))?;

        self.remove_layers(&[shape]);
        let layer = self.layer_mut(text).ok_or(tr("The layer disappeared"))?;
        layer.shared.on_path = OnPath::default();
        layer.shared.warp = WarpStyle::default();
        layer.shared.area = AreaText {
            path: shared.clone(),
            ..AreaText::default()
        };
        for (format, (unit, rect), turned) in outlines {
            let Some(p) = layer.placements.get_mut(&format) else {
                continue;
            };
            p.rect = rect;
            p.rotation = turned;
            p.overrides.clear(Prop::OnPath);
            p.overrides.clear(Prop::Warp);
            p.overrides.clear(Prop::AreaText);
            // Rounding alone must not count as a change.
            if differs(&unit, &shared) {
                p.overrides.set(Value::AreaText(AreaText {
                    path: unit,
                    ..AreaText::default()
                }));
            }
        }
        Ok(())
    }

    pub fn set_text_shape_options(&mut self, id: LayerId, inset: f32, top: bool) {
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        let inset = if inset.is_finite() {
            inset.clamp(0.0, 4000.0)
        } else {
            0.0
        };
        let own = (layer.placements.values_mut()).filter_map(|p| p.overrides.area.as_mut());
        for area in own.chain([&mut layer.shared.area]) {
            area.inset = inset;
            area.top = top;
        }
    }

    pub fn release_text_shape(&mut self, id: LayerId) {
        if let Some(layer) = self.layer_mut(id) {
            layer.shared.area = AreaText::default();
            for p in layer.placements.values_mut() {
                p.overrides.clear(Prop::AreaText);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        Command, Document, FormatId, LayerId, LayerKind, Props, Rect, Scope, Target, TextEngine,
    };

    const WORDS: &str = "Fresh bread every morning from our own oven, \
        baked while the street is still asleep and sold until it runs out.";

    fn setup(kind: LayerKind, text: &str) -> (Document, LayerId) {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let shape = doc.add_layer(
            kind,
            feed,
            Rect::new(240.0, 300.0, 600.0, 600.0),
            Props::default(),
        );
        let words = doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(0.0, 0.0, 500.0, 80.0),
            Props {
                text: text.into(),
                font_size: 40.0,
                ..Props::default()
            },
        );
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        Command::TextInShape { text: words, shape }
            .apply(&mut doc, target)
            .unwrap();
        (doc, words)
    }

    /// The box of the text and, for each line, its top and its two ends.
    fn lines(doc: &Document, words: LayerId, format: FormatId) -> (Rect, Vec<(f32, f32, f32)>) {
        let layer = doc.layer(words).unwrap();
        let p = &layer.placements[&format];
        let props = layer.props(format);
        let mut engine = TextEngine::bundled_only();
        let size = props.font_size * p.scale;
        let lines = engine
            .caret_lines(&props, size, p.rect.w)
            .iter()
            .map(|l| {
                let first = l.stops.first().unwrap().1;
                let last = l.stops.last().unwrap().1;
                (l.top, first, last)
            })
            .collect();
        (p.rect, lines)
    }

    #[test]
    fn lines_are_as_long_as_the_shape_is_wide() {
        let (doc, words) = setup(LayerKind::Ellipse, WORDS);
        for format in &doc.formats {
            let (rect, lines) = lines(&doc, words, format.id);
            assert!(lines.len() >= 4, "{}", lines.len());
            for &(top, from, to) in &lines {
                // Both ends are inside the ellipse at the height of the line.
                let (rx, ry) = (rect.w / 2.0, rect.h / 2.0);
                let y = (top + 20.0 - ry) / ry;
                let half = rx * (1.0 - y * y).max(0.0).sqrt();
                assert!(from >= rx - half - 4.0, "{from} {half}");
                assert!(to <= rx + half + 4.0, "{to} {half}");
            }
            let longest = lines.iter().map(|l| l.2 - l.1).fold(0.0, f32::max);
            assert!(longest > lines[0].2 - lines[0].1);
            // The block stands in the middle.
            let above = lines[0].0;
            let below = rect.h - lines[lines.len() - 1].0 - 48.0;
            assert!((above - below).abs() < 60.0, "{above} {below}");
        }
    }

    #[test]
    fn every_word_is_shown_and_the_rest_is_reported() {
        let (mut doc, words) = setup(LayerKind::Rect, WORDS);
        let feed = doc.formats[0].id;
        let mut engine = TextEngine::bundled_only();
        let props = doc.layer(words).unwrap().props(feed);
        assert!(!engine.overflows(&props, 40.0, 600.0));
        let shown = engine.caret_lines(&props, 40.0, 600.0);
        assert_eq!(shown.last().unwrap().end(), WORDS.len());
        assert_eq!(engine.height(&props, 40.0, 600.0), 600.0);

        let layer = doc.layer_mut(words).unwrap();
        layer.shared.text = WORDS.repeat(20);
        let props = layer.props(feed);
        assert!(engine.overflows(&props, 40.0, 600.0));
        let shown = engine.caret_lines(&props, 40.0, 600.0);
        assert!(shown.last().unwrap().end() < props.text.len());
        assert!(shown.last().unwrap().top + 40.0 <= 600.0);
    }

    #[test]
    fn exports_place_each_line_where_it_is_drawn() {
        let (doc, words) = setup(LayerKind::Ellipse, WORDS);
        let feed = doc.formats[0].id;
        let props = doc.layer(words).unwrap().props(feed);
        let mut engine = TextEngine::bundled_only();
        let pieces = engine.pieces(&props, 40.0, 600.0);
        let lines = engine.caret_lines(&props, 40.0, 600.0);
        assert_eq!(pieces.len(), lines.len());
        for (piece, line) in pieces.iter().zip(&lines) {
            assert!((piece.x - line.stops[0].1).abs() < 0.5);
            assert!(WORDS.contains(piece.text.trim()));
        }
        let shown: Vec<&str> = pieces.iter().map(|p| p.text.trim()).collect();
        assert_eq!(shown.join(" "), WORDS);
    }

    #[test]
    fn words_stay_whole_where_the_shape_is_narrow() {
        let (mut doc, words) = setup(LayerKind::Ellipse, &WORDS.repeat(8));
        let feed = doc.formats[0].id;
        let layer = doc.layer_mut(words).unwrap();
        layer.shared.align = crate::TextAlign::Center;
        let text = layer.shared.text.clone();
        let props = layer.props(feed);
        let mut engine = TextEngine::bundled_only();
        assert!(engine.overflows(&props, 40.0, 600.0));
        for line in engine.caret_lines(&props, 40.0, 600.0) {
            let before = &text[..line.start()];
            assert!(
                before.is_empty() || before.ends_with([' ', '.']),
                "{before:?}"
            );
        }
    }

    #[test]
    fn line_breaks_and_words_with_their_own_style_are_kept() {
        let (mut doc, words) = setup(LayerKind::Rect, "One\ntwo\n\nfour\n");
        let feed = doc.formats[0].id;
        let layer = doc.layer_mut(words).unwrap();
        layer.shared.runs = vec![crate::StyleRun {
            start: 4,
            end: 7,
            fill: Some([255, 0, 0, 255]),
            ..Default::default()
        }];
        let props = layer.props(feed);
        let mut engine = TextEngine::bundled_only();
        let lines = engine.caret_lines(&props, 40.0, 600.0);
        let starts: Vec<usize> = lines.iter().map(|l| l.start()).collect();
        assert_eq!(starts, [0, 4, 8, 9, 14]);
        let paths = engine.coloured_paths(&props, 40.0, 600.0);
        assert!(paths.iter().any(|p| p.0 == Some([255, 0, 0, 255])));
    }

    #[test]
    fn a_new_format_keeps_the_shape_and_the_lines() {
        let (mut doc, words) = setup(LayerKind::Ellipse, WORDS);
        let feed = doc.formats[0].id;
        let wide = doc.add_format("Wide", 1920, 1080);
        let (rect, before) = lines(&doc, words, feed);
        let (new, after) = lines(&doc, words, wide);
        assert!((new.w / new.h - rect.w / rect.h).abs() < 0.02, "{new:?}");
        assert_eq!(before.len(), after.len());
    }

    #[test]
    fn a_line_cannot_hold_text_and_release_gives_the_words_back() {
        let (mut doc, words) = setup(LayerKind::Ellipse, WORDS);
        let feed = doc.formats[0].id;
        assert_eq!(doc.layers.len(), 1);
        let saved = crate::io::to_json(&doc).unwrap();
        assert!(saved.contains("\"version\":5"), "{}", &saved[..80]);
        let opened = crate::io::from_json(&saved).unwrap();
        assert_eq!(
            opened.layer(words).unwrap().props(feed),
            doc.layer(words).unwrap().props(feed)
        );
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        Command::ReleaseTextInShape { id: words }
            .apply(&mut doc, target)
            .unwrap();
        assert!(!doc.layer(words).unwrap().props(feed).is_in_area());
    }
}
