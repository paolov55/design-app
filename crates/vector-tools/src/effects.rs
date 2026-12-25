//! Distort, warp, blend and repeat.

use kurbo::{
    Affine, BezPath, CubicBez, ParamCurve, ParamCurveArclen, PathEl, PathSeg, Point, Rect, Vec2,
};

use crate::path::{ACCURACY, SAME};
use crate::{Anchor, AnchorKind, Path, Subpath, arrange};

fn map_points(path: &mut Path, f: impl Fn(Point) -> Point) {
    for a in path.subpaths.iter_mut().flat_map(|s| &mut s.anchors) {
        a.pos = f(a.pos);
        a.handle_in = a.handle_in.map(&f);
        a.handle_out = a.handle_out.map(&f);
        a.detect_kind();
    }
}

/// Cuts every segment into `n` cubic pieces (same shape), so that bending the
/// control points gives a faithful result.
fn subdivide(path: &Path, n: usize) -> Path {
    subdivide_by(path, |_| n)
}

fn subdivide_by(path: &Path, pieces: impl Fn(PathSeg) -> usize) -> Path {
    let subpaths = path
        .subpaths
        .iter()
        .map(|s| {
            let Some(first) = s.anchors.first() else {
                return s.clone();
            };
            let mut anchors = vec![Anchor::corner(first.pos)];
            for seg in s.segments() {
                let n = pieces(seg);
                let c = match seg {
                    PathSeg::Line(l) => CubicBez::new(
                        l.p0,
                        l.p0.lerp(l.p1, 1.0 / 3.0),
                        l.p0.lerp(l.p1, 2.0 / 3.0),
                        l.p1,
                    ),
                    other => other.to_cubic(),
                };
                for i in 0..n {
                    let part = c.subsegment(i as f64 / n as f64..(i + 1) as f64 / n as f64);
                    if let Some(a) = anchors.last_mut() {
                        a.handle_out = Some(part.p1);
                    }
                    anchors.push(Anchor {
                        handle_in: Some(part.p2),
                        ..Anchor::corner(part.p3)
                    });
                }
            }
            if s.closed && anchors.len() > 2 {
                let last = anchors.pop().unwrap_or(*first);
                anchors[0].handle_in = last.handle_in;
            }
            Subpath::new(anchors, s.closed)
        })
        .collect();
    Path {
        subpaths,
        fill_rule: path.fill_rule,
    }
}

/// Free distortion (envelope): moves every point of the outline through `f`.
pub fn distort(path: &Path, f: impl Fn(Point) -> Point) -> Path {
    let mut out = subdivide(path, 8);
    map_points(&mut out, f);
    out
}

/// How many columns an envelope's top and bottom are measured in.
const COLUMNS: usize = 256;

/// A shape that other shapes are bent to fill, as Illustrator's "make envelope
/// with top object" does.
pub struct Envelope {
    bounds: Rect,
    /// Where the shape starts and ends, down each column from left to right.
    columns: Vec<(f64, f64)>,
}

