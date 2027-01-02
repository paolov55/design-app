//! The editable path: anchors with direction handles, as in the pen tool.

use kurbo::{
    Affine, BezPath, CubicBez, Line, ParamCurve, ParamCurveArclen, ParamCurveNearest, PathEl,
    PathSeg, Point, Rect, Shape as _, Vec2,
};
use tandem_i18n::noop;

/// Distance under which two points count as the same point.
pub(crate) const SAME: f64 = 1e-6;
/// Accuracy used for lengths and nearest-point searches, in pixels.
pub(crate) const ACCURACY: f64 = 1e-4;

/// How the two handles of an anchor move together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum AnchorKind {
    /// Handles are independent.
    #[default]
    Corner,
    /// Handles stay on one straight line; lengths are independent.
    Smooth,
    /// Handles stay on one line and have equal length.
    Symmetric,
}

/// A point on the path, with optional direction handles (absolute positions).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Anchor {
    #[cfg_attr(feature = "schema", schemars(with = "crate::schema::Xy"))]
    pub pos: Point,
    /// Handle of the segment arriving at this anchor.
    #[cfg_attr(feature = "schema", schemars(with = "Option<crate::schema::Xy>"))]
    pub handle_in: Option<Point>,
    /// Handle of the segment leaving this anchor.
    #[cfg_attr(feature = "schema", schemars(with = "Option<crate::schema::Xy>"))]
    pub handle_out: Option<Point>,
    pub kind: AnchorKind,
}

impl Anchor {
    pub fn corner(pos: impl Into<Point>) -> Self {
        Anchor {
            pos: pos.into(),
            handle_in: None,
            handle_out: None,
            kind: AnchorKind::Corner,
        }
    }

    /// An anchor whose handles are `pos - out` and `pos + out`.
    pub fn symmetric(pos: impl Into<Point>, out: impl Into<Vec2>) -> Self {
        let (pos, out) = (pos.into(), out.into());
        Anchor {
            pos,
            handle_in: Some(pos - out),
            handle_out: Some(pos + out),
            kind: AnchorKind::Symmetric,
        }
    }

    /// Moves the anchor together with its handles.
    pub fn translate(&mut self, d: Vec2) {
        self.pos += d;
        self.handle_in = self.handle_in.map(|p| p + d);
        self.handle_out = self.handle_out.map(|p| p + d);
    }

    fn transform(&mut self, m: Affine) {
        self.pos = m * self.pos;
        self.handle_in = self.handle_in.map(|p| m * p);
        self.handle_out = self.handle_out.map(|p| m * p);
    }

    /// Drops handles that sit on the anchor itself.
    pub(crate) fn tidy(&mut self) {
        if self.handle_in.is_some_and(|h| h.distance(self.pos) < SAME) {
            self.handle_in = None;
        }
        if self.handle_out.is_some_and(|h| h.distance(self.pos) < SAME) {
            self.handle_out = None;
        }
    }

    /// Works out the kind from where the handles are.
    pub(crate) fn detect_kind(&mut self) {
        self.kind = AnchorKind::Corner;
        let (Some(i), Some(o)) = (self.handle_in, self.handle_out) else {
            return;
        };
        let (i, o) = (i - self.pos, o - self.pos);
        let (li, lo) = (i.hypot(), o.hypot());
        if li < SAME || lo < SAME || i.dot(o) >= 0.0 || (i.cross(o) / (li * lo)).abs() > 1e-3 {
            return;
        }
        self.kind = if (li - lo).abs() <= 1e-3 * li.max(lo) {
            AnchorKind::Symmetric
        } else {
            AnchorKind::Smooth
        };
    }
}

/// One continuous run of anchors, open or closed.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Subpath {
    pub anchors: Vec<Anchor>,
    pub closed: bool,
}

impl Subpath {
    pub fn new(anchors: Vec<Anchor>, closed: bool) -> Self {
        Subpath { anchors, closed }
    }

    pub fn polyline(points: impl IntoIterator<Item = impl Into<Point>>, closed: bool) -> Self {
        Subpath {
            anchors: points.into_iter().map(Anchor::corner).collect(),
            closed,
        }
    }

    /// Number of segments. Segment `i` runs from anchor `i` to anchor `i + 1`
    /// (wrapping to 0 on closed subpaths).
    pub fn segment_count(&self) -> usize {
        match self.anchors.len() {
            0 | 1 => 0,
            n if self.closed => n,
            n => n - 1,
        }
    }

    /// Anchor indices at the two ends of segment `i`.
    pub fn segment_ends(&self, i: usize) -> Option<(usize, usize)> {
        (i < self.segment_count()).then(|| (i, (i + 1) % self.anchors.len()))
    }

    pub fn segment(&self, i: usize) -> Option<PathSeg> {
        let (a, b) = self.segment_ends(i)?;
        Some(segment_between(&self.anchors[a], &self.anchors[b]))
    }

