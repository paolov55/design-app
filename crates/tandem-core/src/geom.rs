use serde::{Deserialize, Serialize};

/// Axis aligned rectangle in the pixels of one format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }

    /// Rectangle spanned by two opposite corners, in any order.
    pub fn from_corners(a: (f32, f32), b: (f32, f32)) -> Self {
        Rect::new(
            a.0.min(b.0),
            a.1.min(b.1),
            (a.0 - b.0).abs(),
            (a.1 - b.1).abs(),
        )
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }

    pub fn union(&self, o: &Rect) -> Rect {
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        Rect::new(
            x,
            y,
            self.right().max(o.right()) - x,
            self.bottom().max(o.bottom()) - y,
        )
    }

    pub fn translated(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }

    /// The upright box around this one turned `degrees` about its centre.
    pub fn turned_bounds(&self, degrees: f32) -> Rect {
        if degrees == 0.0 {
            return *self;
        }
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (w, h) = (
            self.w * cos.abs() + self.h * sin.abs(),
            self.w * sin.abs() + self.h * cos.abs(),
        );
        let (cx, cy) = self.center();
        Rect::new(cx - w / 2.0, cy - h / 2.0, w, h)
    }

    /// For a turned layer whose box changed from `old` to `self`, both given
    /// as if it were upright: where the new box has to be so that whatever did
    /// not change stays put on screen, now that it turns about a new centre.
    pub fn pinned(&self, old: &Rect, degrees: f32) -> Rect {
        if degrees == 0.0 {
            return *self;
        }
        let ((x, y), (ox, oy)) = (self.center(), old.center());
        let turned = turn((x, y), (ox, oy), degrees);
        self.translated(turned.0 - x, turned.1 - y)
    }
}

/// `point` turned clockwise (y points down) by `degrees` about `center`.
pub fn turn(point: (f32, f32), center: (f32, f32), degrees: f32) -> (f32, f32) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (x, y) = (point.0 - center.0, point.1 - center.1);
    (center.0 + x * cos - y * sin, center.1 + x * sin + y * cos)
}

/// The same angle written between -180 (excluded) and 180 degrees.
pub fn wrap_degrees(degrees: f32) -> f32 {
    let d = degrees.rem_euclid(360.0);
    let d = if d > 180.0 { d - 360.0 } else { d };
    if d.abs() < 0.005 { 0.0 } else { d }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_and_pinning() {
        let r = Rect::new(0.0, 0.0, 100.0, 20.0);
        let b = r.turned_bounds(90.0);
        assert!(
            (b.x - 40.0).abs() < 0.01 && (b.w - 20.0).abs() < 0.01,
            "{b:?}"
        );
        // Widening to the right keeps the left end where it was on screen.
        let wider = Rect::new(0.0, 0.0, 200.0, 20.0).pinned(&r, 90.0);
        let before = turn((0.0, 10.0), r.center(), 90.0);
        let after = turn((wider.x, wider.y + 10.0), wider.center(), 90.0);
        assert!((before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01);
        assert_eq!(wrap_degrees(270.0), -90.0);
        assert_eq!(wrap_degrees(-180.0), 180.0);
    }
}
