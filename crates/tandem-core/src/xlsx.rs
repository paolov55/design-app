//! Reads the first sheet of an Excel workbook as rows of words, written as
//! Excel shows them, so that a price stays `R$ 9,90` and does not become `9.9`.

use std::io::{Cursor, Read};

use roxmltree::{Document, Node};
use tandem_i18n::{Lang, tr};
use zip::ZipArchive;

/// No sheet of the size that is accepted comes near this.
const MAX_PART: u64 = 20 * 1024 * 1024;
/// Excel's last column.
const LAST_COLUMN: usize = 16_384;

/// Stand for the date formats that follow the language.
const SHORT_DATE: &str = "@date";
const SHORT_DATE_AND_TIME: &str = "@datetime";

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

/// How numbers and dates are written where a cell's format does not say.
#[derive(Clone, Copy)]
struct Writing {
    lang: Lang,
    /// Dates count from 1904, as in workbooks first made on old Macs.
    from_1904: bool,
}

impl Writing {
    fn comma(self) -> bool {
        matches!(
            self.lang,
            Lang::Spanish | Lang::French | Lang::Portuguese | Lang::Indonesian | Lang::Russian
        )
    }
}

fn unreadable() -> String {
    tr("The spreadsheet could not be read.").into()
}

/// The text of one file inside the workbook, if it has it.
fn part(archive: &mut Archive<'_>, name: &str) -> Result<Option<String>, String> {
    let file = match archive.by_name(name) {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(_) => return Err(unreadable()),
    };
    let mut text = String::new();
    file.take(MAX_PART + 1)
        .read_to_string(&mut text)
        .map_err(|_| unreadable())?;
    if text.len() as u64 > MAX_PART {
        return Err(tr("The spreadsheet is too big.").into());
    }
    Ok(Some(text))
}

fn parse(text: &str) -> Result<Document<'_>, String> {
    Document::parse(text).map_err(|_| unreadable())
}

fn all<'a, 'd>(node: Node<'a, 'd>, name: &'static str) -> impl Iterator<Item = Node<'a, 'd>> {
    node.descendants()
        .filter(move |n| n.tag_name().name() == name)
}

/// The words of a shared or inline string, whose parts may be styled. The
/// reading aids of Japanese text are left out.
fn words(node: Node<'_, '_>) -> String {
    all(node, "t")
        .filter(|t| !t.ancestors().any(|a| a.tag_name().name() == "rPh"))
        .filter_map(|t| t.text())
        .collect()
}

/// Where the first sheet that is not hidden, the shared words and the styles
/// are, and whether dates count from 1904.
struct Parts {
    sheet: String,
    strings: Option<String>,
    styles: Option<String>,
    from_1904: bool,
}

fn parts(archive: &mut Archive<'_>) -> Result<Parts, String> {
    let workbook = part(archive, "xl/workbook.xml")?.ok_or_else(unreadable)?;
    let links = part(archive, "xl/_rels/workbook.xml.rels")?.ok_or_else(unreadable)?;
    let (workbook, links) = (parse(&workbook)?, parse(&links)?);
    let path = |target: &str| match target.strip_prefix('/') {
        Some(whole) => whole.to_string(),
        None => format!("xl/{target}"),
    };
    let link = |wanted: &dyn Fn(Node<'_, '_>) -> bool| {
        all(links.root(), "Relationship")
            .find(|r| wanted(*r))
            .and_then(|r| r.attribute("Target"))
            .map(path)
    };
    let id = all(workbook.root(), "sheet")
        .find(|s| s.attribute("state").is_none_or(|state| state == "visible"))
        .and_then(|s| {
            s.attributes()
                .find(|a| a.name() == "id" && a.namespace().is_some())
        })
        .map(|a| a.value())
        .ok_or_else(unreadable)?;
    let of_kind = |kind: &str| link(&|r| r.attribute("Type").is_some_and(|t| t.ends_with(kind)));
    Ok(Parts {
        sheet: link(&|r| r.attribute("Id") == Some(id)).ok_or_else(unreadable)?,
        strings: of_kind("/sharedStrings"),
        styles: of_kind("/styles"),
        from_1904: all(workbook.root(), "workbookPr")
            .any(|p| matches!(p.attribute("date1904"), Some("1" | "true"))),
    })
}

