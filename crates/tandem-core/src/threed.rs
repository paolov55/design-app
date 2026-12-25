//! Simple 3D: text and shapes given depth and turned, as with Extrude and
//! Rotate in Illustrator. The front is the layer itself seen in perspective,
//! and the sides are flat shades of it, painted from the furthest to the
//! nearest.

use tiny_skia::{Path, PathBuilder, PathSegment};

use crate::geom::Rect;
use crate::model::LayerKind;
use crate::props::{Color, Rgba, ThreeD};

/// The furthest a layer turns or tilts, in degrees, short of showing its back.
pub const MOST_TURN: f32 = 75.0;

/// Whether a layer of this kind with these settings is drawn in 3D. Pictures
/// and adjustment layers stay flat.
pub fn shows(three: ThreeD, kind: LayerKind) -> bool {
    three.is_on()
        && matches!(
            kind,
            LayerKind::Text | LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path
        )
}

/// Where a layer is seen from.
pub(crate) struct Camera {
    center: (f32, f32),
    turn: (f32, f32),
    tilt: (f32, f32),
    distance: f32,
    depth: f32,
}

type Point = (f32, f32);

/// One run of straight edges of an outline.
pub(crate) struct Contour {
    points: Vec<Point>,
    closed: bool,
}

/// A wall between an edge of the front and the same edge of the back.
pub(crate) struct Side {
    far: f32,
    color: Rgba,
    corners: [Point; 4],
}

impl Camera {
    /// For a box of `width` by `height` about `center`, in the pixels its
    /// outlines are drawn in. `scale` is the pixels in a design unit.
    pub fn new(three: ThreeD, center: Point, width: f32, height: f32, scale: f32) -> Self {
        let angle = |degrees: f32| {
            let radians = degrees.clamp(-MOST_TURN, MOST_TURN).to_radians();
            radians.sin_cos()
        };
        let depth = (three.depth * scale).clamp(0.0, 4000.0);
        Camera {
            center,
            turn: angle(three.turn),
            tilt: angle(three.tilt),
            distance: (width.max(height).max(1.0) + depth) * 3.0,
            depth,
        }
    }

    /// Turns a direction as the layer is turned: about the upright axis, then
    /// about the level one. z runs away from the viewer.
    fn turned(&self, (x, y, z): (f32, f32, f32)) -> (f32, f32, f32) {
        let ((sin_turn, cos_turn), (sin_tilt, cos_tilt)) = (self.turn, self.tilt);
        let (x, z) = (x * cos_turn - z * sin_turn, x * sin_turn + z * cos_turn);
        let (y, z) = (y * cos_tilt - z * sin_tilt, y * sin_tilt + z * cos_tilt);
        (x, y, z)
    }

    /// Where a point of the outline, `back` pixels behind the front, is seen,
    /// and how far away it is.
    fn see(&self, (x, y): Point, back: f32) -> (Point, f32) {
        let (cx, cy) = self.center;
        let (x, y, z) = self.turned((x - cx, y - cy, back));
        let near = self.distance / (self.distance + z).max(self.distance * 0.1);
        ((cx + x * near, cy + y * near), z)
    }

    /// The front of an outline as it is seen.
    pub fn front(&self, contours: &[Contour]) -> Vec<Contour> {
        contours
            .iter()
            .map(|c| Contour {
                points: c.points.iter().map(|&p| self.see(p, 0.0).0).collect(),
                closed: c.closed,
            })
            .collect()
    }

    /// Adds the walls of an outline, in shades of `color`.
    pub fn sides(&self, contours: &[Contour], color: Rgba, out: &mut Vec<Side>) {
        if self.depth <= 0.0 {
            return;
        }
        // From above and to the left, a little in front.
        let light = (-0.45, -0.7, -0.55);
        for contour in contours {
            let n = contour.points.len();
            let edges = if contour.closed {
                n
            } else {
                n.saturating_sub(1)
            };
            for i in 0..edges {
                let (a, b) = (contour.points[i], contour.points[(i + 1) % n]);
                let long = (b.0 - a.0).hypot(b.1 - a.1);
                if long < 0.01 {
                    continue;
                }
                let normal = self.turned(((b.1 - a.1) / long, (a.0 - b.0) / long, 0.0));
                let facing = normal.0 * light.0 + normal.1 * light.1 + normal.2 * light.2;
                // Both sides of a wall are lit alike, so that it does not
                // matter which way round the outline runs. A few shades join
                // neighbouring walls into one shape.
                let shade = 0.65 + 0.35 * (facing.abs() * 16.0).round() / 16.0;
                let [r, g, b_, alpha] = color;
                let tone = |v: u8| (f32::from(v) * shade).round() as u8;
                let seen = [
                    self.see(a, 0.0),
                    self.see(b, 0.0),
                    self.see(b, self.depth),
                    self.see(a, self.depth),
                ];
                out.push(Side {
                    far: seen.iter().map(|s| s.1).sum::<f32>() / 4.0,
                    color: [tone(r), tone(g), tone(b_), alpha],
                    corners: seen.map(|s| s.0),
                });
            }
        }
    }
}

