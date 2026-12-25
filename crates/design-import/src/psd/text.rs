//! Photoshop text layers (`TySh`).

use super::descriptor::{self, Descriptor};
use super::engine::{self, Data};
use super::pixels::cmyk_to_rgb;
use super::reader::Reader;
use crate::color::Profile;
use crate::report::{At, Report};
use crate::types::*;
use tandem_i18n::tr;

const MAX_CHARS: usize = 100_000;
const MAX_RUNS: usize = 2_000;

/// The warp of a text layer, if it has one the app can show.
fn warp(w: &Descriptor, report: &mut Report, at: At<'_>) -> Option<Warp> {
    let style = w.enumeration("warpStyle").filter(|s| *s != "warpNone")?;
    let vertical = w.enumeration("warpRotate") == Some("Vrtc");
    // Photoshop's two bent arches look alike; inflating is close to bulging.
    let shape = match style {
        "warpArc" | "warpArch" => Some(WarpShape::Arc),
        "warpArcLower" => Some(WarpShape::ArcLower),
        "warpArcUpper" => Some(WarpShape::ArcUpper),
        "warpBulge" | "warpInflate" => Some(WarpShape::Bulge),
        "warpFlag" => Some(WarpShape::Flag),
        "warpWave" => Some(WarpShape::Wave),
        "warpRise" => Some(WarpShape::Rise),
        "warpSqueeze" => Some(WarpShape::Squeeze),
        _ => None,
    };
    let bend = w.number("warpValue").unwrap_or(0.0) / 100.0;
    let tilted = ["warpPerspective", "warpPerspectiveOther"]
        .iter()
        .any(|key| w.number(key).is_some_and(|v| v != 0.0));
    let shape = shape.filter(|_| !vertical && bend.is_finite());
    if shape.is_none() {
        report.approximated(
            "psd.text-warp",
            Some(at),
            tr("Warped text was imported without the warp."),
        );
    } else if tilted {
        report.approximated(
            "psd.text-warp",
            Some(at),
            tr("The distortion added to a warp was not imported."),
        );
    }
    Some(Warp {
        shape: shape?,
        bend: bend.clamp(-1.0, 1.0),
    })
}

/// Editable text and the transform that places its local origin. `cmyk` is
/// the document's profile for colors given as inks.
pub(super) fn read(
    data: &[u8],
    cmyk: Option<&Profile>,
    report: &mut Report,
    at: At<'_>,
) -> Option<(Text, Transform)> {
    let mut r = Reader::new(data);
    r.u16().ok()?; // Version.
    let mut m = [0.0; 6];
    for v in &mut m {
        *v = r.f64().ok()?;
    }
    let transform = Transform {
        a: m[0],
        b: m[1],
        c: m[2],
        d: m[3],
        e: m[4],
        f: m[5],
    };
    if !transform.is_finite() {
        return None;
    }
    r.u16().ok()?; // Text version.
    let text = descriptor::read_versioned(&mut r).ok()?;
    // Warp follows the text descriptor.
    let warp = r
        .u16()
        .ok()
        .and_then(|_| descriptor::read_versioned(&mut r).ok())
        .and_then(|w| warp(&w, report, at));
    if text.enumeration("Ornt").is_some_and(|o| o == "Vrtc") {
        report.approximated(
            "psd.text-vertical",
            Some(at),
            tr("Vertical text was imported as horizontal."),
        );
    }
    let engine = text.data("EngineData").and_then(engine::parse);
    let plain = text.text("Txt").map(str::to_string);
    let (mut text, placed) = build(engine.as_ref(), plain, transform, cmyk, report, at)?;
    text.warp = warp;
    Some((text, placed))
}

/// Settings of one style run; missing keys fall back to the document default.
struct Sheet<'a> {
    run: Option<&'a Data>,
    default: Option<&'a Data>,
    cmyk: Option<&'a Profile>,
}

impl<'a> Sheet<'a> {
    fn get(&self, key: &str) -> Option<&'a Data> {
        self.run
            .and_then(|d| d.at(&[key]))
            .or_else(|| self.default.and_then(|d| d.at(&[key])))
    }

    fn number(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(|d| d.number(&[]))
    }

    fn flag(&self, key: &str) -> bool {
        self.get(key).and_then(|d| d.bool(&[])) == Some(true)
    }

    /// `FillColor` and friends: alpha, then gray, RGB or CMYK from 0 to 1.
    fn color(&self, key: &str) -> Option<Color> {
        let values = self.get(key)?.array(&["Values"]);
        let values: Vec<f32> = values
            .iter()
            .map(|d| d.number(&[]).unwrap_or(0.0).clamp(0.0, 1.0) as f32)
            .collect();
        let v: Vec<u8> = values.iter().map(|v| (v * 255.0).round() as u8).collect();
        match v.as_slice() {
            [a, r, g, b] => Some(Color {
                r: *r,
                g: *g,
                b: *b,
                a: *a,
            }),
            [a, gray] => Some(Color {
                r: *gray,
                g: *gray,
                b: *gray,
                a: *a,
            }),
            &[a, ..] if values.len() == 5 => {
                let inks = [values[1], values[2], values[3], values[4]];
                let [r, g, b] = self.cmyk.map_or_else(
                    || cmyk_to_rgb(inks[0], inks[1], inks[2], inks[3]),
                    |p| p.ink(inks),
                );
                Some(Color { r, g, b, a })
            }
            _ => None,
        }
    }
}

