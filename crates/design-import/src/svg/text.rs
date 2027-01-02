//! `<text>` and `<tspan>`.
//!
//! SVG places pieces of text one by one and has no notion of a paragraph, so
//! lines are reconstructed from the positions.

use super::style::{Style, props};
use super::units::{Axis, length};
use super::{Ctx, Importer};
use crate::bidi;
use crate::report::At;
use crate::types::*;
use roxmltree::Node;
use tandem_i18n::tr;

const MAX_TEXT_BYTES: usize = 200_000;
const MAX_DEPTH: usize = 32;

/// A run of characters with one style.
struct Piece {
    text: String,
    style: Style,
    /// Set when the file positions this piece explicitly.
    x: Option<f64>,
    y: f64,
}

#[derive(Default)]
struct Cursor {
    x: Option<f64>,
    y: f64,
    bytes: usize,
}

struct Line {
    x: f64,
    y: f64,
    /// Each stretch with its style and how far above the baseline it sits.
    spans: Vec<(String, Style, f64)>,
}

impl<'a> Importer<'a> {
    pub(super) fn text_layers(
        &mut self,
        node: Node<'a, 'a>,
        ctx: &Ctx,
        mut layer: Layer,
        at_path: &str,
    ) -> Option<Layer> {
        let at = At {
            id: layer.id,
            path: at_path,
        };
        let mut pieces = Vec::new();
        let mut cursor = Cursor::default();
        if let Some((child, path)) = self.line_followed(node, ctx, at) {
            let p = props(child, &self.sheet);
            let style = ctx.style.inherit(&p, ctx.viewport);
            self.collect_text(child, ctx, &style, &mut cursor, &mut pieces, 0, at);
            normalize_whitespace(&mut pieces);
            return self.text_along(path, pieces, ctx, layer, at);
        }
        self.collect_text(node, ctx, &ctx.style, &mut cursor, &mut pieces, 0, at);
        normalize_whitespace(&mut pieces);
        let lines = self.split_lines(pieces, at);
        if lines.is_empty() {
            return None;
        }

        let content_preview: String = lines[0].spans.iter().map(|s| s.0.as_str()).collect();
        if layer.name.is_empty() {
            layer.name = content_preview.trim().chars().take(40).collect();
        }
        let align = lines[0].spans[0].1.anchor;
        let same_x = lines.iter().all(|l| (l.x - lines[0].x).abs() < 0.5);

        if same_x {
            let lines = with_empty_lines(lines);
            let gaps: Vec<f64> = lines.windows(2).map(|w| w[1].y - w[0].y).collect();
            let line_height =
                (!gaps.is_empty()).then(|| gaps.iter().sum::<f64>() / gaps.len() as f64);
            if let Some(h) = line_height
                && gaps.iter().any(|g| (g - h).abs() > 0.5)
            {
                self.report.approximated(
                    "svg.text-line-spacing",
                    Some(at),
                    tr("Uneven line spacing was averaged."),
                );
            }
            let (x, y) = (lines[0].x, lines[0].y);
            let text = self.build_text(&lines, align, line_height, ctx, at);
            layer.transform = ctx.transform.then_inner(&Transform::translate(x, y));
            layer.kind = LayerKind::Text(text);
            return Some(layer);
        }

        // Lines start at different places (centered by hand, for example), so
        // one text box could not reproduce them. Keep every line where it is.
        self.report.approximated(
            "svg.text-split-lines",
            Some(at),
            tr("Lines start at different positions, so each line is its own text layer."),
        );
        let mut children = Vec::new();
        for line in &lines {
            let id = self.new_id();
            let name: String = line
                .spans
                .iter()
                .map(|s| s.0.as_str())
                .collect::<String>()
                .trim()
                .chars()
                .take(40)
                .collect();
            let text = self.build_text(
                std::slice::from_ref(line),
                line.spans[0].1.anchor,
                None,
                ctx,
                at,
            );
            let mut child = super::blank_layer(id, name);
            child.visible = layer.visible;
            child.transform = ctx
                .transform
                .then_inner(&Transform::translate(line.x, line.y));
            child.kind = LayerKind::Text(text);
            children.push(child);
        }
        layer.transform = ctx.transform;
        layer.kind = LayerKind::Group(Group {
            children,
            artboard: None,
            pass_through: false,
        });
        Some(layer)
    }

