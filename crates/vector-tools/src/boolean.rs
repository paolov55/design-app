//! Combining shapes: the Pathfinder panel, the knife, and the pieces behind a
//! shape-builder tool. Curves stay curves.
//!
//! Path lists are ordered **bottom to top**, like layers. Open subpaths are
//! treated as closed.

use kurbo::{BezPath, CubicBez, ParamCurve, PathEl, PathSeg, Point, Shape as _};
use linesweeper::{BinaryOp, FillRule as LsFill};
use tandem_i18n::noop;

use crate::{Error, FillRule, Path, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum BooleanOp {
    /// In either.
    Unite,
    /// In the first but not the second.
    Subtract,
    /// In both.
    Intersect,
    /// In exactly one.
    Exclude,
}

/// One fragment of a [`divide`], [`trim`] or [`merge`].
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub path: Path,
    /// Indices of the input paths covering this piece, bottom to top. The last
    /// one gives the piece its appearance.
    pub sources: Vec<usize>,
}

/// One connected area: an outline and its holes.
type Region = Vec<BezPath>;

/// Runs the geometry engine once, returning connected areas.
fn engine(a: &BezPath, fill: LsFill, b: &BezPath, op: BinaryOp, eps: f64) -> Result<Vec<Region>> {
    let contours =
        std::panic::catch_unwind(|| linesweeper::binary_op_with_eps(a, b, fill, op, eps))
            .map_err(|_| Error::Geometry(noop("the shapes could not be combined").into()))?
            .map_err(|e| Error::Geometry(e.to_string()))?;
    let loops: Vec<BezPath> = contours
        .contours()
        .map(|c| c.path.clone())
        .filter(|p| p.area().abs() > 1e-3)
        .collect();
    Ok(nest(loops))
}

/// Whether `out`, filled non-zero, covers what `drawn` covers, judged at a
/// grid of points. A few may differ, lying on an edge.
fn covers_the_same(drawn: &BezPath, fill: LsFill, out: &BezPath) -> bool {
    const SIDE: u32 = 24;
    // Too long to check point by point, as traced pictures can be.
    if drawn.elements().len() > 600 {
        return true;
    }
    let r = drawn.bounding_box();
    let mut differ = 0;
    for x in 0..SIDE {
        for y in 0..SIDE {
            let p = Point::new(
                r.x0 + r.width() * (f64::from(x) + 0.43) / f64::from(SIDE),
                r.y0 + r.height() * (f64::from(y) + 0.57) / f64::from(SIDE),
            );
            let w = drawn.winding(p);
            let inside = match fill {
                LsFill::EvenOdd => w % 2 != 0,
                _ => w != 0,
            };
            differ += u32::from(inside != (out.winding(p) != 0));
        }
    }
    differ <= 2
}

/// Every curve as its two halves. The engine can misplace a crossing where a
/// shape cuts through its own long curves, and does not with the halves.
/// [`heal`] joins them up again. Only tried when cleaning a shape went wrong:
/// on shapes that share an edge, halves cut at different points stop matching.
fn halved(path: &BezPath) -> BezPath {
    let mut out = BezPath::new();
    let mut from = Point::ZERO;
    for &element in path.elements() {
        match element {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => {
                out.push(element);
                from = p;
            }
            PathEl::QuadTo(c, p) => {
                let whole = kurbo::QuadBez::new(from, c, p);
                for half in [whole.subsegment(0.0..0.5), whole.subsegment(0.5..1.0)] {
                    out.quad_to(half.p1, half.p2);
                }
                from = p;
            }
            PathEl::CurveTo(c1, c2, p) => {
                let whole = CubicBez::new(from, c1, c2, p);
                for half in [whole.subsegment(0.0..0.5), whole.subsegment(0.5..1.0)] {
                    out.curve_to(half.p1, half.p2, half.p3);
                }
                from = p;
            }
            PathEl::ClosePath => out.close_path(),
        }
    }
    out
}

