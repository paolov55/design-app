//! The words in a shape, with what they take from the layout, the master and
//! the presentation when they do not say it themselves.

use super::EMU_PER_PX;
use super::paint::{Fill, Palette};
use super::xml::{self, Node};
use crate::report::{At, Report};
use crate::types::*;
use tandem_i18n::tr;

/// Longest text kept of one box, in bytes.
const MAX_TEXT: usize = 100_000;

/// A point is 1/72 of an inch and a pixel 1/96.
const PX_PER_POINT: f64 = 96.0 / 72.0;

pub(super) struct Sources<'a> {
    /// Lists of paragraph styles by level (`a:lstStyle`), the strongest first.
    pub lists: Vec<Node<'a>>,
    /// The master's and the presentation's, which the shape's own theme style
    /// comes before.
    pub weak: Vec<Node<'a>>,
    /// The `a:bodyPr` of the shape and of what it is based on.
    pub bodies: Vec<Node<'a>>,
    /// The text color and font of the shape's theme style.
    pub color: Option<Color>,
    pub heading: bool,
    pub bold: bool,
    pub slide_number: usize,
}

/// The text of a box of `width` by `height`, and where its own box starts
/// inside it.
pub(super) fn read(
    body: Option<Node<'_>>,
    sources: &Sources<'_>,
    palette: Palette<'_>,
    (width, height): (f64, f64),
    report: &mut Report,
    at: At<'_>,
) -> Option<(Text, f64, f64)> {
    let body = body?;
    let setting = |name: &str| sources.bodies.iter().find_map(|b| xml::attr(*b, name));
    let inset = |name: &str, default: f64| {
        setting(name)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(default)
            / EMU_PER_PX
    };
    let fit = sources.bodies.iter().find_map(|b| {
        xml::elements(*b).find(|n| {
            matches!(
                n.tag_name().name(),
                "normAutofit" | "spAutoFit" | "noAutofit"
            )
        })
    });
    let shrink = fit
        .and_then(|f| xml::share(f, "fontScale"))
        .unwrap_or(1.0)
        .clamp(0.05, 1.0);
    let tighten = fit
        .and_then(|f| xml::share(f, "lnSpcReduction"))
        .unwrap_or(0.0)
        .clamp(0.0, 0.5);

    let mut content = String::new();
    let mut runs: Vec<TextRun> = Vec::new();
    let mut align: Option<TextAlign> = None;
    // The line spacing each paragraph with words asks for, and where in the
    // text it starts.
    let mut spacings: Vec<(Spacing, usize, usize)> = Vec::new();
    // The number each level of a numbered list has got to.
    let mut numbers = [0u32; 9];
    let mut spaced = false;
    // The gradient of each run that has words, if it has one.
    let mut gradients: Vec<Option<Paint>> = Vec::new();
    let paragraphs = xml::elements(body).filter(|n| n.tag_name().name() == "p");
    for (i, paragraph) in paragraphs.enumerate() {
        if content.len() >= MAX_TEXT {
            report.dropped(
                "pptx.long-text",
                Some(at),
                tr("Very long text was cut short."),
            );
            break;
        }
        let own = xml::child(paragraph, "pPr");
        let level = own
            .and_then(|p| xml::number(p, "lvl"))
            .unwrap_or(0.0)
            .clamp(0.0, 8.0) as usize;
        let strong: Vec<Node<'_>> = own
            .into_iter()
            .chain(sources.lists.iter().filter_map(|l| at_level(*l, level)))
            .collect();
        let weak: Vec<Node<'_>> = sources
            .weak
            .iter()
            .filter_map(|l| at_level(*l, level))
            .collect();
        let all = || strong.iter().chain(&weak).copied();

        let style = |run: Option<Node<'_>>| {
            let near: Vec<Node<'_>> = run
                .into_iter()
                .chain(strong.iter().filter_map(|p| xml::child(*p, "defRPr")))
                .collect();
            let far: Vec<Node<'_>> = weak
                .iter()
                .filter_map(|p| xml::child(*p, "defRPr"))
                .collect();
            run_style(&near, &far, sources, palette, shrink)
        };
        gradients.extend(xml::elements(paragraph).filter_map(|n| {
            xml::child(n, "t")?
                .text()
                .filter(|t| !t.trim().is_empty())?;
            let near: Vec<Node<'_>> = xml::child(n, "rPr")
                .into_iter()
                .chain(strong.iter().filter_map(|p| xml::child(*p, "defRPr")))
                .collect();
            Some(match filled(palette, &near) {
                // Across the box around the letters.
                Some(Fill::Gradient(g)) => palette.gradient(g, 1.0, 1.0),
                _ => None,
            })
        }));

        let pieces: Vec<(String, TextStyle)> = xml::elements(paragraph)
            .filter_map(|n| {
                let run = xml::child(n, "rPr");
                let (text, style) = match n.tag_name().name() {
                    "r" => (xml::child(n, "t")?.text().unwrap_or_default(), style(run)),
                    "fld" => {
                        let (mut style, mut caps) = style(run);
                        if xml::attr(n, "type") == Some("slidenum") {
                            caps = false;
                            style.small_caps = false;
                            return Some((sources.slide_number.to_string(), style, caps));
                        }
                        (
                            xml::child(n, "t")?.text().unwrap_or_default(),
                            (style, caps),
                        )
                    }
                    "br" => ("\n", style(run)),
                    _ => return None,
                };
                let (style, caps) = style;
                Some((text.to_string(), style, caps))
            })
            .map(|(text, style, caps): (String, TextStyle, bool)| {
                // Line ends inside a run would not be the file's paragraphs.
                let text = if text == "\n" {
                    text
                } else {
                    text.replace(['\r', '\n'], " ")
                };
                if caps {
                    (text.to_uppercase(), style)
                } else {
                    (text, style)
                }
            })
            .collect();

        if i > 0 {
            let before = runs.last().map(|r| r.style.clone());
            let before = before.unwrap_or_else(|| style(xml::child(paragraph, "endParaRPr")).0);
            push(&mut content, &mut runs, "\n", before);
        }
        let words = pieces.iter().any(|(text, _)| !text.trim().is_empty());
        if !words {
            for (text, style) in pieces {
                push(&mut content, &mut runs, &text, style);
            }
            continue;
        }

        let bullet = all().find_map(|p| {
            xml::elements(p).find(|n| {
                matches!(
                    n.tag_name().name(),
                    "buNone" | "buChar" | "buAutoNum" | "buBlip"
                )
            })
        });
        let marker = bullet.and_then(|b| match b.tag_name().name() {
            "buChar" => Some(match xml::attr(b, "char") {
                Some("-" | "–" | "—") => "– ".to_string(),
                _ => "• ".to_string(),
            }),
            "buBlip" => Some("• ".to_string()),
            "buAutoNum" => {
                let start = xml::number(b, "startAt")
                    .unwrap_or(1.0)
                    .clamp(1.0, 32_767.0) as u32;
                numbers[level] = if numbers[level] == 0 {
                    start
                } else {
                    numbers[level] + 1
                };
                let n = numbers[level];
                let letters = xml::attr(b, "type").is_some_and(|t| t.starts_with("alpha"));
                Some(if letters {
                    format!("{}. ", char::from(b'a' + ((n - 1) % 26) as u8))
                } else {
                    format!("{n}. ")
                })
            }
            _ => None,
        });
        if bullet.is_none_or(|b| b.tag_name().name() != "buAutoNum") {
            numbers[level..].fill(0);
        }
        let paragraph_align = match all().find_map(|p| xml::attr(p, "algn")) {
            Some("ctr") => TextAlign::Center,
            Some("r") => TextAlign::Right,
            Some("just" | "dist" | "justLow" | "thaiDist") => TextAlign::Justify,
            _ => TextAlign::Left,
        };
        // A sub-item sits further in. Centred and right-aligned lines have no
        // left edge to sit in from.
        let indent = if paragraph_align == TextAlign::Left {
            "    ".repeat(level)
        } else {
            String::new()
        };
        let start = content.len();
        let lead = indent + marker.as_deref().unwrap_or_default();
        if !lead.is_empty()
            && let Some((_, style)) = pieces.first()
        {
            push(&mut content, &mut runs, &lead, style.clone());
        }
        for (text, style) in pieces {
            push(&mut content, &mut runs, &text, style);
        }

        match align {
            None => align = Some(paragraph_align),
            Some(first) if first != paragraph_align => report.approximated(
                "pptx.text-alignment",
                Some(at),
                tr("Paragraphs aligned in different ways were aligned like the first."),
            ),
            _ => {}
        }
        let spacing = match all().find_map(|p| xml::child(p, "lnSpc")) {
            Some(n) => match xml::child(n, "spcPts").and_then(|p| xml::number(p, "val")) {
                Some(points) => Spacing::Fixed(points / 100.0 * PX_PER_POINT * shrink),
                None => Spacing::Lines(
                    xml::child(n, "spcPct")
                        .and_then(|p| xml::share(p, "val"))
                        .unwrap_or(1.0),
                ),
            },
            None => Spacing::Lines(1.0),
        };
        spacings.push((spacing, start, content.len() - start));
        spaced |= i > 0
            && all()
                .find_map(|p| xml::path(p, &["spcBef", "spcPts"]))
                .and_then(|p| xml::number(p, "val"))
                .is_some_and(|v| v > 400.0);
    }

    // A box has one line spacing: the one most of its letters have.
    let sizes = largest_sizes(&spacings, &runs);
    let spacing = usual_spacing(&spacings, &sizes);
    // Some writers leave a line empty by asking the next for twice the room or
    // more, which is put back as empty lines.
    if let Some(usual) = spacing {
        for (i, (own, start, _)) in spacings.iter().enumerate().skip(1).rev() {
            // Under a larger line the room is wider without a line being left.
            let lines = lines_in(*own, usual).filter(|_| sizes[i] == sizes[i - 1]);
            let Some(lines) = lines else {
                continue;
            };
            let more = "\n".repeat(lines - 1);
            content.insert_str(*start, &more);
            for run in &mut runs {
                if run.start >= *start {
                    run.start += more.len();
                }
                if run.end >= *start {
                    run.end += more.len();
                }
            }
        }
    }

    // Empty lines at the end only make the box taller.
    let kept = content.trim_end().len();
    content.truncate(kept);
    runs.retain(|r| r.start < kept);
    for run in &mut runs {
        run.end = run.end.min(kept);
    }
    if content.trim().is_empty() {
        return None;
    }
    if spaced {
        report.approximated(
            "pptx.paragraph-spacing",
            Some(at),
            tr("Extra space between paragraphs was not kept."),
        );
    }
    if setting("vert").is_some_and(|v| v != "horz") {
        report.approximated(
            "pptx.vertical-text",
            Some(at),
            tr("Text written downwards reads across."),
        );
    }

    // The size most of the letters have, which the line spacing is a share of.
    let size = runs
        .iter()
        .max_by_key(|r| {
            runs.iter()
                .filter(|other| other.style.size == r.style.size)
                .map(|other| other.end - other.start)
                .sum::<usize>()
        })
        .map_or(18.0 * PX_PER_POINT, |r| r.style.size);
    let line_height = match spacing.unwrap_or(Spacing::Lines(1.0)) {
        Spacing::Fixed(px) => Some(px),
        Spacing::Lines(share) => {
            let share = share - tighten;
            ((share - 1.0).abs() > 0.001).then_some(size * 1.2 * share)
        }
    };

    let (left, right) = (inset("lIns", 91_440.0), inset("rIns", 91_440.0));
    let (top, bottom) = (inset("tIns", 45_720.0), inset("bIns", 45_720.0));
    let align = align.unwrap_or_default();
    // Fonts differ a little from the writer's, and a word that no longer fits
    // would move to a line of its own.
    let slack = (size * 0.25).max(2.0);
    let inner = (width - left - right).max(1.0);
    let wide = if setting("wrap") == Some("none") {
        let longest = content
            .lines()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0);
        inner.max(longest as f64 * size)
    } else {
        inner + slack
    };
    let x = left
        + match align {
            TextAlign::Center => (inner - wide) / 2.0,
            TextAlign::Right => inner - wide,
            _ => 0.0,
        };
    let anchor = match setting("anchor") {
        Some("ctr") => TextAnchor::Middle,
        Some("b") => TextAnchor::Bottom,
        _ => TextAnchor::Top,
    };
    // One gradient over all the letters can be kept.
    let first = gradients.first().cloned().flatten();
    let shared = first.filter(|g| gradients.iter().all(|other| other.as_ref() == Some(g)));
    if shared.is_none() && gradients.iter().any(Option::is_some) {
        report.approximated(
            "pptx.text-gradient",
            Some(at),
            tr("A gradient on text became a single colour"),
        );
    }
    let text = Text {
        content,
        runs,
        align,
        frame: TextFrame::Area {
            width: wide,
            height: (height - top - bottom).max(0.0),
        },
        anchor,
        line_height,
        warp: None,
        gradient: shared.map(|paint| TextGradient { paint, boxed: true }),
        path: None,
    };
    Some((text, x, top))
}

