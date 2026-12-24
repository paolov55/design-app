//! Editable text in a PSD: the "type tool" block of a layer. Its layout follows
//! what the `ag-psd` library writes, which Photoshop reads.

use std::fmt::Write;

/// Where the lines sit relative to their starting point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PsdAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Text that stays editable. The layer's pixels show until it is edited.
#[derive(Clone, Debug)]
pub struct PsdText {
    /// The lines as laid out, separated by `\n`.
    pub content: String,
    /// The font's PostScript name, such as "Inter-Bold".
    pub font: String,
    /// Font size in image pixels, at a transform that does not scale.
    pub size: f32,
    /// From one baseline to the next, in pixels.
    pub leading: f32,
    /// Extra space between letters, in thousandths of the font size.
    pub tracking: f32,
    pub underline: bool,
    pub strikethrough: bool,
    /// sRGB.
    pub color: [u8; 3],
    pub align: PsdAlign,
    /// `[a, b, c, d, tx, ty]`: places the first line's anchor (its left, middle
    /// or right end, on the baseline) at `tx, ty` of the image.
    pub transform: [f32; 6],
    /// Stretches with a font or color of their own, such as one word of a
    /// headline, one after the other from the start of `content`. Empty when
    /// all of it has `font` and `color`; what they leave at the end has them too.
    pub spans: Vec<PsdSpan>,
}

/// Part of a text that looks its own way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PsdSpan {
    /// How many characters of the content, line breaks included.
    pub chars: usize,
    /// PostScript name.
    pub font: String,
    /// sRGB.
    pub color: [u8; 3],
}

/// A stretch of the text as the file says it.
struct Run {
    /// In UTF-16 units.
    length: usize,
    /// Place in the font set.
    font: usize,
    color: [u8; 3],
}

/// The fonts of `text`, and its runs over `lines`, which ends in one `\r` more
/// than the content.
fn runs<'a>(text: &'a PsdText, lines: &str) -> (Vec<&'a str>, Vec<Run>) {
    let mut fonts = vec![text.font.as_str()];
    let mut runs: Vec<Run> = Vec::new();
    let mut units = lines.chars().map(char::len_utf16);
    let rest = PsdSpan {
        chars: usize::MAX,
        font: text.font.clone(),
        color: text.color,
    };
    for span in &text.spans {
        let length: usize = units.by_ref().take(span.chars).sum();
        if length == 0 {
            continue;
        }
        let font = match fonts.iter().position(|f| *f == span.font) {
            Some(at) => at,
            None => {
                fonts.push(&span.font);
                fonts.len() - 1
            }
        };
        runs.push(Run {
            length,
            font,
            color: span.color,
        });
    }
    let left: usize = units.take(rest.chars).sum();
    // What is left is the closing return and, without spans, all the text.
    match runs.last_mut() {
        Some(last) if left <= 1 => last.length += left,
        _ if left > 0 => runs.push(Run {
            length: left,
            font: 0,
            color: rest.color,
        }),
        _ => {}
    }
    (fonts, runs)
}