    /// The `textPath` that holds all of a text's words, and its line.
    fn line_followed(
        &mut self,
        node: Node<'a, 'a>,
        ctx: &Ctx,
        at: At<'_>,
    ) -> Option<(Node<'a, 'a>, TextOnPath)> {
        let mut inside = node.children().filter(|c| {
            if c.is_element() {
                !matches!(c.tag_name().name(), "title" | "desc")
            } else {
                c.text().is_some_and(|t| !t.trim().is_empty())
            }
        });
        let child = inside.next()?;
        if child.tag_name().name() != "textPath" || inside.next().is_some() {
            return None;
        }
        // A line of its own wins over one that is referred to.
        let (geometry, transform) = match child.attribute("path") {
            Some(d) => {
                let (segments, _) = super::geometry::path(d);
                (
                    (segments.len() > 1).then_some(Geometry::Path(segments))?,
                    Transform::IDENTITY,
                )
            }
            None => {
                let id = super::href(child)?.trim().strip_prefix('#')?;
                let target = self.ids.get(id).copied()?;
                let geometry = self.geometry(target, &ctx.style, ctx.viewport, at)?;
                let transform = target
                    .attribute("transform")
                    .and_then(super::parse_transform)
                    .unwrap_or(Transform::IDENTITY);
                (geometry, transform)
            }
        };
        let start = child.attribute("startOffset").map(str::trim);
        let (offset, relative) = match start.and_then(|v| v.strip_suffix('%')) {
            Some(percent) => (percent.trim().parse::<f64>().unwrap_or(0.0) / 100.0, true),
            None => (
                start
                    .and_then(|v| length(v, Axis::Other, ctx.viewport, ctx.style.font_size))
                    .unwrap_or(0.0),
                false,
            ),
        };
        let path = TextOnPath {
            geometry,
            transform,
            offset: if offset.is_finite() { offset } else { 0.0 },
            relative,
            flip: child.attribute("side") == Some("right"),
        };
        Some((child, path))
    }

    /// One line of words that follows `path`.
    fn text_along(
        &mut self,
        path: TextOnPath,
        pieces: Vec<Piece>,
        ctx: &Ctx,
        mut layer: Layer,
        at: At<'_>,
    ) -> Option<Layer> {
        // Positions inside the text do not move it off its line.
        let line = Line {
            x: 0.0,
            y: 0.0,
            spans: pieces
                .into_iter()
                .filter(|p| !p.text.is_empty())
                .map(|p| (p.text, p.style, 0.0))
                .collect(),
        };
        let align = line.spans.first()?.1.anchor;
        if line.spans.iter().all(|s| s.0.trim().is_empty()) {
            return None;
        }
        if layer.name.is_empty() {
            let words: String = line.spans.iter().map(|s| s.0.as_str()).collect();
            layer.name = words.trim().chars().take(40).collect();
        }
        let mut text = self.build_text(std::slice::from_ref(&line), align, None, ctx, at);
        text.path = Some(path);
        layer.transform = ctx.transform;
        layer.kind = LayerKind::Text(text);
        Some(layer)
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_text(
        &mut self,
        node: Node<'a, 'a>,
        ctx: &Ctx,
        style: &Style,
        cursor: &mut Cursor,
        pieces: &mut Vec<Piece>,
        depth: usize,
        at: At<'_>,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        let first = |this: &mut Self, name: &str, axis: Axis| -> Option<f64> {
            let mut values = node
                .attribute(name)?
                .split([',', ' ', '\t', '\n', '\r'])
                .filter(|v| !v.is_empty());
            let v = values.next()?;
            if values.next().is_some() {
                this.report.approximated(
                    "svg.text-glyph-positions",
                    Some(at),
                    tr("Positions of individual letters were not kept."),
                );
            }
            length(v, axis, ctx.viewport, style.font_size)
        };
        if let Some(x) = first(self, "x", Axis::X) {
            cursor.x = Some(x);
        }
        if let Some(y) = first(self, "y", Axis::Y) {
            cursor.y = y;
        }
        if let Some(dx) = first(self, "dx", Axis::X)
            && dx != 0.0
        {
            match &mut cursor.x {
                Some(x) => *x += dx,
                None => self.report.approximated(
                    "svg.text-glyph-positions",
                    Some(at),
                    tr("A horizontal text offset was not kept."),
                ),
            }
        }
        if let Some(dy) = first(self, "dy", Axis::Y) {
            cursor.y += dy;
        }
        if node.has_attribute("rotate") || node.has_attribute("textLength") {
            self.report.approximated(
                "svg.text-adjustments",
                Some(at),
                tr("Rotated letters or a forced text width were not kept."),
            );
        }

        for child in node.children() {
            if cursor.bytes >= MAX_TEXT_BYTES {
                self.report.dropped(
                    "svg.text-too-long",
                    Some(at),
                    tr("Very long text was cut off."),
                );
                return;
            }
            if child.is_text() {
                let text = child.text().unwrap_or_default();
                if text.is_empty() {
                    continue;
                }
                let mut end = text.len().min(MAX_TEXT_BYTES - cursor.bytes);
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                cursor.bytes += end.max(1);
                // Indentation between tags must not use up a pending position.
                let blank = !style.preserve_space && text.trim().is_empty();
                pieces.push(Piece {
                    text: text[..end].to_string(),
                    style: style.clone(),
                    x: if blank { None } else { cursor.x.take() },
                    y: if blank { f64::NAN } else { cursor.y },
                });
            } else if child.is_element() {
                match child.tag_name().name() {
                    "tspan" | "a" | "textPath" => {
                        if child.tag_name().name() == "textPath" {
                            self.report.approximated(
                                "svg.text-on-path",
                                Some(at),
                                tr("Text along a path was imported as straight text."),
                            );
                        }
                        let p = props(child, &self.sheet);
                        if p.get("display") == Some(&"none") {
                            continue;
                        }
                        let child_style = style.inherit(&p, ctx.viewport);
                        self.collect_text(child, ctx, &child_style, cursor, pieces, depth + 1, at);
                    }
                    "title" | "desc" => {}
                    _ => self.report.dropped(
                        "svg.text-content",
                        Some(at),
                        tr("Some content inside the text was not imported."),
                    ),
                }
            }
        }
    }

