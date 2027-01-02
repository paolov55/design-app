//! Node editing: what the direct-selection, pen-add/delete, convert-anchor,
//! scissors and join tools do.

use kurbo::{ParamCurve, PathSeg, Point, Rect, Vec2};
use tandem_i18n::noop;

use crate::freehand::fit_single;
use crate::path::{ACCURACY, SAME};
use crate::{Anchor, AnchorKind, Error, Path, Result, Subpath};

/// Which of an anchor's two direction handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum HandleSide {
    In,
    Out,
}

/// Address of an anchor inside a [`Path`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AnchorRef {
    pub subpath: usize,
    pub anchor: usize,
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Handle(AnchorRef, HandleSide),
    Anchor(AnchorRef),
    Segment {
        subpath: usize,
        segment: usize,
        t: f64,
        point: Point,
    },
    Fill,
}

/// Hit test for direct selection. Handles are only tested for the anchors in
/// `selected` (the ones whose handles are on screen). `tol` is in document
/// pixels, so divide a screen tolerance by the zoom.
pub fn hit_test(path: &Path, p: Point, tol: f64, selected: &[AnchorRef]) -> Option<Hit> {
    let mut best: Option<(f64, Hit)> = None;
    let mut consider = |d: f64, hit: Hit| {
        if d <= tol && best.is_none_or(|(b, _)| d < b) {
            best = Some((d, hit));
        }
    };
    for &r in selected {
        let Ok(a) = path.anchor(r.subpath, r.anchor) else {
            continue;
        };
        for (h, side) in [
            (a.handle_in, HandleSide::In),
            (a.handle_out, HandleSide::Out),
        ] {
            if let Some(h) = h {
                consider(h.distance(p), Hit::Handle(r, side));
            }
        }
    }
    if let Some((_, h)) = best {
        return Some(h);
    }
    let mut consider = |d: f64, hit: Hit| {
        if d <= tol && best.is_none_or(|(b, _)| d < b) {
            best = Some((d, hit));
        }
    };
    for (si, s) in path.subpaths.iter().enumerate() {
        for (ai, a) in s.anchors.iter().enumerate() {
            consider(
                a.pos.distance(p),
                Hit::Anchor(AnchorRef {
                    subpath: si,
                    anchor: ai,
                }),
            );
        }
    }
    if let Some((_, h)) = best {
        return Some(h);
    }
    if let Some(n) = path.nearest(p)
        && n.distance <= tol
    {
        return Some(Hit::Segment {
            subpath: n.subpath,
            segment: n.segment,
            t: n.t,
            point: n.point,
        });
    }
    path.contains(p).then_some(Hit::Fill)
}

/// Anchors inside a marquee rectangle.
pub fn anchors_in_rect(path: &Path, r: Rect) -> Vec<AnchorRef> {
    let r = r.abs();
    path.subpaths
        .iter()
        .enumerate()
        .flat_map(|(si, s)| {
            s.anchors.iter().enumerate().filter_map(move |(ai, a)| {
                let inside =
                    a.pos.x >= r.x0 && a.pos.x <= r.x1 && a.pos.y >= r.y0 && a.pos.y <= r.y1;
                inside.then_some(AnchorRef {
                    subpath: si,
                    anchor: ai,
                })
            })
        })
        .collect()
}

/// Moves a set of anchors (with their handles).
pub fn move_anchors(path: &mut Path, which: &[AnchorRef], delta: Vec2) {
    let mut which = which.to_vec();
    which.sort_unstable();
    which.dedup();
    for r in which {
        if let Some(a) = path
            .subpaths
            .get_mut(r.subpath)
            .and_then(|s| s.anchors.get_mut(r.anchor))
        {
            a.translate(delta);
        }
    }
}

fn anchor_mut(path: &mut Path, r: AnchorRef) -> Result<&mut Anchor> {
    path.subpaths
        .get_mut(r.subpath)
        .and_then(|s| s.anchors.get_mut(r.anchor))
        .ok_or(Error::OutOfRange)
}

