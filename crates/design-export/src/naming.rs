//! File names from a pattern such as `{name}-{format}{at_scale}`.
//!
//! Tokens: `{name}` document, `{format}` artboard, `{w}` `{h}` pixels,
//! `{scale}` ("2x"), `{at_scale}` ("@2x", empty at 1x), `{n}` position in the
//! document (`{n:02}` pads with zeros), `{date}`, `{type}` ("png").
//! Text tokens take `:lower`, `:upper` or `:slug`. A `/` in the pattern makes a
//! subfolder. The extension is added for you.

use std::collections::HashSet;
use tandem_i18n::{tr, trf};

use crate::error::ExportError;

pub const DEFAULT_PATTERN: &str = "{name}-{format}{at_scale}";

#[derive(Clone, Debug)]
pub struct NameValues<'a> {
    pub document: &'a str,
    pub format: &'a str,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    /// 1-based.
    pub index: usize,
    pub date: &'a str,
    pub extension: &'a str,
}

/// Longest file name stem in bytes; file systems allow 255 for the whole name.
const MAX_STEM: usize = 180;

fn scale_text(scale: f32) -> String {
    let rounded = (scale * 100.0).round() / 100.0;
    format!("{rounded}x")
}

fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

fn token(body: &str, v: &NameValues<'_>) -> Result<String, ExportError> {
    let (key, modifier) = match body.split_once(':') {
        Some((k, m)) => (k, Some(m)),
        None => (body, None),
    };
    let unknown = || {
        ExportError::Invalid(trf!(
            "unknown file name token {token}",
            token = format!("{{{body}}}")
        ))
    };
    let value = match key {
        "name" => v.document.to_owned(),
        "format" => v.format.to_owned(),
        "w" => v.width.to_string(),
        "h" => v.height.to_string(),
        "scale" => scale_text(v.scale),
        "at_scale" if (v.scale - 1.0).abs() < 0.005 => String::new(),
        "at_scale" => format!("@{}", scale_text(v.scale)),
        "date" => v.date.to_owned(),
        "type" => v.extension.to_owned(),
        "n" => {
            let width = match modifier {
                None => 0,
                Some(m) => m.parse::<usize>().map_err(|_| unknown())?.min(9),
            };
            return Ok(format!("{:0width$}", v.index));
        }
        _ => return Err(unknown()),
    };
    // A value never creates a folder, whatever the document or format is called.
    let value = value.replace(['/', '\\'], "-");
    match modifier {
        None => Ok(value),
        Some("lower") => Ok(value.to_lowercase()),
        Some("upper") => Ok(value.to_uppercase()),
        Some("slug") => Ok(slug(&value)),
        Some(_) => Err(unknown()),
    }
}

/// Make one path component safe on Windows and macOS.
fn sanitize(component: &str) -> String {
    let cleaned: String = component
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let mut cleaned = cleaned.trim().trim_end_matches(['.', ' ']).to_owned();
    if cleaned.len() > MAX_STEM {
        let mut end = MAX_STEM;
        while !cleaned.is_char_boundary(end) {
            end -= 1;
        }
        cleaned.truncate(end);
        cleaned = cleaned.trim_end_matches(['.', ' ']).to_owned();
    }
    let base = cleaned
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.ends_with(|c: char| c.is_ascii_digit()));
    if reserved {
        cleaned.insert(0, '_');
    }
    // Hidden files on macOS; `..` would leave the folder.
    if cleaned.starts_with('.') {
        cleaned.replace_range(..1, "_");
    }
    cleaned
}

/// Expand a pattern to a relative path without extension, `/` separated.
pub fn expand(pattern: &str, values: &NameValues<'_>) -> Result<String, ExportError> {
    let mut parts = Vec::new();
    // Split before expanding so that only the pattern can make folders.
    for segment in pattern.split(['/', '\\']) {
        let mut out = String::new();
        let mut rest = segment;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let close = rest[open..].find('}').ok_or_else(|| {
                ExportError::Invalid(tr("file name pattern has an unclosed {").into())
            })?;
            out.push_str(&token(&rest[open + 1..open + close], values)?);
            rest = &rest[open + close + 1..];
        }
        out.push_str(rest);
        let safe = sanitize(&out);
        if !safe.is_empty() {
            parts.push(safe);
        }
    }
    if parts.is_empty() {
        parts.push(tr("Untitled").into());
    }
    Ok(parts.join("/"))
}

/// Hands out names that don't collide, ignoring case as Windows and macOS do.
#[derive(Default)]
pub(crate) struct Taken(HashSet<String>);

impl Taken {
    /// `stem.ext`, or `stem (2).ext`, `stem (3).ext`, … until neither this
    /// batch nor `exists` has it. The brackets keep a second copy from reading
    /// as slide 2 of a carousel.
    pub fn claim(&mut self, stem: &str, extension: &str, exists: impl Fn(&str) -> bool) -> String {
        let mut n = 1u32;
        loop {
            let candidate = if n == 1 {
                format!("{stem}.{extension}")
            } else {
                format!("{stem} ({n}).{extension}")
            };
            if !exists(&candidate) && self.0.insert(candidate.to_lowercase()) {
                return candidate;
            }
            n += 1;
        }
    }
}