/// The largest size in each paragraph.
fn largest_sizes(spacings: &[(Spacing, usize, usize)], runs: &[TextRun]) -> Vec<f64> {
    spacings
        .iter()
        .map(|(_, start, letters)| {
            runs.iter()
                .filter(|r| r.start < start + letters && r.end > *start)
                .fold(0.0, |most, r| r.style.size.max(most))
        })
        .collect()
}

/// The spacing most letters have; the first of them where two are level.
fn usual_spacing(spacings: &[(Spacing, usize, usize)], sizes: &[f64]) -> Option<Spacing> {
    let letters_of = |size: f64| -> usize {
        spacings
            .iter()
            .zip(sizes)
            .filter(|(_, s)| **s == size)
            .map(|(p, _)| p.2)
            .sum()
    };
    let size = sizes.iter().copied().max_by_key(|s| letters_of(*s))?;
    // The room above a line belongs to its own size and the one before it, so
    // it says most between two lines of the size most letters have.
    let between = |i: usize| i > 0 && sizes[i] == size && sizes[i - 1] == size;
    let any = (0..spacings.len()).any(between);
    let mut totals: Vec<(Spacing, usize)> = Vec::new();
    for (i, (spacing, _, letters)) in spacings.iter().enumerate() {
        if any && !between(i) {
            continue;
        }
        match totals.iter_mut().find(|t| t.0 == *spacing) {
            Some(total) => total.1 += letters,
            None => totals.push((*spacing, *letters)),
        }
    }
    // A gap of whole lines speaks for the single line it is made of.
    for i in 0..totals.len() {
        let single = totals
            .iter()
            .position(|(one, _)| lines_in(totals[i].0, *one).is_some());
        if let Some(single) = single {
            totals[single].1 += totals[i].1;
            totals[i].1 = 0;
        }
    }
    // Reversed, so that of two with as many letters the first wins.
    totals.into_iter().rev().max_by_key(|t| t.1).map(|t| t.0)
}