    pub fn segments(&self) -> impl Iterator<Item = PathSeg> + '_ {
        (0..self.segment_count()).filter_map(|i| self.segment(i))
    }

    /// Reverses the drawing direction. The shape does not change.
    pub fn reverse(&mut self) {
        self.anchors.reverse();
        for a in &mut self.anchors {
            std::mem::swap(&mut a.handle_in, &mut a.handle_out);
        }
        if self.closed && self.anchors.len() > 1 {
            // Keep the same start anchor.
            self.anchors.rotate_right(1);
        }
    }

    pub(crate) fn append_to(&self, out: &mut BezPath) {
        let Some(first) = self.anchors.first() else {
            return;
        };
        out.move_to(first.pos);
        for i in 0..self.segment_count() {
            let Some(seg) = self.segment(i) else { continue };
            match seg {
                // The straight closing side is drawn by `close_path`.
                PathSeg::Line(_) if self.closed && i + 1 == self.segment_count() => {}
                PathSeg::Line(l) => out.line_to(l.p1),
                PathSeg::Quad(q) => out.quad_to(q.p1, q.p2),
                PathSeg::Cubic(c) => out.curve_to(c.p1, c.p2, c.p3),
            }
        }
        if self.closed {
            out.close_path();
        }
    }
}

pub(crate) fn segment_between(a: &Anchor, b: &Anchor) -> PathSeg {
    match (a.handle_out, b.handle_in) {
        (None, None) => PathSeg::Line(Line::new(a.pos, b.pos)),
        (c1, c2) => PathSeg::Cubic(CubicBez::new(
            a.pos,
            c1.unwrap_or(a.pos),
            c2.unwrap_or(b.pos),
            b.pos,
        )),
    }
}

/// Which areas of a path are filled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

/// A vector object: one or more subpaths filled together (a compound path).
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Path {
    pub subpaths: Vec<Subpath>,
    pub fill_rule: FillRule,
}