/// Groups non-crossing loops into outlines and their holes, and sets each
/// loop's direction from its depth. The engine's own nesting is not used: it is
/// unreliable where loops touch each other.
fn nest(loops: Vec<BezPath>) -> Vec<Region> {
    let areas: Vec<f64> = loops.iter().map(|p| p.area()).collect();
    let boxes: Vec<kurbo::Rect> = loops.iter().map(|p| p.bounding_box()).collect();
    // Several points along each loop, so that a few lying on a shared boundary
    // cannot decide the answer.
    let samples: Vec<Vec<Point>> = loops
        .iter()
        .map(|p| {
            let segs: Vec<PathSeg> = p.segments().collect();
            let per = (16 / segs.len().max(1)).max(1);
            segs.iter()
                .flat_map(|s| (0..per).map(|k| s.eval((k as f64 + 0.5) / per as f64)))
                .collect()
        })
        .collect();
    let inside = |i: usize, j: usize| {
        let (a, b) = (boxes[i], boxes[j]);
        if areas[j].abs() <= areas[i].abs()
            || a.x0 < b.x0 - 1e-3
            || a.y0 < b.y0 - 1e-3
            || a.x1 > b.x1 + 1e-3
            || a.y1 > b.y1 + 1e-3
        {
            return false;
        }
        let hits = samples[i]
            .iter()
            .filter(|&&p| loops[j].winding(p) != 0)
            .count();
        hits * 2 > samples[i].len()
    };
    let containers: Vec<Vec<usize>> = (0..loops.len())
        .map(|i| {
            (0..loops.len())
                .filter(|&j| j != i && inside(i, j))
                .collect()
        })
        .collect();
    let oriented = |i: usize, positive: bool| {
        let path = heal(&loops[i]);
        if (path.area() > 0.0) == positive {
            path
        } else {
            path.reverse_subpaths()
        }
    };
    let mut regions: Vec<Region> = Vec::new();
    let mut region_of = vec![usize::MAX; loops.len()];
    // Outlines first, then attach each hole to the smallest outline around it.
    for i in 0..loops.len() {
        if containers[i].len().is_multiple_of(2) {
            region_of[i] = regions.len();
            regions.push(vec![oriented(i, true)]);
        }
    }
    for (i, around) in containers.iter().enumerate() {
        if around.len() % 2 == 1 {
            let parent = around
                .iter()
                .copied()
                .min_by(|&a, &b| areas[a].abs().total_cmp(&areas[b].abs()));
            if let Some(r) = parent.map(|p| region_of[p]).filter(|&r| r != usize::MAX) {
                regions[r].push(oriented(i, false));
            }
        }
    }
    regions
}

fn net_area(regions: &[Region]) -> f64 {
    regions.iter().flatten().map(|p| p.area()).sum()
}

/// Whether a result's area is possible for these inputs. Both inputs must be
/// clean (simple outlines, holes wound backwards).
fn plausible(result: f64, a: f64, b: f64, op: BinaryOp) -> bool {
    let tol = (a + b) * 1e-3 + 1.0;
    let (lo, hi) = match op {
        BinaryOp::Union => (a.max(b), a + b),
        BinaryOp::Intersection => (0.0, a.min(b)),
        BinaryOp::Difference => (a - b, a),
        BinaryOp::Xor => ((a - b).abs(), a + b),
    };
    result >= lo - tol && result <= hi + tol
}

/// Runs the engine with a default precision, retrying more coarsely if it
/// fails or, for clean inputs, returns an impossible area.
fn run(
    a: &BezPath,
    fill: LsFill,
    b: &BezPath,
    op: BinaryOp,
    clean_inputs: bool,
) -> Result<Vec<Region>> {
    if !a.is_finite() || !b.is_finite() {
        return Err(Error::NotFinite);
    }
    if a.elements().is_empty() && b.elements().is_empty() {
        return Ok(Vec::new());
    }
    let extent = |p: &BezPath| {
        let r = p.bounding_box();
        r.x0.abs().max(r.x1.abs()).max(r.y0.abs()).max(r.y1.abs())
    };
    let base = (extent(a).max(extent(b)) * f64::EPSILON * 64.0).max(1e-6);
    let (area_a, area_b) = if clean_inputs {
        (a.area(), b.area())
    } else {
        (0.0, 0.0)
    };
    let mut failure = Error::Geometry(noop("the shapes could not be combined").into());
    // The last tries also nudge the second shape, which breaks exact tangencies.
    for (eps, nudge) in [
        (base, 0.0),
        (base * 100.0, 0.0),
        (base, 1.3e-4),
        (base * 1000.0, -7.1e-4),
    ] {
        let moved;
        let b = if nudge == 0.0 {
            b
        } else {
            moved = kurbo::Affine::translate((nudge, nudge * 0.61)) * b.clone();
            &moved
        };
        match engine(a, fill, b, op, eps) {
            Ok(r) if !clean_inputs || plausible(net_area(&r), area_a, area_b, op) => return Ok(r),
            Ok(_) => failure = Error::Geometry(noop("the shapes could not be combined").into()),
            Err(e) => failure = e,
        }
    }
    Err(failure)
}