impl Envelope {
    /// None for a shape with no width or height to fill.
    pub fn new(shape: &Path) -> Option<Envelope> {
        let bounds = shape.bounds()?;
        if bounds.width() < SAME || bounds.height() < SAME {
            return None;
        }
        let mut sides: Vec<(Point, Point)> = Vec::new();
        let tolerance = bounds.width().max(bounds.height()) / 2000.0;
        for sub in &shape.subpaths {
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
            // An open path is filled as if closed.
            if let (Some(a), Some(b)) = (last, first) {
                sides.push((a, b));
            }
        }
        let found: Vec<Option<(f64, f64)>> = (0..=COLUMNS)
            .map(|i| {
                // Just inside, so that the outermost columns of a round shape
                // are not single points.
                let u = (i as f64 / COLUMNS as f64).clamp(0.002, 0.998);
                let x = bounds.x0 + u * bounds.width();
                let mut ends: Option<(f64, f64)> = None;
                for &(a, b) in &sides {
                    if (a.x <= x) == (b.x <= x) {
                        continue;
                    }
                    let y = a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x);
                    let (top, bottom) = ends.unwrap_or((y, y));
                    ends = Some((top.min(y), bottom.max(y)));
                }
                ends
            })
            .collect();
        // A gap between two pieces of the shape takes its neighbour's height.
        let mut last = found.iter().flatten().next().copied()?;
        let columns = found
            .into_iter()
            .map(|ends| {
                last = ends.unwrap_or(last);
                last
            })
            .collect();
        Some(Envelope { bounds, columns })
    }

    /// Bends `path` so that the box `from` fills the shape: each point keeps
    /// how far across it is, and how far it is from the top to the bottom.
    pub fn fit(&self, path: &Path, from: Rect) -> Path {
        let (w, h) = (from.width().max(SAME), from.height().max(SAME));
        let to = |p: Point| {
            let u = ((p.x - from.x0) / w).clamp(0.0, 1.0);
            let v = (p.y - from.y0) / h;
            let at = u * COLUMNS as f64;
            let i = (at.floor() as usize).min(COLUMNS - 1);
            let t = at - i as f64;
            let (a, b) = (self.columns[i], self.columns[i + 1]);
            let (top, bottom) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            Point::new(
                self.bounds.x0 + u * self.bounds.width(),
                top + v * (bottom - top),
            )
        };
        // Long sides are cut finer, so that they can follow the curve.
        let mut out = subdivide_by(path, |seg| {
            let across = (seg.end().x - seg.start().x).abs();
            ((across / w * 32.0).ceil() as usize).clamp(2, 32)
        });
        map_points(&mut out, to);
        out
    }
}

/// Illustrator's warp presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Warp {
    Arc,
    ArcLower,
    ArcUpper,
    Bulge,
    Flag,
    Wave,
    Rise,
    Squeeze,
}

/// Warps the shape within its own bounds. `bend` runs from -1 to 1.
pub fn warp(path: &Path, kind: Warp, bend: f64) -> Path {
    match path.bounds() {
        Some(bounds) => warp_within(path, kind, bend, bounds),
        None => path.clone(),
    }
}

/// `warp` as if `path` were part of a larger shape filling `b`, so that pieces
/// of one shape bend together.
pub fn warp_within(path: &Path, kind: Warp, bend: f64, b: Rect) -> Path {
    let bend = bend.clamp(-1.0, 1.0);
    let (hw, hh) = (b.width().max(SAME) / 2.0, b.height().max(SAME) / 2.0);
    let c = b.center();
    // A long, low shape such as a headline has to move by more than its own
    // height for the bend to show.
    let lift = hh.max(hw * 0.6);
    // An edge that moves into the shape may not pass the other one.
    let edge = if bend > 0.0 { lift } else { hh };
    distort(path, |p| {
        // Position relative to the centre, -1 to 1 on each axis.
        let (u, v) = ((p.x - c.x) / hw, (p.y - c.y) / hh);
        let arch = 1.0 - u * u;
        let dy = match kind {
            Warp::Arc => -bend * lift * arch,
            Warp::ArcLower => bend * edge * arch * (v + 1.0) / 2.0,
            Warp::ArcUpper => -bend * edge * arch * (1.0 - v) / 2.0,
            Warp::Bulge => bend * hh * arch * v,
            Warp::Flag => bend * lift * (u * std::f64::consts::PI).sin() * 0.5,
            Warp::Wave => bend * hh * (u * std::f64::consts::PI).sin() * (1.0 - v.abs().min(1.0)),
            Warp::Rise => -bend * lift * (u * std::f64::consts::FRAC_PI_2).sin() * 0.5,
            Warp::Squeeze => 0.0,
        };
        let dx = match kind {
            Warp::Squeeze => -bend * hw * u * (1.0 - v * v) * 0.5,
            _ => 0.0,
        };
        Point::new(p.x + dx, p.y + dy)
    })
}

/// Slants a shape about its centre. A positive `horizontal` angle moves the
/// top to the right, a positive `vertical` one lifts the right side. Angles are
/// degrees, kept within 80 either way.
pub fn skew(path: &Path, horizontal: f64, vertical: f64) -> Path {
    let Some(b) = path.bounds() else {
        return path.clone();
    };
    let c = b.center();
    let slope = |degrees: f64| degrees.clamp(-80.0, 80.0).to_radians().tan();
    let lean = Affine::new([1.0, -slope(vertical), -slope(horizontal), 1.0, 0.0, 0.0]);
    path.transformed(Affine::translate(c.to_vec2()) * lean * Affine::translate(-c.to_vec2()))
}