/// The number format of each cell style, in the order cells name them.
fn formats(styles: &str) -> Result<Vec<String>, String> {
    let styles = parse(styles)?;
    let own: Vec<(&str, &str)> = all(styles.root(), "numFmt")
        .filter_map(|f| Some((f.attribute("numFmtId")?, f.attribute("formatCode")?)))
        .collect();
    let Some(cells) = all(styles.root(), "cellXfs").next() else {
        return Ok(Vec::new());
    };
    Ok(all(cells, "xf")
        .map(|xf| {
            let id = xf.attribute("numFmtId").unwrap_or("0");
            match own.iter().find(|(i, _)| *i == id) {
                Some((_, code)) => code.to_string(),
                None => built_in(id).to_string(),
            }
        })
        .collect())
}

/// The formats Excel does not write down.
fn built_in(id: &str) -> &'static str {
    match id {
        "1" => "0",
        "2" => "0.00",
        "3" | "5" | "6" | "41" | "42" => "#,##0",
        "4" | "7" | "8" | "43" | "44" => "#,##0.00",
        "9" => "0%",
        "10" => "0.00%",
        // Excel writes these in the order of the computer's country.
        "14" | "15" => SHORT_DATE,
        "22" => SHORT_DATE_AND_TIME,
        "16" => "d-mmm",
        "17" => "mmm-yy",
        "18" => "h:mm AM/PM",
        "19" => "h:mm:ss AM/PM",
        "20" => "h:mm",
        "21" => "h:mm:ss",
        "45" | "47" => "mm:ss",
        "46" => "[h]:mm:ss",
        "37" | "38" => "#,##0;(#,##0)",
        "39" | "40" => "#,##0.00;(#,##0.00)",
        _ => "General",
    }
}

/// The column of a cell reference such as `AB12`, counted from 0.
fn column(reference: &str) -> Option<usize> {
    let mut column = 0;
    for letter in reference.bytes().take_while(u8::is_ascii_uppercase) {
        column = column * 26 + usize::from(letter - b'A') + 1;
        if column > LAST_COLUMN {
            return None;
        }
    }
    column.checked_sub(1)
}

/// The rows of the first sheet that have anything in them, up to one past
/// `most`, so that the caller can tell there are too many.
pub(crate) fn records(bytes: &[u8], lang: Lang, most: usize) -> Result<Vec<Vec<String>>, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| unreadable())?;
    let found = parts(&mut archive)?;
    let writing = Writing {
        lang,
        from_1904: found.from_1904,
    };
    let strings = match &found.strings {
        Some(name) => part(&mut archive, name)?,
        None => None,
    };
    let strings: Vec<String> = match &strings {
        Some(text) => all(parse(text)?.root(), "si").map(words).collect(),
        None => Vec::new(),
    };
    let formats = match &found.styles {
        Some(name) => part(&mut archive, name)?,
        None => None,
    };
    let formats = match &formats {
        Some(text) => self::formats(text)?,
        None => Vec::new(),
    };
    let sheet = part(&mut archive, &found.sheet)?.ok_or_else(unreadable)?;
    let sheet = parse(&sheet)?;

    let mut records = Vec::new();
    for row in all(sheet.root(), "row") {
        let mut record: Vec<String> = Vec::new();
        let mut next = 0;
        for cell in all(row, "c") {
            // A cell without a reference follows the one before it.
            let at = cell.attribute("r").and_then(column).unwrap_or(next);
            next = at + 1;
            let value = || all(cell, "v").next().and_then(|v| v.text()).unwrap_or("");
            let text = match cell.attribute("t") {
                Some("s") => (value().parse::<usize>().ok())
                    .and_then(|i| strings.get(i).cloned())
                    .unwrap_or_default(),
                Some("inlineStr") => words(cell),
                Some("str" | "d") => value().to_string(),
                Some("b") => match value() {
                    "1" => "TRUE".to_string(),
                    _ => "FALSE".to_string(),
                },
                // A formula that failed leaves the design's own words.
                Some("e") => String::new(),
                _ => match value().parse::<f64>() {
                    Ok(number) if number.is_finite() => {
                        let style = cell.attribute("s").and_then(|s| s.parse::<usize>().ok());
                        let code = style.and_then(|s| formats.get(s));
                        shown(number, code.map_or("General", String::as_str), writing)
                    }
                    _ => String::new(),
                },
            };
            if !text.is_empty() && at < LAST_COLUMN {
                record.resize(record.len().max(at + 1), String::new());
                record[at] = text;
            }
        }
        if record.iter().any(|c| !c.trim().is_empty()) {
            records.push(record);
            if records.len() > most {
                break;
            }
        }
    }
    Ok(records)
}