fn join_region(r: &Region) -> BezPath {
    r.iter()
        .flat_map(|p| p.elements().iter().copied())
        .collect()
}

fn flatten_regions(regions: &[Region]) -> BezPath {
    regions
        .iter()
        .flat_map(|r| r.iter().flat_map(|p| p.elements().iter().copied()))
        .collect()
}

fn to_path(regions: &[Region]) -> Path {
    Path::from_bez(&flatten_regions(regions))
}

/// Resolves fill rule, self-intersections and direction, so that the result
/// can be combined with non-zero filling.
fn clean(path: &Path) -> Result<BezPath> {
    let mut closed = path.clone();
    closed.subpaths.retain(|s| s.anchors.len() >= 2);
    closed.subpaths.iter_mut().for_each(|s| s.closed = true);
    let fill = match path.fill_rule {
        FillRule::NonZero => LsFill::NonZero,
        FillRule::EvenOdd => LsFill::EvenOdd,
    };
    let drawn = closed.to_bez();
    let resolve = |shape: &BezPath| -> Result<BezPath> {
        let empty = BezPath::new();
        Ok(flatten_regions(&run(
            shape,
            fill,
            &empty,
            BinaryOp::Union,
            false,
        )?))
    };
    let out = resolve(&drawn)?;
    if covers_the_same(&drawn, fill, &out) {
        return Ok(out);
    }
    let again = resolve(&halved(&drawn))?;
    Ok(if covers_the_same(&drawn, fill, &again) {
        again
    } else {
        out
    })
}

fn op(a: &BezPath, b: &BezPath, o: BinaryOp) -> Result<Vec<Region>> {
    run(a, LsFill::NonZero, b, o, true)
}

fn union_all(paths: &[Path]) -> Result<BezPath> {
    if let [only] = paths {
        return clean(only);
    }
    // All cleaned outlines wind the same way, so one non-zero pass unites them.
    let mut all = BezPath::new();
    let (mut largest, mut sum) = (0.0f64, 0.0);
    for p in paths {
        let c = clean(p)?;
        largest = largest.max(c.area());
        sum += c.area();
        all.extend(c);
    }
    let out = run(
        &all,
        LsFill::NonZero,
        &BezPath::new(),
        BinaryOp::Union,
        false,
    )?;
    let area = net_area(&out);
    let tol = sum * 1e-3 + 1.0;
    if area >= largest - tol && area <= sum + tol {
        return Ok(flatten_regions(&out));
    }
    // The single pass went wrong: add one shape at a time, each step checked.
    let mut acc = BezPath::new();
    for p in paths {
        acc = flatten_regions(&op(&acc, &clean(p)?, BinaryOp::Union)?);
    }
    Ok(acc)
}

/// Combines two paths.
pub fn boolean(a: &Path, b: &Path, how: BooleanOp) -> Result<Path> {
    let how = match how {
        BooleanOp::Unite => BinaryOp::Union,
        BooleanOp::Subtract => BinaryOp::Difference,
        BooleanOp::Intersect => BinaryOp::Intersection,
        BooleanOp::Exclude => BinaryOp::Xor,
    };
    Ok(to_path(&op(&clean(a)?, &clean(b)?, how)?))
}

/// Merges any number of shapes into one (also resolves self-intersections).
pub fn unite(paths: &[Path]) -> Result<Path> {
    Ok(Path::from_bez(&union_all(paths)?))
}

/// The bottom shape with everything above it cut away.
pub fn minus_front(paths: &[Path]) -> Result<Path> {
    let Some((first, rest)) = paths.split_first() else {
        return Ok(Path::default());
    };
    Ok(to_path(&op(
        &clean(first)?,
        &union_all(rest)?,
        BinaryOp::Difference,
    )?))
}

/// The top shape with everything below it cut away.
pub fn minus_back(paths: &[Path]) -> Result<Path> {
    let Some((last, rest)) = paths.split_last() else {
        return Ok(Path::default());
    };
    Ok(to_path(&op(
        &clean(last)?,
        &union_all(rest)?,
        BinaryOp::Difference,
    )?))
}