fn build(
    engine: Option<&Data>,
    plain: Option<String>,
    transform: Transform,
    cmyk: Option<&Profile>,
    report: &mut Report,
    at: At<'_>,
) -> Option<(Text, Transform)> {
    let raw: String = engine
        .and_then(|e| e.text(&["EngineDict", "Editor", "Text"]))
        .map(str::to_string)
        .or(plain)?
        .chars()
        .take(MAX_CHARS)
        .collect();
    // Photoshop ends every paragraph, including the last, with a return.
    let units: Vec<u16> = raw.encode_utf16().collect();
    let mut chars: Vec<char> = raw.chars().collect();
    if chars.last() == Some(&'\r') {
        chars.pop();
    }

    // (length in UTF-16 units, style) for each run.
    let mut spans: Vec<(usize, TextStyle, bool)> = Vec::new();
    let fonts: Vec<&str> = engine
        .map(|e| {
            e.array(&["ResourceDict", "FontSet"])
                .iter()
                .map(|f| f.text(&["Name"]).unwrap_or(""))
                .collect()
        })
        .unwrap_or_default();
    let default = engine.and_then(|e| {
        e.array(&["ResourceDict", "StyleSheetSet"])
            .first()
            .and_then(|s| s.at(&["StyleSheetData"]))
    });
    let runs = engine.map_or(&[][..], |e| {
        e.array(&["EngineDict", "StyleRun", "RunArray"])
    });
    let lengths = engine.map_or(&[][..], |e| {
        e.array(&["EngineDict", "StyleRun", "RunLengthArray"])
    });
    let mut leading = None;
    for (run, length) in runs.iter().zip(lengths).take(MAX_RUNS) {
        let sheet = Sheet {
            run: run.at(&["StyleSheet", "StyleSheetData"]),
            default,
            cmyk,
        };
        let length = length.number(&[]).unwrap_or(0.0).max(0.0) as usize;
        let (style, caps) = style(&sheet, &fonts, report, at);
        if spans.is_empty() && !sheet.flag("AutoLeading") {
            leading = sheet.number("Leading");
        }
        spans.push((length, style, caps));
    }
    if spans.is_empty() {
        report.approximated(
            "psd.text-style",
            Some(at),
            tr("The text styling could not be read; default styling was used."),
        );
        spans.push((units.len(), TextStyle::default(), false));
    }

    // Walk the characters and the runs together.
    let mut content = String::new();
    let mut out: Vec<TextRun> = Vec::new();
    let mut run = 0;
    let mut run_end = spans[0].0;
    let mut position = 0;
    for c in chars {
        while position >= run_end && run + 1 < spans.len() {
            run += 1;
            run_end = run_end.saturating_add(spans[run].0);
        }
        position += c.len_utf16();
        let (_, style, all_caps) = &spans[run];
        let start = content.len();
        match c {
            // Paragraph break, and Shift+Enter line break.
            '\r' | '\u{3}' => content.push('\n'),
            c if *all_caps => content.extend(c.to_uppercase()),
            c => content.push(c),
        }
        match out.last_mut() {
            Some(last) if last.style == *style => last.end = content.len(),
            _ => out.push(TextRun {
                start,
                end: content.len(),
                style: style.clone(),
            }),
        }
    }
    if content.is_empty() {
        return None;
    }
    if spans.iter().any(|s| s.2) {
        report.approximated(
            "psd.text-caps",
            Some(at),
            tr("The \"all caps\" setting was applied to the letters."),
        );
    }

    let paragraphs = engine.map_or(&[][..], |e| {
        e.array(&["EngineDict", "ParagraphRun", "RunArray"])
    });
    let justification = |p: &Data| {
        p.number(&["ParagraphSheet", "Properties", "Justification"])
            .unwrap_or(0.0) as i64
    };
    let first = paragraphs.first().map_or(0, justification);
    if paragraphs.iter().any(|p| justification(p) != first) {
        report.approximated(
            "psd.text-mixed-alignment",
            Some(at),
            tr("Paragraphs with different alignment were given the first one's."),
        );
    }
    let align = match first {
        1 => TextAlign::Right,
        2 => TextAlign::Center,
        3..=6 => TextAlign::Justify,
        _ => TextAlign::Left,
    };

    let shape = engine.and_then(|e| {
        e.array(&["EngineDict", "Rendered", "Shapes", "Children"])
            .first()
    });
    let mut frame = TextFrame::Point;
    let mut origin = Transform::IDENTITY;
    if let Some(shape) = shape
        && shape.number(&["ShapeType"]) == Some(1.0)
    {
        let b: Vec<f64> = shape
            .array(&["Cookie", "Photoshop", "BoxBounds"])
            .iter()
            .filter_map(|d| d.number(&[]))
            .collect();
        if let [left, top, right, bottom] = b[..] {
            // Ordinary text boxes start at the layer's own origin.
            if left.abs() > 1.0 || top.abs() > 1.0 {
                report.approximated(
                    "psd.text-on-path",
                    Some(at),
                    tr("Text that follows a path or shape was imported as a rectangular text box."),
                );
            }
            frame = TextFrame::Area {
                width: right - left,
                height: bottom - top,
            };
            origin = Transform::translate(left, top);
        }
    }

    let mut text = Text {
        content,
        runs: out,
        align,
        frame,
        line_height: leading,
        warp: None,
        gradient: None,
        path: None,
    };
    let mut placed = transform.then_inner(&origin);
    // A plain scale is folded into the sizes, so that the font size shown
    // matches what Photoshop shows.
    if placed.b == 0.0 && placed.c == 0.0 && placed.a > 0.0 && (placed.a - placed.d).abs() < 1e-6 {
        let s = placed.a;
        if (s - 1.0).abs() > 1e-9 {
            scale_text(&mut text, s);
            placed.a = 1.0;
            placed.d = 1.0;
        }
    }
    Some((text, placed))
}