/// One piece of a number format.
enum Piece {
    /// A place for a digit: `0` shows a zero when there is none.
    Digit(char),
    Point,
    Words(String),
}

/// The parts of a format between its semicolons.
fn sections(code: &str) -> Vec<&str> {
    let mut sections = Vec::new();
    let (mut from, mut quoted, mut bracket, mut escaped) = (0, false, false, false);
    for (i, c) in code.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '"' => quoted = !quoted,
            '\\' if !quoted => escaped = true,
            '[' if !quoted => bracket = true,
            ']' if !quoted => bracket = false,
            ';' if !quoted && !bracket => {
                sections.push(&code[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    sections.push(&code[from..]);
    sections
}

/// The letters of a format that are not words to be shown.
fn letters(code: &str) -> String {
    let mut out = String::new();
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                chars.by_ref().find(|&c| c == '"');
            }
            '[' => {
                chars.by_ref().find(|&c| c == ']');
            }
            '\\' | '_' | '*' => {
                chars.next();
            }
            _ => out.push(c.to_ascii_lowercase()),
        }
    }
    out
}

/// A number as Excel shows it in a cell with this format.
fn shown(number: f64, code: &str, writing: Writing) -> String {
    if code.eq_ignore_ascii_case("general") || code == "@" {
        return plain(number, writing);
    }
    if code == SHORT_DATE || code == SHORT_DATE_AND_TIME {
        let (day, clock) = match writing.lang {
            Lang::English => ("m/d/yyyy", " h:mm"),
            Lang::Chinese => ("yyyy/m/d", " h:mm"),
            _ => ("dd/mm/yyyy", " hh:mm"),
        };
        let clock = if code == SHORT_DATE { "" } else { clock };
        return date(number, &format!("{day}{clock}"), writing);
    }
    let letters = letters(code);
    if letters.contains(['y', 'd', 'h', 's'])
        || (letters.contains('m') && !letters.contains(['0', '#']))
    {
        return date(number, code, writing);
    }
    let sections = sections(code);
    let (section, sign) = match sections.as_slice() {
        [_, negative, ..] if number < 0.0 => (*negative, ""),
        [_, _, zero, ..] if number == 0.0 => (*zero, ""),
        _ if number < 0.0 => (sections[0], "-"),
        _ => (sections[0], ""),
    };

    let mut pieces = Vec::new();
    let mut comma = writing.comma();
    let (mut grouped, mut scale) = (false, 1.0);
    let mut chars = section.chars().peekable();
    let say = |pieces: &mut Vec<Piece>, text: &str| match pieces.last_mut() {
        Some(Piece::Words(before)) => before.push_str(text),
        _ => pieces.push(Piece::Words(text.to_string())),
    };
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let words: String = chars.by_ref().take_while(|&c| c != '"').collect();
                if words.contains("R$") || words.contains('€') {
                    comma = true;
                }
                say(&mut pieces, &words);
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    say(&mut pieces, next.encode_utf8(&mut [0; 4]));
                }
            }
            '_' => {
                chars.next();
                say(&mut pieces, " ");
            }
            '*' => {
                chars.next();
            }
            '[' => {
                let inner: String = chars.by_ref().take_while(|&c| c != ']').collect();
                // `[$R$-416]`: a currency sign and the country it is written in.
                if let Some(money) = inner.strip_prefix('$') {
                    let (symbol, place) = money.split_once('-').unwrap_or((money, ""));
                    say(&mut pieces, symbol);
                    let language = u32::from_str_radix(place, 16).map(|p| p & 0x3ff);
                    match language {
                        // German, Spanish, French, Italian, Dutch, Portuguese,
                        // Russian and Indonesian.
                        Ok(0x07 | 0x0a | 0x0c | 0x10 | 0x13 | 0x16 | 0x19 | 0x21) => comma = true,
                        // Chinese, English, Japanese and Hindi.
                        Ok(0x04 | 0x09 | 0x11 | 0x39) => comma = false,
                        _ => comma |= symbol == "R$" || symbol == "€",
                    }
                }
            }
            '0' | '#' | '?' => pieces.push(Piece::Digit(c)),
            '.' => pieces.push(Piece::Point),
            ',' if matches!(pieces.last(), Some(Piece::Digit(_))) => {
                if matches!(chars.peek(), Some('0' | '#' | '?')) {
                    grouped = true;
                } else {
                    scale /= 1000.0;
                }
            }
            '%' => {
                scale *= 100.0;
                say(&mut pieces, "%");
            }
            // Scientific notation and fractions are rare on a card.
            'E' | 'e' | '/' if matches!(pieces.last(), Some(Piece::Digit(_))) => {
                return plain(number, writing);
            }
            _ => say(&mut pieces, c.encode_utf8(&mut [0; 4])),
        }
    }

    let point = pieces.iter().position(|p| matches!(p, Piece::Point));
    let (whole, fraction) = pieces.split_at(point.unwrap_or(pieces.len()));
    let places = |zero_only: bool| {
        fraction
            .iter()
            .filter(|p| matches!(p, Piece::Digit(d) if !zero_only || *d == '0'))
            .count()
            .min(15)
    };
    let written = format!("{:.*}", places(false), number.abs() * scale);
    let (digits, decimals) = written.split_once('.').unwrap_or((&written, ""));
    let mut decimals = decimals.to_string();
    while decimals.len() > places(true) && decimals.ends_with('0') {
        decimals.pop();
    }
    let mut digits: Vec<char> = digits.chars().collect();
    if digits == ['0'] {
        digits.clear();
    }

    // The whole part is filled from the right, as in `(00) 00000-0000`.
    let thousands = if comma { '.' } else { ',' };
    let first = whole.iter().position(|p| matches!(p, Piece::Digit(_)));
    let mut backwards: Vec<char> = Vec::new();
    let mut count = 0;
    let mut put = |backwards: &mut Vec<char>, digit: char| {
        if grouped && count > 0 && count % 3 == 0 {
            backwards.push(thousands);
        }
        backwards.push(digit);
        count += 1;
    };
    for (i, piece) in whole.iter().enumerate().rev() {
        match piece {
            Piece::Digit(kind) => {
                match digits.pop() {
                    Some(digit) => put(&mut backwards, digit),
                    None if *kind == '0' => put(&mut backwards, '0'),
                    None => {}
                }
                if Some(i) == first {
                    while let Some(digit) = digits.pop() {
                        put(&mut backwards, digit);
                    }
                }
            }
            Piece::Words(words) => backwards.extend(words.chars().rev()),
            Piece::Point => {}
        }
    }
    let mut out = String::from(sign);
    out.extend(backwards.iter().rev());
    if !decimals.is_empty() {
        out.push(if comma { ',' } else { '.' });
        out.push_str(&decimals);
    }
    for piece in fraction {
        if let Piece::Words(words) = piece {
            out.push_str(words);
        }
    }
    out.trim().to_string()
}