/// The box that a 3D layer is seen to cover, walls included, when its flat
/// box is `rect`.
pub fn reach(three: ThreeD, rect: Rect, scale: f32) -> Rect {
    if !three.is_on() {
        return rect;
    }
    let middle = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    let camera = Camera::new(three, middle, rect.w, rect.h, scale);
    let (mut least, mut most) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        for back in [0.0, camera.depth] {
            let (p, _) = camera.see((rect.x + x * rect.w, rect.y + y * rect.h), back);
            least = (least.0.min(p.0), least.1.min(p.1));
            most = (most.0.max(p.0), most.1.max(p.1));
        }
    }
    Rect::new(least.0, least.1, most.0 - least.0, most.1 - least.1)
}

/// The walls as shapes of one colour each, the furthest first.
pub(crate) fn painted(mut sides: Vec<Side>) -> Vec<(Rgba, Path)> {
    sides.sort_by(|a, b| b.far.total_cmp(&a.far));
    sides
        .chunk_by(|a, b| a.color == b.color)
        .filter_map(|run| {
            let mut path = PathBuilder::new();
            for side in run {
                let mut c = side.corners;
                // All the same way round, so that overlaps do not cancel.
                let area: f32 = (0..4)
                    .map(|i| c[i].0 * c[(i + 1) % 4].1 - c[(i + 1) % 4].0 * c[i].1)
                    .sum();
                if area < 0.0 {
                    c.reverse();
                }
                path.move_to(c[0].0, c[0].1);
                for p in &c[1..] {
                    path.line_to(p.0, p.1);
                }
                path.close();
            }
            Some((run[0].color, path.finish()?))
        })
        .collect()
}

/// The colour of the walls when none is chosen: the face's, in shadow. A face
/// near black has no darker shade to tell its walls by, so theirs are grey.
pub fn side_color(three: ThreeD, face: Rgba) -> Rgba {
    if let Some(Color(chosen)) = three.side {
        return chosen;
    }
    let [r, g, b, a] = face;
    let dark = u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b) < 450;
    let shade = |v: u8| {
        if dark {
            v + ((255 - u16::from(v)) * 2 / 5) as u8
        } else {
            (u16::from(v) * 3 / 5) as u8
        }
    };
    [shade(r), shade(g), shade(b), a]
}

/// An outline as straight edges, curves cut fine enough to look round.
pub(crate) fn contours(path: &Path) -> Vec<Contour> {
    let mut out: Vec<Contour> = Vec::new();
    let mut points: Vec<Point> = Vec::new();
    let mut done = |points: &mut Vec<Point>, closed| {
        if points.len() > 1 {
            out.push(Contour {
                points: std::mem::take(points),
                closed,
            });
        }
        points.clear();
    };
    let steps = |length: f32| ((length / 6.0) as usize).clamp(3, 24);
    let far = |a: Point, b: Point| (b.0 - a.0).hypot(b.1 - a.1);
    for segment in path.segments() {
        let from = points.last().copied().unwrap_or_default();
        match segment {
            PathSegment::MoveTo(p) => {
                done(&mut points, false);
                points.push((p.x, p.y));
            }
            PathSegment::LineTo(p) => points.push((p.x, p.y)),
            PathSegment::QuadTo(c, p) => {
                let (c, p) = ((c.x, c.y), (p.x, p.y));
                let n = steps(far(from, c) + far(c, p));
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    let at = |a: f32, b: f32, d: f32| u * u * a + 2.0 * u * t * b + t * t * d;
                    points.push((at(from.0, c.0, p.0), at(from.1, c.1, p.1)));
                }
            }
            PathSegment::CubicTo(c, d, p) => {
                let (c, d, p) = ((c.x, c.y), (d.x, d.y), (p.x, p.y));
                let n = steps(far(from, c) + far(c, d) + far(d, p));
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    let at = |a: f32, b: f32, e: f32, f: f32| {
                        u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * e + t * t * t * f
                    };
                    points.push((at(from.0, c.0, d.0, p.0), at(from.1, c.1, d.1, p.1)));
                }
            }
            PathSegment::Close => done(&mut points, true),
        }
    }
    done(&mut points, false);
    out
}

