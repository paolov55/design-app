//! Many versions of one design from a spreadsheet: each row of a CSV or Excel
//! file fills the design once, in every format.
//!
//! A column fills every `{{column}}` written in a text, and every layer named
//! like the column: a text takes the words, a picture layer takes the file the
//! cell names, and a shape takes a colour such as `#1A7F4B`.

use std::collections::BTreeSet;
use std::sync::Arc;
use tandem_i18n::tr;

use crate::asset::Asset;
use crate::model::{Document, FormatId, Layer, LayerId, LayerKind, Scope};
use crate::props::{Prop, Rgba, Value};
use crate::runs;
use crate::text::TextEngine;
use crate::xlsx;

/// More rows than this is more files than anyone wants at once.
pub const MAX_ROWS: usize = 1000;
const MAX_COLUMNS: usize = 100;
/// A shrunk text stops at this part of its size, so that it can still be read.
const SMALLEST: f32 = 0.6;

/// The cells of a spreadsheet. The first line names the columns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub columns: Vec<String>,
    /// Each as long as `columns`.
    pub rows: Vec<Vec<String>>,
}

/// Windows-1252, which Excel writes in many countries unless asked for UTF-8.
fn windows_1252(byte: u8) -> char {
    const HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    match byte {
        0x80..=0x9f => (HIGH.chars().nth(usize::from(byte - 0x80))).unwrap_or('?'),
        _ => char::from(byte),
    }
}

fn decode(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.chunks_exact(2).map(|p| unit([p[0], p[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => text.to_string(),
            Err(_) => bytes.iter().map(|&b| windows_1252(b)).collect(),
        },
    }
}

/// What separates the cells: whichever of these the first line has most of.
/// Spreadsheets set to a comma as the decimal sign use a semicolon.
fn separator(text: &str) -> char {
    let mut counts = [(',', 0), (';', 0), ('\t', 0)];
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\n' if !quoted => break,
            _ if !quoted => {
                for (mark, count) in &mut counts {
                    *count += usize::from(c == *mark);
                }
            }
            _ => {}
        }
    }
    let mut best = counts[0];
    for next in &counts[1..] {
        if next.1 > best.1 {
            best = *next;
        }
    }
    best.0
}

/// The lines of the file as cells. A cell in quotes may hold the separator,
/// line breaks and, doubled, quotes.
fn records(text: &str, separator: char) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                '"' => quoted = false,
                '\r' if chars.peek() == Some(&'\n') => {}
                _ => cell.push(c),
            }
        } else if c == '"' && cell.is_empty() {
            quoted = true;
        } else if c == separator {
            record.push(std::mem::take(&mut cell));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            record.push(std::mem::take(&mut cell));
            records.push(std::mem::take(&mut record));
        } else {
            cell.push(c);
        }
    }
    if !cell.is_empty() || !record.is_empty() {
        record.push(cell);
        records.push(record);
    }
    records
}

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

impl Table {
    /// Reads an `.xlsx` workbook, or else text with separated cells.
    pub fn parse(bytes: &[u8]) -> Result<Table, String> {
        let records = match bytes {
            [b'P', b'K', 3, 4, ..] => xlsx::records(bytes, tandem_i18n::current(), MAX_ROWS + 1)?,
            // The old `.xls`, and any workbook locked with a password.
            [0xd0, 0xcf, 0x11, 0xe0, ..] => {
                return Err(
                    tr("Save this spreadsheet as .xlsx or CSV, without a password.").into(),
                );
            }
            _ => {
                let text = decode(bytes);
                records(&text, separator(&text))
            }
        };
        let mut records = records.into_iter();
        let columns: Vec<String> = (records.next().unwrap_or_default().iter())
            .map(|c| c.trim().to_string())
            .collect();
        if columns.iter().all(String::is_empty) {
            return Err(tr("The first line should name the columns.").into());
        }
        if columns.len() > MAX_COLUMNS {
            return Err(tr("Use at most 100 columns.").into());
        }
        let rows: Vec<Vec<String>> = records
            .filter(|r| r.iter().any(|c| !c.trim().is_empty()))
            .map(|mut r| {
                r.resize(columns.len(), String::new());
                r
            })
            .collect();
        if rows.is_empty() {
            return Err(tr("There are no rows under the column names.").into());
        }
        if rows.len() > MAX_ROWS {
            return Err(tr("Use at most 1000 rows at once.").into());
        }
        Ok(Table { columns, rows })
    }