/// A number with no format of its own.
fn plain(number: f64, writing: Writing) -> String {
    let mut text = format!("{number:.9}");
    if text.contains('.') {
        let kept = text.trim_end_matches('0').trim_end_matches('.').len();
        text.truncate(kept);
    }
    if writing.comma() {
        text = text.replace('.', ",");
    }
    text
}

/// The year, month and day that are `days` after 1 January 1970.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = (month_from_march + 2) % 12 + 1;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// One piece of a date format.
enum Field {
    /// A run of one of `y`, `m`, `d`, `h` or `s`, and how long it is.
    Run(char, usize),
    /// A count of all the hours, minutes or seconds, as `[h]`.
    Total(char),
    HalfDay,
    Words(String),
}

/// The pieces of the first part of a date format.
fn fields(code: &str) -> Vec<Field> {
    let mut fields: Vec<Field> = Vec::new();
    let chars: Vec<char> = sections(code)[0].chars().collect();
    let mut i = 0;
    let say = |fields: &mut Vec<Field>, c: char| match fields.last_mut() {
        Some(Field::Words(before)) => before.push(c),
        _ => fields.push(Field::Words(c.to_string())),
    };
    // Where the next `end` is, from `from`.
    let until = |from: usize, end: char| {
        (from..chars.len())
            .find(|&i| chars[i] == end)
            .unwrap_or(chars.len())
    };
    while i < chars.len() {
        let c = chars[i];
        let starts = |mark: &str| {
            let rest = chars[i..].iter().map(char::to_ascii_uppercase);
            rest.take(mark.len()).eq(mark.chars())
        };
        match c {
            '"' => {
                let end = until(i + 1, '"');
                chars[i + 1..end].iter().for_each(|&c| say(&mut fields, c));
                i = end + 1;
                continue;
            }
            '[' => {
                let end = until(i + 1, ']');
                if let Some(first @ ('h' | 'm' | 's')) =
                    chars.get(i + 1).map(char::to_ascii_lowercase)
                {
                    fields.push(Field::Total(first));
                }
                i = end + 1;
                continue;
            }
            '\\' => {
                if let Some(&next) = chars.get(i + 1) {
                    say(&mut fields, next);
                }
                i += 2;
                continue;
            }
            '_' | '*' => {
                if c == '_' {
                    say(&mut fields, ' ');
                }
                i += 2;
                continue;
            }
            _ => {}
        }
        if starts("AM/PM") || starts("A/P") {
            i += if starts("AM/PM") { 5 } else { 3 };
            fields.push(Field::HalfDay);
            continue;
        }
        let letter = c.to_ascii_lowercase();
        if matches!(letter, 'y' | 'm' | 'd' | 'h' | 's') {
            let run = chars[i..]
                .iter()
                .take_while(|c| c.to_ascii_lowercase() == letter)
                .count();
            fields.push(Field::Run(letter, run));
            i += run;
            // Parts of a second are left out.
            if letter == 's' && chars.get(i) == Some(&'.') && chars.get(i + 1) == Some(&'0') {
                i += 1;
                while chars.get(i) == Some(&'0') {
                    i += 1;
                }
            }
            continue;
        }
        say(&mut fields, c);
        i += 1;
    }
    fields
}

