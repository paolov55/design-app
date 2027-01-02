//! Turns PostScript font names ("Montserrat-SemiBoldItalic") into the family,
//! weight and slant that a font picker understands.

pub(crate) struct FontName {
    pub family: String,
    pub postscript_name: Option<String>,
    pub weight: Option<u16>,
    pub italic: Option<bool>,
}

/// Checked in order, so longer words come before the words they contain.
const WEIGHTS: &[(&str, u16)] = &[
    ("hairline", 100),
    ("thin", 100),
    ("extralight", 200),
    ("ultralight", 200),
    ("semilight", 300),
    ("light", 300),
    ("regular", 400),
    ("book", 400),
    ("roman", 400),
    ("medium", 500),
    ("semibold", 600),
    ("demibold", 600),
    ("demi", 600),
    ("extrabold", 800),
    ("ultrabold", 800),
    ("bold", 700),
    ("black", 900),
    ("heavy", 900),
];

pub(crate) fn parse(name: &str) -> FontName {
    // PDF writers add how the letters are numbered to the name.
    let name = name
        .strip_suffix("-Identity-H")
        .or_else(|| name.strip_suffix("-Identity-V"))
        .unwrap_or(name);
    // Windows fonts whose PostScript names hide the family name.
    let name = match name {
        "ArialMT" => "Arial",
        "TimesNewRomanPSMT" => "Times New Roman",
        "CourierNewPSMT" => "Courier New",
        other => other,
    };
    let plain = || FontName {
        family: name.to_string(),
        postscript_name: None,
        weight: None,
        italic: None,
    };
    // Only "Family-Style" (or "Family,Style") is taken apart, and only when
    // the style is one we know, so that names such as "PT-Serif" stay whole.
    let Some((family, style)) = name.rsplit_once(['-', ',']) else {
        return plain();
    };
    let lower = style.to_ascii_lowercase();
    let lower = lower.strip_suffix("mt").unwrap_or(&lower);
    let (lower, italic) = match lower
        .strip_suffix("italic")
        .or_else(|| lower.strip_suffix("oblique"))
        .or_else(|| lower.strip_suffix("it"))
    {
        Some(rest) => (rest, true),
        None => (lower, false),
    };
    let weight = if lower.is_empty() {
        italic.then_some(400)
    } else {
        WEIGHTS.iter().find(|(w, _)| *w == lower).map(|(_, n)| *n)
    };
    let Some(weight) = weight else {
        return plain();
    };
    if family.is_empty() {
        return plain();
    }
    FontName {
        family: split_words(family.strip_suffix("PS").unwrap_or(family)),
        postscript_name: Some(name.to_string()),
        weight: Some(weight),
        italic: Some(italic),
    }
}

/// "OpenSans" → "Open Sans".
fn split_words(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let mut prev_lower = false;
    for c in s.chars() {
        if c.is_uppercase() && prev_lower {
            out.push(' ');
        }
        prev_lower = c.is_lowercase();
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn splits_style_suffixes() {
        let f = parse("OpenSans-SemiBoldItalic");
        assert_eq!(
            (f.family.as_str(), f.weight, f.italic),
            ("Open Sans", Some(600), Some(true))
        );
        let f = parse("Arial-BoldMT");
        assert_eq!((f.family.as_str(), f.weight), ("Arial", Some(700)));
        let f = parse("Montserrat-Italic");
        assert_eq!((f.weight, f.italic), (Some(400), Some(true)));
        let f = parse("Inter-Bold-Identity-H");
        assert_eq!((f.family.as_str(), f.weight), ("Inter", Some(700)));
        assert_eq!(f.postscript_name.as_deref(), Some("Inter-Bold"));
        assert_eq!(parse("PT-Serif").family, "PT-Serif");
        let f = parse("Arial,BoldItalic");
        assert_eq!((f.family.as_str(), f.weight), ("Arial", Some(700)));
        assert_eq!(parse("Helvetica Neue").family, "Helvetica Neue");
    }
}