    fn column(&self, name: &str) -> Option<usize> {
        let name = key(name);
        if name.is_empty() {
            return None;
        }
        self.columns.iter().position(|c| key(c) == name)
    }
}

/// What a layer says, in every format: the words of a text or of a QR code.
fn written(layer: &Layer) -> impl Iterator<Item = &str> {
    let code = !layer.shared.qr.is_empty();
    let said = layer.kind == LayerKind::Text || code;
    let own = layer.placements.values().filter_map(move |p| {
        let text = match code {
            true => &p.overrides.qr,
            false => &p.overrides.text,
        };
        text.as_deref()
    });
    let shared = match code {
        true => &layer.shared.qr,
        false => &layer.shared.text,
    };
    own.chain([shared.as_str()]).filter(move |_| said)
}

/// The names written as `{{name}}` in a text.
fn placeholders(text: &str) -> impl Iterator<Item = &str> {
    text.split("{{")
        .skip(1)
        .filter_map(|rest| rest.split_once("}}").map(|(name, _)| name))
}

/// What a table would fill in a design.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// Columns that fill something.
    pub used: Vec<String>,
    /// Columns that fill nothing.
    pub unused: Vec<String>,
    /// Names written as `{{name}}` that no column has.
    pub missing: Vec<String>,
}

pub fn plan(doc: &Document, table: &Table) -> Plan {
    let mut used = BTreeSet::new();
    let mut missing = BTreeSet::new();
    for layer in &doc.layers {
        used.extend(table.column(&layer.name));
        for name in written(layer).flat_map(placeholders) {
            match table.column(name) {
                Some(at) => {
                    used.insert(at);
                }
                None => {
                    missing.insert(name.trim().to_string());
                }
            }
        }
    }
    let mut plan = Plan {
        missing: missing.into_iter().collect(),
        ..Plan::default()
    };
    for (at, column) in table.columns.iter().enumerate() {
        match used.contains(&at) {
            true => plan.used.push(column.clone()),
            false if column.is_empty() => {}
            false => plan.unused.push(column.clone()),
        }
    }
    plan
}

/// `#RGB` or `#RRGGBB`.
fn colour(cell: &str) -> Option<Rgba> {
    let digits = cell.trim().strip_prefix('#')?;
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        3 => Some([8, 4, 0].map(|at| (value >> at & 0xf) as u8 * 17)),
        6 => Some([16, 8, 0].map(|at| (value >> at) as u8)),
        _ => None,
    }
    .map(|[r, g, b]| [r, g, b, 255])
}

/// The first `{{name}}` at or after byte `from` that the row has a cell for, as
/// its byte range and the cell.
fn next_placeholder<'a>(
    text: &str,
    from: usize,
    table: &Table,
    row: &'a [String],
) -> Option<(std::ops::Range<usize>, &'a str)> {
    let mut at = from;
    while let Some(open) = text[at..].find("{{").map(|i| at + i) {
        let close = open + 2 + text[open + 2..].find("}}")?;
        if let Some(column) = table.column(&text[open + 2..close]) {
            return Some((open..close + 2, row[column].as_str()));
        }
        at = open + 2;
    }
    None
}

impl Document {
    /// Gives a layer a new value in every format, including those that have
    /// their own, which get what `change` makes of theirs.
    fn fill_value(
        &mut self,
        id: LayerId,
        prop: Prop,
        change: impl Fn(&mut Document, FormatId, Scope),
    ) {
        let Some(layer) = self.layer(id) else {
            return;
        };
        let has_own = |f: &FormatId| {
            let placement = layer.placements.get(f);
            placement.is_some_and(|p| match prop {
                Prop::Text => p.overrides.text.is_some(),
                Prop::Qr => p.overrides.qr.is_some(),
                Prop::Asset => p.overrides.asset.is_some(),
                Prop::Fill => p.overrides.fill.is_some(),
                _ => false,
            })
        };
        let (own, shared): (Vec<FormatId>, Vec<FormatId>) =
            self.formats.iter().map(|f| f.id).partition(has_own);
        if let Some(&format) = shared.first() {
            change(self, format, Scope::All);
        }
        for format in own {
            change(self, format, Scope::Format);
        }
    }

