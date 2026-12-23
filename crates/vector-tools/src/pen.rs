//! The pen tool as a small state machine. Feed it pointer events in document
//! coordinates; it behaves like the Illustrator and Photoshop pen.
//!
//! Click for a corner, drag for a smooth point, click the first anchor to
//! close, Alt-drag to bend one handle only, Shift to snap to 45°, click the
//! last anchor to drop its outgoing handle.

use kurbo::{PathSeg, Point};

use crate::path::segment_between;
use crate::{Anchor, AnchorKind, Path, Subpath};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PenModifiers {
    /// Shift: angles snap to multiples of 45°.
    pub constrain: bool,
    /// Alt: move the outgoing handle without its partner.
    pub break_handle: bool,
    /// Space: move the anchor being placed.
    pub reposition: bool,
}

/// What a press did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PenEvent {
    Started,
    Added,
    /// The path was closed; call [`Pen::release`] to collect it.
    Closed,
    /// Clicked the last anchor, removing its outgoing handle.
    Retracted,
}

#[derive(Clone, Copy, Debug)]
enum Drag {
    Out(usize),
    Close,
    Retracted,
}

/// An in-progress pen path.
#[derive(Clone, Debug, Default)]
pub struct Pen {
    sub: Subpath,
    drag: Option<(Drag, Point)>,
}

/// Snaps the direction from `from` to `p` to a multiple of 45°.
pub fn snap_45(from: Point, p: Point) -> Point {
    let v = p - from;
    let step = std::f64::consts::FRAC_PI_4;
    let a = (v.atan2() / step).round() * step;
    let dir = kurbo::Vec2::from_angle(a);
    from + dir * v.dot(dir)
}

impl Pen {
    pub fn new() -> Self {
        Pen::default()
    }

    /// Continues an existing open subpath from its end.
    pub fn resume(sub: Subpath) -> Self {
        Pen {
            sub: Subpath {
                closed: false,
                ..sub
            },
            drag: None,
        }
    }

    pub fn is_active(&self) -> bool {
        !self.sub.anchors.is_empty()
    }

    /// The path drawn so far.
    pub fn path(&self) -> Path {
        Path::new(vec![self.sub.clone()])
    }

    pub fn anchors(&self) -> &[Anchor] {
        &self.sub.anchors
    }

    fn constrained(&self, p: Point, m: PenModifiers) -> Point {
        match self.sub.anchors.last() {
            Some(last) if m.constrain => snap_45(last.pos, p),
            _ => p,
        }
    }

    /// Pointer down. `tol` is the grab radius in document pixels.
    pub fn press(&mut self, p: Point, tol: f64, m: PenModifiers) -> PenEvent {
        let n = self.sub.anchors.len();
        if n >= 2 && self.sub.anchors[0].pos.distance(p) <= tol {
            self.sub.closed = true;
            self.drag = Some((Drag::Close, self.sub.anchors[0].pos));
            return PenEvent::Closed;
        }
        if let Some(last) = self.sub.anchors.last_mut()
            && last.pos.distance(p) <= tol
        {
            last.handle_out = None;
            last.kind = AnchorKind::Corner;
            self.drag = Some((Drag::Retracted, last.pos));
            return PenEvent::Retracted;
        }
        let p = self.constrained(p, m);
        self.sub.anchors.push(Anchor::corner(p));
        self.drag = Some((Drag::Out(n), p));
        if n == 0 {
            PenEvent::Started
        } else {
            PenEvent::Added
        }
    }

    /// Pointer moved while down.
    pub fn drag(&mut self, p: Point, m: PenModifiers) {
        let Some((drag, origin)) = self.drag else {
            return;
        };
        // Ignore jitter so a click stays a corner.
        let still = p.distance(origin) < 1.0;
        match drag {
            Drag::Retracted => {
                if let Some(a) = self.sub.anchors.last_mut() {
                    let p = if m.constrain { snap_45(a.pos, p) } else { p };
                    a.handle_out = (!still).then_some(p);
                }
            }
            Drag::Out(i) => {
                if m.reposition {
                    let a = &mut self.sub.anchors[i];
                    let out = a.handle_out.map(|h| h - a.pos).unwrap_or_default();
                    let d = p - (a.pos + out);
                    a.translate(d);
                    self.drag = Some((drag, self.sub.anchors[i].pos));
                    return;
                }
                let a = &mut self.sub.anchors[i];
                let p = if m.constrain { snap_45(a.pos, p) } else { p };
                if still {
                    (a.handle_in, a.handle_out, a.kind) = (None, None, AnchorKind::Corner);
                } else {
                    a.handle_out = Some(p);
                    if m.break_handle {
                        a.kind = AnchorKind::Corner;
                    } else {
                        a.handle_in = Some(a.pos - (p - a.pos));
                        a.kind = AnchorKind::Symmetric;
                    }
                }
            }
            Drag::Close => {
                let a = &mut self.sub.anchors[0];
                let p = if m.constrain { snap_45(a.pos, p) } else { p };
                if !still {
                    // The drag continues past the start point: the incoming
                    // handle mirrors the pointer.
                    a.handle_in = Some(a.pos - (p - a.pos));
                    if m.break_handle {
                        a.kind = AnchorKind::Corner;
                    } else {
                        a.handle_out = Some(p);
                        a.kind = AnchorKind::Symmetric;
                    }
                }
            }
        }
    }

    /// Pointer up. Returns the finished path if this press closed it.
    pub fn release(&mut self) -> Option<Path> {
        self.drag = None;
        if !self.sub.closed {
            return None;
        }
        self.finish()
    }

    /// The segment that would be added by clicking at `p` (the rubber band).
    pub fn preview(&self, p: Point, m: PenModifiers) -> Option<PathSeg> {
        let last = self.sub.anchors.last()?;
        Some(segment_between(
            last,
            &Anchor::corner(self.constrained(p, m)),
        ))
    }

    /// Removes the last anchor (Backspace while drawing).
    pub fn undo_last(&mut self) {
        self.drag = None;
        self.sub.closed = false;
        self.sub.anchors.pop();
    }

    /// Ends the path (Enter, Esc or switching tool). `None` if it has fewer
    /// than two anchors. The pen is ready for a new path afterwards.
    pub fn finish(&mut self) -> Option<Path> {
        let sub = std::mem::take(self).sub;
        (sub.anchors.len() >= 2).then(|| Path::new(vec![sub]))
    }
}
