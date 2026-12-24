//! PDF layers ("optional content groups").

use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::hayro_syntax::object::{Array, Dict, Name, String as PdfString};

/// Decodes a PDF text string.
pub(super) fn text_string(bytes: &[u8]) -> String {
    match bytes {
        [0xFE, 0xFF, rest @ ..] => {
            let units: Vec<u16> = rest
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        // PDFDocEncoding agrees with Latin-1 for everything likely in a name.
        _ => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

pub(super) fn name(group: &Dict<'_>) -> Option<String> {
    let name = group.get::<PdfString<'_>>(&b"Name"[..])?;
    Some(text_string(name.as_bytes())).filter(|n| !n.trim().is_empty())
}

fn catalog<'a>(pdf: &'a Pdf) -> Option<Dict<'a>> {
    pdf.xref().get::<Dict<'_>>(pdf.xref().root_id())
}

/// Names of the layers that are switched off.
pub(super) fn hidden(pdf: &Pdf) -> Vec<String> {
    let Some(properties) =
        catalog(pdf).and_then(|c| c.get::<Dict<'_>>(&b"OCProperties"[..]))
    else {
        return Vec::new();
    };
    let Some(config) = properties.get::<Dict<'_>>(&b"D"[..]) else {
        return Vec::new();
    };
    let all_off = config
        .get::<Name<'_>>(&b"BaseState"[..])
        .is_some_and(|s| s.as_ref() == b"OFF");
    let names = |dict: &Dict<'_>, key: &[u8]| -> Vec<String> {
        dict.get::<Array<'_>>(key)
            .map(|list| list.iter::<Dict<'_>>().filter_map(|g| name(&g)).collect())
            .unwrap_or_default()
    };
    if all_off {
        let on = names(&config, b"ON");
        let mut off = names(&properties, b"OCGs");
        off.retain(|n| !on.contains(n));
        off
    } else {
        names(&config, b"OFF")
    }
}

/// The file followed by an incremental update that defines `objects`, given as
/// (number, generation, body). The catalog keeps its number.
pub(super) fn update(data: &[u8], pdf: &Pdf, objects: &[(u32, i32, String)]) -> Option<Vec<u8>> {
    let find_last = |needle: &[u8]| data.windows(needle.len()).rposition(|w| w == needle);
    // An update to an encrypted file would need encrypting too.
    if find_last(b"/Encrypt").is_some() {
        return None;
    }
    let root = pdf.xref().root_id();
    let start = find_last(b"startxref")?;
    let previous: String = data[start + 9..]
        .iter()
        .skip_while(|b| b.is_ascii_whitespace())
        .take_while(|b| b.is_ascii_digit())
        .map(|&b| char::from(b))
        .collect();
    let previous: u64 = previous.parse().ok()?;

    let mut copy = data.to_vec();
    copy.push(b'\n');
    let mut entries = String::new();
    let mut size = pdf.len() as u32;
    for (number, generation, body) in objects {
        let at = copy.len();
        copy.extend_from_slice(format!("{number} {generation} obj\n{body}\nendobj\n").as_bytes());
        entries += &format!("{number} 1\n{at:010} {generation:05} n \n");
        size = size.max(*number);
    }
    let table = copy.len();
    copy.extend_from_slice(
        format!(
            "xref\n{entries}trailer\n<< /Size {} /Root {} {} R /Prev {previous} >>\n\
             startxref\n{table}\n%%EOF\n",
            size + 1,
            root.obj_number,
            root.gen_number,
        )
        .as_bytes(),
    );
    Some(copy)
}

/// A copy of the file with every layer switched on: the catalog is replaced by
/// one that keeps only the pages, without the layer settings.
pub(super) fn reveal(data: &[u8], pdf: &Pdf) -> Option<Pdf> {
    let root = pdf.xref().root_id();
    let pages = catalog(pdf)?.get_ref(&b"Pages"[..])?;
    let body = format!(
        "<< /Type /Catalog /Pages {} {} R >>",
        pages.obj_number, pages.gen_number
    );
    let copy = update(data, pdf, &[(root.obj_number, root.gen_number, body)])?;
    let shown = Pdf::new(copy).ok()?;
    // Make sure the update was actually picked up.
    let works = shown.pages().len() == pdf.pages().len()
        && catalog(&shown).is_some_and(|c| !c.contains_key(&b"OCProperties"[..]));
    works.then_some(shown)
}