/// Tilts a shape away from the viewer. A positive `vertical` narrows the top
/// and a negative one the bottom; a positive `horizontal` narrows the left side
/// and a negative one the right. Both run from -0.9 to 0.9, the share of the
/// side that is lost. Straight sides stay straight.
pub fn perspective(path: &Path, horizontal: f64, vertical: f64) -> Path {
    let Some(b) = path.bounds() else {
        return path.clone();
    };
    let c = b.center();
    let (hw, hh) = (b.width().max(SAME) / 2.0, b.height().max(SAME) / 2.0);
    // `along` runs from -1 to 1 towards the far end, `across` sideways.
    let tilt = |across: f64, along: f64, amount: f64| {
        let amount = amount.clamp(-0.9, 0.9);
        let first = 1.0 - amount.max(0.0);
        let last = 1.0 - (-amount).max(0.0);
        let t = (along + 1.0) / 2.0;
        // Even steps crowd together towards the shorter side.
        let placed = t * first / (last * (1.0 - t) + first * t);
        let width = first + (last - first) * placed;
        (across * width, placed * 2.0 - 1.0)
    };
    distort(path, |p| {
        let (u, v) = ((p.x - c.x) / hw, (p.y - c.y) / hh);
        let (u, v) = tilt(u, v, vertical);
        let (v, u) = tilt(v, u, horizontal);
        Point::new(c.x + u * hw, c.y + v * hh)
    })
}

/// The corners of a box moved by `shifts`, as shares of its width and height:
/// top left, top right, bottom right, bottom left. None unless the four still
/// make a convex shape the same way round, which the distortion needs.
fn moved_corners(shifts: [[f64; 2]; 4]) -> Option<[Point; 4]> {
    let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let quad: [Point; 4] = std::array::from_fn(|i| {
        Point::new(square[i][0] + shifts[i][0], square[i][1] + shifts[i][1])
    });
    let convex = (0..4).all(|i| {
        let [a, b, c] = [0, 1, 2].map(|k| quad[(i + k) % 4]);
        (b - a).cross(c - b) > 0.01
    });
    convex.then_some(quad)
}

/// Whether `free_distort` can take these corners.
pub fn corners_hold(shifts: [[f64; 2]; 4]) -> bool {
    moved_corners(shifts).is_some()
}

/// Illustrator's Free Distort: moves the corners of the box around a shape
/// each on its own, and the shape with them, as a picture seen at an angle.
/// Straight sides stay straight. See `corners_hold` for the shifts it takes;
/// any others leave the shape as it is.
pub fn free_distort(path: &Path, shifts: [[f64; 2]; 4]) -> Path {
    let (Some(b), Some([p0, p1, p2, p3])) = (path.bounds(), moved_corners(shifts)) else {
        return path.clone();
    };
    // The projective map from the unit square onto the four points (Heckbert).
    let (d1, d2) = (p1 - p2, p3 - p2);
    let s = (p0 - p1) + (p2 - p3);
    let under = d1.cross(d2);
    let (g, h) = (s.cross(d2) / under, d1.cross(s) / under);
    let along = (p1 - p0) + p1.to_vec2() * g;
    let down = (p3 - p0) + p3.to_vec2() * h;
    let (w, ht) = (b.width().max(SAME), b.height().max(SAME));
    distort(path, |p| {
        let (u, v) = ((p.x - b.x0) / w, (p.y - b.y0) / ht);
        let at = (p0.to_vec2() + along * u + down * v) / (g * u + h * v + 1.0);
        Point::new(b.x0 + at.x * w, b.y0 + at.y * ht)
    })
}

/// Twirl: rotates points more the closer they are to the centre.
pub fn twirl(path: &Path, angle_deg: f64) -> Path {
    let Some(b) = path.bounds() else {
        return path.clone();
    };
    let c = b.center();
    let radius = (Point::new(b.x0, b.y0) - c).hypot().max(SAME);
    distort(path, |p| {
        let fall = (1.0 - (p - c).hypot() / radius).max(0.0);
        arrange::rotate(angle_deg * fall, c) * p
    })
}