/// The language whose month and day names a format asks for, as in `[$-416]`,
/// or else that of the app.
fn names_of(code: &str, writing: Writing) -> Lang {
    let place = code
        .split_once("[$")
        .and_then(|(_, rest)| rest.split_once(']'))
        .and_then(|(inner, _)| inner.split_once('-'))
        .and_then(|(_, place)| u32::from_str_radix(place, 16).ok());
    match place.map(|p| p & 0x3ff) {
        Some(0x09) => Lang::English,
        Some(0x0a) => Lang::Spanish,
        Some(0x0c) => Lang::French,
        Some(0x16) => Lang::Portuguese,
        _ => writing.lang,
    }
}

/// Month names, short and whole, then day names from Sunday. These are words
/// of the spreadsheet, not of the interface; other languages get English.
fn names(lang: Lang) -> [&'static str; 4] {
    match lang {
        Lang::Portuguese => [
            "jan fev mar abr mai jun jul ago set out nov dez",
            "janeiro fevereiro março abril maio junho julho agosto setembro outubro novembro dezembro",
            "dom seg ter qua qui sex sáb",
            "domingo segunda-feira terça-feira quarta-feira quinta-feira sexta-feira sábado",
        ],
        Lang::Spanish => [
            "ene feb mar abr may jun jul ago sept oct nov dic",
            "enero febrero marzo abril mayo junio julio agosto septiembre octubre noviembre diciembre",
            "dom lun mar mié jue vie sáb",
            "domingo lunes martes miércoles jueves viernes sábado",
        ],
        Lang::French => [
            "janv. févr. mars avr. mai juin juil. août sept. oct. nov. déc.",
            "janvier février mars avril mai juin juillet août septembre octobre novembre décembre",
            "dim. lun. mar. mer. jeu. ven. sam.",
            "dimanche lundi mardi mercredi jeudi vendredi samedi",
        ],
        _ => [
            "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec",
            "January February March April May June July August September October November December",
            "Sun Mon Tue Wed Thu Fri Sat",
            "Sunday Monday Tuesday Wednesday Thursday Friday Saturday",
        ],
    }
}