/// Drags one direction handle. With `independent` (Alt-drag) the anchor turns
/// into a corner and the other handle stays put; otherwise smooth and symmetric
/// anchors keep their rule.
pub fn move_handle(
    path: &mut Path,
    r: AnchorRef,
    side: HandleSide,
    to: Point,
    independent: bool,
) -> Result<()> {
    let a = anchor_mut(path, r)?;
    if independent {
        a.kind = AnchorKind::Corner;
    }
    let pos = a.pos;
    let v = to - pos;
    let (this, other) = match side {
        HandleSide::In => (&mut a.handle_in, &mut a.handle_out),
        HandleSide::Out => (&mut a.handle_out, &mut a.handle_in),
    };
    *this = Some(to);
    if v.hypot() > SAME {
        match a.kind {
            AnchorKind::Corner => {}
            AnchorKind::Smooth => {
                if let Some(o) = other {
                    *o = pos - v.normalize() * (*o - pos).hypot();
                }
            }
            AnchorKind::Symmetric => *other = Some(pos - v),
        }
    }
    a.tidy();
    Ok(())
}

/// Changes an anchor's kind, like the convert-anchor tool. `Corner` keeps the
/// handles where they are (use [`remove_handles`] to make the corner sharp).
/// `Smooth` and `Symmetric` align the handles, creating them from the
/// neighbouring anchors if there are none.
pub fn set_kind(path: &mut Path, r: AnchorRef, kind: AnchorKind) -> Result<()> {
    let s = path.subpaths.get(r.subpath).ok_or(Error::OutOfRange)?;
    let n = s.anchors.len();
    let a = *s.anchors.get(r.anchor).ok_or(Error::OutOfRange)?;
    let prev = (r.anchor > 0 || s.closed).then(|| s.anchors[(r.anchor + n - 1) % n].pos);
    let next = (r.anchor + 1 < n || s.closed).then(|| s.anchors[(r.anchor + 1) % n].pos);

    let target = anchor_mut(path, r)?;
    target.kind = kind;
    if kind == AnchorKind::Corner {
        return Ok(());
    }
    let vin = a.handle_in.map(|h| h - a.pos);
    let vout = a.handle_out.map(|h| h - a.pos);
    // Direction of travel through the anchor.
    let dir = match (vin, vout) {
        (Some(i), Some(o)) => o.normalize() - i.normalize(),
        (Some(i), None) => -i,
        (None, Some(o)) => o,
        (None, None) => next.unwrap_or(a.pos) - prev.unwrap_or(a.pos),
    };
    if dir.hypot() < SAME {
        return Ok(());
    }
    let dir = dir.normalize();
    let mut lin = vin.map_or_else(
        || prev.map_or(0.0, |p| p.distance(a.pos) / 3.0),
        Vec2::hypot,
    );
    let mut lout = vout.map_or_else(
        || next.map_or(0.0, |p| p.distance(a.pos) / 3.0),
        Vec2::hypot,
    );
    if kind == AnchorKind::Symmetric {
        let l = match (lin > 0.0, lout > 0.0) {
            (true, true) => (lin + lout) / 2.0,
            _ => lin.max(lout),
        };
        (lin, lout) = (l, l);
    }
    target.handle_in = (lin > SAME).then(|| a.pos - dir * lin);
    target.handle_out = (lout > SAME).then(|| a.pos + dir * lout);
    Ok(())
}

/// Removes both handles, giving a sharp corner.
pub fn remove_handles(path: &mut Path, r: AnchorRef) -> Result<()> {
    let a = anchor_mut(path, r)?;
    a.handle_in = None;
    a.handle_out = None;
    a.kind = AnchorKind::Corner;
    Ok(())
}

