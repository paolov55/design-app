//! Tables: rows and columns made of ordinary shapes and texts in one group.
//! Each format lays the table out in its own room: columns take the width their
//! words need, cells wrap, the text is as large as fits, and where the columns
//! would be squeezed the table turns on its side.
//!
//! The words live in the text layers, so what is typed on the canvas, filled by
//! data merge or swapped by find and replace is what an edit starts from. The
//! group only keeps the settings and where the table stands in each format.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use tandem_i18n::{tr, trf};

use crate::adapt::unit;
use crate::geom::Rect;
use crate::groups::GroupId;
use crate::model::{Document, FormatId, Layer, LayerId, LayerKind, Scope};
use crate::props::{Prop, Props, Rgba, TextAlign, Value};
use crate::text::TextEngine;

/// The most rows and columns one table may have.
pub const MAX_ROWS: usize = 30;
pub const MAX_COLUMNS: usize = 8;
/// The most letters one cell may hold.
const MAX_CELL: usize = 300;
/// The header and lines of a table in a design with no saved colours.
const BLUE: Rgba = [47, 111, 237, 255];
/// How much larger the text must get for a table to turn on its side by itself.
const WORTH_TURNING: f32 = 1.3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum TableStyle {
    /// A line under each row.
    #[default]
    Lines,
    /// Every other row tinted.
    Striped,
    /// Lines around every cell.
    Grid,
    /// Words only, with a line under the header.
    Plain,
}

/// Which way round a table is laid out in a format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum TableFit {
    /// On its side in the formats where that makes the text much larger.
    #[default]
    Auto,
    /// Always with the rows across.
    AsTyped,
    /// Always on its side: each row becomes a column.
    Turned,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Table {
    /// The words, row by row. Shorter rows are filled with empty cells.
    pub rows: Vec<Vec<String>>,
    /// Whether the first row names the columns.
    #[serde(default = "yes")]
    pub header: bool,
    #[serde(default)]
    pub style: TableStyle,
    #[serde(default)]
    pub fit: TableFit,
    /// Of the header and tints. The design's first saved colour if not given.
    #[serde(default)]
    pub color: Option<Rgba>,
    /// Black or white by the background if not given.
    #[serde(default)]
    pub text_color: Option<Rgba>,
}

fn yes() -> bool {
    true
}

impl Table {
    fn check(&self) -> Result<(), String> {
        let columns = self.columns();
        if self.rows.is_empty() || columns == 0 {
            return Err(tr("A table needs at least one row and one column.").into());
        }
        if self.rows.len() > MAX_ROWS || columns > MAX_COLUMNS {
            return Err(trf!(
                "A table can have at most {rows} rows and {columns} columns.",
                rows = MAX_ROWS,
                columns = MAX_COLUMNS
            ));
        }
        let cells = self.rows.iter().flatten();
        if cells.clone().any(|c| c.chars().count() > MAX_CELL) {
            return Err(trf!(
                "A cell can have at most {count} letters.",
                count = MAX_CELL
            ));
        }
        if cells.clone().all(|c| c.trim().is_empty()) {
            return Err(tr("The table has no words.").into());
        }
        Ok(())
    }

    pub fn columns(&self) -> usize {
        self.rows.iter().map(Vec::len).max().unwrap_or(0)
    }

    /// Writes `cells` over the table from `(row, column)` on, adding the rows
    /// and columns they need, up to the most a table may have.
    pub fn fill(&mut self, (row, column): (usize, usize), cells: &[Vec<String>]) {
        let wide = cells.iter().map(Vec::len).max().unwrap_or(0);
        let columns = self.columns().max((column + wide).min(MAX_COLUMNS));
        let rows = self.rows.len().max((row + cells.len()).min(MAX_ROWS));
        self.rows.resize(rows, Vec::new());
        for r in &mut self.rows {
            r.resize(columns, String::new());
        }
        for (into, from) in self.rows.iter_mut().skip(row).zip(cells) {
            for (into, from) in into.iter_mut().skip(column).zip(from) {
                into.clone_from(from);
            }
        }
    }

    fn cell(&self, row: usize, column: usize) -> &str {
        let cell = self.rows.get(row).and_then(|r| r.get(column));
        cell.map_or("", String::as_str)
    }

    fn is_header(&self, row: usize) -> bool {
        self.header && row == 0
    }

    /// Whether everything under the header of a column is a number.
    fn is_numbers(&self, column: usize) -> bool {
        let body = usize::from(self.header)..self.rows.len();
        let mut cells = body.map(|r| self.cell(r, column).trim()).peekable();
        cells.peek().is_some() && cells.all(is_number)
    }

    /// The rows as typed: one on a line, its cells parted by `|`.
    pub fn lines(&self) -> String {
        let bar = !self.rows.iter().flatten().any(|c| c.contains('|'));
        let between = if bar { " | " } else { "\t" };
        let rows = self.rows.iter().map(|row| {
            let cells: Vec<String> = (0..self.columns())
                .map(|c| row.get(c).map_or("", String::as_str).replace('\n', "\\n"))
                .collect();
            cells.join(between)
        });
        rows.collect::<Vec<_>>().join("\n")
    }
}

/// "12", "R$ 1.500,00", "-3%" or "$ 30".
fn is_number(cell: &str) -> bool {
    let cell = ["R$", "US$", "$", "€", "£"]
        .iter()
        .fold(cell, |c, sign| c.trim_start_matches(sign).trim());
    let cell = cell.trim_end_matches('%').trim();
    cell.chars().any(|c| c.is_ascii_digit())
        && cell
            .chars()
            .all(|c| c.is_ascii_digit() || " .,+-".contains(c))
}

/// Cells as a spreadsheet copies them: a row on each line, tabs between cells,
/// and quotes round a cell that has a line break.
pub fn pasted(input: &str) -> Vec<Vec<String>> {
    let text = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut chars = text.strip_suffix('\n').unwrap_or(&text).chars().peekable();
    let (mut rows, mut row) = (Vec::new(), Vec::new());
    loop {
        let mut cell = String::new();
        // A quote that does not close at the end of the cell is just a letter.
        if chars.peek() == Some(&'"') {
            let mut ahead = chars.clone();
            ahead.next();
            let mut quoted = String::new();
            while let Some(c) = ahead.next() {
                if c != '"' {
                    quoted.push(c);
                } else if ahead.next_if_eq(&'"').is_some() {
                    quoted.push('"');
                } else {
                    if matches!(ahead.peek(), None | Some('\t' | '\n')) {
                        cell = std::mem::take(&mut quoted);
                        chars = ahead;
                    }
                    break;
                }
            }
        }
        while let Some(c) = chars.next_if(|&c| c != '\t' && c != '\n') {
            cell.push(c);
        }
        row.push(cell.trim().to_string());
        match chars.next() {
            Some('\t') => {}
            Some(_) => rows.push(std::mem::take(&mut row)),
            None => break,
        }
    }
    rows.push(row);
    rows
}