    fn split_lines(&mut self, pieces: Vec<Piece>, at: At<'_>) -> Vec<Line> {
        let mut lines: Vec<Line> = Vec::new();
        let mut force_break = false;
        // Baseline of whitespace-only pieces is unknown: they stay on the line.
        for piece in pieces {
            for (i, part) in piece.text.split('\n').enumerate() {
                let explicit_break = i > 0;
                if explicit_break {
                    force_break = true;
                }
                if part.is_empty() {
                    continue;
                }
                let size = piece.style.font_size.max(1.0);
                let new_line = match lines.last() {
                    None => true,
                    Some(line) => {
                        // Without an x of its own a piece carries on where
                        // the last one ended, so a smaller shift than a line
                        // only raises or lowers it, as with the cents of a
                        // price.
                        let reach = if piece.x.is_some() {
                            size * 0.5
                        } else {
                            line.spans
                                .iter()
                                .map(|s| s.1.font_size)
                                .fold(size, f64::max)
                                * 0.9
                        };
                        force_break || (piece.y.is_finite() && (piece.y - line.y).abs() > reach)
                    }
                };
                if new_line {
                    let previous = lines.last().map(|l| (l.x, l.y));
                    let x = piece.x.or(previous.map(|p| p.0)).unwrap_or(0.0);
                    let mut y = if piece.y.is_finite() { piece.y } else { 0.0 };
                    if let Some((_, previous_y)) = previous
                        && force_break
                        && (y - previous_y).abs() <= size * 0.5
                    {
                        y = previous_y + size * 1.2;
                    }
                    if previous.is_some() && piece.x.is_none() && !force_break {
                        self.report.approximated(
                            "svg.text-glyph-positions",
                            Some(at),
                            tr("A new line had no horizontal position; it starts like the line above."),
                        );
                    }
                    lines.push(Line {
                        x,
                        y,
                        spans: Vec::new(),
                    });
                    force_break = false;
                } else if let Some(x) = piece.x
                    && i == 0
                    && let Some(line) = lines.last_mut()
                {
                    let leftwards = line
                        .spans
                        .iter()
                        .map(|s| s.0.as_str())
                        .chain([part])
                        .any(|t| t.chars().any(bidi::is_right_to_left));
                    // Writing that reads leftwards is often placed word by
                    // word from its right end; the line starts at the leftmost.
                    if leftwards && piece.style.anchor == TextAlign::Left {
                        line.x = line.x.min(x);
                    } else {
                        self.report.approximated(
                            "svg.text-glyph-positions",
                            Some(at),
                            tr("Manual spacing within a line was not kept."),
                        );
                    }
                }
                if let Some(line) = lines.last_mut() {
                    let rise = if piece.y.is_finite() && (piece.y - line.y).abs() > 0.01 {
                        line.y - piece.y
                    } else {
                        0.0
                    };
                    line.spans
                        .push((part.to_string(), piece.style.clone(), rise));
                }
            }
        }
        // Indentation between positioned pieces must not leave trailing spaces.
        for line in &mut lines {
            while let Some((text, style, _)) = line.spans.last_mut() {
                if style.preserve_space || !text.ends_with(' ') {
                    break;
                }
                text.pop();
                if text.is_empty() {
                    line.spans.pop();
                }
            }
        }
        lines.retain(|l| !l.spans.is_empty());
        lines
    }

