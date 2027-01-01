//! PowerPoint files, one slide a page, with text, pictures and shapes that can
//! still be edited. Canva and Google Slides open them too.
//!
//! What PowerPoint has no way to say (blending, clipping of several things,
//! most effects) has to be in the scene as pictures already.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use rustybuzz::ttf_parser;
use tandem_i18n::{tr, trf};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use crate::encode::{self, PngMeta};
use crate::error::ExportError;
use crate::pdf::Page;
use crate::report::{Note, NoteKind, Notes};
use crate::scene::{
    Align, Blend, Content, FallbackMode, FontFace, ImageBox, ImageData, LineCap, LineJoin, Node,
    Paint, PathCmd, Scene, Shape, Stop, Stroke, Text, TextRun, Transform,
};
use crate::vector::{check_scene, dashes};

/// A finished `.pptx` file.
pub struct Pptx {
    pub bytes: Vec<u8>,
    pub notes: Vec<Note>,
}

/// One slide a scene. All slides of a file have one size, the first scene's.
pub fn to_pptx(scenes: &[&Scene]) -> Result<Pptx, ExportError> {
    let pages: Vec<Page<'_>> = scenes.iter().map(|s| Page::whole(s)).collect();
    pages_to_pptx(&pages)
}

/// English Metric Units, PowerPoint's length, in a pixel at 96 a inch.
const EMU_PER_PX: f64 = 9525.0;
const EMU_PER_POINT: f64 = 12_700.0;
/// PowerPoint takes slides from 1 to 56 inches a side.
const SIDE: (f64, f64) = (914_400.0, 51_206_400.0);

/// A box in the space of the node being written.
#[derive(Clone, Copy)]
struct Area {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// Where something lies on the slide, in EMU: left, top, right, bottom.
type Bounds = [f64; 4];

fn union(a: Option<Bounds>, b: Bounds) -> Option<Bounds> {
    Some(a.map_or(b, |a| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    }))
}

/// `inner` first, then `outer`.
fn compose(outer: Transform, inner: Transform) -> Transform {
    let [a, b, c, d, e, f] = outer.0;
    let [g, h, i, j, k, l] = inner.0;
    Transform([
        a * g + c * h,
        b * g + d * h,
        a * i + c * j,
        b * i + d * j,
        a * k + c * l + e,
        b * k + d * l + f,
    ])
}

/// A box as PowerPoint places one: where it would be upright, turned about its
/// middle.
struct Frame {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// Clockwise, in degrees.
    turn: f64,
    flip: bool,
    /// EMU for one unit of the node's space, across and down.
    sx: f64,
    sy: f64,
}

impl Frame {
    /// The frame of `area` under `m`, unless `m` slants it.
    fn of(area: Area, m: Transform, k: f64) -> Option<Frame> {
        let [a, b, c, d, ..] = m.0.map(f64::from);
        let sx = a.hypot(b);
        let det = a * d - b * c;
        if sx <= 0.0 || det == 0.0 {
            return None;
        }
        let sy = det.abs() / sx;
        if (a * c + b * d).abs() > 1e-3 * sx * sy {
            return None;
        }
        let (cx, cy) = m.apply(area.x + area.w / 2.0, area.y + area.h / 2.0);
        let (w, h) = (f64::from(area.w) * sx * k, f64::from(area.h) * sy * k);
        Some(Frame {
            x: f64::from(cx) * k - w / 2.0,
            y: f64::from(cy) * k - h / 2.0,
            w,
            h,
            turn: b.atan2(a).to_degrees(),
            flip: det < 0.0,
            sx: sx * k,
            sy: sy * k,
        })
    }