/// Reads rows typed one on a line, or pasted from a spreadsheet. Cells are
/// parted by tabs, `|` or `;`, or by commas where every line has as many.
pub fn parse(input: &str) -> Vec<Vec<String>> {
    if input.contains('\t') {
        let mut rows = pasted(input);
        rows.retain(|row| row.iter().any(|cell| !cell.is_empty()));
        return rows;
    }
    let lines: Vec<&str> = input.lines().filter(|l| !l.trim().is_empty()).collect();
    let commas = |l: &str| l.matches(',').count();
    let between = ['|', ';']
        .into_iter()
        .find(|&d| lines.iter().any(|l| l.contains(d)))
        .or_else(|| {
            let first = lines.first().map_or(0, |l| commas(l));
            (first > 0 && lines.iter().all(|l| commas(l) == first)).then_some(',')
        });
    lines
        .iter()
        .map(|line| {
            let cells: Vec<&str> = match between {
                Some(d) => line.split(d).collect(),
                None => vec![line],
            };
            let cells = cells.iter().map(|c| c.trim().replace("\\n", "\n"));
            cells.collect()
        })
        .collect()
}

/// Where a table stands in one format.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableBox {
    /// The room it was given.
    pub area: Rect,
    /// What it took of it when last laid out.
    pub frame: Rect,
}

impl TableBox {
    /// The room as it is now that the table's frame is at `now`: moved and
    /// sized as much as the frame was.
    fn follow(&self, now: Rect) -> Rect {
        let sx = now.w / self.frame.w.max(1.0);
        let sy = now.h / self.frame.h.max(1.0);
        Rect::new(
            now.x + (self.area.x - self.frame.x) * sx,
            now.y + (self.area.y - self.frame.y) * sy,
            self.area.w * sx,
            self.area.h * sy,
        )
    }
}

/// What a table's group remembers, to lay it out again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableData {
    pub table: Table,
    /// The font size the cells were given, which the size in each format is
    /// measured against, so that cells made larger by hand stay larger.
    pub base: f32,
    pub boxes: BTreeMap<FormatId, TableBox>,
}

/// One part of a table, named by what it is in the rows, not by where it is
/// drawn, so that it is the same part in a format where the table is turned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Frame,
    /// The tint behind a row.
    Band(usize),
    /// The line before a row, or after the last.
    RowRule(usize),
    /// The line before a column, or after the last.
    ColumnRule(usize),
    Cell(usize, usize),
}

impl Key {
    fn written(self) -> String {
        match self {
            Key::Frame => "frame".into(),
            Key::Band(r) => format!("band:{r}"),
            Key::RowRule(r) => format!("row:{r}"),
            Key::ColumnRule(c) => format!("column:{c}"),
            Key::Cell(r, c) => format!("cell:{r}:{c}"),
        }
    }

    /// What the layer of a part is called.
    fn name(self) -> String {
        match self {
            Key::Frame => tr("Table background").to_string(),
            Key::Band(r) => trf!("Table row {number}", number = r + 1),
            Key::RowRule(_) | Key::ColumnRule(_) => tr("Table line").to_string(),
            Key::Cell(r, c) => {
                trf!("Table cell {row}, {column}", row = r + 1, column = c + 1)
            }
        }
    }

    fn read(text: &str) -> Option<Key> {
        let mut parts = text.split(':');
        let kind = parts.next()?;
        let mut number = || parts.next()?.parse::<usize>().ok();
        Some(match kind {
            "frame" => Key::Frame,
            "band" => Key::Band(number()?),
            "row" => Key::RowRule(number()?),
            "column" => Key::ColumnRule(number()?),
            "cell" => Key::Cell(number()?, number()?),
            _ => return None,
        })
    }
}

/// The colours of a table.
#[derive(Clone, Copy)]
struct Colors {
    accent: Rgba,
    words: Rgba,
}

/// Black or white, whichever reads on `back`.
fn on(back: Rgba) -> Rgba {
    let [r, g, b, _] = back;
    let light = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    if light > 150.0 {
        [30, 30, 30, 255]
    } else {
        [255, 255, 255, 255]
    }
}

fn faded([r, g, b, _]: Rgba, alpha: u8) -> Rgba {
    [r, g, b, alpha]
}

/// Which parts a table has and their colours, bottom first. Cells with no words
/// have none.
fn keys(table: &Table, colors: Colors) -> Vec<(Key, Rgba)> {
    let (rows, columns) = (table.rows.len(), table.columns());
    let mut keys = vec![(Key::Frame, [0, 0, 0, 0])];
    for r in 0..rows {
        if table.is_header(r) && table.style != TableStyle::Plain {
            keys.push((Key::Band(r), colors.accent));
        } else if table.style == TableStyle::Striped && r % 2 == 1 {
            keys.push((Key::Band(r), faded(colors.accent, 36)));
        }
    }
    let rule = faded(colors.words, 64);
    match table.style {
        TableStyle::Lines => keys.extend((1..=rows).map(|r| (Key::RowRule(r), rule))),
        TableStyle::Grid => {
            keys.extend((0..=rows).map(|r| (Key::RowRule(r), rule)));
            keys.extend((0..=columns).map(|c| (Key::ColumnRule(c), rule)));
        }
        TableStyle::Plain if table.header => keys.push((Key::RowRule(1), colors.accent)),
        TableStyle::Plain | TableStyle::Striped => {}
    }
    for r in 0..rows {
        for c in 0..columns {
            if table.cell(r, c).is_empty() {
                continue;
            }
            let color = match (table.is_header(r), table.style) {
                (true, TableStyle::Plain) => colors.words,
                (true, _) => on(colors.accent),
                (false, _) => colors.words,
            };
            keys.push((Key::Cell(r, c), color));
        }
    }
    keys
}

/// A table laid out in one format, in its pixels.
struct Laid {
    /// The size of the text.
    size: f32,
    frame: Rect,
    parts: BTreeMap<Key, (Rect, TextAlign)>,
}

/// What measuring one cell needs.
struct Cell {
    props: Props,
    /// Its size against the table's.
    larger: f32,
    /// The width of its longest line and of its longest word, at size 100.
    natural: f32,
    word: f32,
}

struct Sheet<'a> {
    text: &'a mut TextEngine,
    cells: BTreeMap<(usize, usize), Cell>,
    rows: usize,
    columns: usize,
}

/// The space beside and above the words, in text sizes.
const BESIDE: f32 = 0.55;
const ABOVE: f32 = 0.45;