    fn build_text(
        &mut self,
        lines: &[Line],
        align: TextAlign,
        line_height: Option<f64>,
        ctx: &Ctx,
        at: At<'_>,
    ) -> Text {
        let mut content = String::new();
        let mut runs: Vec<TextRun> = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                content.push('\n');
                if let Some(run) = runs.last_mut() {
                    run.end = content.len();
                }
            }
            for (text, style, rise) in &line.spans {
                let start = content.len();
                content.push_str(text);
                let mut style = self.text_style(style, ctx, at);
                style.rise = *rise;
                match runs.last_mut() {
                    Some(run) if run.style == style => run.end = content.len(),
                    _ => runs.push(TextRun {
                        start,
                        end: content.len(),
                        style,
                    }),
                }
            }
        }
        Text {
            content,
            runs,
            align,
            frame: TextFrame::Point,
            line_height,
            warp: None,
            anchor: Default::default(),
            gradient: self.fill_of_all(lines, ctx, at),
            path: None,
        }
    }

    /// The gradient that fills the whole text, moved to its local space,
    /// whose origin is where the first line is anchored.
    fn fill_of_all(&mut self, lines: &[Line], ctx: &Ctx, at: At<'_>) -> Option<TextGradient> {
        let mut spans = lines
            .iter()
            .flat_map(|l| &l.spans)
            .filter(|(text, ..)| !text.trim().is_empty());
        let first = &spans.next()?.1;
        let mut found = self.text_gradient(&first.fill, first.fill_opacity, first, ctx);
        // Some writers give each line a gradient of its own, all alike.
        let same = spans.all(|(_, s, _)| {
            s.fill == first.fill
                || (found.is_some() && self.text_gradient(&s.fill, s.fill_opacity, s, ctx) == found)
        });
        if !same {
            found = None;
        }
        let painted = lines
            .iter()
            .flat_map(|l| &l.spans)
            .any(|(_, s, _)| matches!(s.fill, super::style::PaintRef::Url(..)));
        match &mut found {
            Some(gradient) if !gradient.boxed => {
                let back = Transform::translate(-lines[0].x, -lines[0].y);
                if let Paint::LinearGradient { transform, .. }
                | Paint::RadialGradient { transform, .. } = &mut gradient.paint
                {
                    *transform = back.then_inner(transform);
                }
            }
            None if painted => self.report.approximated(
                "svg.text-gradient",
                Some(at),
                tr("A gradient or pattern on text became a single color."),
            ),
            _ => {}
        }
        found
    }

    fn text_style(&mut self, style: &Style, ctx: &Ctx, at: At<'_>) -> TextStyle {
        let font = crate::fonts::parse(&style.font_family);
        let fill = self.resolve_paint(&style.fill, style.fill_opacity, style, None, ctx, at);
        let color = match &fill {
            None => None,
            Some(Paint::Solid(c)) => Some(*c),
            Some(Paint::LinearGradient { stops, .. } | Paint::RadialGradient { stops, .. }) => {
                stops.first().map(|s| s.color)
            }
            // `resolve_paint` makes no tiles.
            Some(Paint::Pattern { .. }) => None,
        };
        // Whether a gradient is kept is settled for the text as a whole.
        let color = color.or_else(|| match &style.fill {
            super::style::PaintRef::Url(..) => {
                Some(self.first_stop(&style.fill).unwrap_or(Color::BLACK))
            }
            _ => None,
        });
        let stroke = self
            .resolve_paint(&style.stroke, style.stroke_opacity, style, None, ctx, at)
            .and_then(|p| match p {
                Paint::Solid(color) => Some(TextStroke {
                    color,
                    width: style.stroke_width,
                }),
                _ => None,
            });
        TextStyle {
            font_family: font.family,
            postscript_name: font.postscript_name,
            size: style.font_size,
            weight: match font.weight {
                Some(w) if style.font_weight == 400 => w,
                _ => style.font_weight,
            },
            italic: style.italic || font.italic == Some(true),
            color,
            stroke,
            letter_spacing: style.letter_spacing,
            underline: style.underline,
            strikethrough: style.strikethrough,
            rise: 0.0,
            small_caps: false,
            no_ligatures: false,
        }
    }

    /// First stop color of the gradient a paint points to.
    fn first_stop(&self, paint: &super::style::PaintRef) -> Option<Color> {
        let super::style::PaintRef::Url(id, _) = paint else {
            return None;
        };
        let mut node = *self.ids.get(id.as_str())?;
        for _ in 0..16 {
            if let Some(stop) = node.children().find(|c| c.tag_name().name() == "stop") {
                let p = props(stop, &self.sheet);
                return p.get("stop-color").and_then(|v| super::style::color(v));
            }
            node = *self.ids.get(super::href(node)?.strip_prefix('#')?)?;
        }
        None
    }
}