impl Path {
    pub fn new(subpaths: Vec<Subpath>) -> Self {
        Path {
            subpaths,
            fill_rule: FillRule::NonZero,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.subpaths.iter().all(|s| s.anchors.is_empty())
    }

    pub fn anchor_count(&self) -> usize {
        self.subpaths.iter().map(|s| s.anchors.len()).sum()
    }

    pub fn subpath(&self, sub: usize) -> crate::Result<&Subpath> {
        self.subpaths.get(sub).ok_or(crate::Error::OutOfRange)
    }

    pub fn anchor(&self, sub: usize, i: usize) -> crate::Result<&Anchor> {
        self.subpath(sub)?
            .anchors
            .get(i)
            .ok_or(crate::Error::OutOfRange)
    }

    /// The path as Bézier commands, ready for any renderer.
    pub fn to_bez(&self) -> BezPath {
        let mut out = BezPath::new();
        for s in &self.subpaths {
            s.append_to(&mut out);
        }
        out
    }

    /// Builds an editable path from Bézier commands. Quadratics become cubics
    /// and smooth joints are recognised.
    pub fn from_bez(bez: &BezPath) -> Path {
        fn finish(subs: &mut Vec<Subpath>, mut cur: Subpath) {
            if cur.anchors.len() < 2 {
                return;
            }
            // A closing segment that returns to the start duplicates the first anchor.
            let first = cur.anchors[0].pos;
            if cur.closed && cur.anchors.len() > 2 {
                let last = cur.anchors[cur.anchors.len() - 1];
                if last.pos.distance(first) < SAME {
                    cur.anchors[0].handle_in = last.handle_in;
                    cur.anchors.pop();
                }
            }
            for a in &mut cur.anchors {
                a.tidy();
                a.detect_kind();
            }
            subs.push(cur);
        }

        let mut subs = Vec::new();
        let mut cur = Subpath::default();
        let mut start = Point::ZERO;
        for el in bez.elements() {
            // Commands that follow a close continue from the start point.
            if cur.anchors.is_empty() && !matches!(el, PathEl::MoveTo(_) | PathEl::ClosePath) {
                cur.anchors.push(Anchor::corner(start));
            }
            match *el {
                PathEl::MoveTo(p) => {
                    finish(&mut subs, std::mem::take(&mut cur));
                    start = p;
                    cur.anchors.push(Anchor::corner(p));
                }
                PathEl::LineTo(p) => cur.anchors.push(Anchor::corner(p)),
                PathEl::QuadTo(c, p) => {
                    let p0 = cur.anchors.last().map_or(start, |a| a.pos);
                    let c1 = p0 + (c - p0) * (2.0 / 3.0);
                    let c2 = p + (c - p) * (2.0 / 3.0);
                    push_curve(&mut cur, c1, c2, p);
                }
                PathEl::CurveTo(c1, c2, p) => push_curve(&mut cur, c1, c2, p),
                PathEl::ClosePath => {
                    cur.closed = true;
                    finish(&mut subs, std::mem::take(&mut cur));
                }
            }
        }
        finish(&mut subs, cur);
        Path::new(subs)
    }

    /// Parses SVG path data (the `d` attribute).
    pub fn from_svg(d: &str) -> crate::Result<Path> {
        let bez = BezPath::from_svg(d)
            .map_err(|_| crate::Error::Invalid(noop("not valid SVG path data")))?;
        if !bez.is_finite() {
            return Err(crate::Error::NotFinite);
        }
        Ok(Path::from_bez(&bez))
    }

    /// SVG path data (the `d` attribute).
    pub fn to_svg(&self) -> String {
        self.to_bez().to_svg()
    }

    /// Tight bounds of the drawn shape (handles excluded), or `None` if empty.
    pub fn bounds(&self) -> Option<Rect> {
        let mut r: Option<Rect> = None;
        for s in &self.subpaths {
            if let Some(a) = s.anchors.first() {
                let first = Rect::from_points(a.pos, a.pos);
                r = Some(r.map_or(first, |r| r.union(first)));
            }
            for seg in s.segments() {
                let b = seg.bounding_box();
                r = Some(r.map_or(b, |r| r.union(b)));
            }
        }
        r
    }

    /// Total length of all segments.
    pub fn length(&self) -> f64 {
        self.subpaths
            .iter()
            .flat_map(|s| s.segments())
            .map(|s| s.arclen(ACCURACY))
            .sum()
    }

    /// Enclosed area. Open subpaths are treated as closed; holes wound the
    /// opposite way subtract.
    pub fn area(&self) -> f64 {
        let mut closed = self.clone();
        for s in &mut closed.subpaths {
            s.closed = true;
        }
        closed.to_bez().area().abs()
    }

    /// Whether `p` is inside the filled area, following the fill rule.
    pub fn contains(&self, p: Point) -> bool {
        let w = self.to_bez().winding(p);
        match self.fill_rule {
            FillRule::NonZero => w != 0,
            FillRule::EvenOdd => w % 2 != 0,
        }
    }

    /// Point on the outline closest to `p`.
    pub fn nearest(&self, p: Point) -> Option<Nearest> {
        let mut best: Option<Nearest> = None;
        for (si, s) in self.subpaths.iter().enumerate() {
            for (gi, seg) in s.segments().enumerate() {
                let n = seg.nearest(p, ACCURACY);
                let d = n.distance_sq.sqrt();
                if best.is_none_or(|b| d < b.distance) {
                    best = Some(Nearest {
                        subpath: si,
                        segment: gi,
                        t: n.t,
                        point: seg.eval(n.t),
                        distance: d,
                    });
                }
            }
        }
        best
    }

    /// Applies an affine transform to anchors and handles.
    pub fn transform(&mut self, m: Affine) {
        for s in &mut self.subpaths {
            for a in &mut s.anchors {
                a.transform(m);
            }
        }
    }

    pub fn transformed(&self, m: Affine) -> Path {
        let mut p = self.clone();
        p.transform(m);
        p
    }

    /// Scales and moves the path so its bounds become `target`. An axis with no
    /// extent (a straight horizontal or vertical line) is only moved.
    pub fn fit_to(&self, target: Rect) -> Path {
        let Some(b) = self.bounds() else {
            return self.clone();
        };
        let sx = if b.width() > SAME {
            target.width() / b.width()
        } else {
            1.0
        };
        let sy = if b.height() > SAME {
            target.height() / b.height()
        } else {
            1.0
        };
        self.transformed(
            Affine::translate(target.origin().to_vec2())
                * Affine::scale_non_uniform(sx, sy)
                * Affine::translate(-b.origin().to_vec2()),
        )
    }

    /// The path stretched into the unit square, plus the bounds it had. Store
    /// this in a layer and `fit_to` each format's rectangle to draw it.
    pub fn normalized(&self) -> (Path, Rect) {
        let b = self.bounds().unwrap_or(Rect::ZERO);
        (self.fit_to(Rect::new(0.0, 0.0, 1.0, 1.0)), b)
    }

    /// Adds the subpaths of `other`, making a compound path.
    pub fn append(&mut self, other: &Path) {
        self.subpaths.extend(other.subpaths.iter().cloned());
    }

    /// Splits a compound path into one path per subpath.
    pub fn release_compound(&self) -> Vec<Path> {
        self.subpaths
            .iter()
            .map(|s| Path {
                subpaths: vec![s.clone()],
                fill_rule: self.fill_rule,
            })
            .collect()
    }

    pub fn reverse(&mut self) {
        self.subpaths.iter_mut().for_each(Subpath::reverse);
    }

    pub fn is_finite(&self) -> bool {
        self.subpaths.iter().flat_map(|s| &s.anchors).all(|a| {
            a.pos.is_finite()
                && a.handle_in.is_none_or(|p| p.is_finite())
                && a.handle_out.is_none_or(|p| p.is_finite())
        })
    }
}

fn push_curve(cur: &mut Subpath, c1: Point, c2: Point, p: Point) {
    if let Some(prev) = cur.anchors.last_mut() {
        prev.handle_out = Some(c1);
    }
    cur.anchors.push(Anchor {
        handle_in: Some(c2),
        ..Anchor::corner(p)
    });
}

/// Result of [`Path::nearest`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nearest {
    pub subpath: usize,
    pub segment: usize,
    /// Curve parameter of the closest point, 0 to 1.
    pub t: f64,
    pub point: Point,
    pub distance: f64,
}