fn scale_text(text: &mut Text, s: f64) {
    for run in &mut text.runs {
        run.style.size *= s;
        run.style.letter_spacing *= s;
        run.style.rise *= s;
        if let Some(stroke) = &mut run.style.stroke {
            stroke.width *= s;
        }
    }
    if let Some(h) = &mut text.line_height {
        *h *= s;
    }
    if let TextFrame::Area { width, height } = &mut text.frame {
        *width *= s;
        *height *= s;
    }
}

fn style(sheet: &Sheet<'_>, fonts: &[&str], report: &mut Report, at: At<'_>) -> (TextStyle, bool) {
    let index = sheet.number("Font").unwrap_or(0.0) as usize;
    let name = fonts
        .get(index)
        .copied()
        .filter(|n| !n.is_empty())
        .unwrap_or("sans-serif");
    let font = crate::fonts::parse(name);
    let mut size = sheet.number("FontSize").unwrap_or(12.0);
    let mut rise = sheet.number("BaselineShift").unwrap_or(0.0);
    // Superscript and subscript shrink the characters and move them by a
    // third of the size, as Photoshop does unless the file says otherwise.
    let position = sheet.number("FontBaseline").unwrap_or(0.0) as i64;
    if position == 1 || position == 2 {
        rise += if position == 1 { size } else { -size } / 3.0;
        size *= 0.583;
    }
    let stretched = |key| sheet.number(key).is_some_and(|v| (v - 1.0).abs() > 0.001);
    if stretched("HorizontalScale") || stretched("VerticalScale") {
        report.approximated(
            "psd.text-stretch",
            Some(at),
            tr("Stretched characters were imported at normal proportions."),
        );
    }
    let faux_bold = sheet.flag("FauxBold");
    if faux_bold {
        report.approximated(
            "psd.text-faux-bold",
            Some(at),
            tr("Faux bold became a bold font weight."),
        );
    }
    let caps = sheet.number("FontCaps").unwrap_or(0.0) as i64;
    if caps == 1 {
        report.approximated(
            "psd.text-small-caps",
            Some(at),
            tr("Small caps were not kept."),
        );
    }
    let filled = sheet.get("FillFlag").and_then(|d| d.bool(&[])) != Some(false);
    let stroked = sheet.flag("StrokeFlag");
    let stroke = sheet
        .color("StrokeColor")
        .filter(|_| stroked)
        .map(|color| TextStroke {
            color,
            width: sheet.number("OutlineWidth").unwrap_or(1.0),
        });
    let style = TextStyle {
        font_family: font.family,
        postscript_name: font.postscript_name.or_else(|| Some(name.to_string())),
        size,
        weight: if faux_bold {
            font.weight.unwrap_or(400).max(700)
        } else {
            font.weight.unwrap_or(400)
        },
        italic: font.italic.unwrap_or(false) || sheet.flag("FauxItalic"),
        color: filled.then(|| sheet.color("FillColor").unwrap_or(Color::BLACK)),
        stroke,
        letter_spacing: sheet.number("Tracking").unwrap_or(0.0) / 1000.0 * size,
        underline: sheet.flag("Underline"),
        strikethrough: sheet.flag("Strikethrough"),
        rise,
    };
    (style, caps == 2)
}