/// Applies the white-space rules across all pieces and drops empty ones.
/// Puts back the lines left empty, which a file that places each line only
/// shows as a wider gap.
fn with_empty_lines(lines: Vec<Line>) -> Vec<Line> {
    let usual = lines
        .windows(2)
        .map(|w| w[1].y - w[0].y)
        .filter(|gap| *gap > 0.0)
        .fold(f64::INFINITY, f64::min);
    // A whole number of the usual gap, or the spacing is merely uneven.
    let skipped = |gap: f64| {
        let steps = (gap / usual).round();
        let whole = (gap - steps * usual).abs() < (usual * 0.03).max(0.5);
        (whole && (2.0..=8.0).contains(&steps)).then_some(steps as usize - 1)
    };
    if !usual.is_finite()
        || !lines.windows(2).all(|w| {
            let gap = w[1].y - w[0].y;
            (gap - usual).abs() < (usual * 0.03).max(0.5) || skipped(gap).is_some()
        })
    {
        return lines;
    }
    let mut out: Vec<Line> = Vec::with_capacity(lines.len());
    for line in lines {
        if let Some(last) = out.last() {
            let (x, y) = (last.x, last.y);
            for i in 0..skipped(line.y - y).unwrap_or(0) {
                out.push(Line {
                    x,
                    y: y + usual * (i + 1) as f64,
                    spans: Vec::new(),
                });
            }
        }
        out.push(line);
    }
    out
}

fn normalize_whitespace(pieces: &mut Vec<Piece>) {
    let mut after_space = true;
    for piece in pieces.iter_mut() {
        let style = &piece.style;
        if style.preserve_space {
            let newlines = style.preserve_newlines;
            piece.text = piece
                .text
                .replace("\r\n", "\n")
                .chars()
                .map(|c| match c {
                    '\n' if newlines => '\n',
                    '\n' | '\r' | '\t' => ' ',
                    c => c,
                })
                .collect();
            after_space = false;
            continue;
        }
        let mut out = String::with_capacity(piece.text.len());
        for c in piece.text.chars() {
            if matches!(c, ' ' | '\n' | '\r' | '\t') {
                if !after_space {
                    out.push(' ');
                    after_space = true;
                }
            } else {
                out.push(c);
                after_space = false;
            }
        }
        piece.text = out;
    }
    pieces.retain(|p| !p.text.is_empty());
    // Trailing collapsed space.
    while let Some(last) = pieces.last_mut() {
        if last.style.preserve_space || !last.text.ends_with(' ') {
            break;
        }
        last.text.pop();
        if last.text.is_empty() {
            pieces.pop();
        }
    }
}
