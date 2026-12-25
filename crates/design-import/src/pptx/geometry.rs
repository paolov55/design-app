//! The outlines of shapes: the ready-made ones by name, and hand-drawn ones
//! with their little formulas.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use super::xml::{self, Node};
use crate::types::*;

/// Longest outline kept of one shape.
const MAX_SEGMENTS: usize = 100_000;
/// Longest list of formulas read of one shape.
const MAX_GUIDES: usize = 2_000;

/// Values a shape's formulas and coordinates are written in.
pub(super) struct Guides(HashMap<String, f64>);

impl Guides {
    /// For a shape of the given size in its own units.
    pub fn new(width: f64, height: f64) -> Guides {
        let mut all = HashMap::new();
        let mut set = |name: &str, value: f64| {
            all.insert(name.to_string(), value);
        };
        let (short, long) = (width.min(height), width.max(height));
        set("w", width);
        set("h", height);
        set("l", 0.0);
        set("t", 0.0);
        set("r", width);
        set("b", height);
        set("hc", width / 2.0);
        set("vc", height / 2.0);
        set("ss", short);
        set("ls", long);
        for n in [2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 16.0, 32.0] {
            set(&format!("wd{n}"), width / n);
            set(&format!("hd{n}"), height / n);
            set(&format!("ssd{n}"), short / n);
        }
        for (name, value) in [
            ("cd2", 10_800_000.0),
            ("cd4", 5_400_000.0),
            ("cd8", 2_700_000.0),
            ("3cd4", 16_200_000.0),
            ("3cd8", 8_100_000.0),
            ("5cd8", 13_500_000.0),
            ("7cd8", 18_900_000.0),
        ] {
            set(name, value);
        }
        Guides(all)
    }

    pub fn value(&self, text: &str) -> f64 {
        let v = text
            .parse()
            .ok()
            .or_else(|| self.0.get(text).copied())
            .unwrap_or(0.0);
        if v.is_finite() { v } else { 0.0 }
    }

    /// Reads the formulas of an `a:avLst` or `a:gdLst`.
    pub fn read(&mut self, list: Node<'_>) {
        for guide in xml::elements(list).take(MAX_GUIDES) {
            let (Some(name), Some(formula)) = (xml::attr(guide, "name"), xml::attr(guide, "fmla"))
            else {
                continue;
            };
            let value = self.formula(formula);
            self.0.insert(name.to_string(), value);
        }
    }

    fn formula(&self, formula: &str) -> f64 {
        let mut words = formula.split_whitespace();
        let op = words.next().unwrap_or_default();
        let mut next = || words.next().map_or(0.0, |w| self.value(w));
        let (x, y, z) = (next(), next(), next());
        let angle = |a: f64| (a / 60_000.0).to_radians();
        let v = match op {
            "val" => x,
            "*/" => x * y / z,
            "+-" => x + y - z,
            "+/" => (x + y) / z,
            "?:" => {
                if x > 0.0 {
                    y
                } else {
                    z
                }
            }
            "abs" => x.abs(),
            "at2" => y.atan2(x).to_degrees() * 60_000.0,
            "cat2" => x * z.atan2(y).cos(),
            "sat2" => x * z.atan2(y).sin(),
            "cos" => x * angle(y).cos(),
            "sin" => x * angle(y).sin(),
            "tan" => x * angle(y).tan(),
            "max" => x.max(y),
            "min" => x.min(y),
            "mod" => (x * x + y * y + z * z).sqrt(),
            "pin" => {
                if y < x {
                    x
                } else if y > z {
                    z
                } else {
                    y
                }
            }
            "sqrt" => x.sqrt(),
            _ => 0.0,
        };
        if v.is_finite() { v } else { 0.0 }
    }
}

fn curve(c: (f64, f64), d: (f64, f64), p: (f64, f64)) -> PathSegment {
    let point = |(x, y)| Point { x, y };
    PathSegment::CubicTo(point(c), point(d), point(p))
}

