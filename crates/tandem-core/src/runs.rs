//! Bold, italic, lines, colour, size or font on part of a text, such as one
//! word in a headline.
//! Positions count characters, so that they mean the same to every client.

use serde::{Deserialize, Serialize};

use crate::props::Rgba;

/// What some characters of a text have of their own. What is left out follows
/// the layer. Where two runs cover the same character, the later one wins.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct StyleRun {
    /// The first character, counted from 0.
    pub start: u32,
    /// The character after the last one.
    pub end: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Rgba>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// The size as a multiple of the layer's font size, so that it keeps its
    /// proportion in every format: 2 is twice as large.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
}

/// The style of one character, or of a stretch of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharStyle {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
    pub fill: Option<Rgba>,
    pub font: Option<String>,
    pub scale: Option<f32>,
}

/// The style of each of the `len` characters.
pub fn per_char(runs: &[StyleRun], len: usize) -> Vec<CharStyle> {
    let mut styles = vec![CharStyle::default(); len];
    for run in runs {
        let end = (run.end as usize).min(len);
        let start = (run.start as usize).min(end);
        for style in &mut styles[start..end] {
            style.bold = run.bold.or(style.bold);
            style.italic = run.italic.or(style.italic);
            style.underline = run.underline.or(style.underline);
            style.strikethrough = run.strikethrough.or(style.strikethrough);
            style.fill = run.fill.or(style.fill);
            style.font = run.font.clone().or_else(|| style.font.take());
            style.scale = run.scale.or(style.scale);
        }
    }
    styles
}

/// The fewest runs that give each character its style.
pub fn from_chars(styles: &[CharStyle]) -> Vec<StyleRun> {
    let mut runs = Vec::new();
    let mut start = 0;
    for same in styles.chunk_by(|a, b| a == b) {
        let end = start + same.len() as u32;
        if same[0] != CharStyle::default() {
            let CharStyle {
                bold,
                italic,
                underline,
                strikethrough,
                fill,
                font,
                scale,
            } = same[0].clone();
            runs.push(StyleRun {
                start,
                end,
                bold,
                italic,
                underline,
                strikethrough,
                fill,
                font,
                scale,
            });
        }
        start = end;
    }
    runs
}

/// The runs of `text` after `change` to the characters from `start` to `end`.
pub fn restyled(
    runs: &[StyleRun],
    text: &str,
    start: usize,
    end: usize,
    change: impl Fn(&mut CharStyle),
) -> Vec<StyleRun> {
    let mut styles = per_char(runs, text.chars().count());
    let end = end.min(styles.len());
    styles[start.min(end)..end].iter_mut().for_each(change);
    from_chars(&styles)
}

/// The runs of the `len` characters starting at `from`, counted from there.
pub fn slice(runs: &[StyleRun], from: usize, len: usize) -> Vec<StyleRun> {
    let styles = per_char(runs, from + len);
    from_chars(&styles[from..])
}

/// The runs after `old` becomes `new`, staying on the words they were on.
/// Typed text takes the style of what it replaces, or of the character before.
pub fn shifted(runs: &[StyleRun], old: &str, new: &str) -> Vec<StyleRun> {
    if runs.is_empty() {
        return Vec::new();
    }
    let old: Vec<char> = old.chars().collect();
    let new: Vec<char> = new.chars().collect();
    let shorter = old.len().min(new.len());
    let before = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let after = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(shorter - before)
        .take_while(|(a, b)| a == b)
        .count();
    let styles = per_char(runs, old.len());
    let replaced = before..old.len() - after;
    let typed = new.len() - after - before;
    let source = if replaced.is_empty() {
        before.saturating_sub(1)
    } else {
        before
    };
    let style = styles.get(source).cloned().unwrap_or_default();
    let mut out = styles[..before].to_vec();
    out.extend(std::iter::repeat_n(style, typed));
    out.extend_from_slice(&styles[replaced.end..]);
    from_chars(&out)
}