impl Sheet<'_> {
    fn new<'a>(
        table: &Table,
        text: &'a mut TextEngine,
        style: &dyn Fn(usize, usize) -> (Props, f32),
    ) -> Sheet<'a> {
        let (rows, columns) = (table.rows.len(), table.columns());
        let mut cells = BTreeMap::new();
        for r in 0..rows {
            for c in 0..columns {
                if table.cell(r, c).is_empty() {
                    continue;
                }
                let (props, larger) = style(r, c);
                let mut width = |words: &str| {
                    let mut line = props.clone();
                    line.text = words.to_string();
                    line.runs.clear();
                    // How far the letters advance, which is what lines wrap by.
                    let letters = text.glyphs(&line, 100.0);
                    letters.iter().map(|g| g.0).sum::<f32>() * larger
                };
                let natural = props.text.lines().map(&mut width).fold(0.0, f32::max);
                let word = props
                    .text
                    .split_whitespace()
                    .map(&mut width)
                    .fold(0.0, f32::max);
                let cell = Cell {
                    props,
                    larger,
                    natural,
                    word,
                };
                cells.insert((r, c), cell);
            }
        }
        Sheet {
            text,
            cells,
            rows,
            columns,
        }
    }

    /// The row and column of the words drawn at `(down, across)`.
    fn at(turned: bool, down: usize, across: usize) -> (usize, usize) {
        if turned {
            (across, down)
        } else {
            (down, across)
        }
    }

    fn shape(&self, turned: bool) -> (usize, usize) {
        if turned {
            (self.columns, self.rows)
        } else {
            (self.rows, self.columns)
        }
    }

    /// The column widths that fill `width` at text size `size`, or none where
    /// the longest words do not fit.
    fn widths(&self, turned: bool, size: f32, width: f32) -> Option<Vec<f32>> {
        let (down, across) = self.shape(turned);
        let pad = 2.0 * BESIDE * size;
        let widest = |a: usize, of: fn(&Cell) -> f32| {
            let cells = (0..down).filter_map(|d| self.cells.get(&Self::at(turned, d, a)));
            // A hair more, so that a word just fitting does not wrap.
            cells.map(of).fold(0.0, f32::max) * size / 100.0 * 1.02 + pad
        };
        let least: Vec<f32> = (0..across).map(|a| widest(a, |c| c.word)).collect();
        let most: Vec<f32> = (0..across).map(|a| widest(a, |c| c.natural)).collect();
        let (low, high): (f32, f32) = (least.iter().sum(), most.iter().sum());
        if low > width {
            return None;
        }
        Some(if high <= width {
            most.iter().map(|w| w * width / high.max(1.0)).collect()
        } else {
            let share = (width - low) / (high - low).max(1.0);
            let pairs = least.iter().zip(&most);
            pairs.map(|(l, m)| l + (m - l) * share).collect()
        })
    }

    /// The height of the words of one cell in a column `inner` wide.
    fn tall(&mut self, at: (usize, usize), size: f32, inner: f32) -> f32 {
        let Some(cell) = self.cells.get(&at) else {
            return size * 1.2;
        };
        let size = size * cell.larger;
        let line = size * cell.props.line_height.clamp(0.5, 4.0);
        if cell.natural * size / cell.larger / 100.0 <= inner {
            line * cell.props.text.lines().count().max(1) as f32
        } else {
            self.text.height(&cell.props, size, inner)
        }
    }

    fn heights(&mut self, turned: bool, size: f32, widths: &[f32]) -> Vec<f32> {
        let (down, _) = self.shape(turned);
        (0..down)
            .map(|d| {
                let tallest = widths.iter().enumerate().fold(0.0_f32, |most, (a, w)| {
                    let inner = (w - 2.0 * BESIDE * size).max(1.0);
                    most.max(self.tall(Self::at(turned, d, a), size, inner))
                });
                tallest + 2.0 * ABOVE * size
            })
            .collect()
    }

    /// The largest text at which the table fits in `area`.
    fn largest(&mut self, turned: bool, area: Rect) -> f32 {
        let (down, _) = self.shape(turned);
        let (mut low, mut high) = (4.0_f32, (area.w * 0.05).max(4.0));
        high = high.min(area.h / (down as f32 * 2.1)).max(low);
        for step in 0..16 {
            let size = if step == 0 { high } else { (low + high) / 2.0 };
            let fits = self
                .widths(turned, size, area.w)
                .is_some_and(|w| self.heights(turned, size, &w).iter().sum::<f32>() <= area.h);
            if fits {
                low = size;
                if step == 0 {
                    break;
                }
            } else {
                high = size;
            }
        }
        low
    }
}

fn lay(
    table: &Table,
    area: Rect,
    text: &mut TextEngine,
    style: &dyn Fn(usize, usize) -> (Props, f32),
) -> Laid {
    let numbers: Vec<bool> = (0..table.columns()).map(|c| table.is_numbers(c)).collect();
    let mut sheet = Sheet::new(table, text, style);
    let (turned, size) = match table.fit {
        TableFit::AsTyped => (false, sheet.largest(false, area)),
        TableFit::Turned => (true, sheet.largest(true, area)),
        TableFit::Auto => {
            let straight = sheet.largest(false, area);
            let turned = if sheet.rows > 1 && sheet.columns > 1 {
                sheet.largest(true, area)
            } else {
                0.0
            };
            if turned > straight * WORTH_TURNING {
                (true, turned)
            } else {
                (false, straight)
            }
        }
    };
    let (down, across) = sheet.shape(turned);
    // Words too long for any size share the width evenly.
    let widths = sheet
        .widths(turned, size, area.w)
        .unwrap_or_else(|| vec![area.w / across as f32; across]);
    let heights = sheet.heights(turned, size, &widths);
    let edges = |from: f32, sizes: &[f32]| {
        let mut at = from;
        let mut edges = vec![at];
        for s in sizes {
            at += s;
            edges.push(at);
        }
        edges
    };
    let xs = edges(area.x, &widths);
    let ys = edges(area.y, &heights);
    let frame = Rect::new(area.x, area.y, xs[across] - area.x, ys[down] - area.y);
    let rule = (size * 0.07).max(1.0);
    // A line across the table after `after` rows of it, or down it.
    let flat = |after: usize| Rect::new(frame.x, ys[after] - rule / 2.0, frame.w, rule);
    let upright = |after: usize| Rect::new(xs[after] - rule / 2.0, frame.y, rule, frame.h);

    let mut parts = BTreeMap::new();
    let none = TextAlign::Left;
    parts.insert(Key::Frame, (frame, none));
    for r in 0..table.rows.len() {
        let band = if turned {
            Rect::new(xs[r], frame.y, widths[r], frame.h)
        } else {
            Rect::new(frame.x, ys[r], frame.w, heights[r])
        };
        parts.insert(Key::Band(r), (band, none));
    }
    for r in 0..=table.rows.len() {
        let line = if turned { upright(r) } else { flat(r) };
        parts.insert(Key::RowRule(r), (line, none));
    }
    for c in 0..=table.columns() {
        let line = if turned { flat(c) } else { upright(c) };
        parts.insert(Key::ColumnRule(c), (line, none));
    }
    for d in 0..down {
        for a in 0..across {
            let (r, c) = Sheet::at(turned, d, a);
            let inner = (widths[a] - 2.0 * BESIDE * size).max(1.0);
            let tall = sheet.tall((r, c), size, inner);
            let rect = Rect::new(
                xs[a] + BESIDE * size,
                ys[d] + (heights[d] - tall) / 2.0,
                inner,
                tall,
            );
            let align = if turned && !table.is_header(r) {
                TextAlign::Center
            } else if !turned && numbers[c] {
                TextAlign::Right
            } else {
                TextAlign::Left
            };
            parts.insert(Key::Cell(r, c), (rect, align));
        }
    }
    Laid { size, frame, parts }
}