    /// Replaces the placeholders of a text, one at a time, so that the styles
    /// of words stay on their words.
    fn fill_placeholders(&mut self, id: LayerId, table: &Table, row: &[String]) {
        self.fill_value(id, Prop::Text, |doc, format, scope| {
            let mut from = 0;
            loop {
                let Some(layer) = doc.layer(id) else {
                    return;
                };
                let text = layer.props(format).text;
                let Some((range, cell)) = next_placeholder(&text, from, table, row) else {
                    return;
                };
                from = range.start + cell.len();
                let mut new = text.clone();
                new.replace_range(range, cell);
                doc.set_prop(id, format, scope, Value::Text(new));
            }
        });
    }
}

impl Document {
    /// Writes the row into a QR code: its `{{names}}`, or else all of it from
    /// the cell of the column the layer is named like.
    fn fill_code(
        &mut self,
        id: LayerId,
        table: &Table,
        row: &[String],
        cell: Option<&str>,
    ) -> Result<(), String> {
        let named = self.layer(id).is_some_and(|l| {
            written(l)
                .flat_map(placeholders)
                .any(|n| table.column(n).is_some())
        });
        let mut failed = Ok(());
        let failure = std::cell::RefCell::new(&mut failed);
        self.fill_value(id, Prop::Qr, |doc, format, scope| {
            let Some(layer) = doc.layer(id) else {
                return;
            };
            let mut words = layer.props(format).qr;
            if named {
                let mut from = 0;
                while let Some((range, cell)) = next_placeholder(&words, from, table, row) {
                    from = range.start + cell.len();
                    words.replace_range(range, cell);
                }
            } else if let Some(cell) = cell.map(str::trim).filter(|c| !c.is_empty()) {
                words = cell.to_string();
            } else {
                return;
            }
            if let Err(why) = doc.set_qr(id, format, scope, &words) {
                **failure.borrow_mut() = Err(why);
            }
        });
        failed
    }
}

/// Something in a row that could not be done as asked. The app words these in
/// the person's language.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// A picture could not be read.
    Picture { layer: String, why: String },
    /// A cell for a shape is not a colour.
    Colour { layer: String, cell: String },
    /// A row's words do not make a QR code.
    Code { layer: String },
    /// A text is still longer than it was in the design, in these formats.
    Crowded { layer: String, formats: String },
}

/// The design with one row in it. `pictures` reads the file a cell names.
pub fn fill(
    doc: &Document,
    table: &Table,
    row: &[String],
    pictures: &mut dyn FnMut(&str) -> Result<Arc<Asset>, String>,
) -> (Document, Vec<Problem>) {
    let mut filled = doc.clone();
    let mut problems = Vec::new();
    let stacks = crate::autolayout::watch(doc);
    for layer in &doc.layers {
        let id = layer.id;
        let column = table.column(&layer.name);
        let cell = column.map(|at| row[at].as_str());
        if !layer.shared.qr.is_empty() {
            if filled.fill_code(id, table, row, cell).is_err() {
                problems.push(Problem::Code {
                    layer: layer.name.clone(),
                });
            }
            continue;
        }
        if layer.kind == LayerKind::Text {
            let own = layer.placements.values();
            let written = own
                .filter_map(|p| p.overrides.text.as_deref())
                .chain([layer.shared.text.as_str()])
                .flat_map(placeholders)
                .any(|name| table.column(name).is_some());
            if written {
                filled.fill_placeholders(id, table, row);
            } else if let Some(cell) = cell.filter(|c| !c.trim().is_empty()) {
                filled.fill_value(id, Prop::Text, |doc, format, scope| {
                    doc.set_prop(id, format, scope, Value::Text(cell.to_string()));
                });
            }
            continue;
        }
        let Some(cell) = cell.map(str::trim).filter(|c| !c.is_empty()) else {
            continue;
        };
        match layer.kind {
            LayerKind::Image => match pictures(cell) {
                Ok(picture) => {
                    let asset = filled.add_asset(Asset::clone(&picture));
                    filled.fill_value(id, Prop::Asset, |doc, format, scope| {
                        doc.reset_framing(id, format, scope);
                        doc.set_prop(id, format, scope, Value::Asset(Some(asset)));
                    });
                }
                Err(why) => problems.push(Problem::Picture {
                    layer: layer.name.clone(),
                    why,
                }),
            },
            LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path => match colour(cell) {
                Some(colour) => filled.fill_value(id, Prop::Fill, |doc, format, scope| {
                    doc.set_prop(id, format, scope, Value::Fill(colour));
                }),
                None => problems.push(Problem::Colour {
                    layer: layer.name.clone(),
                    cell: cell.to_string(),
                }),
            },
            LayerKind::Text | LayerKind::Adjustment => {}
        }
    }
    crate::autolayout::refresh(&mut filled, &stacks);
    crate::textwrap::refresh(&mut filled);
    (filled, problems)
}

