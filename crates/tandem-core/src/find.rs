//! Find and replace across the text of a design, as in `Edit > Find and
//! replace text`. Words keep the style they have.

use crate::model::{Document, FormatId, Layer, LayerId, LayerKind, Scope};
use crate::props::{Prop, Value};

/// What to look for, and how.
#[derive(Clone, Copy, Debug, Default)]
pub struct Search<'a> {
    pub what: &'a str,
    pub match_case: bool,
    /// Only where a letter or digit does not come just before or after.
    pub whole_words: bool,
}

/// One text to change: a layer's words as every format shares them, or as one
/// format has them.
struct Place {
    id: LayerId,
    format: FormatId,
    scope: Scope,
    text: String,
    /// Where the matches start and end, in bytes.
    matches: Vec<(usize, usize)>,
}

/// How many matches `replace` would change, and in how many layers.
pub fn count(doc: &Document, search: Search, format: FormatId, scope: Scope) -> (usize, usize) {
    let places = places(doc, search, format, scope);
    let matches = places.iter().map(|p| p.matches.len()).sum();
    let mut layers: Vec<_> = places.iter().map(|p| p.id).collect();
    layers.dedup();
    (matches, layers.len())
}

/// Puts `with` where `search` matches, in every format or only in `format`.
/// Returns how many matches were changed.
pub fn replace(
    doc: &mut Document,
    search: Search,
    with: &str,
    format: FormatId,
    scope: Scope,
) -> usize {
    let places = places(doc, search, format, scope);
    let mut changed = 0;
    for place in places {
        let mut text = place.text;
        // From the end, so that the earlier matches stay where they were; and
        // one at a time, so that the styles between them stay too.
        for &(start, end) in place.matches.iter().rev() {
            text.replace_range(start..end, with);
            let value = Value::Text(text.clone());
            doc.set_prop(place.id, place.format, place.scope, value);
            changed += 1;
        }
    }
    changed
}

fn places(doc: &Document, search: Search, format: FormatId, scope: Scope) -> Vec<Place> {
    let mut places = Vec::new();
    let texts = doc
        .layers
        .iter()
        // Chart labels come from the chart's own figures.
        .filter(|l| l.kind == LayerKind::Text && !l.locked && l.chart_part.is_none());
    for layer in texts {
        let mut add = |format, scope, text: String| {
            let matches = matches(&text, search);
            if !matches.is_empty() {
                places.push(Place {
                    id: layer.id,
                    format,
                    scope,
                    text,
                    matches,
                });
            }
        };
        match scope {
            Scope::Format => add(format, scope, layer.props(format).text),
            Scope::All => {
                if let Some(through) = sharing(layer) {
                    add(through, Scope::All, layer.shared.text.clone());
                }
                for (&own, placement) in &layer.placements {
                    if let Some(text) = &placement.overrides.text {
                        add(own, Scope::Format, text.clone());
                    }
                }
            }
        }
    }
    places
}

/// A format that shows the shared words, to change them through. Preferably
/// one with no styles of its own, which would otherwise become everyone's.
fn sharing(layer: &Layer) -> Option<FormatId> {
    let mut shows: Vec<_> = layer
        .placements
        .iter()
        .filter(|(_, p)| p.overrides.text.is_none())
        .collect();
    shows.sort_by_key(|(_, p)| p.overrides.has(Prop::Runs));
    shows.first().map(|&(&id, _)| id)
}

/// `text` with every `what` in it, in capitals or not, made into `with`.
pub fn swap(text: &str, what: &str, with: &str) -> String {
    let search = Search {
        what,
        match_case: false,
        whole_words: false,
    };
    let mut out = String::new();
    let mut from = 0;
    for (start, end) in matches(text, search) {
        out.push_str(&text[from..start]);
        out.push_str(with);
        from = end;
    }
    out + &text[from..]
}

fn matches(text: &str, search: Search) -> Vec<(usize, usize)> {
    let what: Vec<char> = search.what.chars().collect();
    if what.is_empty() {
        return Vec::new();
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let same =
        |a: char, b: char| a == b || !search.match_case && a.to_lowercase().eq(b.to_lowercase());
    let word = |at: usize| chars.get(at).is_some_and(|(_, c)| c.is_alphanumeric());
    let mut found = Vec::new();
    let mut at = 0;
    while at + what.len() <= chars.len() {
        let here = chars[at..]
            .iter()
            .zip(&what)
            .all(|(&(_, a), &b)| same(a, b));
        let end = at + what.len();
        let alone = !search.whole_words || !(at > 0 && word(at - 1) || word(end));
        if here && alone {
            let to = chars.get(end).map_or(text.len(), |&(byte, _)| byte);
            found.push((chars[at].0, to));
            at = end;
        } else {
            at += 1;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_every_match_whatever_its_capitals() {
        assert_eq!(swap("Cup cup rim", "CUP", "Mug"), "Mug Mug rim");
        assert_eq!(swap("Été à côté", "é", "e"), "ete à côte");
        assert_eq!(swap("Cup", "", "Mug"), "Cup");
    }
    use crate::geom::Rect;
    use crate::props::Props;
    use crate::runs::StyleRun;

    fn search(what: &str) -> Search<'_> {
        Search {
            what,
            ..Search::default()
        }
    }

    #[test]
    fn matches_ignore_case_and_can_ask_for_whole_words() {
        let found = |what, whole_words, match_case| {
            matches(
                "Sale: ÚLTIMA sale, wholesale",
                Search {
                    what,
                    whole_words,
                    match_case,
                },
            )
            .len()
        };
        assert_eq!(found("sale", false, false), 3);
        assert_eq!(found("sale", true, false), 2);
        assert_eq!(found("sale", false, true), 2);
        assert_eq!(found("última", false, false), 1);
        assert_eq!(found("", false, false), 0);
    }

    fn design() -> (Document, LayerId) {
        let mut doc = Document::new_social();
        let format = doc.formats[0].id;
        let props = Props {
            text: "Sale ends, sale now".into(),
            runs: vec![StyleRun {
                start: 5,
                end: 9,
                bold: Some(true),
                ..StyleRun::default()
            }],
            ..Props::default()
        };
        let rect = Rect::new(0.0, 0.0, 500.0, 100.0);
        let id = doc.add_layer(LayerKind::Text, format, rect, props);
        (doc, id)
    }

    #[test]
    fn every_format_changes_and_styles_stay_on_their_words() {
        let (mut doc, id) = design();
        let [feed, story] = [doc.formats[0].id, doc.formats[1].id];
        doc.set_prop(id, story, Scope::Format, Value::Text("Story sale".into()));
        assert_eq!(count(&doc, search("sale"), feed, Scope::All), (3, 1));
        assert_eq!(
            replace(&mut doc, search("sale"), "offer", feed, Scope::All),
            3
        );
        let layer = doc.layer(id).unwrap();
        assert_eq!(layer.props(feed).text, "offer ends, offer now");
        assert_eq!(layer.props(story).text, "Story offer");
        // "ends" was bold, one character further along now.
        assert_eq!(
            (layer.shared.runs[0].start, layer.shared.runs[0].end),
            (6, 10)
        );
    }

    #[test]
    fn one_format_can_be_changed_alone() {
        let (mut doc, id) = design();
        let [feed, story] = [doc.formats[0].id, doc.formats[1].id];
        replace(&mut doc, search("now"), "today", story, Scope::Format);
        let layer = doc.layer(id).unwrap();
        assert_eq!(layer.props(story).text, "Sale ends, sale today");
        assert_eq!(layer.props(feed).text, "Sale ends, sale now");
    }
}