/// Adds an anchor at parameter `t` of a segment without changing the shape.
pub fn insert_anchor(path: &mut Path, subpath: usize, segment: usize, t: f64) -> Result<AnchorRef> {
    let s = path.subpaths.get_mut(subpath).ok_or(Error::OutOfRange)?;
    let (i, j) = s.segment_ends(segment).ok_or(Error::OutOfRange)?;
    let seg = s.segment(segment).ok_or(Error::OutOfRange)?;
    let t = t.clamp(1e-6, 1.0 - 1e-6);
    let new = match seg {
        PathSeg::Cubic(c) => {
            let (l, r) = (c.subsegment(0.0..t), c.subsegment(t..1.0));
            s.anchors[i].handle_out = Some(l.p1);
            s.anchors[j].handle_in = Some(r.p2);
            // A symmetric neighbour becomes merely smooth once one side shortens.
            for k in [i, j] {
                if s.anchors[k].kind == AnchorKind::Symmetric {
                    s.anchors[k].kind = AnchorKind::Smooth;
                }
                s.anchors[k].tidy();
            }
            let mut a = Anchor {
                pos: l.p3,
                handle_in: Some(l.p2),
                handle_out: Some(r.p1),
                kind: AnchorKind::Smooth,
            };
            a.tidy();
            a
        }
        other => Anchor::corner(other.eval(t)),
    };
    s.anchors.insert(i + 1, new);
    Ok(AnchorRef {
        subpath,
        anchor: i + 1,
    })
}

/// Deletes an anchor. With `keep_shape` (the pen's delete-anchor tool) the two
/// neighbouring segments are replaced by the single curve that best follows
/// them; without it they are simply joined. A subpath left with fewer than two
/// anchors is removed.
pub fn remove_anchor(path: &mut Path, r: AnchorRef, keep_shape: bool) -> Result<()> {
    let s = path.subpaths.get_mut(r.subpath).ok_or(Error::OutOfRange)?;
    let n = s.anchors.len();
    if r.anchor >= n {
        return Err(Error::OutOfRange);
    }
    let interior = s.closed && n > 2 || r.anchor > 0 && r.anchor + 1 < n;
    if keep_shape && interior {
        let prev = (r.anchor + n - 1) % n;
        let next = (r.anchor + 1) % n;
        let before = s.segment(prev).ok_or(Error::OutOfRange)?;
        let after = s.segment(r.anchor).ok_or(Error::OutOfRange)?;
        let both_lines = matches!(before, PathSeg::Line(_)) && matches!(after, PathSeg::Line(_));
        if !both_lines {
            let mut pts: Vec<Point> = (0..=24).map(|k| before.eval(k as f64 / 24.0)).collect();
            pts.extend((1..=24).map(|k| after.eval(k as f64 / 24.0)));
            let c = fit_single(&pts, start_tangent(before), end_tangent(after));
            s.anchors[prev].handle_out = Some(c.p1);
            s.anchors[next].handle_in = Some(c.p2);
            for k in [prev, next] {
                if s.anchors[k].kind == AnchorKind::Symmetric {
                    s.anchors[k].kind = AnchorKind::Smooth;
                }
                s.anchors[k].tidy();
            }
        }
    }
    s.anchors.remove(r.anchor);
    if s.anchors.len() < 2 {
        path.subpaths.remove(r.subpath);
    }
    Ok(())
}

fn start_tangent(s: PathSeg) -> Vec2 {
    let c = s.to_cubic();
    [c.p1, c.p2, c.p3]
        .iter()
        .map(|&p| p - c.p0)
        .find(|v| v.hypot() > SAME)
        .unwrap_or(Vec2::ZERO)
}

/// Points backwards along the curve from its end.
fn end_tangent(s: PathSeg) -> Vec2 {
    let c = s.to_cubic();
    [c.p2, c.p1, c.p0]
        .iter()
        .map(|&p| p - c.p3)
        .find(|v| v.hypot() > SAME)
        .unwrap_or(Vec2::ZERO)
}