/// Points given as shares of the box, joined by straight lines.
fn polygon(points: &[(f64, f64)], w: f64, h: f64) -> Geometry {
    let mut path: Vec<PathSegment> = points
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| {
            let p = Point { x: x * w, y: y * h };
            if i == 0 {
                PathSegment::MoveTo(p)
            } else {
                PathSegment::LineTo(p)
            }
        })
        .collect();
    path.push(PathSegment::Close);
    Geometry::Path(path)
}

fn regular(sides: u32, inner: Option<f64>, w: f64, h: f64) -> Geometry {
    let count = if inner.is_some() { sides * 2 } else { sides };
    let points: Vec<(f64, f64)> = (0..count)
        .map(|i| {
            let reach = match inner {
                Some(inner) if i % 2 == 1 => inner,
                _ => 0.5,
            };
            let a = TAU * f64::from(i) / f64::from(count) - PI / 2.0;
            (0.5 + reach * a.cos(), 0.5 + reach * a.sin())
        })
        .collect();
    polygon(&points, w, h)
}

/// The ready-made shape called `name`, filling a box of `w` by `h`. `None`
/// for one that is not known.
pub(super) fn preset(name: &str, adjust: Option<Node<'_>>, w: f64, h: f64) -> Option<Geometry> {
    let mut guides = Guides::new(w, h);
    if let Some(list) = adjust {
        guides.read(list);
    }
    let adj = |name: &str, default: f64| guides.0.get(name).copied().unwrap_or(default) / 100_000.0;
    let short = w.min(h);
    let rect = |r: f64| Geometry::Rect {
        rect: Rect::new(0.0, 0.0, w, h),
        rx: r,
        ry: r,
    };
    Some(match name {
        "rect" | "flowChartProcess" | "snip1Rect" | "frame" => rect(0.0),
        "roundRect"
        | "flowChartAlternateProcess"
        | "round2SameRect"
        | "round1Rect"
        | "round2DiagRect" => {
            rect(short * adj("adj", adj("adj1", 16_667.0) * 100_000.0).clamp(0.0, 0.5))
        }
        "flowChartTerminator" => rect(short / 2.0),
        "ellipse" | "flowChartConnector" => Geometry::Ellipse {
            center: Point {
                x: w / 2.0,
                y: h / 2.0,
            },
            rx: w / 2.0,
            ry: h / 2.0,
        },
        "line" | "straightConnector1" => Geometry::Path(vec![
            PathSegment::MoveTo(Point { x: 0.0, y: 0.0 }),
            PathSegment::LineTo(Point { x: w, y: h }),
        ]),
        "bentConnector2" => Geometry::Path(vec![
            PathSegment::MoveTo(Point { x: 0.0, y: 0.0 }),
            PathSegment::LineTo(Point { x: w, y: 0.0 }),
            PathSegment::LineTo(Point { x: w, y: h }),
        ]),
        "bentConnector3" => {
            let x = w * adj("adj1", 50_000.0);
            Geometry::Path(vec![
                PathSegment::MoveTo(Point { x: 0.0, y: 0.0 }),
                PathSegment::LineTo(Point { x, y: 0.0 }),
                PathSegment::LineTo(Point { x, y: h }),
                PathSegment::LineTo(Point { x: w, y: h }),
            ])
        }
        "triangle" | "flowChartExtract" => {
            let top = adj("adj", 50_000.0);
            polygon(&[(top, 0.0), (1.0, 1.0), (0.0, 1.0)], w, h)
        }
        "rtTriangle" => polygon(&[(0.0, 0.0), (1.0, 1.0), (0.0, 1.0)], w, h),
        "diamond" | "flowChartDecision" => {
            polygon(&[(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)], w, h)
        }
        "parallelogram" | "flowChartInputOutput" => {
            let s = (short * adj("adj", 25_000.0) / w).clamp(0.0, 1.0);
            polygon(&[(s, 0.0), (1.0, 0.0), (1.0 - s, 1.0), (0.0, 1.0)], w, h)
        }
        "trapezoid" => {
            let s = (short * adj("adj", 25_000.0) / w).clamp(0.0, 0.5);
            polygon(&[(s, 0.0), (1.0 - s, 0.0), (1.0, 1.0), (0.0, 1.0)], w, h)
        }
        "pentagon" => regular(5, None, w, h),
        "hexagon" => {
            let s = (short * adj("adj", 25_000.0) / w).clamp(0.0, 0.5);
            let points = [
                (s, 0.0),
                (1.0 - s, 0.0),
                (1.0, 0.5),
                (1.0 - s, 1.0),
                (s, 1.0),
                (0.0, 0.5),
            ];
            polygon(&points, w, h)
        }
        "heptagon" => regular(7, None, w, h),
        "octagon" => {
            let s = short * adj("adj", 29_289.0).clamp(0.0, 0.5);
            let (x, y) = (s / w, s / h);
            let points = [
                (x, 0.0),
                (1.0 - x, 0.0),
                (1.0, y),
                (1.0, 1.0 - y),
                (1.0 - x, 1.0),
                (x, 1.0),
                (0.0, 1.0 - y),
                (0.0, y),
            ];
            polygon(&points, w, h)
        }
        "decagon" => regular(10, None, w, h),
        "dodecagon" => regular(12, None, w, h),
        "star4" => regular(4, Some(adj("adj", 12_500.0)), w, h),
        "star5" => regular(5, Some(adj("adj", 19_098.0)), w, h),
        "star6" => regular(6, Some(adj("adj", 28_868.0)), w, h),
        "star8" => regular(8, Some(adj("adj", 37_500.0)), w, h),
        "star10" => regular(10, Some(adj("adj", 42_533.0)), w, h),
        "star12" => regular(12, Some(adj("adj", 37_500.0)), w, h),
        "star16" => regular(16, Some(adj("adj", 37_500.0)), w, h),
        "star24" => regular(24, Some(adj("adj", 37_500.0)), w, h),
        "star32" => regular(32, Some(adj("adj", 37_500.0)), w, h),
        "flowChartManualInput" => polygon(&[(0.0, 0.2), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)], w, h),
        "flowChartMerge" => polygon(&[(0.0, 0.0), (1.0, 0.0), (0.5, 1.0)], w, h),
        "flowChartDelay" => {
            let (rx, ry) = (w / 2.0, h / 2.0);
            let mut path = vec![
                PathSegment::MoveTo(Point { x: 0.0, y: 0.0 }),
                PathSegment::LineTo(Point { x: rx, y: 0.0 }),
            ];
            arc((rx, 0.0), (rx, ry), -PI / 2.0, PI, |c, d, p| {
                path.push(curve(c, d, p));
            });
            path.push(PathSegment::LineTo(Point { x: 0.0, y: h }));
            path.push(PathSegment::Close);
            Geometry::Path(path)
        }
        "pie" | "arc" => {
            let pie = name == "pie";
            let degrees = |v: f64| (v * 100_000.0 / 60_000.0).to_radians();
            let from = degrees(adj("adj1", if pie { 0.0 } else { 16_200_000.0 }));
            let to = degrees(adj("adj2", if pie { 16_200_000.0 } else { 0.0 }));
            let sweep = (to - from).rem_euclid(TAU);
            let (rx, ry) = (w / 2.0, h / 2.0);
            let t = (rx * from.sin()).atan2(ry * from.cos());
            let start = (rx + rx * t.cos(), ry + ry * t.sin());
            let at = Point {
                x: start.0,
                y: start.1,
            };
            let mut path = if pie {
                vec![
                    PathSegment::MoveTo(Point { x: rx, y: ry }),
                    PathSegment::LineTo(at),
                ]
            } else {
                vec![PathSegment::MoveTo(at)]
            };
            arc(start, (rx, ry), from, sweep, |c, d, p| {
                path.push(curve(c, d, p));
            });
            if pie {
                path.push(PathSegment::Close);
            }
            Geometry::Path(path)
        }
        "leftBrace" | "rightBrace" => {
            let turn = (short * 0.083).min(h / 4.0);
            let (end, tip) = if name == "leftBrace" {
                (w, 0.0)
            } else {
                (0.0, w)
            };
            let (middle, half) = (w / 2.0, h / 2.0);
            let p = |x, y| Point { x, y };
            Geometry::Path(vec![
                PathSegment::MoveTo(p(end, 0.0)),
                PathSegment::QuadTo(p(middle, 0.0), p(middle, turn)),
                PathSegment::LineTo(p(middle, half - turn)),
                PathSegment::QuadTo(p(middle, half), p(tip, half)),
                PathSegment::QuadTo(p(middle, half), p(middle, half + turn)),
                PathSegment::LineTo(p(middle, h - turn)),
                PathSegment::QuadTo(p(middle, h), p(end, h)),
            ])
        }
        "curvedConnector3" => {
            let x = w * adj("adj1", 50_000.0);
            Geometry::Path(vec![
                PathSegment::MoveTo(Point { x: 0.0, y: 0.0 }),
                curve((x / 2.0, 0.0), (x, h / 4.0), (x, h / 2.0)),
                curve((x, h * 0.75), ((x + w) / 2.0, h), (w, h)),
            ])
        }
        "rightArrow" | "leftArrow" | "upArrow" | "downArrow" | "leftRightArrow"
        | "stripedRightArrow" => {
            let upright = matches!(name, "upArrow" | "downArrow");
            let (along, across) = if upright { (h, w) } else { (w, h) };
            let shaft = (1.0 - adj("adj1", 50_000.0).clamp(0.0, 1.0)) / 2.0;
            let head = (across.min(along) * adj("adj2", 50_000.0) / along).clamp(0.0, 1.0);
            let mut points = vec![
                (0.0, shaft),
                (1.0 - head, shaft),
                (1.0 - head, 0.0),
                (1.0, 0.5),
                (1.0 - head, 1.0),
                (1.0 - head, 1.0 - shaft),
                (0.0, 1.0 - shaft),
            ];
            if name == "leftRightArrow" {
                points.truncate(6);
                points.remove(0);
                points.extend([
                    (head, 1.0 - shaft),
                    (head, 1.0),
                    (0.0, 0.5),
                    (head, 0.0),
                    (head, shaft),
                ]);
            }
            for p in &mut points {
                *p = match name {
                    "leftArrow" => (1.0 - p.0, p.1),
                    "upArrow" => (p.1, 1.0 - p.0),
                    "downArrow" => (p.1, p.0),
                    _ => *p,
                };
            }
            polygon(&points, w, h)
        }
        "chevron" | "homePlate" => {
            let head = (short * adj("adj", 50_000.0) / w).clamp(0.0, 1.0);
            let mut points = vec![
                (0.0, 0.0),
                (1.0 - head, 0.0),
                (1.0, 0.5),
                (1.0 - head, 1.0),
                (0.0, 1.0),
            ];
            if name == "chevron" {
                points.push((head, 0.5));
            }
            polygon(&points, w, h)
        }
        "plus" | "mathPlus" => {
            let s = short * adj("adj", 25_000.0).clamp(0.0, 0.5);
            let (x, y) = (s / w, s / h);
            let points = [
                (x, 0.0),
                (1.0 - x, 0.0),
                (1.0 - x, y),
                (1.0, y),
                (1.0, 1.0 - y),
                (1.0 - x, 1.0 - y),
                (1.0 - x, 1.0),
                (x, 1.0),
                (x, 1.0 - y),
                (0.0, 1.0 - y),
                (0.0, y),
                (x, y),
            ];
            polygon(&points, w, h)
        }
        "wedgeRectCallout" | "wedgeRoundRectCallout" => {
            let tip = (0.5 + adj("adj1", -20_833.0), 0.5 + adj("adj2", 62_500.0));
            let points = [
                (0.0, 0.0),
                (1.0, 0.0),
                (1.0, 1.0),
                (0.45, 1.0),
                tip,
                (0.2, 1.0),
                (0.0, 1.0),
            ];
            polygon(&points, w, h)
        }
        _ => return None,
    })
}