/// Pucker (`amount < 0`, points out, sides in) and bloat (`> 0`, sides out).
/// `amount` runs from -1 to 1.
pub fn pucker_bloat(path: &Path, amount: f64) -> Path {
    let amount = amount.clamp(-1.0, 1.0);
    let Some(b) = path.bounds() else {
        return path.clone();
    };
    let c = b.center();
    let mut out = path.clone();
    for s in &mut out.subpaths {
        for i in 0..s.segment_count() {
            let Some((a, z)) = s.segment_ends(i) else {
                continue;
            };
            let Some(seg) = s.segment(i) else { continue };
            let q = match seg {
                PathSeg::Line(l) => CubicBez::new(
                    l.p0,
                    l.p0.lerp(l.p1, 1.0 / 3.0),
                    l.p0.lerp(l.p1, 2.0 / 3.0),
                    l.p1,
                ),
                other => other.to_cubic(),
            };
            s.anchors[a].handle_out = Some(q.p1 + (q.p1 - c) * amount);
            s.anchors[z].handle_in = Some(q.p2 + (q.p2 - c) * amount);
        }
        for a in &mut s.anchors {
            a.pos += (c - a.pos) * (amount * 0.5);
            a.handle_in = a.handle_in.map(|h| h + (c - h) * (amount * 0.1));
            a.handle_out = a.handle_out.map(|h| h + (c - h) * (amount * 0.1));
            a.kind = AnchorKind::Corner;
        }
    }
    out
}

/// Zig-zag (`smooth` gives waves): `ridges` per segment, `size` from the path.
pub fn zig_zag(path: &Path, size: f64, ridges: u32, smooth: bool) -> Path {
    let ridges = ridges.clamp(1, 200) as usize;
    let mut side = 1.0;
    displace(
        path,
        |_| ridges + 1,
        smooth,
        |n| {
            side = -side;
            n * (size * side)
        },
    )
}

/// Roughen: adds `detail` points per 100 px, pushed randomly by up to `size`.
/// The same `seed` always gives the same result.
pub fn roughen(path: &Path, size: f64, detail: f64, seed: u64, smooth: bool) -> Path {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    };
    let parts = |len: f64| ((len / 100.0 * detail.max(0.0)).round() as usize).clamp(1, 500);
    displace(path, parts, smooth, |_| {
        Vec2::new(random() * size, random() * size)
    })
}

/// Splits each segment into equal lengths and moves the new interior points.
fn displace(
    path: &Path,
    parts: impl Fn(f64) -> usize,
    smooth: bool,
    mut offset: impl FnMut(Vec2) -> Vec2,
) -> Path {
    let subpaths = path
        .subpaths
        .iter()
        .map(|s| {
            let Some(first) = s.anchors.first() else {
                return s.clone();
            };
            let mut points = vec![first.pos];
            for seg in s.segments() {
                let len = seg.arclen(ACCURACY);
                if len <= SAME {
                    continue;
                }
                let n = parts(len);
                for i in 1..n {
                    let t = seg.inv_arclen(len * i as f64 / n as f64, ACCURACY);
                    let ahead = seg.eval((t + 1e-3).min(1.0)) - seg.eval((t - 1e-3).max(0.0));
                    let normal = if ahead.hypot() > 0.0 {
                        ahead.normalize().turn_90()
                    } else {
                        Vec2::ZERO
                    };
                    points.push(seg.eval(t) + offset(normal));
                }
                points.push(seg.end());
            }
            if s.closed && points.len() > 2 && points[0].distance(points[points.len() - 1]) < SAME {
                points.pop();
            }
            Subpath::polyline(points, s.closed)
        })
        .collect();
    let out = Path {
        subpaths,
        fill_rule: path.fill_rule,
    };
    if smooth {
        crate::simplify::smooth(&out, 1.0)
    } else {
        out
    }
}