/// Reshapes a segment by dragging the point at `t` by `delta`, moving only the
/// two handles (direct selection dragging a curve).
pub fn drag_segment(
    path: &mut Path,
    subpath: usize,
    segment: usize,
    t: f64,
    delta: Vec2,
) -> Result<()> {
    let s = path.subpaths.get_mut(subpath).ok_or(Error::OutOfRange)?;
    let (i, j) = s.segment_ends(segment).ok_or(Error::OutOfRange)?;
    let c = s.segment(segment).ok_or(Error::OutOfRange)?.to_cubic();
    let t = t.clamp(0.1, 0.9);
    let b1 = 3.0 * t * (1.0 - t) * (1.0 - t);
    let b2 = 3.0 * t * t * (1.0 - t);
    let norm = b1 * b1 + b2 * b2;
    // A straight line has its handles at the thirds once it starts bending.
    let line = s.anchors[i].handle_out.is_none() && s.anchors[j].handle_in.is_none();
    let (mut c1, mut c2) = if line {
        (c.p0.lerp(c.p3, 1.0 / 3.0), c.p0.lerp(c.p3, 2.0 / 3.0))
    } else {
        (c.p1, c.p2)
    };
    c1 += delta * (b1 / norm);
    c2 += delta * (b2 / norm);
    for (k, side, to) in [(i, HandleSide::Out, c1), (j, HandleSide::In, c2)] {
        move_handle(path, AnchorRef { subpath, anchor: k }, side, to, false)?;
    }
    Ok(())
}

/// Scissors at an anchor: opens a closed subpath there, or splits an open one
/// into two.
pub fn cut_at_anchor(path: &mut Path, r: AnchorRef) -> Result<()> {
    let s = path.subpaths.get_mut(r.subpath).ok_or(Error::OutOfRange)?;
    if r.anchor >= s.anchors.len() {
        return Err(Error::OutOfRange);
    }
    if s.closed {
        s.anchors.rotate_left(r.anchor);
        let mut end = s.anchors[0];
        end.handle_out = None;
        end.kind = AnchorKind::Corner;
        s.anchors[0].handle_in = None;
        s.anchors[0].kind = AnchorKind::Corner;
        s.anchors.push(end);
        s.closed = false;
    } else {
        if r.anchor == 0 || r.anchor + 1 == s.anchors.len() {
            return Err(Error::Invalid(noop("the path already ends at that anchor")));
        }
        let mut tail = s.anchors.split_off(r.anchor);
        let mut end = tail[0];
        end.handle_out = None;
        end.kind = AnchorKind::Corner;
        s.anchors.push(end);
        tail[0].handle_in = None;
        tail[0].kind = AnchorKind::Corner;
        path.subpaths
            .insert(r.subpath + 1, Subpath::new(tail, false));
    }
    Ok(())
}

/// Scissors on a segment.
pub fn cut_at_point(path: &mut Path, subpath: usize, segment: usize, t: f64) -> Result<()> {
    if t <= ACCURACY || t >= 1.0 - ACCURACY {
        let s = path.subpaths.get(subpath).ok_or(Error::OutOfRange)?;
        let (i, j) = s.segment_ends(segment).ok_or(Error::OutOfRange)?;
        let anchor = if t <= ACCURACY { i } else { j };
        return cut_at_anchor(path, AnchorRef { subpath, anchor });
    }
    let r = insert_anchor(path, subpath, segment, t)?;
    cut_at_anchor(path, r)
}