/// A hand-drawn shape (`a:custGeom`), stretched over a box of `w` by `h`. The
/// first outline is what is filled and the second what is drawn around.
pub(super) fn custom(
    node: Node<'_>,
    mut guides: Guides,
    w: f64,
    h: f64,
) -> (Vec<PathSegment>, Vec<PathSegment>) {
    let (width, height) = (guides.value("w"), guides.value("h"));
    for list in ["avLst", "gdLst"] {
        if let Some(list) = xml::child(node, list) {
            guides.read(list);
        }
    }
    let (mut filled, mut drawn) = (Vec::new(), Vec::new());
    for path in xml::child(node, "pathLst")
        .into_iter()
        .flat_map(xml::elements)
    {
        let unit = |name: &str, whole: f64| {
            xml::number(path, name)
                .filter(|v| *v > 0.0)
                .unwrap_or(whole.max(1.0))
        };
        let (sx, sy) = (w / unit("w", width), h / unit("h", height));
        let mut out = Vec::new();
        let mut at = (0.0, 0.0);
        let mut start = at;
        for command in xml::elements(path) {
            if out.len() + filled.len() + drawn.len() >= MAX_SEGMENTS {
                break;
            }
            let points: Vec<(f64, f64)> = xml::elements(command)
                .take(3)
                .map(|p| {
                    let v = |name| xml::attr(p, name).map_or(0.0, |v| guides.value(v));
                    (v("x"), v("y"))
                })
                .collect();
            let px = |p: (f64, f64)| Point {
                x: p.0 * sx,
                y: p.1 * sy,
            };
            match (command.tag_name().name(), points.as_slice()) {
                ("moveTo", &[p]) => {
                    out.push(PathSegment::MoveTo(px(p)));
                    (at, start) = (p, p);
                }
                ("lnTo", &[p]) => {
                    out.push(PathSegment::LineTo(px(p)));
                    at = p;
                }
                ("quadBezTo", &[c, p]) => {
                    out.push(PathSegment::QuadTo(px(c), px(p)));
                    at = p;
                }
                ("cubicBezTo", &[c, d, p]) => {
                    out.push(PathSegment::CubicTo(px(c), px(d), px(p)));
                    at = p;
                }
                ("arcTo", _) => {
                    let v = |name| xml::attr(command, name).map_or(0.0, |v| guides.value(v));
                    let radii = (v("wR"), v("hR"));
                    let from = (v("stAng") / 60_000.0).to_radians();
                    let sweep = (v("swAng") / 60_000.0).to_radians().clamp(-TAU, TAU);
                    at = arc(at, radii, from, sweep, |c, d, p| {
                        out.push(PathSegment::CubicTo(px(c), px(d), px(p)));
                    });
                }
                ("close", _) => {
                    out.push(PathSegment::Close);
                    at = start;
                }
                _ => {}
            }
        }
        if xml::attr(path, "fill") != Some("none") {
            filled.extend_from_slice(&out);
        }
        if xml::attr(path, "stroke").is_none_or(xml::flag) {
            drawn.extend_from_slice(&out);
        }
    }
    (filled, drawn)
}