/// The area covered by every shape.
pub fn intersect(paths: &[Path]) -> Result<Path> {
    let Some((first, rest)) = paths.split_first() else {
        return Ok(Path::default());
    };
    let mut acc = clean(first)?;
    for p in rest {
        acc = flatten_regions(&op(&acc, &clean(p)?, BinaryOp::Intersection)?);
    }
    Ok(Path::from_bez(&acc))
}

/// The areas covered by an odd number of shapes.
pub fn exclude(paths: &[Path]) -> Result<Path> {
    let mut acc = BezPath::new();
    for p in paths {
        acc = flatten_regions(&op(&acc, &clean(p)?, BinaryOp::Xor)?);
    }
    Ok(Path::from_bez(&acc))
}

/// Splits overlapping shapes into non-overlapping pieces. Also the model for a
/// shape builder: merge pieces by uniting them, erase them by dropping them.
pub fn divide(paths: &[Path]) -> Result<Vec<Piece>> {
    let mut pieces: Vec<(Region, Vec<usize>)> = Vec::new();
    let mut covered = BezPath::new();
    for (i, path) in paths.iter().enumerate() {
        let shape = clean(path)?;
        let area = shape.bounding_box();
        let mut next = Vec::with_capacity(pieces.len() + 2);
        for (region, sources) in pieces {
            let outline = join_region(&region);
            if !outline.bounding_box().overlaps(area) {
                next.push((region, sources));
                continue;
            }
            let inside = op(&outline, &shape, BinaryOp::Intersection)?;
            if inside.is_empty() {
                next.push((region, sources));
                continue;
            }
            let mut both = sources.clone();
            both.push(i);
            next.extend(inside.into_iter().map(|r| (r, both.clone())));
            next.extend(
                op(&outline, &shape, BinaryOp::Difference)?
                    .into_iter()
                    .map(|r| (r, sources.clone())),
            );
        }
        next.extend(
            op(&shape, &covered, BinaryOp::Difference)?
                .into_iter()
                .map(|r| (r, vec![i])),
        );
        covered = flatten_regions(&op(&covered, &shape, BinaryOp::Union)?);
        pieces = next;
    }
    Ok(pieces
        .into_iter()
        .map(|(r, sources)| Piece {
            path: to_path(std::slice::from_ref(&r)),
            sources,
        })
        .collect())
}

/// Removes the hidden parts of each shape. Shapes keep their order; fully
/// hidden ones disappear.
pub fn trim(paths: &[Path]) -> Result<Vec<Piece>> {
    let mut above = BezPath::new();
    let mut out = Vec::new();
    for (i, p) in paths.iter().enumerate().rev() {
        let shape = clean(p)?;
        let visible = to_path(&op(&shape, &above, BinaryOp::Difference)?);
        above = flatten_regions(&op(&above, &shape, BinaryOp::Union)?);
        if !visible.is_empty() {
            out.push(Piece {
                path: visible,
                sources: vec![i],
            });
        }
    }
    out.reverse();
    Ok(out)
}

/// [`trim`], then unites pieces whose `key` (for example the fill colour) is
/// equal. `keys` must have one entry per path.
pub fn merge<K: PartialEq>(paths: &[Path], keys: &[K]) -> Result<Vec<Piece>> {
    if keys.len() != paths.len() {
        return Err(Error::Invalid(noop("merge needs one key per path")));
    }
    let mut groups: Vec<(usize, Vec<Path>, Vec<usize>)> = Vec::new();
    for piece in trim(paths)? {
        let i = piece.sources[0];
        match groups.iter_mut().find(|g| keys[g.0] == keys[i]) {
            Some(g) => {
                g.1.push(piece.path);
                g.2.push(i);
            }
            None => groups.push((i, vec![piece.path], vec![i])),
        }
    }
    groups
        .into_iter()
        .map(|(_, parts, sources)| {
            Ok(Piece {
                path: unite(&parts)?,
                sources,
            })
        })
        .collect()
}

/// Keeps only what falls inside the top shape.
pub fn crop(paths: &[Path]) -> Result<Vec<Piece>> {
    let Some((cropper, rest)) = paths.split_last() else {
        return Ok(Vec::new());
    };
    let cropper = clean(cropper)?;
    let mut out = Vec::new();
    for piece in trim(rest)? {
        let inside = to_path(&op(&clean(&piece.path)?, &cropper, BinaryOp::Intersection)?);
        if !inside.is_empty() {
            out.push(Piece {
                path: inside,
                sources: piece.sources,
            });
        }
    }
    Ok(out)
}