/// `text` cut where the style changes.
pub fn segments<'a>(runs: &[StyleRun], text: &'a str) -> Vec<(&'a str, CharStyle)> {
    let styles = per_char(runs, text.chars().count());
    let mut segments = Vec::new();
    let mut from = 0;
    let mut chars = text.char_indices().zip(&styles).peekable();
    while let Some(((_, _), style)) = chars.next() {
        let next = chars.peek();
        if next.is_none_or(|(_, s)| *s != style) {
            let to = next.map_or(text.len(), |((at, _), _)| *at);
            segments.push((&text[from..to], style.clone()));
            from = to;
        }
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
    use crate::props::{Props, Value};
    use crate::render::render_format;
    use crate::text::TextEngine;

    fn bold(start: u32, end: u32) -> StyleRun {
        StyleRun {
            start,
            end,
            bold: Some(true),
            ..StyleRun::default()
        }
    }

    #[test]
    fn styles_stay_on_their_words_as_the_text_changes() {
        // "Big sale today" with "sale" bold.
        let runs = [bold(4, 8)];
        let after = |new| shifted(&runs, "Big sale today", new);
        assert_eq!(after("Huge sale today"), [bold(5, 9)]);
        assert_eq!(after("Big sale now"), [bold(4, 8)]);
        // Typing at the end of the word carries its style on.
        assert_eq!(after("Big sales today"), [bold(4, 9)]);
        // Typing before it does not.
        assert_eq!(after("Big xsale today"), [bold(5, 9)]);
        assert_eq!(after("Big deal today"), [bold(4, 8)]);
        assert_eq!(after("Big today"), []);
        assert_eq!(after(""), []);
    }

    #[test]
    fn restyling_merges_and_splits_runs() {
        let text = "ação já";
        let runs = restyled(&[], text, 0, 4, |s| s.bold = Some(true));
        assert_eq!(runs, [bold(0, 4)]);
        let runs = restyled(&runs, text, 1, 3, |s| s.bold = None);
        assert_eq!(runs, [bold(0, 1), bold(3, 4)]);
        let parts: Vec<&str> = segments(&runs, text).iter().map(|s| s.0).collect();
        assert_eq!(parts, ["a", "çã", "o", " já"]);
    }

    const RED: Rgba = [255, 0, 0, 255];

    fn headline() -> (Document, LayerId, FormatId, FormatId) {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let props = Props {
            text: "Big sale".into(),
            fill: [0, 0, 0, 255],
            font_size: 120.0,
            ..Props::default()
        };
        let area = Rect::new(40.0, 40.0, 900.0, 200.0);
        let id = doc.add_layer(LayerKind::Text, feed, area, props);
        let red = StyleRun {
            start: 4,
            end: 8,
            fill: Some(RED),
            bold: Some(true),
            ..StyleRun::default()
        };
        doc.set_prop(id, feed, Scope::All, Value::Runs(vec![red]));
        (doc, id, feed, story)
    }

    fn runs_in(doc: &Document, id: LayerId, format: FormatId) -> Vec<StyleRun> {
        doc.layer(id).unwrap().props(format).runs
    }

    #[test]
    fn a_style_follows_its_word_in_every_format() {
        let (mut doc, id, feed, story) = headline();
        // Story words it differently, and keeps its style where it was.
        doc.set_prop(id, story, Scope::Format, Value::Text("Big sale!".into()));
        doc.set_prop(id, feed, Scope::All, Value::Text("Huge sale".into()));
        let at = |doc: &Document, f| {
            runs_in(doc, id, f)
                .iter()
                .map(|r| (r.start, r.end))
                .collect()
        };
        let shared: Vec<_> = at(&doc, feed);
        let own: Vec<_> = at(&doc, story);
        assert_eq!(shared, [(5, 9)]);
        assert_eq!(own, [(4, 9)]);
    }

    #[test]
    fn styling_the_whole_layer_takes_the_setting_out_of_its_words() {
        let (mut doc, id, feed, _) = headline();
        doc.set_prop(id, feed, Scope::All, Value::Fill([0, 0, 255, 255]));
        let runs = runs_in(&doc, id, feed);
        assert_eq!((runs[0].fill, runs[0].bold), (None, Some(true)));
        doc.set_prop(id, feed, Scope::All, Value::Bold(false));
        assert!(runs_in(&doc, id, feed).is_empty());
    }

    #[test]
    fn a_word_is_drawn_and_outlined_in_its_own_colour() {
        let (mut doc, id, feed, _) = headline();
        let mut text = TextEngine::bundled_only();
        let reds = |doc: &Document, text: &mut TextEngine| {
            let picture = render_format(doc, feed, text, 0.5).unwrap();
            picture
                .pixels()
                .iter()
                .filter(|p| p.red() == 255 && p.green() == 0 && p.blue() == 0)
                .count()
        };
        assert!(reds(&doc, &mut text) > 100);

        // A recoloured design takes the word with it.
        let green = [0, 255, 0, 255];
        let mut other = doc.clone();
        other.replace_color(RED, green, feed, Scope::All);
        assert_eq!(runs_in(&other, id, feed)[0].fill, Some(green));
        other.replace_color(green, RED, feed, Scope::Format);
        assert_eq!(runs_in(&other, id, feed)[0].fill, Some(RED));

        doc.create_outlines(id, &mut text).unwrap();
        assert_eq!(doc.layers.len(), 2);
        assert!(doc.layers.iter().all(|l| l.kind == LayerKind::Path));
        assert!(doc.layers.iter().all(|l| l.group.is_some()));
        assert!(reds(&doc, &mut text) > 100);
    }
}