    fn xml(&self) -> String {
        let turn = (self.turn.rem_euclid(360.0) * 60_000.0).round() as i64 % 21_600_000;
        let mut attributes = String::new();
        if turn != 0 {
            let _ = write!(attributes, r#" rot="{turn}""#);
        }
        if self.flip {
            attributes.push_str(r#" flipV="1""#);
        }
        format!(
            r#"<a:xfrm{attributes}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm>"#,
            emu(self.x),
            emu(self.y),
            emu(self.w).max(0),
            emu(self.h).max(0)
        )
    }

    /// The upright box round the turned one.
    fn bounds(&self) -> Bounds {
        let (s, c) = self.turn.to_radians().sin_cos();
        let (w, h) = (
            (self.w * c).abs() + (self.h * s).abs(),
            (self.w * s).abs() + (self.h * c).abs(),
        );
        let (cx, cy) = (self.x + self.w / 2.0, self.y + self.h / 2.0);
        [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0]
    }
}

fn emu(v: f64) -> i64 {
    // Far outside any slide, but still a number PowerPoint reads.
    v.clamp(-2e9, 2e9).round() as i64
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push(' '),
            // XML has no way to hold the others.
            c if c < ' ' || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

fn colour(c: [u8; 4], opacity: f32) -> String {
    let alpha = f32::from(c[3]) / 255.0 * opacity.clamp(0.0, 1.0);
    let rgb = format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
    if alpha >= 0.999 {
        return format!(r#"<a:srgbClr val="{rgb}"/>"#);
    }
    format!(
        r#"<a:srgbClr val="{rgb}"><a:alpha val="{}"/></a:srgbClr>"#,
        (alpha * 100_000.0).round() as u32
    )
}

/// The colour a gradient shows at `at`.
fn colour_at(stops: &[(f64, [u8; 4])], at: f64) -> [u8; 4] {
    let after = stops.iter().position(|s| s.0 >= at);
    match after {
        None => stops.last().map_or([0; 4], |s| s.1),
        Some(0) => stops[0].1,
        Some(i) => {
            let (from, to) = (stops[i - 1], stops[i]);
            let t = if to.0 > from.0 {
                (at - from.0) / (to.0 - from.0)
            } else {
                1.0
            };
            std::array::from_fn(|c| {
                let (a, b) = (f64::from(from.1[c]), f64::from(to.1[c]));
                (a + (b - a) * t).round() as u8
            })
        }
    }
}

/// Stops at positions along the box, which PowerPoint wants from 0 to 1.
fn stop_list(stops: &[(f64, [u8; 4])], opacity: f32) -> String {
    let mut inside = vec![(0.0, colour_at(stops, 0.0))];
    inside.extend(stops.iter().filter(|s| s.0 > 0.0 && s.0 < 1.0));
    inside.push((1.0, colour_at(stops, 1.0)));
    let mut out = String::from("<a:gsLst>");
    for (at, c) in inside {
        let _ = write!(
            out,
            r#"<a:gs pos="{}">{}</a:gs>"#,
            (at * 100_000.0).round() as u32,
            colour(c, opacity)
        );
    }
    out.push_str("</a:gsLst>");
    out
}

/// `paint` over `area`, which is in the node's space and is drawn `sx` by `sy`
/// times as large.
fn fill(paint: Option<&Paint>, area: Area, sx: f64, sy: f64, opacity: f32) -> String {
    let (w, h) = (
        (f64::from(area.w) * sx).max(1.0),
        (f64::from(area.h) * sy).max(1.0),
    );
    let inside = |p: (f32, f32)| (f64::from(p.0 - area.x) * sx, f64::from(p.1 - area.y) * sy);
    let listed = |stops: &[Stop], place: &dyn Fn(f64) -> f64| -> Vec<(f64, [u8; 4])> {
        stops
            .iter()
            .map(|s| (place(f64::from(s.offset)), s.color))
            .collect()
    };
    match paint {
        None => "<a:noFill/>".into(),
        Some(Paint::Solid(c)) if c[3] == 0 => "<a:noFill/>".into(),
        Some(Paint::Solid(c)) => format!("<a:solidFill>{}</a:solidFill>", colour(*c, opacity)),
        Some(Paint::Linear { from, to, stops }) if !stops.is_empty() => {
            let (dx, dy) = (f64::from(to.0 - from.0), f64::from(to.1 - from.1));
            let length = dx * dx + dy * dy;
            if length <= 0.0 {
                let last = stops[stops.len() - 1].color;
                return format!("<a:solidFill>{}</a:solidFill>", colour(last, opacity));
            }
            // How far along the gradient a point of the drawn box is.
            let (gx, gy) = (dx / sx / length, dy / sy / length);
            let start = inside(*from);
            let along = |x: f64, y: f64| (x - start.0) * gx + (y - start.1) * gy;
            let corners = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].map(|c| along(c.0, c.1));
            let low = corners.into_iter().fold(f64::MAX, f64::min);
            let high = corners.into_iter().fold(f64::MIN, f64::max);
            let span = (high - low).max(1e-9);
            let stops = listed(stops, &|o| (o - low) / span);
            let angle = (gy.atan2(gx).to_degrees().rem_euclid(360.0) * 60_000.0).round() as i64;
            format!(
                r#"<a:gradFill rotWithShape="1">{}<a:lin ang="{}" scaled="0"/></a:gradFill>"#,
                stop_list(&stops, opacity),
                angle % 21_600_000
            )
        }
        Some(Paint::Radial {
            center,
            radius,
            stops,
        }) if !stops.is_empty() => {
            let at = inside(*center);
            // PowerPoint's circle ends at the corner farthest from its middle.
            let reach = at.0.max(w - at.0).hypot(at.1.max(h - at.1)).max(1.0);
            let radius = f64::from(*radius) * (sx * sy).sqrt();
            let stops = listed(stops, &|o| o * radius / reach);
            let percent = |v: f64| (v * 100_000.0).round() as i64;
            let (x, y) = (percent(at.0 / w), percent(at.1 / h));
            format!(
                r#"<a:gradFill rotWithShape="1">{}<a:path path="circle"><a:fillToRect l="{x}" t="{y}" r="{}" b="{}"/></a:path></a:gradFill>"#,
                stop_list(&stops, opacity),
                100_000 - x,
                100_000 - y
            )
        }
        _ => "<a:noFill/>".into(),
    }
}

fn line(stroke: Option<&Stroke>, area: Area, sx: f64, sy: f64, opacity: f32) -> String {
    let Some(stroke) = stroke.filter(|s| s.width > 0.0) else {
        return "<a:ln><a:noFill/></a:ln>".into();
    };
    let width = f64::from(stroke.width) * (sx * sy).sqrt();
    let cap = match stroke.cap {
        LineCap::Butt => "flat",
        LineCap::Round => "rnd",
        LineCap::Square => "sq",
    };
    let mut out = format!(
        r#"<a:ln w="{}" cap="{cap}">{}"#,
        emu(width).clamp(0, 20_116_800),
        fill(Some(&stroke.paint), area, sx, sy, opacity)
    );
    if let Some(dash) = dashes(&stroke.dash) {
        out.push_str("<a:custDash>");
        // Lengths are shares of the line's width.
        let share = |v: f32| (f64::from(v / stroke.width) * 100_000.0).clamp(0.0, 2e9) as i64;
        let pairs = if dash.len() % 2 == 0 {
            dash.len() / 2
        } else {
            dash.len()
        };
        for i in 0..pairs.min(32) {
            let d = dash[2 * i % dash.len()];
            let gap = dash[(2 * i + 1) % dash.len()];
            let _ = write!(
                out,
                r#"<a:ds d="{}" sp="{}"/>"#,
                share(d).max(1),
                share(gap).max(1)
            );
        }
        out.push_str("</a:custDash>");
    }
    match stroke.join {
        LineJoin::Miter => {
            let limit = (f64::from(stroke.miter_limit) * 100_000.0).clamp(0.0, 2e9) as i64;
            let _ = write!(out, r#"<a:miter lim="{limit}"/>"#);
        }
        LineJoin::Round => out.push_str("<a:round/>"),
        LineJoin::Bevel => out.push_str("<a:bevel/>"),
    }
    out.push_str("</a:ln>");
    out
}

/// The box round a path's points, its handles included.
fn path_area(commands: &[PathCmd]) -> Option<Area> {
    let mut found: Option<[f32; 4]> = None;
    let mut add = |x: f32, y: f32| {
        if x.is_finite() && y.is_finite() {
            let [l, t, r, b] = found.unwrap_or([x, y, x, y]);
            found = Some([l.min(x), t.min(y), r.max(x), b.max(y)]);
        }
    };
    for command in commands {
        match *command {
            PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => add(x, y),
            PathCmd::QuadTo(a, b, x, y) => {
                add(a, b);
                add(x, y);
            }
            PathCmd::CubicTo(a, b, c, d, x, y) => {
                add(a, b);
                add(c, d);
                add(x, y);
            }
            PathCmd::Close => {}
        }
    }
    found.map(|[l, t, r, b]| Area {
        x: l,
        y: t,
        w: r - l,
        h: b - t,
    })
}

fn moved(commands: &[PathCmd], m: Transform) -> Vec<PathCmd> {
    let p = |x: f32, y: f32| m.apply(x, y);
    commands
        .iter()
        .map(|command| match *command {
            PathCmd::MoveTo(x, y) => {
                let (x, y) = p(x, y);
                PathCmd::MoveTo(x, y)
            }
            PathCmd::LineTo(x, y) => {
                let (x, y) = p(x, y);
                PathCmd::LineTo(x, y)
            }
            PathCmd::QuadTo(a, b, x, y) => {
                let ((a, b), (x, y)) = (p(a, b), p(x, y));
                PathCmd::QuadTo(a, b, x, y)
            }
            PathCmd::CubicTo(a, b, c, d, x, y) => {
                let ((a, b), (c, d), (x, y)) = (p(a, b), p(c, d), p(x, y));
                PathCmd::CubicTo(a, b, c, d, x, y)
            }
            PathCmd::Close => PathCmd::Close,
        })
        .collect()
}

/// A custom geometry of `commands`, whose box is `area`.
fn custom(commands: &[PathCmd], area: Area, sx: f64, sy: f64) -> String {
    let at = |x: f32, y: f32| {
        format!(
            r#"<a:pt x="{}" y="{}"/>"#,
            emu(f64::from(x - area.x) * sx),
            emu(f64::from(y - area.y) * sy)
        )
    };
    let mut out = format!(
        r#"<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="0" t="0" r="r" b="b"/><a:pathLst><a:path w="{}" h="{}">"#,
        emu(f64::from(area.w) * sx).max(0),
        emu(f64::from(area.h) * sy).max(0)
    );
    // Anything drawn must follow a move.
    let mut started = false;
    for command in commands {
        if !started && !matches!(command, PathCmd::MoveTo(..)) {
            continue;
        }
        started = true;
        match *command {
            PathCmd::MoveTo(x, y) => {
                let _ = write!(out, "<a:moveTo>{}</a:moveTo>", at(x, y));
            }
            PathCmd::LineTo(x, y) => {
                let _ = write!(out, "<a:lnTo>{}</a:lnTo>", at(x, y));
            }
            PathCmd::QuadTo(a, b, x, y) => {
                let _ = write!(out, "<a:quadBezTo>{}{}</a:quadBezTo>", at(a, b), at(x, y));
            }
            PathCmd::CubicTo(a, b, c, d, x, y) => {
                let _ = write!(
                    out,
                    "<a:cubicBezTo>{}{}{}</a:cubicBezTo>",
                    at(a, b),
                    at(c, d),
                    at(x, y)
                );
            }
            PathCmd::Close => out.push_str("<a:close/>"),
        }
    }
    out.push_str("</a:path></a:pathLst></a:custGeom>");
    out
}

/// A shape placed on the slide: its geometry and the box paints are laid over.
struct Placed {
    frame: Frame,
    geometry: String,
    /// The box in the node's space, or on the page when the node is slanted.
    area: Area,
}

fn preset(name: &str, adjust: Option<i64>) -> String {
    let guide = adjust.map_or(String::new(), |v| {
        format!(r#"<a:gd name="adj" fmla="val {v}"/>"#)
    });
    format!(r#"<a:prstGeom prst="{name}"><a:avLst>{guide}</a:avLst></a:prstGeom>"#)
}

/// `shape` under `m`. A slanted shape is redrawn point by point, and then its
/// paints are on the page too.
fn place(shape: &Shape, m: Transform, k: f64) -> Option<Placed> {
    let simple = match *shape {
        Shape::Rect { x, y, w, h, radius } => {
            let area = Area { x, y, w, h };
            Frame::of(area, m, k).map(|frame| {
                let short = frame.w.min(frame.h);
                let radius = f64::from(radius) * frame.sx.min(frame.sy);
                let geometry = if radius > 0.0 && short > 0.0 {
                    let share = (radius / short * 100_000.0).min(50_000.0);
                    preset("roundRect", Some(share.round() as i64))
                } else {
                    preset("rect", None)
                };
                Placed {
                    frame,
                    geometry,
                    area,
                }
            })
        }
        Shape::Ellipse { cx, cy, rx, ry } => {
            let area = Area {
                x: cx - rx,
                y: cy - ry,
                w: rx * 2.0,
                h: ry * 2.0,
            };
            Frame::of(area, m, k).map(|frame| Placed {
                frame,
                geometry: preset("ellipse", None),
                area,
            })
        }
        Shape::Line { .. } | Shape::Path(_) => None,
    };
    if simple.is_some() {
        return simple;
    }
    let commands = shape.to_path();
    let area = path_area(&commands)?;
    if let Some(frame) = Frame::of(area, m, k) {
        let geometry = custom(&commands, area, frame.sx, frame.sy);
        return Some(Placed {
            frame,
            geometry,
            area,
        });
    }
    let commands = moved(&commands, m);
    let area = path_area(&commands)?;
    let frame = Frame::of(area, Transform::IDENTITY, k)?;
    let geometry = custom(&commands, area, k, k);
    Some(Placed {
        frame,
        geometry,
        area,
    })
}

/// How a font's letters stand on their line, as shares of the size.
#[derive(Clone, Copy)]
struct Metrics {
    ascent: f64,
    descent: f64,
}

fn metrics(face: &FontFace) -> Metrics {
    let usual = Metrics {
        ascent: 0.95,
        descent: 0.25,
    };
    let Ok(parsed) = ttf_parser::Face::parse(&face.data, face.index) else {
        return usual;
    };
    let unit = f64::from(parsed.units_per_em()).max(1.0);
    // The font's own line measures, which web apps and office programs go by.
    let (up, down) = (
        f64::from(parsed.ascender()),
        f64::from(parsed.descender()).abs(),
    );
    if up <= 0.0 {
        return usual;
    }
    Metrics {
        ascent: up / unit,
        descent: down / unit,
    }
}

/// Runs that stand side by side on one line.
struct Segment<'a> {
    runs: Vec<(String, &'a TextRun)>,
    baseline: f32,
    left: f32,
    right: f32,
    size: f32,
    right_to_left: bool,
}

fn right_to_left(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}'))
}

/// The text's lines, top to bottom, each cut where its words are far apart.
fn lines(runs: &[TextRun]) -> Vec<Vec<Segment<'_>>> {
    let width = |r: &TextRun| {
        r.width
            .unwrap_or_else(|| r.size * 0.5 * r.text.chars().count() as f32)
    };
    let mut sorted: Vec<&TextRun> = runs.iter().filter(|r| !r.text.is_empty()).collect();
    sorted.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    let mut rows: Vec<Vec<&TextRun>> = Vec::new();
    for run in sorted {
        match rows.last_mut() {
            Some(row) if (run.y - row[0].y).abs() < run.size.max(row[0].size) * 0.3 => {
                row.push(run);
            }
            _ => rows.push(vec![run]),
        }
    }
    rows.into_iter()
        .map(|mut row| {
            row.sort_by(|a, b| a.x.total_cmp(&b.x));
            let mut segments: Vec<Segment<'_>> = Vec::new();
            for run in row {
                let (left, right) = (run.x, run.x + width(run));
                match segments.last_mut() {
                    Some(last) if left - last.right <= run.size * 1.2 => {
                        let spaced = last.runs.last().is_some_and(|r| r.0.ends_with(' '))
                            || run.text.starts_with(' ');
                        if !spaced
                            && left - last.right > run.size * 0.15
                            && let Some(before) = last.runs.last_mut()
                        {
                            before.0.push(' ');
                        }
                        last.runs.push((run.text.clone(), run));
                        last.right = last.right.max(right);
                        last.size = last.size.max(run.size);
                    }
                    _ => segments.push(Segment {
                        runs: vec![(run.text.clone(), run)],
                        baseline: run.y,
                        left,
                        right,
                        size: run.size,
                        right_to_left: false,
                    }),
                }
            }
            for segment in &mut segments {
                segment.right_to_left = segment.runs.iter().any(|r| right_to_left(&r.0));
                // PowerPoint takes the letters in reading order.
                if segment.right_to_left {
                    segment.runs.reverse();
                }
            }
            segments
        })
        .collect()
}

struct Writer<'a> {
    /// Pixels to EMU.
    k: f64,
    next_id: u32,
    fonts: &'a [FontFace],
    metrics: Vec<Metrics>,
    /// Pictures of the file, and where each already written one is.
    media: &'a mut Media,
    /// The pictures this slide points to, by their number in `media`.
    used: Vec<usize>,
    notes: &'a mut Notes,
}

#[derive(Default)]
struct Media {
    files: Vec<(String, Vec<u8>)>,
    known: HashMap<(u8, u32, Vec<u8>), usize>,
}

impl Media {
    fn add(&mut self, data: &ImageData) -> Result<usize, ExportError> {
        let key = match data {
            ImageData::Png(d) => (0, 0, d.to_vec()),
            ImageData::Jpeg(d) => (1, 0, d.to_vec()),
            ImageData::Pixels(r) => (2, r.width(), r.data().to_vec()),
        };
        if let Some(&at) = self.known.get(&key) {
            return Ok(at);
        }
        let (extension, bytes) = match data {
            ImageData::Png(d) => ("png", d.to_vec()),
            ImageData::Jpeg(d) => ("jpeg", d.to_vec()),
            ImageData::Pixels(r) => {
                let meta = PngMeta {
                    icc: None,
                    srgb_chunk: true,
                    dpi: None,
                };
                ("png", encode::png_truecolor(r, &meta)?)
            }
        };
        let at = self.files.len();
        let name = format!("image{}.{extension}", at + 1);
        self.files.push((name, bytes));
        self.known.insert(key, at);
        Ok(at)
    }
}

/// XML for some objects and the box they fill.
struct Drawn {
    xml: String,
    bounds: Bounds,
}

impl Writer<'_> {
    fn named(&mut self, name: &str) -> String {
        self.next_id += 1;
        format!(
            r#"<p:cNvPr id="{}" name="{}"/>"#,
            self.next_id,
            escape(name)
        )
    }

    fn shape(&mut self, name: &str, placed: &Placed, fill: &str, line: &str) -> Drawn {
        let id = self.named(name);
        Drawn {
            xml: format!(
                "<p:sp><p:nvSpPr>{id}<p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{}{}{fill}{line}</p:spPr></p:sp>",
                placed.frame.xml(),
                placed.geometry
            ),
            bounds: placed.frame.bounds(),
        }
    }

    fn picture(
        &mut self,
        name: &str,
        image: &ImageBox,
        clip: Option<&Shape>,
        m: Transform,
        opacity: f32,
    ) -> Result<Option<Drawn>, ExportError> {
        if !(image.w > 0.0 && image.h > 0.0) {
            return Ok(None);
        }
        let whole = Shape::Rect {
            x: image.x,
            y: image.y,
            w: image.w,
            h: image.h,
            radius: 0.0,
        };
        let shape = clip.unwrap_or(&whole);
        let Some(placed) = place(shape, m, self.k) else {
            return Ok(None);
        };
        // A slanted picture can't be told apart from its slanted outline.
        if Frame::of(placed.area, m, self.k).is_none() {
            self.notes.changed(
                NoteKind::Image,
                Some(name),
                tr("PowerPoint can't slant a picture, so it stays upright"),
            );
        }
        let at = self.media.add(&image.data)?;
        let number = match self.used.iter().position(|u| *u == at) {
            Some(i) => i,
            None => {
                self.used.push(at);
                self.used.len() - 1
            }
        };
        // What the box cuts off each side, or leaves empty when negative.
        let a = placed.area;
        let share = |v: f32, of: f32| (f64::from(v / of) * 100_000.0).round() as i64;
        let left = share(a.x - image.x, image.w);
        let top = share(a.y - image.y, image.h);
        let right = share(image.x + image.w - (a.x + a.w), image.w);
        let bottom = share(image.y + image.h - (a.y + a.h), image.h);
        let mut crop = String::new();
        if [left, top, right, bottom] != [0; 4] {
            let _ = write!(
                crop,
                r#"<a:srcRect l="{left}" t="{top}" r="{right}" b="{bottom}"/>"#
            );
        }
        let fade = if opacity < 0.999 {
            format!(
                r#"<a:alphaModFix amt="{}"/>"#,
                (opacity.clamp(0.0, 1.0) * 100_000.0).round() as u32
            )
        } else {
            String::new()
        };
        let id = self.named(name);
        Ok(Some(Drawn {
            xml: format!(
                r#"<p:pic><p:nvPicPr>{id}<p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId{}">{fade}</a:blip>{crop}<a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{}{}</p:spPr></p:pic>"#,
                number + 2,
                placed.frame.xml(),
                placed.geometry
            ),
            bounds: placed.frame.bounds(),
        }))
    }

    /// Text boxes: one for the whole block where each line is in one piece,
    /// otherwise one a piece.
    fn text(&mut self, name: &str, block: &Text, m: Transform, opacity: f32) -> Vec<Drawn> {
        let rows = lines(&block.runs);
        if rows.iter().all(|r| r.len() == 1) {
            let all: Vec<&Segment<'_>> = rows.iter().flatten().collect();
            return self
                .text_box(name, &all, block.align, m, opacity)
                .into_iter()
                .collect();
        }
        rows.iter()
            .flatten()
            .filter_map(|s| self.text_box(name, &[s], Align::Left, m, opacity))
            .collect()
    }

    fn text_box(
        &mut self,
        name: &str,
        lines: &[&Segment<'_>],
        align: Align,
        m: Transform,
        opacity: f32,
    ) -> Option<Drawn> {
        let first = lines.first()?;
        let widest = lines.iter().map(|l| l.right - l.left).fold(0.0, f32::max);
        let least = lines.iter().map(|l| l.left).fold(f32::MAX, f32::min);
        let most = lines.iter().map(|l| l.right).fold(f32::MIN, f32::max);
        let (left, width) = match align {
            Align::Left => (least, most - least),
            Align::Right => (most - widest, widest),
            Align::Center => {
                let middles: f32 = lines.iter().map(|l| (l.left + l.right) / 2.0).sum();
                (middles / lines.len() as f32 - widest / 2.0, widest)
            }
        };
        let font = |run: &TextRun| self.metrics[run.font];
        // From one baseline to the next. PowerPoint splits the room given to a
        // line as the font splits its own, so the baseline is that far down.
        let natural = first
            .runs
            .iter()
            .map(|r| (f64::from(r.1.size) * (font(r.1).ascent + font(r.1).descent)) as f32)
            .fold(0.0, f32::max);
        let steps: Vec<f32> = (0..lines.len())
            .map(|i| match i {
                0 => lines
                    .get(1)
                    .map_or(natural, |next| next.baseline - first.baseline),
                _ => lines[i].baseline - lines[i - 1].baseline,
            })
            .collect();
        let largest = first
            .runs
            .iter()
            .map(|r| r.1)
            .max_by(|a, b| a.size.total_cmp(&b.size))?;
        let metrics = font(largest);
        let share = metrics.ascent / (metrics.ascent + metrics.descent);
        let top = first.baseline - steps[0] * share as f32;
        let area = Area {
            x: left,
            y: top,
            w: width.max(1.0),
            h: steps.iter().sum::<f32>().max(1.0),
        };

        let slanted = Frame::of(area, m, self.k).is_none();
        let frame = match Frame::of(area, m, self.k) {
            Some(frame) => frame,
            // Faked italics: the box keeps its turn and size, and stands where
            // the first baseline does.
            None => {
                let [a, b, ..] = m.0;
                let size = a.hypot(b);
                let turn = b.atan2(a);
                let (bx, by) = m.apply(area.x + area.w / 2.0, first.baseline);
                let drop = (area.y + area.h / 2.0 - first.baseline) * size;
                let upright =
                    Transform([a, b, -b, a, bx - turn.sin() * drop, by + turn.cos() * drop]);
                let middle = Area {
                    x: -area.w / 2.0,
                    y: -area.h / 2.0,
                    ..area
                };
                Frame::of(middle, upright, self.k)?
            }
        };

        let points = |v: f64| v / EMU_PER_POINT;
        let algn = match align {
            Align::Left => "l",
            Align::Center => "ctr",
            Align::Right => "r",
        };
        let mut paragraphs = String::new();
        for (row, step) in lines.iter().zip(&steps) {
            let indent = if align == Align::Left {
                f64::from(row.left - left) * frame.sx
            } else {
                0.0
            };
            let mut attributes = format!(r#" algn="{algn}""#);
            if indent > 0.5 * frame.sx {
                let _ = write!(attributes, r#" marL="{}""#, emu(indent).min(51_206_400));
            }
            if row.right_to_left {
                attributes.push_str(r#" rtl="1""#);
            }
            let spacing = (points(f64::from(*step) * frame.sy) * 100.0).round();
            let _ = write!(
                paragraphs,
                r#"<a:p><a:pPr{attributes}><a:lnSpc><a:spcPts val="{}"/></a:lnSpc><a:buNone/></a:pPr>"#,
                spacing.clamp(0.0, 158_400.0) as u32
            );
            for (text, run) in &row.runs {
                let face = &self.fonts[run.font];
                let size = (points(f64::from(run.size) * frame.sy) * 100.0).round();
                let size = size.clamp(100.0, 400_000.0) as u32;
                let mut attributes = format!(r#" lang="en-US" sz="{size}" dirty="0""#);
                let _ = write!(
                    attributes,
                    r#" b="{}" i="{}""#,
                    u8::from(face.weight >= 600),
                    u8::from(face.italic || slanted)
                );
                if run.underline {
                    attributes.push_str(r#" u="sng""#);
                }
                if run.strikethrough {
                    attributes.push_str(r#" strike="sngStrike""#);
                }
                if run.letter_spacing != 0.0 {
                    let spacing = points(f64::from(run.letter_spacing) * frame.sx) * 100.0;
                    let _ = write!(
                        attributes,
                        r#" spc="{}""#,
                        spacing.clamp(-400_000.0, 400_000.0).round() as i64
                    );
                }
                if !matches!(face.weight, 400 | 700) {
                    self.notes.changed(
                        NoteKind::Font,
                        Some(name),
                        trf!(
                            "PowerPoint has only regular and bold, so check the weight of {family}",
                            family = face.family
                        ),
                    );
                }
                let outline = match &run.stroke {
                    Some(s) => {
                        self.notes.info(
                            NoteKind::Effect,
                            Some(name),
                            tr("its outline may not show outside PowerPoint"),
                        );
                        line(Some(s), area, frame.sx, frame.sy, opacity)
                    }
                    None => String::new(),
                };
                let paint = fill(Some(&run.fill), area, frame.sx, frame.sy, opacity);
                let family = escape(&face.family);
                let _ = write!(
                    paragraphs,
                    r#"<a:r><a:rPr{attributes}>{outline}{paint}<a:latin typeface="{family}"/><a:ea typeface="{family}"/><a:cs typeface="{family}"/></a:rPr><a:t>{}</a:t></a:r>"#,
                    escape(text)
                );
            }
            paragraphs.push_str("</a:p>");
        }
        let id = self.named(name);
        Some(Drawn {
            xml: format!(
                r#"<p:sp><p:nvSpPr>{id}<p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr>{}{}<a:noFill/></p:spPr><p:txBody><a:bodyPr wrap="none" lIns="0" tIns="0" rIns="0" bIns="0" anchor="t"><a:noAutofit/></a:bodyPr><a:lstStyle/>{paragraphs}</p:txBody></p:sp>"#,
                frame.xml(),
                preset("rect", None)
            ),
            bounds: frame.bounds(),
        })
    }

    fn node(
        &mut self,
        node: &Node,
        parent: Transform,
        faded: f32,
    ) -> Result<Option<Drawn>, ExportError> {
        let m = compose(parent, node.transform);
        let opacity = faded * node.opacity.clamp(0.0, 1.0);
        if node.blend != Blend::Normal {
            self.notes.changed(
                NoteKind::BlendMode,
                Some(&node.name),
                tr("PowerPoint has no blending modes, so it shows as Normal"),
            );
        }
        if !node.effects.is_empty() {
            self.notes.changed(
                NoteKind::Effect,
                Some(&node.name),
                tr("its effect was left out"),
            );
        }
        if node.clip.is_some() && !matches!(node.content, Content::Image(_)) {
            self.notes.changed(
                NoteKind::Layers,
                Some(&node.name),
                tr("PowerPoint has no clipping masks, so all of it shows"),
            );
        }
        let mut parts = Vec::new();
        let mut replaced = false;
        if let Some(stand_in) = &node.fallback {
            // Already in the parent's space, opacity and clip included.
            let picture = ImageBox {
                data: ImageData::Pixels(stand_in.image.clone()),
                x: stand_in.x,
                y: stand_in.y,
                w: stand_in.w,
                h: stand_in.h,
            };
            parts.extend(self.picture(&node.name, &picture, None, parent, faded)?);
            replaced = stand_in.mode == FallbackMode::Replace;
        }
        if !replaced {
            match &node.content {
                Content::Group(children) => {
                    for child in children {
                        parts.extend(self.node(child, m, opacity)?);
                    }
                }
                Content::Shape {
                    shape,
                    fill: paint,
                    stroke,
                    ..
                } => {
                    if let Some(placed) = place(shape, m, self.k) {
                        // Where the shape was redrawn on the page, so are its
                        // paints.
                        let (sx, sy) = (placed.frame.sx, placed.frame.sy);
                        let paint = fill(paint.as_ref(), placed.area, sx, sy, opacity);
                        let line = line(stroke.as_ref(), placed.area, sx, sy, opacity);
                        parts.push(self.shape(&node.name, &placed, &paint, &line));
                    }
                }
                Content::Image(image) => {
                    parts.extend(self.picture(
                        &node.name,
                        image,
                        node.clip.as_ref(),
                        m,
                        opacity,
                    )?);
                }
                Content::Text(block) => {
                    parts.extend(self.text(&node.name, block, m, opacity));
                }
            }
        }
        Ok(self.together(&node.name, parts))
    }

    /// Several objects as a group, so that they move as one.
    fn together(&mut self, name: &str, mut parts: Vec<Drawn>) -> Option<Drawn> {
        if parts.len() < 2 {
            return parts.pop();
        }
        let bounds = parts.iter().fold(None, |all, p| union(all, p.bounds))?;
        let [l, t, r, b] = bounds;
        let (x, y, w, h) = (emu(l), emu(t), emu(r - l).max(0), emu(b - t).max(0));
        let id = self.named(name);
        let inside: String = parts.into_iter().map(|p| p.xml).collect();
        Some(Drawn {
            xml: format!(
                r#"<p:grpSp><p:nvGrpSpPr>{id}<p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/><a:chOff x="{x}" y="{y}"/><a:chExt cx="{w}" cy="{h}"/></a:xfrm></p:grpSpPr>{inside}</p:grpSp>"#
            ),
            bounds,
        })
    }
}

const NAMESPACES: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
const HEADER: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const RELATION: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const EMPTY_TREE: &str =
    r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#;

fn relations(list: &[(&str, String)]) -> String {
    let mut out = format!(
        r#"{HEADER}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#
    );
    for (i, (kind, target)) in list.iter().enumerate() {
        let _ = write!(
            out,
            r#"<Relationship Id="rId{}" Type="{RELATION}/{kind}" Target="{target}"/>"#,
            i + 1
        );
    }
    out.push_str("</Relationships>");
    out
}

/// The theme every presentation must have. Nothing on the slides uses it.
fn theme() -> String {
    let colours = [
        ("dk1", "000000"),
        ("lt1", "FFFFFF"),
        ("dk2", "1F1F1F"),
        ("lt2", "EEEEEE"),
        ("accent1", "4472C4"),
        ("accent2", "ED7D31"),
        ("accent3", "A5A5A5"),
        ("accent4", "FFC000"),
        ("accent5", "5B9BD5"),
        ("accent6", "70AD47"),
        ("hlink", "0563C1"),
        ("folHlink", "954F72"),
    ];
    let colours: String = colours
        .iter()
        .map(|(name, rgb)| format!(r#"<a:{name}><a:srgbClr val="{rgb}"/></a:{name}>"#))
        .collect();
    let font = r#"<a:latin typeface="Arial"/><a:ea typeface=""/><a:cs typeface=""/>"#;
    let solid = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
    let fills = solid.repeat(3);
    let lines = format!(r#"<a:ln w="9525">{solid}</a:ln>"#).repeat(3);
    let effects = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    format!(
        r#"{HEADER}<a:theme {NAMESPACES} name="Kinwell"><a:themeElements><a:clrScheme name="Kinwell">{colours}</a:clrScheme><a:fontScheme name="Kinwell"><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name="Kinwell"><a:fillStyleLst>{fills}</a:fillStyleLst><a:lnStyleLst>{lines}</a:lnStyleLst><a:effectStyleLst>{effects}</a:effectStyleLst><a:bgFillStyleLst>{fills}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
    )
}

pub(crate) fn pages_to_pptx(pages: &[Page<'_>]) -> Result<Pptx, ExportError> {
    let first = pages
        .first()
        .ok_or_else(|| ExportError::Invalid(tr("there are no formats to export").into()))?;
    for page in pages {
        check_scene(page.scene)?;
    }
    let (width, height) = (f64::from(first.width), f64::from(first.scene.height));
    // Large and tiny designs are scaled into the sizes PowerPoint takes.
    let k = EMU_PER_PX
        .max(SIDE.0 / width.min(height))
        .min(SIDE.1 / width.max(height));
    let size = |v: f64| (emu(v * k)).clamp(SIDE.0 as i64, SIDE.1 as i64);

    let mut notes = Notes::default();
    let mut media = Media::default();
    let mut slides = Vec::new();
    for page in pages {
        let scene = page.scene;
        let mut writer = Writer {
            k,
            next_id: 1,
            fonts: &scene.fonts,
            metrics: scene.fonts.iter().map(metrics).collect(),
            media: &mut media,
            used: Vec::new(),
            notes: &mut notes,
        };
        let shift = Transform::translate(-page.left, 0.0);
        let mut tree = String::new();
        for node in &scene.nodes {
            let Some(drawn) = writer.node(node, shift, 1.0)? else {
                continue;
            };
            // What belongs to another slide of a carousel is left to it.
            let [l, t, r, b] = drawn.bounds;
            if r > 0.0 && b > 0.0 && l < width * k && t < height * k {
                tree.push_str(&drawn.xml);
            }
        }
        let background = match scene.background {
            Some(c) if c[3] > 0 => format!(
                "<p:bg><p:bgPr><a:solidFill>{}</a:solidFill><a:effectLst/></p:bgPr></p:bg>",
                colour(c, 1.0)
            ),
            _ => String::new(),
        };
        let xml = format!(
            r#"{HEADER}<p:sld {NAMESPACES}><p:cSld>{background}<p:spTree>{EMPTY_TREE}{tree}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#
        );
        let mut targets = vec![(
            "slideLayout",
            "../slideLayouts/slideLayout1.xml".to_string(),
        )];
        targets.extend(
            writer
                .used
                .iter()
                .map(|&at| ("image", format!("../media/{}", media.files[at].0))),
        );
        slides.push((xml, relations(&targets)));
    }
    if pages.iter().any(|p| !p.scene.fonts.is_empty()) {
        notes.info(
            NoteKind::Font,
            None,
            tr("fonts are not put inside PowerPoint files, so whoever opens one needs them"),
        );
    }

    let mut types = format!(
        r#"{HEADER}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpeg" ContentType="image/jpeg"/>"#
    );
    let part = |name: &str, kind: &str| {
        format!(
            r#"<Override PartName="/ppt/{name}" ContentType="application/vnd.openxmlformats-officedocument.{kind}+xml"/>"#
        )
    };
    types += &part("presentation.xml", "presentationml.presentation.main");
    types += &part(
        "slideMasters/slideMaster1.xml",
        "presentationml.slideMaster",
    );
    types += &part(
        "slideLayouts/slideLayout1.xml",
        "presentationml.slideLayout",
    );
    types += &part("theme/theme1.xml", "theme");

    let mut targets = vec![
        ("slideMaster", "slideMasters/slideMaster1.xml".to_string()),
        ("theme", "theme/theme1.xml".to_string()),
    ];
    let mut listed = String::new();
    for i in 0..slides.len() {
        types += &part(
            &format!("slides/slide{}.xml", i + 1),
            "presentationml.slide",
        );
        targets.push(("slide", format!("slides/slide{}.xml", i + 1)));
        let _ = write!(
            listed,
            r#"<p:sldId id="{}" r:id="rId{}"/>"#,
            256 + i,
            targets.len()
        );
    }
    types.push_str("</Types>");

    let presentation = format!(
        r#"{HEADER}<p:presentation {NAMESPACES}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>{listed}</p:sldIdLst><p:sldSz cx="{}" cy="{}"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#,
        size(width),
        size(height)
    );
    let master = format!(
        r#"{HEADER}<p:sldMaster {NAMESPACES}><p:cSld><p:spTree>{EMPTY_TREE}</p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#
    );
    let layout = format!(
        r#"{HEADER}<p:sldLayout {NAMESPACES} type="blank" preserve="1"><p:cSld name="Blank"><p:spTree>{EMPTY_TREE}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#
    );
    let root = relations(&[("officeDocument", "ppt/presentation.xml".to_string())]);

    let mut files: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), types.into_bytes()),
        ("_rels/.rels".into(), root.into_bytes()),
        ("ppt/presentation.xml".into(), presentation.into_bytes()),
        (
            "ppt/_rels/presentation.xml.rels".into(),
            relations(&targets).into_bytes(),
        ),
        (
            "ppt/slideMasters/slideMaster1.xml".into(),
            master.into_bytes(),
        ),
        (
            "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
            relations(&[
                (
                    "slideLayout",
                    "../slideLayouts/slideLayout1.xml".to_string(),
                ),
                ("theme", "../theme/theme1.xml".to_string()),
            ])
            .into_bytes(),
        ),
        (
            "ppt/slideLayouts/slideLayout1.xml".into(),
            layout.into_bytes(),
        ),
        (
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
            relations(&[(
                "slideMaster",
                "../slideMasters/slideMaster1.xml".to_string(),
            )])
            .into_bytes(),
        ),
        ("ppt/theme/theme1.xml".into(), theme().into_bytes()),
    ];
    for (i, (xml, rels)) in slides.into_iter().enumerate() {
        files.push((format!("ppt/slides/slide{}.xml", i + 1), xml.into_bytes()));
        files.push((
            format!("ppt/slides/_rels/slide{}.xml.rels", i + 1),
            rels.into_bytes(),
        ));
    }
    for (name, bytes) in media.files {
        files.push((format!("ppt/media/{name}"), bytes));
    }
    Ok(Pptx {
        bytes: zipped(&files)?,
        notes: notes.0,
    })
}

fn zipped(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, ExportError> {
    let broken = |e: &dyn std::fmt::Display| ExportError::Encode(e.to_string());
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        // Pictures are packed already.
        let method = if name.starts_with("ppt/media/") {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let options = SimpleFileOptions::default().compression_method(method);
        zip.start_file(name.as_str(), options)
            .map_err(|e| broken(&e))?;
        zip.write_all(bytes).map_err(|e| broken(&e))?;
    }
    Ok(zip.finish().map_err(|e| broken(&e))?.into_inner())
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::*;

    fn entry(file: &[u8], name: &str) -> Option<String> {
        let mut zip = zip::ZipArchive::new(Cursor::new(file)).unwrap();
        let mut found = zip.by_name(name).ok()?;
        let mut text = String::new();
        found.read_to_string(&mut text).unwrap();
        Some(text)
    }

    fn square(name: &str, x: f32) -> Node {
        let shape = Shape::Rect {
            x,
            y: 10.0,
            w: 40.0,
            h: 40.0,
            radius: 0.0,
        };
        Node::shape(name, shape, [255, 0, 0, 255])
    }

    #[test]
    fn a_carousel_is_a_file_of_slides_with_only_what_each_shows() {
        let scene = Scene {
            width: 200.0,
            height: 100.0,
            background: Some([0, 0, 255, 255]),
            fonts: Vec::new(),
            nodes: vec![square("First & left", 10.0), square("Second", 150.0)],
        };
        let pages: Vec<Page<'_>> = [0.0, 100.0]
            .map(|left| Page {
                scene: &scene,
                left,
                width: 100.0,
            })
            .into();
        let file = pages_to_pptx(&pages).unwrap().bytes;
        let presentation = entry(&file, "ppt/presentation.xml").unwrap();
        // The smallest side PowerPoint takes is an inch, 96 px.
        assert!(presentation.contains(r#"<p:sldSz cx="952500" cy="952500"/>"#));
        let first = entry(&file, "ppt/slides/slide1.xml").unwrap();
        let second = entry(&file, "ppt/slides/slide2.xml").unwrap();
        assert!(first.contains("First &amp; left") && !first.contains("Second"));
        assert!(second.contains("Second") && !second.contains("First"));
        // 50 px into the second slide.
        assert!(second.contains(r#"<a:off x="476250" y="95250"/>"#));
        assert!(entry(&file, "ppt/slides/slide3.xml").is_none());
    }

    #[test]
    fn a_picture_cut_to_a_circle_stays_one_picture() {
        let raster = crate::Raster::from_rgba8(4, 2, vec![128; 32]).unwrap();
        let mut node = Node::new(
            "Photo",
            Content::Image(ImageBox {
                data: ImageData::Pixels(std::sync::Arc::new(raster)),
                x: 0.0,
                y: 0.0,
                w: 200.0,
                h: 100.0,
            }),
        );
        node.clip = Some(Shape::Ellipse {
            cx: 100.0,
            cy: 50.0,
            rx: 50.0,
            ry: 50.0,
        });
        let scene = Scene {
            width: 200.0,
            height: 100.0,
            background: None,
            fonts: Vec::new(),
            nodes: vec![node.clone(), node],
        };
        let made = to_pptx(&[&scene]).unwrap();
        assert!(made.notes.is_empty(), "{:?}", made.notes);
        let slide = entry(&made.bytes, "ppt/slides/slide1.xml").unwrap();
        assert_eq!(slide.matches("<p:pic>").count(), 2);
        assert!(slide.contains(r#"<a:srcRect l="25000" t="0" r="25000" b="0"/>"#));
        assert!(slide.contains(r#"prst="ellipse""#));
        // The same picture is kept once.
        let links = entry(&made.bytes, "ppt/slides/_rels/slide1.xml.rels").unwrap();
        assert_eq!(links.matches("media/").count(), 1);
    }

    #[test]
    fn a_gradient_reaches_the_corners_as_it_does_on_the_canvas() {
        let area = Area {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
        };
        // A gradient over the middle half of the box, left to right.
        let paint = Paint::Linear {
            from: (25.0, 0.0),
            to: (75.0, 0.0),
            stops: vec![
                Stop {
                    offset: 0.0,
                    color: [0, 0, 0, 255],
                },
                Stop {
                    offset: 1.0,
                    color: [255, 255, 255, 255],
                },
            ],
        };
        let written = fill(Some(&paint), area, 1.0, 1.0, 1.0);
        for stop in [
            r#"<a:gs pos="0"><a:srgbClr val="000000"/>"#,
            r#"<a:gs pos="25000"><a:srgbClr val="000000"/>"#,
            r#"<a:gs pos="75000"><a:srgbClr val="FFFFFF"/>"#,
            r#"<a:gs pos="100000"><a:srgbClr val="FFFFFF"/>"#,
            r#"<a:lin ang="0""#,
        ] {
            assert!(written.contains(stop), "{stop} in {written}");
        }
    }
}