/// Makes texts that grew past the room they had in `before` smaller, format by
/// format, and says which still take more room.
pub fn shrink(before: &Document, filled: &mut Document, engine: &mut TextEngine) -> Vec<Problem> {
    let mut problems = Vec::new();
    let formats: Vec<(FormatId, String)> = (filled.formats.iter())
        .map(|f| (f.id, f.name.clone()))
        .collect();
    for old in &before.layers {
        // An auto layout makes room instead.
        let stacked = (before.group_path(old.id).iter())
            .any(|&g| before.group(g).is_some_and(|g| g.auto.is_some()));
        if old.kind != LayerKind::Text || stacked {
            continue;
        }
        let mut crowded = Vec::new();
        for (format, name) in &formats {
            let (Some(new), Some(placement)) = (filled.layer(old.id), old.placements.get(format))
            else {
                continue;
            };
            let (was, mut props) = (old.props(*format), new.props(*format));
            if was.text == props.text || props.is_on_path() || !props.visible {
                continue;
            }
            let (scale, width) = (placement.scale, placement.rect.w);
            let room = engine.height(&was, was.font_size * scale, width) + 1.0;
            let full = props.font_size;
            let mut fits = |props: &crate::props::Props| {
                let size = props.font_size * scale;
                let broken = props.text.split_whitespace().any(|word| {
                    let from = word.as_ptr() as usize - props.text.as_ptr() as usize;
                    let from = props.text[..from].chars().count();
                    let mut alone = props.clone();
                    alone.text = word.to_string();
                    alone.runs = runs::slice(&props.runs, from, word.chars().count());
                    let wide: f32 = engine.glyphs(&alone, size).iter().map(|g| g.0).sum();
                    wide > width + 1.0
                });
                !broken && engine.height(props, size, width) <= room
            };
            let mut part = 1.0_f32;
            while !fits(&props) && part > SMALLEST {
                part = (part - 0.05).max(SMALLEST);
                props.font_size = full * part;
            }
            if !fits(&props) {
                crowded.push(name.as_str());
            }
            if props.font_size != full {
                let size = Value::FontSize(props.font_size);
                filled.set_prop(old.id, *format, Scope::Format, size);
            }
        }
        if !crowded.is_empty() {
            problems.push(Problem::Crowded {
                layer: old.name.clone(),
                formats: crowded.join(", "),
            });
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::props::Props;
    use crate::runs::StyleRun;

    fn no_pictures(_: &str) -> Result<Arc<Asset>, String> {
        Err("no pictures here".into())
    }

    #[test]
    fn reads_what_spreadsheets_write() {
        let table = Table::parse(b"\xef\xbb\xbfname,price,note\r\nAna,\"1,50\",\"two\r\nlines \"\"here\"\"\"\r\n\r\nBo,2\r\n").unwrap();
        assert_eq!(table.columns, ["name", "price", "note"]);
        assert_eq!(table.rows[0], ["Ana", "1,50", "two\nlines \"here\""]);
        assert_eq!(table.rows[1], ["Bo", "2", ""]);

        // Excel in Portuguese: semicolons and Windows-1252.
        let table = Table::parse(b"nome;pre\xe7o\nJo\xe3o;R$ 9,90 \x96 hoje\n").unwrap();
        assert_eq!(table.columns, ["nome", "preço"]);
        assert_eq!(table.rows[0], ["João", "R$ 9,90 – hoje"]);

        assert!(Table::parse(b"").is_err());
        assert!(Table::parse(b"a,b\n\n").is_err());
    }

    /// A headline with a placeholder in bold, worded differently in one format.
    fn design() -> (Document, LayerId, LayerId, FormatId, FormatId) {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let text = doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(80.0, 80.0, 900.0, 200.0),
            Props {
                text: "Hi {{ Name }}, {{price}} {{other}}".into(),
                runs: vec![StyleRun {
                    start: 3,
                    end: 13,
                    bold: Some(true),
                    ..StyleRun::default()
                }],
                ..Props::default()
            },
        );
        doc.set_prop(text, story, Scope::Format, Value::Text("{{name}}!".into()));
        let badge = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(80.0, 600.0, 200.0, 200.0),
            Props::default(),
        );
        doc.layer_mut(badge).unwrap().name = "Badge".into();
        (doc, text, badge, feed, story)
    }

    #[test]
    fn a_row_fills_placeholders_and_named_layers_in_every_format() {
        let (doc, text, badge, feed, story) = design();
        let table = Table::parse(b"name,price,badge,extra\nAnabel,{{name}},#1a7,x\n").unwrap();
        assert_eq!(
            plan(&doc, &table),
            Plan {
                used: vec!["name".into(), "price".into(), "badge".into()],
                unused: vec!["extra".into()],
                missing: vec!["other".into()],
            }
        );
        let (filled, problems) = fill(&doc, &table, &table.rows[0], &mut no_pictures);
        assert_eq!(problems, []);
        let props = |f| filled.layer(text).unwrap().props(f);
        // A cell that looks like a placeholder stays as it is written.
        assert_eq!(props(feed).text, "Hi Anabel, {{name}} {{other}}");
        assert_eq!(props(story).text, "Anabel!");
        // The bold stays on the name.
        assert_eq!((props(feed).runs[0].start, props(feed).runs[0].end), (3, 9));
        for format in [feed, story] {
            let fill = filled.layer(badge).unwrap().props(format).fill;
            assert_eq!(fill, [0x11, 0xaa, 0x77, 255]);
        }
        // The design itself is not touched.
        assert!(doc.layer(text).unwrap().props(feed).text.contains("{{"));
    }

    #[test]
    fn a_long_text_is_made_smaller_until_it_fits_or_is_reported() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let id = doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(80.0, 80.0, 900.0, 100.0),
            Props {
                text: "Winter sale".into(),
                font_size: 80.0,
                ..Props::default()
            },
        );
        doc.layer_mut(id).unwrap().name = "headline".into();
        let mut engine = TextEngine::bundled_only();
        let mut run = |words: &str| {
            let table = Table::parse(format!("headline\n{words}\n").as_bytes()).unwrap();
            let (mut filled, _) = fill(&doc, &table, &table.rows[0], &mut no_pictures);
            let problems = shrink(&doc, &mut filled, &mut engine);
            let props = filled.layer(id).unwrap().props(feed);
            (props.font_size, problems)
        };
        assert_eq!(run("Spring sale"), (80.0, Vec::new()));
        let (size, problems) = run("Our big end of winter sale");
        assert!(size < 80.0 && size > 80.0 * SMALLEST, "{size}");
        assert_eq!(problems, []);
        let (size, problems) = run(&"a very long headline ".repeat(10));
        assert_eq!(size, 80.0 * SMALLEST);
        assert!(
            matches!(&problems[0], Problem::Crowded { layer, .. } if layer == "headline"),
            "{problems:?}"
        );
    }

    #[test]
    fn an_empty_cell_keeps_the_text_of_the_layer_named_like_its_column() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let id = doc.add_layer(
            LayerKind::Text,
            feed,
            Rect::new(80.0, 80.0, 900.0, 200.0),
            Props {
                text: "Open daily".into(),
                ..Props::default()
            },
        );
        doc.layer_mut(id).unwrap().name = "Text 1".into();
        let table = Table::parse(b"Text 1;other\n\"\";a\n  ;b\nSundays;c\n").unwrap();
        let text = |row: usize| {
            let (filled, _) = fill(&doc, &table, &table.rows[row], &mut no_pictures);
            filled.layer(id).unwrap().props(feed).text.clone()
        };
        assert_eq!(text(0), "Open daily");
        assert_eq!(text(1), "Open daily");
        assert_eq!(text(2), "Sundays");
    }

    #[test]
    fn a_row_fills_the_link_of_a_qr_code() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let rect = Rect::new(100.0, 100.0, 300.0, 300.0);
        let made = doc.add_qr("shop.example/{{code}}", rect, feed, Scope::All);
        let code = made.unwrap()[1];
        let own = "shop.example/story/{{code}}";
        doc.set_qr(code, story, Scope::Format, own).unwrap();
        let table = Table::parse(b"code\nabc\n").unwrap();
        assert_eq!(plan(&doc, &table).used, ["code"]);
        let (filled, problems) = fill(&doc, &table, &table.rows[0], &mut no_pictures);
        assert_eq!(problems, []);
        let layer = filled.layer(code).unwrap();
        assert_eq!(layer.props(feed).qr, "shop.example/abc");
        assert_eq!(layer.props(story).qr, "shop.example/story/abc");
        for format in [feed, story] {
            let props = layer.props(format);
            assert_eq!(props.outline, Some(crate::qr::outline(&props.qr).unwrap()));
        }
    }
}
