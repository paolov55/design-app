//! Text that flows inside a shape: each line is as long as the shape is wide
//! where the line stands.

use std::sync::Arc;

use cosmic_text::LayoutGlyph;
use unicode_linebreak::linebreaks;
use vector_tools::kurbo::{self, BezPath, ParamCurve, PathEl, PathSeg, Point};

use super::list::{Indent, items_before};
use super::{Run, TextEngine};
use crate::geom::Rect;
use crate::props::{AreaText, ListStyle, Props};
use crate::runs;
use crate::textwrap;

/// The straight sides of a shape stretched over a box.
struct Shape(Vec<(Point, Point)>);

impl Shape {
    fn new(area: &AreaText, width: f32, height: f32) -> Shape {
        let placed = crate::outline::place(&area.path, Rect::new(0.0, 0.0, width, height));
        let mut sides = Vec::new();
        let tolerance = f64::from(width.max(height)) / 2000.0 + 0.01;
        for sub in &placed.subpaths {
            let mut outline = BezPath::new();
            for (i, seg) in sub.segments().enumerate() {
                if i == 0 {
                    outline.move_to(seg.start());
                }
                match seg {
                    PathSeg::Line(l) => outline.line_to(l.p1),
                    PathSeg::Quad(q) => outline.quad_to(q.p1, q.p2),
                    PathSeg::Cubic(c) => outline.curve_to(c.p1, c.p2, c.p3),
                }
            }
            let (mut first, mut last) = (None, None);
            kurbo::flatten(&outline, tolerance, |el| match el {
                PathEl::MoveTo(p) => (first, last) = (Some(p), Some(p)),
                PathEl::LineTo(p) => {
                    if let Some(from) = last.replace(p) {
                        sides.push((from, p));
                    }
                }
                _ => {}
            });
            if let (Some(a), Some(b)) = (last, first) {
                sides.push((a, b));
            }
        }
        Shape(sides)
    }

    /// The stretches of the level line at `y` that are inside, left to right.
    fn across(&self, y: f64) -> Vec<(f64, f64)> {
        let mut at: Vec<f64> = self
            .0
            .iter()
            .filter(|(a, b)| (a.y <= y) != (b.y <= y))
            .map(|(a, b)| a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y))
            .collect();
        at.sort_by(f64::total_cmp);
        at.chunks_exact(2).map(|p| (p[0], p[1])).collect()
    }

    /// The stretches that are inside all the way down a line of type.
    fn down(&self, top: f32, height: f32) -> Vec<(f32, f32)> {
        let mut free: Option<Vec<(f64, f64)>> = None;
        for share in [0.1, 0.3, 0.5, 0.7, 0.9] {
            let here = self.across(f64::from(top + height * share));
            free = Some(match free {
                None => here,
                Some(free) => free
                    .iter()
                    .flat_map(|a| {
                        here.iter()
                            .map(|b| (a.0.max(b.0), a.1.min(b.1)))
                            .filter(|c| c.1 > c.0)
                    })
                    .collect(),
            });
        }
        free.unwrap_or_default()
            .into_iter()
            .map(|(a, b)| (a as f32, b as f32))
            .collect()
    }
}

/// Text as laid out in a shape.
pub(super) struct Flow {
    pub runs: Vec<Run>,
    /// How much of the text found room, in bytes.
    pub shown: usize,
}

impl Flow {
    pub fn overflows(&self, text: &str) -> bool {
        !text[self.shown..].trim().is_empty()
    }
}

struct Task<'a> {
    props: &'a Props,
    /// None for a text that only keeps clear of objects: its box, with no
    /// bottom to it.
    shape: Option<Shape>,
    width: f32,
    size: f32,
    height: f32,
    inset: f32,
    /// The height of a line of the largest letters.
    line: f32,
    /// The longest line that fits anywhere in the shape.
    widest: f32,
    indent: Indent,
}

impl Task<'_> {
    /// The widest stretch of a line at `top` that the shape and the objects
    /// beside it leave, kept `inset` away from the sides of the shape.
    fn room(&self, top: f32) -> Option<(f32, f32)> {
        let free = match &self.shape {
            Some(shape) => shape.down(top, self.line),
            None => vec![(0.0, self.width)],
        };
        let inside = free
            .into_iter()
            .map(|(a, b)| (a + self.inset, b - self.inset))
            .filter(|(a, b)| b > a)
            .collect();
        textwrap::clear(inside, &self.props.around, top, self.line)
            .into_iter()
            .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
    }
}

impl TextEngine {
    pub(super) fn flow(&mut self, props: &Props, size: f32, width: f32) -> Flow {
        let size = size.clamp(1.0, 4000.0);
        let width = width.max(1.0);
        let area = props.is_in_area();
        let height = match area {
            true => width * props.area.ratio(),
            false => 1.0e6,
        };
        let largest = props
            .runs
            .iter()
            .filter_map(|r| r.scale)
            .fold(1.0, f32::max)
            .clamp(0.05, 20.0);
        let mut task = Task {
            props,
            shape: area.then(|| Shape::new(&props.area, width, height)),
            width,
            size,
            height,
            inset: match area {
                true => (props.area.inset * size / props.font_size.max(1.0)).max(0.0),
                false => 0.0,
            },
            line: (size * largest * props.line_height.clamp(0.5, 4.0)).max(1.0),
            widest: 0.0,
            indent: self.indent(props, size),
        };
        let steps = ((height / task.line * 4.0) as usize).clamp(1, 2000);
        task.widest = match area {
            true => (0..=steps)
                .map(|i| (height - task.line).max(0.0) * i as f32 / steps as f32)
                .filter_map(|y| task.room(y))
                .map(|(a, b)| b - a - task.indent.width)
                .fold(0.0, f32::max),
            false => width - task.indent.width,
        };
        let mut flow = self.pour_words(&task, task.inset);
        if !area || props.area.top {
            return flow;
        }
        // Move the block to the middle. Its lines change length as it moves,
        // so it takes a few goes to settle.
        for _ in 0..4 {
            let (Some(first), Some(last)) = (flow.runs.first(), flow.runs.last()) else {
                break;
            };
            let tall = last.line_top + last.line_height - first.line_top;
            let start = ((height - tall) / 2.0).max(task.inset);
            if (start - first.line_top).abs() < 1.0 {
                break;
            }
            let moved = self.pour_words(&task, start);
            if moved.shown < flow.shown {
                break;
            }
            flow = moved;
        }
        flow
    }