/// Separate connected areas of one shape.
pub fn split_areas(path: &Path) -> Result<Vec<Path>> {
    let regions = run(
        &clean(path)?,
        LsFill::NonZero,
        &BezPath::new(),
        BinaryOp::Union,
        false,
    )?;
    Ok(regions
        .iter()
        .map(|r| to_path(std::slice::from_ref(r)))
        .collect())
}

/// The knife: cuts a shape along the open path `blade`. Returns the separate
/// pieces (one if the blade does not go all the way across).
pub fn knife(path: &Path, blade: &Path) -> Result<Vec<Path>> {
    // A hair-thin cut: far below a pixel at any practical zoom.
    const WIDTH: f64 = 0.02;
    let style = kurbo::Stroke::new(WIDTH)
        .with_caps(kurbo::Cap::Butt)
        .with_join(kurbo::Join::Round);
    let cut = kurbo::stroke(blade.to_bez(), &style, &Default::default(), 1e-3);
    let regions = op(&clean(path)?, &cut, BinaryOp::Difference)?;
    Ok(regions
        .iter()
        .map(|r| to_path(std::slice::from_ref(r)))
        .collect())
}

// ---------------------------------------------------------------------------
// Cleaning up engine output.

/// Removes the extra points the engine leaves where it split segments: collinear
/// line pieces are merged and halves of one curve are rejoined.
fn heal(path: &BezPath) -> BezPath {
    let mut segs: Vec<PathSeg> = path.segments().filter(|s| !is_tiny(*s)).collect();
    if segs.len() < 2 {
        return path.clone();
    }
    let mut i = 0;
    while segs.len() > 2 && i < segs.len() {
        let j = (i + 1) % segs.len();
        match try_merge(segs[i], segs[j]) {
            Some(m) => {
                segs[i] = m;
                segs.remove(j);
                i = i.saturating_sub(1);
            }
            None => i += 1,
        }
    }
    let mut out = BezPath::new();
    out.move_to(segs[0].start());
    for (k, s) in segs.iter().enumerate() {
        match s {
            PathSeg::Line(_) if k + 1 == segs.len() => {}
            PathSeg::Line(l) => out.line_to(l.p1),
            PathSeg::Quad(q) => out.quad_to(q.p1, q.p2),
            PathSeg::Cubic(c) => out.curve_to(c.p1, c.p2, c.p3),
        }
    }
    out.close_path();
    out
}

fn is_tiny(s: PathSeg) -> bool {
    let c = s.to_cubic();
    [c.p1, c.p2, c.p3].iter().all(|p| p.distance(c.p0) < 1e-5)
}

fn try_merge(a: PathSeg, b: PathSeg) -> Option<PathSeg> {
    match (a, b) {
        (PathSeg::Line(a), PathSeg::Line(b)) => {
            let (u, v) = (a.p1 - a.p0, b.p1 - b.p0);
            let straight = u.cross(v).abs() <= 1e-7 * u.hypot() * v.hypot() && u.dot(v) > 0.0;
            straight.then(|| PathSeg::Line(kurbo::Line::new(a.p0, b.p1)))
        }
        (PathSeg::Cubic(a), PathSeg::Cubic(b)) => unsplit(a, b).map(PathSeg::Cubic),
        _ => None,
    }
}

/// Reverses a de Casteljau split, if `a` and `b` really are two halves.
fn unsplit(a: CubicBez, b: CubicBez) -> Option<CubicBez> {
    let (into, out) = (a.p3 - a.p2, b.p1 - b.p0);
    let (li, lo) = (into.hypot(), out.hypot());
    if li < 1e-9 || lo < 1e-9 || into.cross(out).abs() > 1e-4 * li * lo || into.dot(out) <= 0.0 {
        return None;
    }
    let t = li / (li + lo);
    let whole = CubicBez::new(
        a.p0,
        a.p0 + (a.p1 - a.p0) / t,
        b.p3 + (b.p2 - b.p3) / (1.0 - t),
        b.p3,
    );
    let near = |x: Point, y: Point| x.distance(y) < 1e-4;
    let (l, r) = (whole.subsegment(0.0..t), whole.subsegment(t..1.0));
    (near(l.p1, a.p1)
        && near(l.p2, a.p2)
        && near(l.p3, a.p3)
        && near(r.p1, b.p1)
        && near(r.p2, b.p2))
    .then_some(whole)
}
