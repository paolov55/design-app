//! "Change case": rewrites the letters of a text, keeping the style of each.

use serde::{Deserialize, Serialize};
use tandem_i18n::tr;

use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
use crate::props::Value;
use crate::runs::{self, StyleRun};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LetterCase {
    Upper,
    Lower,
    /// A capital at the start of every word.
    Title,
    /// A capital at the start of every sentence and line.
    Sentence,
}

/// `text` with the characters in `range` (all of them if `None`) in `case`,
/// and its `runs` moved along. A letter such as "ß" can turn into two.
fn recased(
    text: &str,
    runs: &[StyleRun],
    case: LetterCase,
    range: Option<(usize, usize)>,
) -> (String, Vec<StyleRun>) {
    let chars: Vec<char> = text.chars().collect();
    let (from, to) = range.unwrap_or((0, chars.len()));
    let mut out = String::with_capacity(text.len());
    let mut lengths = Vec::with_capacity(chars.len());
    let mut starts_sentence = true;
    let mut stopped = false;
    for (i, &c) in chars.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| chars[i]);
        // "don't" is one word.
        let starts_word = before.is_none_or(|b| !b.is_alphanumeric() && b != '\'' && b != '’');
        let capital = match case {
            LetterCase::Upper => true,
            LetterCase::Lower => false,
            LetterCase::Title => starts_word,
            LetterCase::Sentence => starts_sentence,
        };
        let had = out.chars().count();
        if i < from || i >= to {
            out.push(c);
        } else if capital {
            out.extend(c.to_uppercase());
        } else if c == 'Σ'
            && before.is_some_and(char::is_alphabetic)
            && chars.get(i + 1).is_none_or(|n| !n.is_alphabetic())
        {
            out.push('ς');
        } else {
            out.extend(c.to_lowercase());
        }
        lengths.push(out.chars().count() - had);

        if c.is_alphanumeric() {
            starts_sentence = false;
            stopped = false;
        } else if matches!(c, '.' | '!' | '?' | '…') {
            stopped = true;
        } else if c == '\n' || stopped && c.is_whitespace() {
            starts_sentence = true;
        }
    }
    let styles = runs::per_char(runs, chars.len());
    let moved: Vec<_> = styles
        .into_iter()
        .zip(lengths)
        .flat_map(|(style, n)| std::iter::repeat_n(style, n))
        .collect();
    (out, runs::from_chars(&moved))
}

impl Document {
    /// Rewrites the text of a layer in `case`, in every format or only in
    /// `format`. `range` counts characters of the text that `format` shows;
    /// formats that word it otherwise are then left alone.
    pub fn change_case(
        &mut self,
        id: LayerId,
        case: LetterCase,
        range: Option<(usize, usize)>,
        format: FormatId,
        scope: Scope,
    ) -> Result<(), String> {
        let layer = self
            .layer(id)
            .ok_or_else(|| tr("The layer disappeared").to_string())?;
        if layer.kind != LayerKind::Text {
            return Err(tr("Only text has letters to change.").into());
        }
        // Chart labels come from the chart's own figures.
        if layer.locked || layer.chart_part.is_some() {
            return Ok(());
        }
        let shown = layer.props(format).text;
        let applies = |text: &str| range.is_none() || text == shown;
        if scope == Scope::Format {
            let props = layer.props(format);
            let (text, runs) = recased(&props.text, &props.runs, case, range);
            if text != props.text {
                let styled = !props.runs.is_empty();
                let Some(layer) = self.layer_mut(id) else {
                    return Ok(());
                };
                if let Some(p) = layer.placements.get_mut(&format) {
                    p.overrides.set(Value::Text(text));
                    if styled {
                        p.overrides.set(Value::Runs(runs));
                    }
                }
            }
            return Ok(());
        }
        let Some(layer) = self.layer_mut(id) else {
            return Ok(());
        };
        let (shared_text, shared_runs) = (layer.shared.text.clone(), layer.shared.runs.clone());
        for p in layer.placements.values_mut() {
            let own_text = p.overrides.text.clone();
            let own_runs = p.overrides.runs.clone();
            if own_text.is_none() && own_runs.is_none() {
                continue;
            }
            let text = own_text.as_deref().unwrap_or(&shared_text);
            if !applies(text) {
                continue;
            }
            let styles = own_runs.as_deref().unwrap_or(&shared_runs);
            let (new, moved) = recased(text, styles, case, range);
            if own_text.is_some() {
                p.overrides.set(Value::Text(new));
            }
            if own_runs.is_some() || !styles.is_empty() {
                p.overrides.set(Value::Runs(moved));
            }
        }
        if applies(&shared_text) {
            let (text, runs) = recased(&shared_text, &shared_runs, case, range);
            layer.shared.text = text;
            layer.shared.runs = runs;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Props, Rect, Target};

    fn cased(text: &str, case: LetterCase) -> String {
        recased(text, &[], case, None).0
    }

    #[test]
    fn each_case_reads_as_it_should() {
        let text = "bIG sale: don't miss it. NOW on!\nrua são joão";
        assert_eq!(
            cased(text, LetterCase::Upper),
            "BIG SALE: DON'T MISS IT. NOW ON!\nRUA SÃO JOÃO"
        );
        assert_eq!(
            cased(text, LetterCase::Title),
            "Big Sale: Don't Miss It. Now On!\nRua São João"
        );
        assert_eq!(
            cased(text, LetterCase::Sentence),
            "Big sale: don't miss it. Now on!\nRua são joão"
        );
        assert_eq!(cased("ΟΔΟΣ 2.5 Kg", LetterCase::Lower), "οδος 2.5 kg");
    }

    #[test]
    fn styles_stay_on_their_words_in_every_format() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let red = StyleRun {
            start: 6,
            end: 10,
            fill: Some([255, 0, 0, 255]),
            ..StyleRun::default()
        };
        let id = doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(0.0, 0.0, 900.0, 100.0),
            Props {
                text: "große sale".into(),
                runs: vec![red],
                ..Props::default()
            },
        );
        doc.set_prop(id, story, Scope::Format, Value::Text("today only".into()));
        let own = StyleRun {
            start: 6,
            end: 10,
            bold: Some(true),
            ..StyleRun::default()
        };
        doc.set_prop(id, story, Scope::Format, Value::Runs(vec![own]));
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        let upper = Command::ChangeCase {
            id,
            case: LetterCase::Upper,
            range: None,
        };
        upper.apply(&mut doc, target).unwrap();
        let layer = doc.layer(id).unwrap();
        let shown = layer.props(feed);
        assert_eq!(shown.text, "GROSSE SALE");
        assert_eq!((shown.runs[0].start, shown.runs[0].end), (7, 11));
        assert_eq!(layer.props(story).text, "TODAY ONLY");
        assert_eq!(layer.props(story).runs[0].start, 6);

        // Some characters only: the format with other words is left alone.
        let one = Command::ChangeCase {
            id,
            case: LetterCase::Lower,
            range: Some([0, 6]),
        };
        one.apply(&mut doc, target).unwrap();
        let layer = doc.layer(id).unwrap();
        assert_eq!(layer.props(feed).text, "grosse SALE");
        assert_eq!(layer.props(story).text, "TODAY ONLY");
    }
}