    /// Words stay whole, unless one is longer than any line of the shape or
    /// nothing else would show at all.
    fn pour_words(&mut self, task: &Task, start: f32) -> Flow {
        let whole = self.pour(task, start, true);
        if whole.shown > 0 || task.props.text.is_empty() {
            whole
        } else {
            self.pour(task, start, false)
        }
    }

    /// The width of the first word of `part`, which no line may cut unless it
    /// is longer than every line.
    fn first_word(&mut self, part: &Props, size: f32) -> f32 {
        let text = part.text.trim_start();
        let lead = part.text.len() - text.len();
        let end = linebreaks(text).next().map_or(text.len(), |(i, _)| i);
        let mut word = part.clone();
        word.text = part.text[..lead + end].trim_end().to_string();
        let buffer = self.layout(&word, size, 1_000_000.0);
        buffer.layout_runs().next().map_or(0.0, |line| line.line_w)
    }

    /// Fills the shape with lines from `start` down.
    fn pour(&mut self, task: &Task, start: f32, whole: bool) -> Flow {
        let text = task.props.text.as_str();
        let mut runs: Vec<Run> = Vec::new();
        let (mut at, mut chars, mut y) = (0, 0, start);
        let bottom = task.height - task.inset + 0.5;
        while at <= text.len() && y + task.line <= bottom {
            let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
            let rest = text[at..end].trim_end_matches('\r');
            if rest.is_empty() {
                if at == text.len() && !text.is_empty() && !text.ends_with('\n') {
                    break;
                }
                runs.push(Run {
                    glyphs: Vec::new(),
                    text: Arc::from(""),
                    base: at,
                    line_top: y,
                    line_y: y + task.line * 0.8,
                    line_height: task.line,
                    indent: task.indent.width,
                    marker: false,
                });
                y += task.line;
                if end == text.len() {
                    at = end;
                    break;
                }
                chars += text[at..=end].chars().count();
                at = end + 1;
                continue;
            }
            let room = task.room(y);
            let room = room.map(|(a, b)| (a + task.indent.width, b));
            // A box narrower than a letter still shows its words.
            let least = match task.shape {
                Some(_) => task.size,
                None => task.size.min(task.width - task.indent.width),
            };
            let Some((left, right)) = room.filter(|(a, b)| b - a >= least) else {
                y += task.line * 0.25;
                continue;
            };
            // No line can hold more than a few letters for each size of type
            // across, so only that much of a long paragraph is laid out.
            let most = ((right - left) / task.size * 8.0) as usize + 20;
            let cut = rest.char_indices().nth(most).map_or(rest.len(), |(i, _)| {
                linebreaks(rest)
                    .map(|(at, _)| at)
                    .find(|&at| at >= i)
                    .unwrap_or(rest.len())
            });
            let head = &rest[..cut];
            let mut part = task.props.clone();
            part.area = AreaText::default();
            part.list = ListStyle::Off;
            part.runs = runs::slice(&task.props.runs, chars, head.chars().count());
            part.text = head.to_string();
            let buffer = self.layout(&part, task.size, right - left);
            let mut lines = buffer.layout_runs();
            let Some(first) = lines.next() else {
                break;
            };
            // Where the words left for the lines below start.
            let next = lines
                .next()
                .and_then(|second| second.glyphs.iter().map(|g| g.start).min())
                .or((cut < rest.len()).then_some(cut));
            let cuts_word = next.is_some_and(|n| !linebreaks(head).any(|(i, _)| i == n));
            let too_wide = first.line_w > right - left + 0.5;
            if whole && (cuts_word || too_wide) && self.first_word(&part, task.size) <= task.widest
            {
                y += task.line * 0.25;
                continue;
            }
            // Words read from the right leave the marker's room on that side.
            let rtl = task.props.list != ListStyle::Off
                && first.glyphs.first().is_some_and(|g| g.level.is_rtl());
            let left = if rtl { left - task.indent.width } else { left };
            let glyphs: Vec<LayoutGlyph> = first
                .glyphs
                .iter()
                .cloned()
                .map(|mut glyph| {
                    glyph.x += left;
                    glyph
                })
                .collect();
            let run = Run {
                glyphs,
                text: Arc::from(head),
                base: at,
                line_top: y,
                line_y: y + (first.line_y - first.line_top),
                line_height: first.line_height,
                indent: task.indent.width,
                marker: false,
            };
            let starts = at == 0 || text[..at].ends_with('\n');
            if task.props.list != ListStyle::Off && starts {
                let item = (chars, items_before(text, at) + 1);
                runs.push(self.marker_beside(task.props, task.size, &task.indent, &run, item));
            }
            runs.push(run);
            y += first.line_height;
            match next.filter(|&n| n > 0) {
                Some(n) => {
                    chars += rest[..n].chars().count();
                    at += n;
                }
                None => {
                    if end == text.len() {
                        at = end;
                        break;
                    }
                    chars += text[at..=end].chars().count();
                    at = end + 1;
                }
            }
        }
        Flow {
            runs,
            shown: at.min(text.len()),
        }
    }
}