/// How many lines of `one` make up `gap`, where it is two or more of them.
fn lines_in(gap: Spacing, one: Spacing) -> Option<usize> {
    let (Spacing::Fixed(gap), Spacing::Fixed(one)) = (gap, one) else {
        return None;
    };
    let lines = (gap / one).round();
    (one > 0.0 && (2.0..=8.0).contains(&lines) && (gap / one - lines).abs() < 0.03)
        .then_some(lines as usize)
}

#[derive(Clone, Copy, PartialEq)]
enum Spacing {
    /// A number of single lines.
    Lines(f64),
    /// Pixels from one baseline to the next.
    Fixed(f64),
}

/// The settings of a list of paragraph styles for one level.
fn at_level<'a>(list: Node<'a>, level: usize) -> Option<Node<'a>> {
    xml::child(list, &format!("lvl{}pPr", level + 1)).or_else(|| xml::child(list, "defPPr"))
}

/// The first fill any of `nodes` asks for.
fn filled<'a>(palette: Palette<'_>, nodes: &[Node<'a>]) -> Option<Fill<'a>> {
    nodes.iter().find_map(|n| palette.fill(*n))
}

/// Adds text after what is there, in the same run where the style matches.
fn push(content: &mut String, runs: &mut Vec<TextRun>, text: &str, style: TextStyle) {
    let start = content.len();
    content.push_str(text);
    match runs.last_mut() {
        Some(last) if last.style == style => last.end = content.len(),
        _ => runs.push(TextRun {
            start,
            end: content.len(),
            style,
        }),
    }
}

/// The style of a run, from what it says itself (`near`, strongest first) and
/// from the master and presentation (`far`). Also whether it is all capitals.
fn run_style(
    near: &[Node<'_>],
    far: &[Node<'_>],
    sources: &Sources<'_>,
    palette: Palette<'_>,
    shrink: f64,
) -> (TextStyle, bool) {
    let all = || near.iter().chain(far).copied();
    let value = |name: &str| all().find_map(|n| xml::attr(n, name));
    let number = |name: &str| all().find_map(|n| xml::number(n, name));
    let color = match filled(palette, near) {
        Some(Fill::Empty) => None,
        Some(Fill::Solid(color)) => Some(color),
        Some(Fill::Gradient(g)) => xml::path(g, &["gsLst", "gs"]).and_then(|s| palette.color(s)),
        _ => sources.color.or_else(|| match filled(palette, far) {
            Some(Fill::Solid(color)) => Some(color),
            _ => palette.theme_color("tx1"),
        }),
    };
    let typeface = all()
        .find_map(|n| xml::child(n, "latin").and_then(|f| xml::attr(f, "typeface")))
        .filter(|f| !f.is_empty());
    let theme = palette.theme;
    let family = match typeface {
        Some(f) if f.starts_with("+mj") => theme.major_font.as_str(),
        Some(f) if f.starts_with("+mn") => theme.minor_font.as_str(),
        Some(f) => f,
        None if sources.heading => theme.major_font.as_str(),
        None => theme.minor_font.as_str(),
    };
    let (family, weight, slanted) = family_and_style(family);
    let flag = |name: &str| value(name).map(xml::flag);
    let bold = flag("b").unwrap_or(sources.bold);
    let mut size =
        number("sz").unwrap_or(1800.0).clamp(100.0, 400_000.0) / 100.0 * PX_PER_POINT * shrink;
    let baseline = number("baseline").unwrap_or(0.0) / 100_000.0;
    let rise = size * baseline.clamp(-1.0, 1.0);
    if baseline != 0.0 {
        size *= 0.66;
    }
    let stroke = near
        .iter()
        .find_map(|n| xml::child(*n, "ln"))
        .and_then(|line| palette.stroke(Some(line), None))
        .and_then(|s| match s.paint {
            Paint::Solid(color) => Some(TextStroke {
                color,
                width: s.width,
            }),
            _ => None,
        });
    let style = TextStyle {
        font_family: if family.is_empty() {
            "Calibri".into()
        } else {
            family
        },
        postscript_name: None,
        size,
        weight: weight.unwrap_or(if bold { 700 } else { 400 }),
        italic: flag("i").unwrap_or(slanted),
        color,
        stroke,
        letter_spacing: number("spc").unwrap_or(0.0).clamp(-10_000.0, 100_000.0) / 100.0
            * PX_PER_POINT
            * shrink,
        underline: value("u").is_some_and(|u| u != "none"),
        strikethrough: value("strike").is_some_and(|s| s != "noStrike"),
        rise,
        small_caps: value("cap") == Some("small"),
        no_ligatures: false,
    };
    (style, value("cap") == Some("all"))
}

/// Canva and others name the weight as part of the family, such as "Open Sans
/// Bold".
fn family_and_style(name: &str) -> (String, Option<u16>, bool) {
    let mut name = name.trim();
    let mut italic = false;
    for word in [" Italics", " Italic"] {
        if let Some(rest) = name.strip_suffix(word) {
            (name, italic) = (rest, true);
        }
    }
    const WEIGHTS: &[(&str, u16)] = &[
        (" Thin", 100),
        (" Extra Light", 200),
        (" ExtraLight", 200),
        (" Ultra-Light", 200),
        (" Light", 300),
        (" Regular", 400),
        (" Medium", 500),
        (" Semi-Bold", 600),
        (" Semi Bold", 600),
        (" SemiBold", 600),
        (" Extra Bold", 800),
        (" ExtraBold", 800),
        (" Ultra-Bold", 800),
        (" Bold", 700),
        (" Heavy", 900),
    ];
    for (word, weight) in WEIGHTS {
        if let Some(rest) = name.strip_suffix(word) {
            return (rest.to_string(), Some(*weight), italic);
        }
    }
    (name.to_string(), None, italic)
}