/// Draws part of an ellipse from `at` as curves and says where it ends. The
/// angles are those seen on screen, not the ellipse's own.
fn arc(
    at: (f64, f64),
    (rx, ry): (f64, f64),
    from: f64,
    sweep: f64,
    mut curve: impl FnMut((f64, f64), (f64, f64), (f64, f64)),
) -> (f64, f64) {
    if rx <= 0.0 || ry <= 0.0 || sweep == 0.0 {
        return at;
    }
    let own = |a: f64| (rx * a.sin()).atan2(ry * a.cos());
    let start = own(from);
    let mut turn = own(from + sweep) - start;
    // The same way round as asked, however the angles wrap.
    if sweep > 0.0 && turn <= 1e-9 {
        turn += TAU;
    } else if sweep < 0.0 && turn >= -1e-9 {
        turn -= TAU;
    }
    let center = (at.0 - rx * start.cos(), at.1 - ry * start.sin());
    let steps = (turn.abs() / (PI / 2.0)).ceil().max(1.0);
    let step = turn / steps;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let point = |a: f64| (center.0 + rx * a.cos(), center.1 + ry * a.sin());
    let slope = |a: f64| (-rx * a.sin() * k, ry * a.cos() * k);
    let mut end = at;
    for i in 0..steps as u32 {
        let a = start + step * f64::from(i);
        let b = a + step;
        let (p, q) = (point(a), point(b));
        let (s, t) = (slope(a), slope(b));
        curve((p.0 + s.0, p.1 + s.1), (q.0 - t.0, q.1 - t.1), q);
        end = q;
    }
    end
}