/// The same part of another format's room.
fn scaled_to(area: Rect, from: (f32, f32), to: (f32, f32)) -> Rect {
    let (sx, sy) = (to.0 / from.0.max(1.0), to.1 / from.1.max(1.0));
    Rect::new(area.x * sx, area.y * sy, area.w * sx, area.h * sy)
}

/// Where each old name went: to the same name, or else the same position.
fn follow(old: &[&str], new: &[&str]) -> Vec<Option<usize>> {
    let mut taken = vec![false; new.len()];
    let mut to: Vec<Option<usize>> = old
        .iter()
        .map(|o| {
            let same = (0..new.len()).find(|&i| !taken[i] && !o.is_empty() && new[i] == *o)?;
            taken[same] = true;
            Some(same)
        })
        .collect();
    for (i, to) in to.iter_mut().enumerate() {
        if to.is_none() && taken.get(i) == Some(&false) {
            taken[i] = true;
            *to = Some(i);
        }
    }
    to
}

/// The layers of a table, by part.
type Parts = BTreeMap<Key, LayerId>;

impl Document {
    fn table_colors(&self, table: &Table, format: FormatId) -> Colors {
        let accent = table
            .color
            .or_else(|| self.swatches.first().map(|s| s.color))
            .unwrap_or(BLUE);
        let words = table
            .text_color
            .unwrap_or_else(|| on(self.background_of(format)));
        Colors { accent, words }
    }

    /// The table group that `layer` belongs to, if it is in one.
    pub fn table_of(&self, layer: LayerId) -> Option<GroupId> {
        self.group_path(layer)
            .into_iter()
            .rev()
            .find(|&g| self.group(g).is_some_and(|g| g.table.is_some()))
    }

    /// The row and column of the table cell that `layer` shows.
    pub fn table_cell(&self, layer: LayerId) -> Option<(usize, usize)> {
        match Key::read(self.layer(layer)?.table_part.as_deref()?)? {
            Key::Cell(row, column) => Some((row, column)),
            _ => None,
        }
    }

    fn table_parts(&self, group: GroupId) -> Parts {
        let mut parts = Parts::new();
        for id in self.group_members(group) {
            let part = self.layer(id).and_then(|l| l.table_part.as_deref());
            if let Some(key) = part.and_then(Key::read) {
                // A copy of a part is left as it is.
                parts.entry(key).or_insert(id);
            }
        }
        parts
    }

    /// The table of a group with the words its cells show now.
    pub fn table(&self, group: GroupId) -> Option<Table> {
        let mut table = self.group(group)?.table.as_ref()?.table.clone();
        let parts = self.table_parts(group);
        let columns = table.columns();
        for (r, row) in table.rows.iter_mut().enumerate() {
            row.resize(columns, String::new());
            for (c, cell) in row.iter_mut().enumerate() {
                let layer = parts.get(&Key::Cell(r, c)).and_then(|&id| self.layer(id));
                *cell = layer.map_or(String::new(), |l| l.shared.text.clone());
            }
        }
        Some(table)
    }

    /// How a cell is measured in `format`: the look of its layer, and its size
    /// against the table's.
    fn cell_look(
        &self,
        table: &Table,
        parts: &Parts,
        base: f32,
        format: FormatId,
        (r, c): (usize, usize),
    ) -> (Props, f32) {
        match parts.get(&Key::Cell(r, c)).and_then(|&id| self.layer(id)) {
            Some(layer) => {
                let props = layer.props(format);
                let larger = (props.font_size / base.max(0.01)).clamp(0.2, 5.0);
                (props, larger)
            }
            None => {
                let props = Props {
                    text: table.cell(r, c).to_string(),
                    bold: table.is_header(r),
                    ..Props::default()
                };
                (props, 1.0)
            }
        }
    }

    fn lay_table(
        &self,
        table: &Table,
        parts: &Parts,
        base: f32,
        format: FormatId,
        area: Rect,
        text: &mut TextEngine,
    ) -> Laid {
        let look = |r, c| {
            let (mut props, larger) = self.cell_look(table, parts, base, format, (r, c));
            // Words typed for this format alone are the ones it measures.
            let shared = parts.get(&Key::Cell(r, c)).and_then(|&id| self.layer(id));
            if shared.is_none_or(|l| {
                l.placements
                    .get(&format)
                    .is_none_or(|p| p.overrides.text.is_none())
            }) {
                props.text = table.cell(r, c).to_string();
            }
            (props, larger)
        };
        lay(table, area, text, &look)
    }

    /// Puts a layer where the layout has it in one format.
    fn place_part(&mut self, id: LayerId, key: Key, format: FormatId, laid: &Laid, base: f32) {
        let Some(size) = self.format(format).map(|f| f.size()) else {
            return;
        };
        let Some(&(rect, align)) = laid.parts.get(&key) else {
            return;
        };
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        let is_text = layer.kind == LayerKind::Text;
        let shared_align = layer.shared.align;
        if let Some(p) = layer.placements.get_mut(&format) {
            p.rect = rect;
            p.scale = if is_text {
                laid.size / base.max(0.01)
            } else {
                unit(size)
            };
            if is_text {
                if align == shared_align {
                    p.overrides.clear(Prop::Align);
                } else {
                    p.overrides.set(Value::Align(align));
                }
            }
        }
    }

    /// Adds the layer for one part on top of the stack, placed in every format.
    fn add_table_part(
        &mut self,
        table: &Table,
        home: FormatId,
        key: Key,
        color: Rgba,
        laid: &BTreeMap<FormatId, Laid>,
        base: f32,
    ) -> Option<LayerId> {
        let here = laid.get(&home)?;
        let &(rect, align) = here.parts.get(&key)?;
        let scale = unit(self.format(home)?.size());
        let mut props = Props {
            fill: color,
            ..Props::default()
        };
        let kind = if let Key::Cell(r, c) = key {
            props.text = table.cell(r, c).to_string();
            props.bold = table.is_header(r);
            props.align = align;
            // `add_layer_here` takes pixels.
            props.font_size = base * scale;
            LayerKind::Text
        } else {
            LayerKind::Rect
        };
        let id = self.add_layer_here(kind, home, rect, props);
        let layer = self.layer_mut(id)?;
        layer.name = key.name();
        layer.table_part = Some(key.written());
        for (&f, laid) in laid {
            self.place_part(id, key, f, laid, base);
        }
        Some(id)
    }