/// The blend tool: `steps` in-between shapes from `a` to `b` (ends excluded).
/// Points are matched by distance along the outline; neither end shape changes.
pub fn blend(a: &Path, b: &Path, steps: u32) -> Vec<Path> {
    let mut pairs = Vec::new();
    for (sa, sb) in a.subpaths.iter().zip(&b.subpaths) {
        if sa.segment_count() == 0 || sb.segment_count() == 0 {
            continue;
        }
        let closed = sa.closed && sb.closed;
        let (ta, mut tb) = (Outline::new(sa), Outline::new(sb));
        let mut phase = 0.0;
        if closed {
            (tb, phase) = match_start(&ta, sb);
        }
        // Both shapes get an anchor wherever either has one.
        let mut cuts: Vec<f64> = ta.breaks.clone();
        cuts.extend(tb.breaks.iter().map(|f| {
            if closed {
                (f - phase).rem_euclid(1.0)
            } else {
                *f
            }
        }));
        cuts.push(0.0);
        if !closed {
            cuts.push(1.0);
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|x, y| (*x - *y).abs() < 1e-4);
        if closed {
            cuts.retain(|&f| f < 1.0 - 1e-4);
        }
        pairs.push((
            ta.rebuild(&cuts, 0.0, closed),
            tb.rebuild(&cuts, phase, closed),
        ));
    }
    (1..=steps.min(1000))
        .map(|k| {
            let t = f64::from(k) / f64::from(steps + 1);
            let subpaths = pairs
                .iter()
                .map(|(x, y)| {
                    let anchors = x
                        .anchors
                        .iter()
                        .zip(&y.anchors)
                        .map(|(p, q)| {
                            let pos = p.pos.lerp(q.pos, t);
                            let handle = |h: Option<Point>, g: Option<Point>| {
                                (h.is_some() || g.is_some())
                                    .then(|| h.unwrap_or(p.pos).lerp(g.unwrap_or(q.pos), t))
                            };
                            let mut a = Anchor {
                                pos,
                                handle_in: handle(p.handle_in, q.handle_in),
                                handle_out: handle(p.handle_out, q.handle_out),
                                kind: AnchorKind::Corner,
                            };
                            a.detect_kind();
                            a
                        })
                        .collect();
                    Subpath::new(anchors, x.closed)
                })
                .collect();
            Path {
                subpaths,
                fill_rule: a.fill_rule,
            }
        })
        .collect()
}

/// A subpath addressed by fraction of its length.
struct Outline {
    segs: Vec<(PathSeg, f64, f64)>,
    /// Fraction at which each segment starts.
    breaks: Vec<f64>,
}

impl Outline {
    fn new(s: &Subpath) -> Outline {
        let lengths: Vec<f64> = s.segments().map(|g| g.arclen(ACCURACY)).collect();
        let total: f64 = lengths.iter().sum::<f64>().max(SAME);
        let mut done = 0.0;
        let segs: Vec<(PathSeg, f64, f64)> = s
            .segments()
            .zip(&lengths)
            .map(|(g, &l)| {
                let from = done / total;
                done += l;
                (g, from, done / total)
            })
            .collect();
        let breaks = segs.iter().map(|g| g.1).collect();
        Outline { segs, breaks }
    }

    /// Segment index and curve parameter at a fraction of the length.
    fn locate(&self, f: f64) -> (usize, f64) {
        let i = self
            .segs
            .iter()
            .position(|g| f < g.2)
            .unwrap_or(self.segs.len() - 1);
        let (seg, from, to) = self.segs[i];
        let local = ((f - from) / (to - from).max(1e-12)).clamp(0.0, 1.0);
        let t = if local <= 0.0 || local >= 1.0 {
            local
        } else {
            seg.inv_arclen(local * seg.arclen(ACCURACY), ACCURACY)
        };
        (i, t)
    }

    fn point(&self, f: f64) -> Point {
        let (i, t) = self.locate(f);
        self.segs[i].0.eval(t)
    }