/// A date or time, with the parts of its format in the format's order.
fn date(number: f64, code: &str, writing: Writing) -> String {
    if !(0.0..3_000_000.0).contains(&number) {
        return plain(number, writing);
    }
    let seconds = (number * 86_400.0).round() as i64;
    let (mut days, of_day) = (seconds / 86_400, seconds % 86_400);
    let fields = fields(code);
    let elapsed = |unit| match unit {
        'h' => seconds / 3600,
        'm' => seconds / 60,
        _ => seconds,
    };
    // Excel counts 29 February 1900, which never was.
    days += if writing.from_1904 {
        -24_107
    } else {
        -25_569 + i64::from(days < 61)
    };
    let (year, month, day) = civil(days);
    // 1 January 1970 was a Thursday.
    let weekday = (days + 4).rem_euclid(7);
    let lang = names_of(code, writing);
    let name = |list: usize, at: i64| {
        let found = names(lang)[list].split(' ').nth(at as usize);
        found.unwrap_or_default().to_string()
    };
    let padded = |value: i64, run: usize| match run {
        1 => value.to_string(),
        _ => format!("{value:02}"),
    };
    let half_day = fields.iter().any(|f| matches!(f, Field::HalfDay));
    // `m` is minutes right after hours or right before seconds.
    let part = |field: &Field| match field {
        Field::Run(c, _) | Field::Total(c) => Some(*c),
        _ => None,
    };
    let mut out = String::new();
    for (i, field) in fields.iter().enumerate() {
        match field {
            Field::Words(words) => out.push_str(words),
            Field::HalfDay => out.push_str(if of_day < 43_200 { "AM" } else { "PM" }),
            Field::Total(unit) => out.push_str(&elapsed(*unit).to_string()),
            Field::Run(unit, run) => {
                let run = *run;
                let minutes = *unit == 'm'
                    && run <= 2
                    && (fields[..i].iter().rev().find_map(part) == Some('h')
                        || fields[i + 1..].iter().find_map(part) == Some('s'));
                out.push_str(&match (unit, run) {
                    ('y', 1 | 2) => format!("{:02}", year % 100),
                    ('y', _) => year.to_string(),
                    ('m', _) if minutes => padded(of_day / 60 % 60, run),
                    ('m', 1 | 2) => padded(month, run),
                    ('m', 3) => name(0, month - 1),
                    ('m', 5) => name(1, month - 1).chars().take(1).collect(),
                    ('m', _) => name(1, month - 1),
                    ('d', 1 | 2) => padded(day, run),
                    ('d', 3) => name(2, weekday),
                    ('d', _) => name(3, weekday),
                    ('h', _) if half_day => padded((of_day / 3600 + 11) % 12 + 1, run),
                    ('h', _) => padded(of_day / 3600, run),
                    _ => padded(of_day % 60, run),
                });
            }
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writing(lang: Lang) -> Writing {
        Writing {
            lang,
            from_1904: false,
        }
    }

    #[test]
    fn numbers_are_written_as_excel_shows_them() {
        let pt = writing(Lang::Portuguese);
        let en = writing(Lang::English);
        for (number, code, lang, expected) in [
            (9.9, "General", en, "9.9"),
            (9.9, "General", pt, "9,9"),
            (0.1 + 0.2, "General", en, "0.3"),
            (1200.0, "General", pt, "1200"),
            (9.9, "0.00", pt, "9,90"),
            (1234.5, "#,##0.00", en, "1,234.50"),
            (1234.5, "[$R$-416]\\ #,##0.00", en, "R$ 1.234,50"),
            (9.9, "\"R$\"\\ #,##0.00", en, "R$ 9,90"),
            (9.9, "[$$-409]#,##0.00", pt, "$9.90"),
            (-5.0, "#,##0;(#,##0)", en, "(5)"),
            (-5.0, "0", en, "-5"),
            (0.25, "0%", en, "25%"),
            (1_500_000.0, "#,##0.0,,\"M\"", en, "1.5M"),
            (7.0, "000", en, "007"),
            (11987654321.0, "(00) 00000-0000", pt, "(11) 98765-4321"),
            (3.5, "0.0#", en, "3.5"),
            (
                0.0,
                "_-\"R$\"\\ * #,##0.00_-;-\"R$\"\\ * #,##0.00_-;_-\"R$\"\\ * \"-\"??_-;_-@_-",
                pt,
                "R$ -",
            ),
            // A format's own order holds whatever the language.
            (45000.0, "dd/mm/yyyy", en, "15/03/2023"),
            (45000.0, "d/m/yyyy", pt, "15/3/2023"),
            (45000.0, "m/d/yy", pt, "3/15/23"),
            (45000.0, "yyyy-mm-dd", en, "2023-03-15"),
            (45000.0, "dd/mm", pt, "15/03"),
            (45000.0, "mmm-yy", en, "Mar-23"),
            (45000.0, "[$-416]d \"de\" mmmm;@", en, "15 de março"),
            (45000.0, "dddd, d mmm", pt, "quarta-feira, 15 mar"),
            // The formats Excel localises itself follow the language.
            (45000.0, SHORT_DATE, en, "3/15/2023"),
            (45000.0, SHORT_DATE, pt, "15/03/2023"),
            (45000.75, SHORT_DATE_AND_TIME, pt, "15/03/2023 18:00"),
            (45000.75, "dd/mm/yyyy hh:mm", en, "15/03/2023 18:00"),
            (0.75, "h:mm AM/PM", en, "6:00 PM"),
            (1.5, "[h]:mm", en, "36:00"),
            (0.000_75, "mm:ss.0", en, "01:05"),
            (0.5, "h:mm", en, "12:00"),
            (1.0, "dd/mm/yyyy", pt, "01/01/1900"),
        ] {
            assert_eq!(shown(number, code, lang), expected, "{number} as {code}");
        }
        let mac = Writing {
            from_1904: true,
            ..pt
        };
        assert_eq!(shown(0.0, "dd/mm/yyyy", mac), "01/01/1904");
    }

    #[test]
    fn columns_are_counted_from_their_letters() {
        assert_eq!(column("A1"), Some(0));
        assert_eq!(column("Z9"), Some(25));
        assert_eq!(column("AB12"), Some(27));
        assert_eq!(column("12"), None);
        assert_eq!(column("ZZZZZZZZ1"), None);
    }
}