    /// Draws a table into `area` of `format` and the matching part of every
    /// other format. Returns its layers, which make one group.
    pub fn add_table(
        &mut self,
        table: &Table,
        area: Rect,
        format: FormatId,
        scope: Scope,
        text: &mut TextEngine,
    ) -> Result<Vec<LayerId>, String> {
        table.check()?;
        let finite = [area.x, area.y, area.w, area.h]
            .iter()
            .all(|v| v.is_finite());
        if !finite || area.w < 40.0 || area.h < 40.0 {
            return Err(tr("The table needs a box of at least 40 by 40.").into());
        }
        let home_size = self
            .format(format)
            .ok_or_else(|| tr("The format disappeared").to_string())?
            .size();
        let mut table = table.clone();
        let columns = table.columns();
        for row in &mut table.rows {
            row.resize(columns, String::new());
        }
        let none = Parts::new();
        let areas: Vec<(FormatId, Rect)> = self
            .formats
            .iter()
            .map(|f| (f.id, scaled_to(area, home_size, f.size())))
            .collect();
        let laid: BTreeMap<FormatId, Laid> = areas
            .iter()
            .map(|&(f, area)| (f, self.lay_table(&table, &none, 1.0, f, area, text)))
            .collect();
        let base = laid[&format].size / unit(home_size);
        let colors = self.table_colors(&table, format);

        let mut made = Vec::new();
        for (key, color) in keys(&table, colors) {
            let Some(id) = self.add_table_part(&table, format, key, color, &laid, base) else {
                continue;
            };
            if scope == Scope::Format {
                self.set_prop(id, format, Scope::All, Value::Visible(false));
                self.set_prop(id, format, Scope::Format, Value::Visible(true));
            }
            made.push(id);
        }
        let group = self.group_layers(&made)?;
        let taken = self
            .groups
            .iter()
            .filter(|g| g.name.starts_with(tr("Table")))
            .count();
        if let Some(group) = self.groups.iter_mut().find(|g| g.id == group) {
            group.name = match taken {
                0 => tr("Table").into(),
                n => trf!("Table {number}", number = n + 1),
            };
            let boxes = areas
                .iter()
                .map(|&(f, area)| {
                    let frame = laid[&f].frame;
                    (f, TableBox { area, frame })
                })
                .collect();
            group.table = Some(Box::new(TableData { table, base, boxes }));
        }
        Ok(made)
    }

    /// The room a table has now in each format, told from where its parts are.
    fn table_areas(&self, data: &TableData, parts: &Parts) -> BTreeMap<FormatId, Rect> {
        let mut areas = BTreeMap::new();
        for format in &self.formats {
            let at = |id: &LayerId| Some(self.layer(*id)?.placements.get(&format.id)?.rect);
            // The background says where the table is; without it, all of it.
            let now = parts.get(&Key::Frame).and_then(at).or_else(|| {
                let all = parts.values().filter_map(at);
                all.reduce(|a, b| {
                    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
                    let right = (a.x + a.w).max(b.x + b.w);
                    let bottom = (a.y + a.h).max(b.y + b.h);
                    Rect::new(x, y, right - x, bottom - y)
                })
            });
            let Some(now) = now else {
                continue;
            };
            let area = match data.boxes.get(&format.id) {
                Some(known) => known.follow(now),
                None => now,
            };
            areas.insert(format.id, area);
        }
        areas
    }

    fn home_of_table(&self, parts: &Parts) -> Option<FormatId> {
        parts
            .values()
            .next()
            .and_then(|&id| self.layer(id))
            .map(|l| l.home)
            .filter(|&f| self.format(f).is_some())
            .or_else(|| self.formats.first().map(|f| f.id))
    }

    /// The room for a table that the layout put at `now`: the share of the
    /// canvas it has of its own, as far as that can be reached without running
    /// into anything else.
    fn room_for(&self, format: FormatId, parts: &Parts, now: Rect, share: Rect) -> Rect {
        let Some((w, h)) = self.format(format).map(|f| f.size()) else {
            return share;
        };
        let gap = 0.02 * w.min(h);
        let others: Vec<Rect> = self
            .layers
            .iter()
            .filter(|l| !parts.values().any(|&id| id == l.id) && l.props(format).visible)
            .filter_map(|l| Some(l.placements.get(&format)?.rect))
            // What the table already stands on is not in its way.
            .filter(|r| {
                r.right().min(now.right()) <= r.x.max(now.x)
                    || r.bottom().min(now.bottom()) <= r.y.max(now.y)
            })
            .collect();
        let meets = |a: f32, b: f32, c: f32, d: f32| a.min(c) > b.max(d);

        let (mut left, mut right) = (share.x.min(now.x), share.right().max(now.right()));
        for r in &others {
            if meets(r.bottom(), r.y, now.bottom(), now.y) {
                if r.x >= now.right() {
                    right = right.min((r.x - gap).max(now.right()));
                } else {
                    left = left.max((r.right() + gap).min(now.x));
                }
            }
        }
        let (mut top, mut bottom) = (share.y.min(now.y), share.bottom().max(now.bottom()));
        for r in &others {
            if meets(r.right(), r.x, right, left) {
                if r.y >= now.bottom() {
                    bottom = bottom.min((r.y - gap).max(now.bottom()));
                } else if r.bottom() <= now.y {
                    top = top.max((r.bottom() + gap).min(now.y));
                }
            }
        }
        Rect::new(left, top, right - left, bottom - top)
    }

    /// Lays every table out again in `format`, after the format was made,
    /// resized or arranged anew.
    pub(crate) fn lay_tables_in(&mut self, format: FormatId, text: &mut TextEngine) {
        let groups: Vec<GroupId> = self
            .groups
            .iter()
            .filter(|g| g.table.is_some())
            .map(|g| g.id)
            .collect();
        for group in groups {
            let (Some(data), Some(table)) = (
                self.group(group).and_then(|g| g.table.clone()),
                self.table(group),
            ) else {
                continue;
            };
            let parts = self.table_parts(group);
            let locked = parts
                .values()
                .any(|&id| self.layer(id).is_none_or(|l| l.locked || l.link.is_some()));
            let Some(home) = self.home_of_table(&parts) else {
                continue;
            };
            if locked || home == format {
                continue;
            }
            let (Some(from), Some(to)) = (
                self.format(home).map(|f| f.size()),
                self.format(format).map(|f| f.size()),
            ) else {
                continue;
            };
            let Some(&at_home) = self.table_areas(&data, &parts).get(&home) else {
                continue;
            };
            let share = scaled_to(at_home, from, to);
            let now = parts
                .values()
                .filter_map(|&id| Some(self.layer(id)?.placements.get(&format)?.rect))
                .reduce(|a, b| a.union(&b));
            let area = match now {
                Some(now) => self.room_for(format, &parts, now, share),
                None => share,
            };
            let laid = self.lay_table(&table, &parts, data.base, format, area, text);
            for (&key, &id) in &parts {
                self.place_part(id, key, format, &laid, data.base);
            }
            if let Some(data) = self
                .groups
                .iter_mut()
                .find(|g| g.id == group)
                .and_then(|g| g.table.as_mut())
            {
                let frame = laid.frame;
                data.boxes.insert(format, TableBox { area, frame });
            }
        }
    }