fn u16_be(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn u32_be(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

/// A string of a descriptor: its length, UTF-16 and a closing zero.
pub(crate) fn unicode(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    u32_be(out, units.len() as u32);
    for unit in units {
        u16_be(out, unit);
    }
}

/// A key or class: four bytes after a zero length, or a counted string.
fn id(out: &mut Vec<u8>, key: &str) {
    u32_be(out, if key.len() == 4 { 0 } else { key.len() as u32 });
    out.extend_from_slice(key.as_bytes());
}

pub(crate) enum Item<'a> {
    Text(&'a str),
    Enum(&'a str, &'a str),
    Long(i32),
    Double(f64),
    Bool(bool),
    Object(&'a str, Vec<(&'a str, Item<'a>)>),
    List(Vec<Item<'a>>),
    /// A number with its unit: `#Pxl`, `#Prc` or `#Ang`.
    Unit(&'a [u8; 4], f64),
    Data(&'a [u8]),
}

/// A descriptor with its version in front.
pub(crate) fn descriptor(out: &mut Vec<u8>, class: &str, items: &[(&str, Item<'_>)]) {
    u32_be(out, 16); // descriptor version
    object(out, class, items);
}

fn object(out: &mut Vec<u8>, class: &str, items: &[(&str, Item<'_>)]) {
    unicode(out, "");
    id(out, class);
    u32_be(out, items.len() as u32);
    for (key, item) in items {
        id(out, key);
        value(out, item);
    }
}

/// One value, with its type in front.
fn value(out: &mut Vec<u8>, item: &Item<'_>) {
    match item {
        Item::Text(text) => {
            out.extend_from_slice(b"TEXT");
            unicode(out, text);
        }
        Item::Enum(kind, value) => {
            out.extend_from_slice(b"enum");
            id(out, kind);
            id(out, value);
        }
        Item::Long(v) => {
            out.extend_from_slice(b"long");
            out.extend_from_slice(&v.to_be_bytes());
        }
        Item::Double(v) => {
            out.extend_from_slice(b"doub");
            out.extend_from_slice(&v.to_be_bytes());
        }
        Item::Bool(v) => {
            out.extend_from_slice(b"bool");
            out.push(u8::from(*v));
        }
        Item::Object(class, items) => {
            out.extend_from_slice(b"Objc");
            object(out, class, items);
        }
        Item::List(values) => {
            out.extend_from_slice(b"VlLs");
            u32_be(out, values.len() as u32);
            for item in values {
                value(out, item);
            }
        }
        Item::Unit(unit, v) => {
            out.extend_from_slice(b"UntF");
            out.extend_from_slice(*unit);
            out.extend_from_slice(&v.to_be_bytes());
        }
        Item::Data(data) => {
            out.extend_from_slice(b"tdta");
            u32_be(out, data.len() as u32);
            out.extend_from_slice(data);
        }
    }
}

/// A number as the text engine writes it: `1.0`, `.5`, `24.0`.
fn number(v: f32) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    if v.fract() == 0.0 {
        return format!("{v:.1}");
    }
    let text = format!("{v:.5}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text.strip_prefix("0.") {
        Some(rest) => format!(".{rest}"),
        None => text.replacen("-0.", "-.", 1),
    }
}

/// The text engine's data: nested dictionaries in a PostScript-like notation,
/// with strings in UTF-16.
#[derive(Default)]
struct Engine {
    out: Vec<u8>,
    depth: usize,
}

impl Engine {
    fn line(&mut self, text: &str) {
        self.out.extend(std::iter::repeat_n(b'\t', self.depth));
        self.out.extend_from_slice(text.as_bytes());
        self.out.push(b'\n');
    }

    fn string(&mut self, key: &str, value: &str) {
        self.out.extend(std::iter::repeat_n(b'\t', self.depth));
        let _ = write!(Bytes(&mut self.out), "/{key} (");
        let units = value.encode_utf16().flat_map(u16::to_be_bytes);
        for byte in [0xfe, 0xff].into_iter().chain(units) {
            if matches!(byte, b'(' | b')' | b'\\') {
                self.out.push(b'\\');
            }
            self.out.push(byte);
        }
        self.out.extend_from_slice(b")\n");
    }

    /// `/key << ... >>`, or a bare dictionary inside an array.
    fn dict(&mut self, key: &str, fill: impl FnOnce(&mut Self)) {
        if !key.is_empty() {
            self.line(&format!("/{key}"));
        }
        self.line("<<");
        self.depth += 1;
        fill(self);
        self.depth -= 1;
        self.line(">>");
    }

    fn array(&mut self, key: &str, fill: impl FnOnce(&mut Self)) {
        self.line(&format!("/{key} ["));
        fill(self);
        self.line("]");
    }

    fn values(&mut self, entries: &[(&str, &str)]) {
        for (key, value) in entries {
            self.line(&format!("/{key} {value}"));
        }
    }
}

struct Bytes<'a>(&'a mut Vec<u8>);

impl Write for Bytes<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

fn paragraph_properties(e: &mut Engine, justification: &str) {
    e.values(&[
        ("Justification", justification),
        ("FirstLineIndent", "0.0"),
        ("StartIndent", "0.0"),
        ("EndIndent", "0.0"),
        ("SpaceBefore", "0.0"),
        ("SpaceAfter", "0.0"),
        ("AutoHyphenate", "true"),
        ("HyphenatedWordSize", "6"),
        ("PreHyphen", "2"),
        ("PostHyphen", "2"),
        ("ConsecutiveHyphens", "8"),
        ("Zone", "36.0"),
        ("WordSpacing", "[ .8 1.0 1.33 ]"),
        ("LetterSpacing", "[ 0.0 0.0 0.0 ]"),
        ("GlyphSpacing", "[ 1.0 1.0 1.0 ]"),
        ("AutoLeading", "1.2"),
        ("LeadingType", "0"),
        ("Hanging", "false"),
        ("Burasagari", "false"),
        ("KinsokuOrder", "0"),
        ("EveryLineComposer", "false"),
    ]);
}

fn adjustments(e: &mut Engine) {
    e.dict("Adjustments", |e| {
        e.values(&[("Axis", "[ 1.0 0.0 1.0 ]"), ("XY", "[ 0.0 0.0 ]")]);
    });
}

fn color(e: &mut Engine, key: &str, rgb: [u8; 3]) {
    let [r, g, b] = rgb.map(|v| number(f32::from(v) / 255.0));
    e.dict(key, |e| {
        e.values(&[("Type", "1"), ("Values", &format!("[ 1.0 {r} {g} {b} ]"))]);
    });
}

/// Fonts and default styles, which the engine wants to find twice.
fn resources(e: &mut Engine, fonts: &[&str], justification: &str) {
    // Line breaking rules for Japanese text, which Photoshop expects.
    const HARD_NO_START: &str = "、。，．・：；？！ー―’”）〕］｝〉》」』】ヽヾゝゞ々ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ゛゜?!)]},.:;℃℉¢％‰";
    const SOFT_NO_START: &str = "、。，．・：；？！’”）〕］｝〉》」』】ヽヾゝゞ々";
    const HARD_NO_END: &str = "‘“（〔［｛〈《「『【([{￥＄£＠§〒＃";
    const SOFT_NO_END: &str = "‘“（〔［｛〈《「『【";
    e.array("KinsokuSet", |e| {
        for (name, no_start, no_end) in [
            ("PhotoshopKinsokuHard", HARD_NO_START, HARD_NO_END),
            ("PhotoshopKinsokuSoft", SOFT_NO_START, SOFT_NO_END),
        ] {
            e.dict("", |e| {
                e.string("Name", name);
                e.string("NoStart", no_start);
                e.string("NoEnd", no_end);
                e.string("Keep", "―‥");
                e.string("Hanging", "、。.,");
            });
        }
    });
    e.array("MojiKumiSet", |e| {
        for set in 1..=4 {
            e.dict("", |e| {
                e.string("InternalName", &format!("Photoshop6MojiKumiSet{set}"))
            });
        }
    });
    e.values(&[
        ("TheNormalStyleSheet", "0"),
        ("TheNormalParagraphSheet", "0"),
    ]);
    e.array("ParagraphSheetSet", |e| {
        e.dict("", |e| {
            e.string("Name", "Normal RGB");
            e.values(&[("DefaultStyleSheet", "0")]);
            e.dict("Properties", |e| paragraph_properties(e, justification));
        });
    });
    e.array("StyleSheetSet", |e| {
        e.dict("", |e| {
            e.string("Name", "Normal RGB");
            e.dict("StyleSheetData", |e| {
                e.values(&[
                    ("Font", "1"),
                    ("FontSize", "12.0"),
                    ("FauxBold", "false"),
                    ("FauxItalic", "false"),
                    ("AutoLeading", "true"),
                    ("Leading", "0.0"),
                    ("HorizontalScale", "1.0"),
                    ("VerticalScale", "1.0"),
                    ("Tracking", "0"),
                    ("AutoKerning", "true"),
                    ("Kerning", "0"),
                    ("BaselineShift", "0.0"),
                    ("FontCaps", "0"),
                    ("FontBaseline", "0"),
                    ("Underline", "false"),
                    ("Strikethrough", "false"),
                    ("Ligatures", "true"),
                    ("DLigatures", "false"),
                    ("BaselineDirection", "2"),
                    ("Tsume", "0.0"),
                    ("StyleRunAlignment", "2"),
                    ("Language", "0"),
                    ("NoBreak", "false"),
                ]);
                color(e, "FillColor", [0; 3]);
                color(e, "StrokeColor", [0; 3]);
                e.values(&[
                    ("FillFlag", "true"),
                    ("StrokeFlag", "false"),
                    ("FillFirst", "true"),
                    ("YUnderline", "1"),
                    ("OutlineWidth", "1.0"),
                    ("CharacterDirection", "0"),
                    ("HindiNumbers", "false"),
                    ("Kashida", "1"),
                    ("DiacriticPos", "2"),
                ]);
            });
        });
    });
    e.array("FontSet", |e| {
        // Photoshop's own placeholder comes first; runs use the ones after it.
        for name in ["AdobeInvisFont"].into_iter().chain(fonts.iter().copied()) {
            e.dict("", |e| {
                e.string("Name", name);
                e.values(&[("Script", "0"), ("FontType", "0"), ("Synthetic", "0")]);
            });
        }
    });
    e.values(&[
        ("SuperscriptSize", ".583"),
        ("SuperscriptPosition", ".333"),
        ("SubscriptSize", ".583"),
        ("SubscriptPosition", ".333"),
        ("SmallCapSize", ".7"),
    ]);
}

/// `lines` is the text with `\r` after every line, as Photoshop keeps it.
fn engine_data(text: &PsdText, lines: &str) -> Vec<u8> {
    let (fonts, style_runs) = runs(text, lines);
    let justification = match text.align {
        PsdAlign::Left => "0",
        PsdAlign::Right => "1",
        PsdAlign::Center => "2",
    };
    let paragraphs: Vec<String> = lines
        .split_inclusive('\r')
        .map(|line| line.encode_utf16().count().to_string())
        .collect();

    let mut e = Engine::default();
    e.line("");
    e.line("");
    e.dict("", |e| {
        e.dict("EngineDict", |e| {
            e.dict("Editor", |e| e.string("Text", lines));
            e.dict("ParagraphRun", |e| {
                e.dict("DefaultRunData", |e| {
                    e.dict("ParagraphSheet", |e| {
                        e.values(&[("DefaultStyleSheet", "0")]);
                        e.dict("Properties", |_| {});
                    });
                    adjustments(e);
                });
                e.array("RunArray", |e| {
                    for _ in &paragraphs {
                        e.dict("", |e| {
                            e.dict("ParagraphSheet", |e| {
                                e.values(&[("DefaultStyleSheet", "0")]);
                                e.dict("Properties", |e| paragraph_properties(e, justification));
                            });
                            adjustments(e);
                        });
                    }
                });
                let runs = format!("[ {} ]", paragraphs.join(" "));
                e.values(&[("RunLengthArray", &runs), ("IsJoinable", "1")]);
            });
            e.dict("StyleRun", |e| {
                e.dict("DefaultRunData", |e| {
                    e.dict("StyleSheet", |e| e.dict("StyleSheetData", |_| {}));
                });
                e.array("RunArray", |e| {
                    for run in &style_runs {
                        e.dict("", |e| {
                            e.dict("StyleSheet", |e| {
                                e.dict("StyleSheetData", |e| {
                                    e.values(&[
                                        ("Font", &(run.font + 1).to_string()),
                                        ("FontSize", &number(text.size)),
                                        ("AutoLeading", "false"),
                                        ("Leading", &number(text.leading)),
                                        ("Tracking", &format!("{}", text.tracking.round() as i32)),
                                        ("AutoKerning", "true"),
                                        ("Kerning", "0"),
                                    ]);
                                    for (key, on) in [
                                        ("Underline", text.underline),
                                        ("Strikethrough", text.strikethrough),
                                    ] {
                                        if on {
                                            e.values(&[(key, "true")]);
                                        }
                                    }
                                    color(e, "FillColor", run.color);
                                });
                            });
                        });
                    }
                });
                let lengths: Vec<String> =
                    style_runs.iter().map(|r| r.length.to_string()).collect();
                let lengths = format!("[ {} ]", lengths.join(" "));
                e.values(&[("RunLengthArray", &lengths), ("IsJoinable", "2")]);
            });
            e.dict("GridInfo", |e| {
                e.values(&[
                    ("GridIsOn", "false"),
                    ("ShowGrid", "false"),
                    ("GridSize", "18.0"),
                    ("GridLeading", "22.0"),
                ]);
                color(e, "GridColor", [0, 0, 255]);
                color(e, "GridLeadingFillColor", [0, 0, 255]);
                e.values(&[("AlignLineHeightToGridFlags", "false")]);
            });
            e.values(&[("AntiAlias", "4"), ("UseFractionalGlyphWidths", "true")]);
            e.dict("Rendered", |e| {
                e.values(&[("Version", "1")]);
                e.dict("Shapes", |e| {
                    e.values(&[("WritingDirection", "0")]);
                    e.array("Children", |e| {
                        // Point text: it never wraps, so the lines stay.
                        e.dict("", |e| {
                            e.values(&[("ShapeType", "0"), ("Procession", "0")]);
                            e.dict("Lines", |e| {
                                e.values(&[("WritingDirection", "0"), ("Children", "[ ]")]);
                            });
                            e.dict("Cookie", |e| {
                                e.dict("Photoshop", |e| {
                                    e.values(&[("ShapeType", "0"), ("PointBase", "[ 0.0 0.0 ]")]);
                                    e.dict("Base", |e| {
                                        e.values(&[
                                            ("ShapeType", "0"),
                                            ("TransformPoint0", "[ 1.0 0.0 ]"),
                                            ("TransformPoint1", "[ 0.0 1.0 ]"),
                                            ("TransformPoint2", "[ 0.0 0.0 ]"),
                                        ]);
                                    });
                                });
                            });
                        });
                    });
                });
            });
        });
        e.dict("ResourceDict", |e| resources(e, &fonts, justification));
        e.dict("DocumentResources", |e| resources(e, &fonts, justification));
    });
    e.out
}

/// The body of the layer's `TySh` block. The colors of `text` are those of the
/// file's color profile.
pub(crate) fn type_tool(text: &PsdText) -> Vec<u8> {
    let mut lines = text.content.replace("\r\n", "\r").replace('\n', "\r");
    let typed = lines.clone();
    lines.push('\r');

    let mut out = Vec::new();
    u16_be(&mut out, 1); // version
    for v in text.transform {
        out.extend_from_slice(&f64::from(v).to_be_bytes());
    }
    u16_be(&mut out, 50); // text version
    let engine = engine_data(text, &lines);
    descriptor(
        &mut out,
        "TxLr",
        &[
            ("Txt ", Item::Text(&typed)),
            ("textGridding", Item::Enum("textGridding", "None")),
            ("Ornt", Item::Enum("Ornt", "Hrzn")),
            ("AntA", Item::Enum("Annt", "antiAliasSharp")),
            ("TextIndex", Item::Long(0)),
            ("EngineData", Item::Data(&engine)),
        ],
    );
    u16_be(&mut out, 1); // warp version
    descriptor(
        &mut out,
        "warp",
        &[
            ("warpStyle", Item::Enum("warpStyle", "warpNone")),
            ("warpValue", Item::Double(0.0)),
            ("warpPerspective", Item::Double(0.0)),
            ("warpPerspectiveOther", Item::Double(0.0)),
            ("warpRotate", Item::Enum("Ornt", "Hrzn")),
        ],
    );
    out.extend_from_slice(&[0; 16]); // bounds, which Photoshop works out
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_the_engine_does() {
        for (value, text) in [
            (24.0, "24.0"),
            (0.5, ".5"),
            (-0.25, "-.25"),
            (10.0 / 255.0, ".03922"),
            (12.345, "12.345"),
            (f32::NAN, "0.0"),
        ] {
            assert_eq!(number(value), text);
        }
    }
}