/// Straight edges as a tiny-skia path.
pub(crate) fn skia(contours: &[Contour]) -> Option<Path> {
    let mut path = PathBuilder::new();
    for c in contours {
        path.move_to(c.points[0].0, c.points[0].1);
        for p in &c.points[1..] {
            path.line_to(p.0, p.1);
        }
        if c.closed {
            path.close();
        }
    }
    path.finish()
}

/// Straight edges as a path of the vector tools.
pub(crate) fn outline(contours: &[Contour]) -> vector_tools::Path {
    let mut bez = vector_tools::kurbo::BezPath::new();
    for c in contours {
        let at = |p: Point| (f64::from(p.0), f64::from(p.1));
        bez.move_to(at(c.points[0]));
        for &p in &c.points[1..] {
            bez.line_to(at(p));
        }
        if c.closed {
            bez.close_path();
        }
    }
    vector_tools::Path::from_bez(&bez)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> Vec<Contour> {
        vec![Contour {
            points: vec![(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)],
            closed: true,
        }]
    }

    fn across(contours: &[Contour]) -> (f32, f32) {
        let xs = contours.iter().flat_map(|c| &c.points).map(|p| p.0);
        xs.fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)))
    }

    #[test]
    fn a_turned_front_is_narrower_and_nearer_on_one_side() {
        let three = ThreeD {
            turn: 45.0,
            ..ThreeD::default()
        };
        let camera = Camera::new(three, (50.0, 50.0), 100.0, 100.0, 1.0);
        let front = camera.front(&square());
        let (left, right) = across(&front);
        assert!(right - left < 90.0, "{left} {right}");
        let points = &front[0].points;
        // One upright edge looks longer than the other.
        let tall = |a: usize, b: usize| (points[b].1 - points[a].1).abs();
        assert!((tall(0, 3) - tall(1, 2)).abs() > 5.0);
    }

    #[test]
    fn depth_gives_walls_shaded_from_the_face() {
        let three = ThreeD {
            depth: 30.0,
            turn: -30.0,
            tilt: 20.0,
            side: None,
        };
        let camera = Camera::new(three, (50.0, 50.0), 100.0, 100.0, 1.0);
        let mut sides = Vec::new();
        camera.sides(
            &square(),
            side_color(three, [200, 100, 50, 255]),
            &mut sides,
        );
        assert_eq!(sides.len(), 4);
        let walls = painted(sides);
        assert!(!walls.is_empty());
        for (color, _) in &walls {
            assert!(color[0] <= 120 && color[0] > color[1] && color[3] == 255);
        }
    }

    #[test]
    fn the_reach_takes_in_the_walls_and_values_stay_in_range() {
        let rect = Rect::new(100.0, 100.0, 200.0, 100.0);
        assert_eq!(reach(ThreeD::default(), rect, 1.0), rect);
        let deep = ThreeD {
            depth: 80.0,
            turn: 30.0,
            ..ThreeD::default()
        };
        let seen = reach(deep, rect, 1.0);
        assert!(seen.x + seen.w > 300.0 || seen.x < 100.0, "{seen:?}");

        let read: ThreeD = serde_json::from_str(r#"{"depth":1e9,"turn":-400}"#).unwrap();
        assert_eq!((read.depth, read.turn), (ThreeD::DEEPEST, -MOST_TURN));
    }

    #[test]
    fn black_faces_get_walls_that_can_be_told_from_them() {
        let walls = side_color(ThreeD::START, [20, 20, 20, 255]);
        assert!(walls[0] > 100, "{walls:?}");
        assert_eq!(
            side_color(ThreeD::START, [200, 100, 50, 255]),
            [120, 60, 30, 255]
        );
    }

    #[test]
    fn curves_become_edges() {
        let circle = PathBuilder::from_circle(50.0, 50.0, 40.0).unwrap();
        let found = contours(&circle);
        assert_eq!(found.len(), 1);
        assert!(found[0].closed && found[0].points.len() > 20);
    }
}