    /// Changes a table's words or settings and lays it out again where it now
    /// is in each format. Parts that stay keep their styling; parts that were
    /// deleted stay deleted. Returns its layers.
    pub fn edit_table(
        &mut self,
        group: GroupId,
        table: &Table,
        text: &mut TextEngine,
    ) -> Result<Vec<LayerId>, String> {
        table.check()?;
        let data = self
            .group(group)
            .and_then(|g| g.table.clone())
            .ok_or_else(|| tr("That is not a table.").to_string())?;
        let was = self
            .table(group)
            .ok_or_else(|| tr("That is not a table.").to_string())?;
        let members = self.group_members(group);
        let parts = self.table_parts(group);
        for layer in parts.values().filter_map(|&id| self.layer(id)) {
            if layer.locked {
                return Err(trf!("{name} is locked.", name = layer.name));
            }
            if layer.link.is_some() {
                return Err(tr("Detach the table from its symbol first.").into());
            }
        }
        let home = self
            .home_of_table(&parts)
            .ok_or_else(|| tr("There is no format to draw in.").to_string())?;
        if parts.is_empty() {
            return Err(tr("The table has lost its parts.").into());
        }
        let mut table = table.clone();
        let columns = table.columns();
        for row in &mut table.rows {
            row.resize(columns, String::new());
        }

        // Rows go by their first cell and columns by their header, so that
        // adding one in the middle does not restyle the ones after it.
        let firsts = |t: &Table| -> Vec<String> {
            (0..t.rows.len())
                .map(|r| t.cell(r, 0).to_string())
                .collect()
        };
        let tops = |t: &Table| -> Vec<String> {
            (0..t.columns()).map(|c| t.cell(0, c).to_string()).collect()
        };
        let onward = |old: Vec<String>, new: Vec<String>| {
            let old: Vec<&str> = old.iter().map(String::as_str).collect();
            let new: Vec<&str> = new.iter().map(String::as_str).collect();
            follow(&old, &new)
        };
        let rows_to = onward(firsts(&was), firsts(&table));
        let columns_to = onward(tops(&was), tops(&table));
        let (old_rows, old_columns) = (was.rows.len(), was.columns());
        let to = |map: &[Option<usize>], at: usize| map.get(at).copied().flatten();
        // Where an old part goes. The lines after the last row or column stay
        // after the last.
        let moved = |key: Key| match key {
            Key::Frame => Some(key),
            Key::Band(r) => to(&rows_to, r).map(Key::Band),
            Key::RowRule(r) if r == old_rows => Some(Key::RowRule(table.rows.len())),
            Key::RowRule(r) => to(&rows_to, r).map(Key::RowRule),
            Key::ColumnRule(c) if c == old_columns => Some(Key::ColumnRule(table.columns())),
            Key::ColumnRule(c) => to(&columns_to, c).map(Key::ColumnRule),
            Key::Cell(r, c) => Some(Key::Cell(to(&rows_to, r)?, to(&columns_to, c)?)),
        };
        let colors = self.table_colors(&table, home);
        let new_keys = keys(&table, colors);
        let wanted: BTreeSet<Key> = new_keys.iter().map(|k| k.0).collect();
        let was_colors = self.table_colors(&was, home);
        // What the table had, whether or not its layer is still there.
        let had: BTreeSet<Key> = keys(&was, was_colors)
            .into_iter()
            .filter_map(|(k, _)| moved(k))
            .collect();

        let mut kept = Parts::new();
        let mut gone = Vec::new();
        let mut old_keys = BTreeMap::new();
        for (&key, &id) in &parts {
            match moved(key).filter(|k| wanted.contains(k)) {
                Some(new) if !kept.contains_key(&new) => {
                    kept.insert(new, id);
                    old_keys.insert(new, key);
                }
                _ => gone.push(id),
            }
        }

        let areas = self.table_areas(&data, &parts);
        // The new words are put in first, so that they are what is measured.
        for (&key, &id) in &kept {
            let Key::Cell(r, c) = key else {
                continue;
            };
            let Some(layer) = self.layer_mut(id) else {
                continue;
            };
            if layer.shared.text != table.cell(r, c) {
                layer.shared.text = table.cell(r, c).to_string();
                layer.shared.runs.clear();
                for p in layer.placements.values_mut() {
                    p.overrides.clear(Prop::Text);
                    p.overrides.clear(Prop::Runs);
                }
            }
        }
        let laid: BTreeMap<FormatId, Laid> = areas
            .iter()
            .map(|(&f, &area)| (f, self.lay_table(&table, &kept, data.base, f, area, text)))
            .collect();

        let mut added = Vec::new();
        for &(key, color) in &new_keys {
            if let Some(&id) = kept.get(&key) {
                for (&f, laid) in &laid {
                    self.place_part(id, key, f, laid, data.base);
                }
                let old = old_keys[&key];
                let header = match key {
                    Key::Cell(r, _) => Some(table.is_header(r)),
                    _ => None,
                };
                let was_header = match old {
                    Key::Cell(r, _) => Some(was.is_header(r)),
                    _ => None,
                };
                let was_color = keys(&was, was_colors)
                    .into_iter()
                    .find(|k| k.0 == old)
                    .map(|k| k.1);
                // Colours changed by hand stay unless the table's own changed.
                if was_color != Some(color)
                    && let Some(layer) = self.layer_mut(id)
                {
                    layer.shared.fill = color;
                    for p in layer.placements.values_mut() {
                        p.overrides.clear(Prop::Fill);
                    }
                }
                if header != was_header
                    && let Some(header) = header
                    && let Some(layer) = self.layer_mut(id)
                {
                    layer.shared.bold = header;
                }
                continue;
            }
            // A part that was deleted by hand stays deleted.
            if had.contains(&key) {
                continue;
            }
            // A new part takes the look of one that does the same job.
            let like = kept.iter().find(|(k, _)| match (key, **k) {
                (Key::Cell(r, c), Key::Cell(other, column)) => {
                    table.is_header(r) == table.is_header(other) && c == column
                }
                (Key::Band(r), Key::Band(other)) => table.is_header(r) == table.is_header(other),
                (Key::RowRule(_), Key::RowRule(_)) => true,
                (Key::ColumnRule(_), Key::ColumnRule(_)) => true,
                _ => false,
            });
            let like = like.and_then(|(_, &id)| self.layer(id).cloned());
            let Some(id) = self.add_table_part(&table, home, key, color, &laid, data.base) else {
                continue;
            };
            if let Some(like) = like {
                self.take_table_look(id, &like);
                for (&f, laid) in &laid {
                    self.place_part(id, key, f, laid, data.base);
                }
            }
            added.push(id);
        }

        // New parts go on top of the table, not on top of the whole design.
        let new_layers = self.layers.split_off(self.layers.len() - added.len());
        let top = self
            .layers
            .iter()
            .rposition(|l| members.contains(&l.id))
            .ok_or_else(|| tr("The table has lost its parts.").to_string())?;
        self.layers.splice(
            top + 1..top + 1,
            new_layers.into_iter().map(|mut l| {
                l.group = Some(group);
                l
            }),
        );
        // Lines and tints that are new go under the words.
        let under: Vec<LayerId> = added
            .iter()
            .copied()
            .filter(|&id| self.layer(id).is_some_and(|l| l.kind == LayerKind::Rect))
            .collect();
        self.put_under_words(group, &under);
        for (key, id) in kept {
            if let Some(layer) = self.layer_mut(id) {
                // A name given by hand stays.
                if layer.name == old_keys[&key].name() {
                    layer.name = key.name();
                }
                layer.table_part = Some(key.written());
            }
        }
        self.layers.retain(|l| !gone.contains(&l.id));
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == group) {
            let boxes = areas
                .iter()
                .map(|(&f, &area)| {
                    let frame = laid[&f].frame;
                    (f, TableBox { area, frame })
                })
                .collect();
            g.table = Some(Box::new(TableData {
                table,
                base: data.base,
                boxes,
            }));
        }
        Ok(self.group_members(group))
    }

    fn take_table_look(&mut self, id: LayerId, like: &Layer) {
        let Some(layer) = self.layer_mut(id) else {
            return;
        };
        let own = std::mem::replace(&mut layer.shared, like.shared.clone());
        layer.shared.text = own.text;
        layer.shared.runs = own.runs;
        layer.shared.align = own.align;
        for (f, p) in layer.placements.iter_mut() {
            if let Some(other) = like.placements.get(f) {
                p.overrides = other.overrides.clone();
                p.overrides.text = None;
                p.overrides.runs = None;
            }
        }
    }

    /// Moves `rects` of a table down below its first words.
    fn put_under_words(&mut self, group: GroupId, rects: &[LayerId]) {
        if rects.is_empty() {
            return;
        }
        let members = self.group_members(group);
        let (moving, mut rest): (Vec<Layer>, Vec<Layer>) = std::mem::take(&mut self.layers)
            .into_iter()
            .partition(|l| rects.contains(&l.id));
        let at = rest
            .iter()
            .position(|l| members.contains(&l.id) && l.kind == LayerKind::Text)
            .unwrap_or(rest.len());
        rest.splice(at..at, moving);
        self.layers = rest;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Target;
    use crate::adapt::LayoutOption;
    use crate::command::Command;

    fn table(typed: &str) -> Table {
        Table {
            rows: parse(typed),
            header: true,
            style: TableStyle::Lines,
            fit: TableFit::Auto,
            color: None,
            text_color: None,
        }
    }

    fn design() -> (Document, FormatId, FormatId) {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        doc.layers.clear();
        (doc, feed, story)
    }

    const PRICES: &str = "Plan | Price\nBasic | R$ 29\nPro | R$ 59";
    const AREA: Rect = Rect::new(90.0, 300.0, 900.0, 600.0);

    fn rect(doc: &Document, group: GroupId, key: Key, format: FormatId) -> Rect {
        let id = doc.table_parts(group)[&key];
        doc.layer(id).unwrap().placements[&format].rect
    }

    #[test]
    fn rows_are_read_however_they_were_typed() {
        let rows = |typed| parse(typed);
        assert_eq!(rows("a\tb\nc\td"), rows("a | b\nc | d"));
        assert_eq!(rows("a;1,5\nb;2"), [["a", "1,5"], ["b", "2"]]);
        assert_eq!(rows("a,b\nc,d"), [["a", "b"], ["c", "d"]]);
        assert_eq!(
            rows("Hello, you\nBye"),
            [["Hello, you"], ["Bye"]] as [[&str; 1]; 2]
        );
        let two = table("a | b\\nc");
        assert_eq!(two.rows[0][1], "b\nc");
        assert_eq!(parse(&two.lines()), two.rows);
        assert!(is_number("R$ 1.500,00") && is_number("-3%") && !is_number("3 dias"));
    }

    #[test]
    fn cells_copied_from_a_spreadsheet_are_read_and_filled_in() {
        let copied = "Plan\tNote\r\n\r\nPro\t\"two\nlines, \"\"quoted\"\"\"\r\n\"Big\" plan\t\r\n";
        let cells = pasted(copied);
        assert_eq!(
            cells,
            [
                vec!["Plan", "Note"],
                vec![""],
                vec!["Pro", "two\nlines, \"quoted\""],
                vec!["\"Big\" plan", ""],
            ]
        );
        // A blank line is left out of a table typed or pasted whole.
        assert_eq!(parse(copied).len(), 3);
        let mut grid = table(PRICES);
        grid.fill((2, 1), &pasted("R$ 70\tnew\nR$ 90\tnew"));
        assert_eq!(grid.rows.len(), 4);
        assert_eq!(grid.rows[2], ["Pro", "R$ 70", "new"]);
        assert_eq!(grid.rows[3], ["", "R$ 90", "new"]);
    }

    #[test]
    fn a_table_is_laid_out_in_every_format() {
        let (mut doc, feed, story) = design();
        let mut text = TextEngine::bundled_only();
        let made = doc
            .add_table(&table(PRICES), AREA, feed, Scope::All, &mut text)
            .unwrap();
        // Background, header tint, three lines and six cells.
        assert_eq!(made.len(), 11);
        let group = doc.table_of(made[0]).unwrap();
        for format in [feed, story] {
            let frame = rect(&doc, group, Key::Frame, format);
            for r in 0..3 {
                let name = rect(&doc, group, Key::Cell(r, 0), format);
                let price = rect(&doc, group, Key::Cell(r, 1), format);
                assert!(name.x + name.w < price.x, "{name:?} {price:?}");
                assert!(price.x + price.w <= frame.x + frame.w + 0.5);
                assert!(name.y >= frame.y && name.y + name.h <= frame.y + frame.h + 0.5);
            }
        }
        assert_eq!(doc.table(group).unwrap().rows, parse(PRICES));
    }

    #[test]
    fn many_columns_turn_on_their_side_in_a_tall_narrow_room() {
        let typed = "Plan | Monthly price | Storage space | Support hours | Team members\n\
                     Basic | R$ 29 | 10 GB | Business | 3\n\
                     Pro | R$ 59 | 100 GB | Always | 10";
        let (mut doc, feed, _) = design();
        let mut text = TextEngine::bundled_only();
        let tall = Rect::new(100.0, 100.0, 500.0, 1000.0);
        let made = doc
            .add_table(&table(typed), tall, feed, Scope::All, &mut text)
            .unwrap();
        let group = doc.table_of(made[0]).unwrap();
        let first = rect(&doc, group, Key::Cell(0, 0), feed);
        let second = rect(&doc, group, Key::Cell(0, 1), feed);
        assert!(second.y > first.y, "the header runs down");

        let mut kept = table(typed);
        kept.fit = TableFit::AsTyped;
        doc.edit_table(group, &kept, &mut text).unwrap();
        let first = rect(&doc, group, Key::Cell(0, 0), feed);
        let second = rect(&doc, group, Key::Cell(0, 1), feed);
        assert!(second.x > first.x, "the header runs across");
    }

    #[test]
    fn an_edit_keeps_hand_edits_and_deleted_parts() {
        let (mut doc, feed, _) = design();
        let mut text = TextEngine::bundled_only();
        let made = doc
            .add_table(&table(PRICES), AREA, feed, Scope::All, &mut text)
            .unwrap();
        let group = doc.table_of(made[0]).unwrap();
        let parts = doc.table_parts(group);
        let pro = parts[&Key::Cell(2, 0)];
        let red = [200, 0, 0, 255];
        doc.layer_mut(pro).unwrap().shared.fill = red;
        doc.layer_mut(pro).unwrap().shared.text = "Pro plus".into();
        let line = parts[&Key::RowRule(1)];
        doc.layers.retain(|l| l.id != line);

        let mut more = doc.table(group).unwrap();
        assert_eq!(more.rows[2][0], "Pro plus");
        more.rows.insert(1, vec!["Free".into(), "R$ 0".into()]);
        doc.edit_table(group, &more, &mut text).unwrap();

        let parts = doc.table_parts(group);
        assert_eq!(parts[&Key::Cell(3, 0)], pro, "the styled row moved down");
        assert_eq!(doc.layer(pro).unwrap().shared.fill, red);
        assert_eq!(doc.layer(pro).unwrap().name, "Table cell 4, 1");
        assert_eq!(doc.table(group).unwrap().rows, more.rows);
        // The deleted line is not made again, under its new number or old.
        assert!(!parts.contains_key(&Key::RowRule(2)));
        assert!(doc.layers.iter().all(|l| l.group == Some(group)));

        more.rows.remove(1);
        more.style = TableStyle::Grid;
        doc.edit_table(group, &more, &mut text).unwrap();
        let parts = doc.table_parts(group);
        assert!(parts.contains_key(&Key::ColumnRule(0)));
        assert_eq!(parts[&Key::Cell(2, 0)], pro);
    }

    #[test]
    fn a_table_fills_the_room_it_was_moved_and_stretched_to() {
        let (mut doc, feed, _) = design();
        let mut text = TextEngine::bundled_only();
        let made = doc
            .add_table(&table(PRICES), AREA, feed, Scope::All, &mut text)
            .unwrap();
        let group = doc.table_of(made[0]).unwrap();
        for &id in &made {
            let p = doc
                .layer_mut(id)
                .unwrap()
                .placements
                .get_mut(&feed)
                .unwrap();
            p.rect.x += 40.0;
            p.rect.y -= 30.0;
        }
        let now = rect(&doc, group, Key::Frame, feed);
        let same = doc.table(group).unwrap();
        doc.edit_table(group, &same, &mut text).unwrap();
        let after = rect(&doc, group, Key::Frame, feed);
        for (a, b) in [
            (after.x, now.x),
            (after.y, now.y),
            (after.w, now.w),
            (after.h, now.h),
        ] {
            assert!((a - b).abs() < 0.5, "{after:?} {now:?}");
        }
    }

    #[test]
    fn a_new_format_lays_the_table_out_in_its_own_room() {
        let (mut doc, feed, _) = design();
        let mut text = TextEngine::bundled_only();
        let made = doc
            .add_table(&table(PRICES), AREA, feed, Scope::All, &mut text)
            .unwrap();
        let group = doc.table_of(made[0]).unwrap();
        let wide = doc.add_format("Wide", 1920, 1080);
        doc.lay_tables_in(wide, &mut text);
        let frame = rect(&doc, group, Key::Frame, wide);
        assert!((frame.w - 1600.0).abs() < 1.0, "{frame:?}");
        assert!(frame.y + frame.h <= 1080.0);
    }

    /// The table stays clear of what is above and below it, however the
    /// format came to be.
    #[test]
    fn a_table_does_not_cover_the_words_around_it() {
        let mut doc = Document::default();
        let feed = doc.add_format("Feed", 1080, 1350);
        let mut text = TextEngine::bundled_only();
        let mut words = |words: &str, y: f32, size: f32| {
            let props = Props {
                text: words.into(),
                font_size: size,
                ..Props::default()
            };
            let rect = Rect::new(80.0, y, 920.0, size * 1.2);
            doc.add_layer(LayerKind::Text, feed, rect, props)
        };
        words("OPEN DAY", 90.0, 150.0);
        let above = words("Ticket prices this season", 300.0, 44.0);
        let below = words("Open every day from nine", 1220.0, 34.0);
        let room = Rect::new(80.0, 420.0, 920.0, 640.0);
        let made = doc
            .add_table(&table(PRICES), room, feed, Scope::All, &mut text)
            .unwrap();
        let group = doc.table_of(made[0]).unwrap();
        let clear = |doc: &Document, format| {
            let rect_of = |id| doc.layer(id).unwrap().placements[&format].rect;
            let frame = rect(doc, group, Key::Frame, format);
            assert!(rect_of(above).bottom() <= frame.y + 1.0, "{frame:?}");
            assert!(frame.bottom() <= rect_of(below).y + 1.0, "{frame:?}");
        };

        let all = Target {
            format: feed,
            scope: Scope::All,
        };
        let add = |name: &str, width, height| Command::AddFormat {
            name: name.into(),
            width,
            height,
        };
        let square = add("Square", 1080, 1080).apply(&mut doc, all).unwrap()[0];
        let link = add("Link", 1200, 627).apply(&mut doc, all).unwrap()[0];
        clear(&doc, square);
        clear(&doc, link);
        doc.arrange_format(square, LayoutOption::Airy);
        clear(&doc, square);
        doc.resize_format(link, 1920, 1080);
        clear(&doc, link);
    }
}