/// Joins two ends of open subpaths (Object > Join). Coincident ends merge into
/// one anchor; otherwise a straight segment connects them. Joining the two ends
/// of one subpath closes it.
pub fn join(path: &mut Path, a: AnchorRef, b: AnchorRef) -> Result<()> {
    for r in [a, b] {
        let s = path.subpaths.get(r.subpath).ok_or(Error::OutOfRange)?;
        if r.anchor >= s.anchors.len() {
            return Err(Error::OutOfRange);
        }
        if s.closed || (r.anchor != 0 && r.anchor + 1 != s.anchors.len()) {
            return Err(Error::Invalid(noop(
                "only the ends of open paths can be joined",
            )));
        }
    }
    if a.subpath == b.subpath {
        if a.anchor == b.anchor {
            return Err(Error::Invalid(noop("pick two different end points")));
        }
        let s = &mut path.subpaths[a.subpath];
        if s.anchors.len() > 2
            && s.anchors[0]
                .pos
                .distance(s.anchors[s.anchors.len() - 1].pos)
                < SAME
        {
            let last = s.anchors.pop().ok_or(Error::OutOfRange)?;
            s.anchors[0].handle_in = last.handle_in;
        }
        s.closed = true;
        return Ok(());
    }
    let mut second = path.subpaths[b.subpath].clone();
    if b.anchor != 0 {
        second.reverse();
    }
    let first = &mut path.subpaths[a.subpath];
    if a.anchor == 0 && first.anchors.len() > 1 {
        first.reverse();
    }
    let mut rest = second.anchors;
    if let (Some(end), Some(start)) = (first.anchors.last_mut(), rest.first().copied())
        && end.pos.distance(start.pos) < SAME
    {
        end.handle_out = start.handle_out;
        end.kind = AnchorKind::Corner;
        rest.remove(0);
    }
    first.anchors.extend(rest);
    path.subpaths.remove(b.subpath);
    Ok(())
}

/// Live corners: rounds sharp corners between two straight sides. `which`
/// limits it to some anchors; `None` rounds them all. The radius is reduced
/// where a side is too short.
pub fn round_corners(path: &mut Path, radius: f64, which: Option<&[AnchorRef]>) {
    if radius.is_nan() || radius <= 0.0 {
        return;
    }
    for (si, s) in path.subpaths.iter_mut().enumerate() {
        let n = s.anchors.len();
        if n < 3 {
            continue;
        }
        let old = s.anchors.clone();
        let mut out = Vec::with_capacity(n * 2);
        for i in 0..n {
            let a = old[i];
            let selected = which.is_none_or(|w| {
                w.contains(&AnchorRef {
                    subpath: si,
                    anchor: i,
                })
            });
            let interior = s.closed || (i > 0 && i + 1 < n);
            let prev = old[(i + n - 1) % n];
            let next = old[(i + 1) % n];
            let straight = a.handle_in.is_none()
                && a.handle_out.is_none()
                && prev.handle_out.is_none()
                && next.handle_in.is_none();
            if !(selected && interior && straight) {
                out.push(a);
                continue;
            }
            let (u, v) = (prev.pos - a.pos, next.pos - a.pos);
            let (lu, lv) = (u.hypot(), v.hypot());
            if lu < SAME || lv < SAME {
                out.push(a);
                continue;
            }
            let (u, v) = (u / lu, v / lv);
            // Interior angle between the sides.
            let theta = u.dot(v).clamp(-1.0, 1.0).acos();
            if !(1e-3..=std::f64::consts::PI - 1e-3).contains(&theta) {
                out.push(a);
                continue;
            }
            let half = (theta / 2.0).tan();
            let trim = (radius / half).min(lu / 2.0).min(lv / 2.0);
            let r = trim * half;
            let turn = std::f64::consts::PI - theta;
            let k = 4.0 / 3.0 * (turn / 4.0).tan() * r;
            let (p0, p1) = (a.pos + u * trim, a.pos + v * trim);
            let mut a0 = Anchor {
                handle_out: Some(p0 - u * k),
                ..Anchor::corner(p0)
            };
            let a1 = Anchor {
                handle_in: Some(p1 - v * k),
                ..Anchor::corner(p1)
            };
            a0.tidy();
            out.push(a0);
            out.push(a1);
        }
        // Where two rounded corners meet mid-side, keep one anchor.
        let mut merged: Vec<Anchor> = Vec::with_capacity(out.len());
        for a in out {
            match merged.last_mut() {
                Some(last) if last.pos.distance(a.pos) < SAME => last.handle_out = a.handle_out,
                _ => merged.push(a),
            }
        }
        if s.closed
            && merged.len() > 2
            && merged[0].pos.distance(merged[merged.len() - 1].pos) < SAME
        {
            let last = merged.pop();
            merged[0].handle_in = last.and_then(|a| a.handle_in);
        }
        merged.iter_mut().for_each(Anchor::detect_kind);
        s.anchors = merged;
    }
}