    /// The same outline with anchors at exactly `cuts` (sorted), starting at
    /// fraction `phase`.
    fn rebuild(&self, cuts: &[f64], phase: f64, closed: bool) -> Subpath {
        let count = if closed { cuts.len() } else { cuts.len() - 1 };
        let start = self.point(phase);
        let mut anchors = vec![Anchor::corner(start)];
        for k in 0..count {
            let from = cuts[k] + phase;
            let to = if k + 1 < cuts.len() {
                cuts[k + 1] + phase
            } else {
                1.0 + phase
            };
            // Work from the middle so rounding cannot pick a neighbour.
            let mid = (from + to) / 2.0;
            let turn = if closed { mid.floor() } else { 0.0 };
            let (i, _) = self.locate(mid - turn);
            let (seg, a, b) = self.segs[i];
            let param = |f: f64| {
                let local = ((f - turn - a) / (b - a).max(1e-12)).clamp(0.0, 1.0);
                if local < 1e-6 {
                    0.0
                } else if local > 1.0 - 1e-6 {
                    1.0
                } else {
                    seg.inv_arclen(local * seg.arclen(ACCURACY), ACCURACY)
                }
            };
            let part = seg.subsegment(param(from)..param(to));
            let mut end = Anchor::corner(part.end());
            if !matches!(part, PathSeg::Line(_)) {
                let c = part.to_cubic();
                if let Some(last) = anchors.last_mut() {
                    last.handle_out = Some(c.p1);
                }
                end.handle_in = Some(c.p2);
            }
            anchors.push(end);
        }
        if closed && anchors.len() > 1 {
            let last = anchors.pop().unwrap_or_else(|| Anchor::corner(start));
            anchors[0].handle_in = last.handle_in;
        }
        Subpath::new(anchors, closed)
    }
}

/// Picks the direction and starting point on closed outline `b` that make
/// points travel least from `a`.
fn match_start(a: &Outline, b: &Subpath) -> (Outline, f64) {
    const N: usize = 64;
    const PHASES: usize = 256;
    let sample = |o: &Outline, n: usize| -> Vec<Point> {
        (0..n).map(|k| o.point(k as f64 / n as f64)).collect()
    };
    let centre = |p: &[Point]| p.iter().fold(Vec2::ZERO, |s, q| s + q.to_vec2()) / p.len() as f64;
    let pa = sample(a, N);
    let ca = centre(&pa);
    let mut reversed = b.clone();
    reversed.reverse();
    let mut best = (f64::INFINITY, Outline::new(b), 0.0);
    for candidate in [b.clone(), reversed] {
        let o = Outline::new(&candidate);
        let pb = sample(&o, PHASES);
        let cb = centre(&pb);
        let mut found = (f64::INFINITY, 0);
        for shift in 0..PHASES {
            let cost: f64 = (0..N)
                .map(|i| {
                    let q = pb[(i * PHASES / N + shift) % PHASES];
                    ((pa[i].to_vec2() - ca) - (q.to_vec2() - cb)).hypot2()
                })
                .sum();
            if cost < found.0 {
                found = (cost, shift);
            }
        }
        if found.0 < best.0 - 1e-6 {
            best = (found.0, o, found.1 as f64 / PHASES as f64);
        }
    }
    (best.1, best.2)
}

/// Copies arranged around `center`, the original first.
pub fn repeat_radial(path: &Path, count: u32, center: Point) -> Vec<Path> {
    let count = count.clamp(1, 1000);
    (0..count)
        .map(|i| {
            path.transformed(arrange::rotate(
                360.0 * f64::from(i) / f64::from(count),
                center,
            ))
        })
        .collect()
}

/// Rows and columns of copies with a gap between their bounds, row by row.
pub fn repeat_grid(path: &Path, columns: u32, rows: u32, gap: Vec2) -> Vec<Path> {
    let b = path.bounds().unwrap_or(Rect::ZERO);
    let (columns, rows) = (columns.clamp(1, 200), rows.clamp(1, 200));
    let mut out = Vec::new();
    for r in 0..rows {
        for c in 0..columns {
            let d = Vec2::new(
                f64::from(c) * (b.width() + gap.x),
                f64::from(r) * (b.height() + gap.y),
            );
            out.push(path.transformed(Affine::translate(d)));
        }
    }
    out
}

/// The mirrored copy across a line (see [`arrange::reflect`]).
pub fn mirror(path: &Path, axis_deg: f64, through: Point) -> Path {
    path.transformed(arrange::reflect(axis_deg, through))
}
