//! Many random inputs through the geometry-heavy operations: none may fail or
//! panic, and area identities must hold.

use vector_tools::boolean::{self, BooleanOp};
use vector_tools::offset::offset;
use vector_tools::shapes::Shape;
use vector_tools::stroke::{self, Join, StrokeStyle, WidthPoint};
use vector_tools::{Path, Point, Rect, arrange};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % 1_000_000) as f64 / 1_000_000.0
    }

    /// Half the time on a coarse grid, to provoke shared edges and corners.
    fn shape(&mut self) -> Path {
        let grid = self.next() < 0.5;
        let v = |r: &mut Rng| {
            let x = r.next() * 400.0;
            if grid { (x / 100.0).round() * 100.0 } else { x }
        };
        let (x, y) = (v(self), v(self));
        let (w, h) = (v(self).max(100.0), v(self).max(100.0));
        let rect = Rect::new(x, y, x + w, y + h);
        match (self.next() * 4.0) as u32 {
            0 => Shape::rectangle(rect).to_path(),
            1 => Shape::ellipse(rect).to_path(),
            2 => Shape::Star {
                center: rect.center(),
                outer: w / 2.0,
                inner: w / 5.0,
                points: 3 + (self.next() * 6.0) as u32,
                rotation_deg: self.next() * 360.0,
                corner_radius: self.next() * 8.0,
            }
            .to_path(),
            _ => Shape::rounded_rectangle(rect, 30.0)
                .to_path()
                .transformed(arrange::rotate(self.next() * 360.0, Point::new(x, y))),
        }
    }
}

#[test]
fn random_boolean_identities() {
    let mut rng = Rng(0x1234_5678);
    for i in 0..600 {
        let (a, b) = (rng.shape(), rng.shape());
        let run = |op| {
            boolean::boolean(&a, &b, op)
                .unwrap_or_else(|e| panic!("case {i} {op:?}: {e}\n{}\n{}", a.to_svg(), b.to_svg()))
                .area()
        };
        let (u, n, d, x) = (
            run(BooleanOp::Unite),
            run(BooleanOp::Intersect),
            run(BooleanOp::Subtract),
            run(BooleanOp::Exclude),
        );
        let (aa, ab) = (a.area(), b.area());
        let tol = (aa + ab) * 0.001 + 5.0;
        let ctx = || format!("case {i}\n{}\n{}", a.to_svg(), b.to_svg());
        assert!(
            (u + n - aa - ab).abs() < tol,
            "union {u} {n} {aa} {ab} {}",
            ctx()
        );
        assert!((d + n - aa).abs() < tol, "difference {}", ctx());
        assert!((x - (u - n)).abs() < tol, "exclude {}", ctx());
    }
}

#[test]
fn random_offsets_and_strokes() {
    let mut rng = Rng(0xABCD_EF01);
    let joins = [Join::Miter, Join::Round, Join::Bevel];
    for i in 0..150 {
        let a = rng.shape();
        let d = (rng.next() - 0.5) * 120.0;
        let join = joins[i % 3];
        let o = offset(&a, d, join, 4.0)
            .unwrap_or_else(|e| panic!("case {i} offset {d} {join:?}: {e}\n{}", a.to_svg()));
        if d > 0.0 {
            assert!(
                o.area() >= a.area() - 1.0,
                "case {i} offset {d} shrank\n{}",
                a.to_svg()
            );
        } else {
            assert!(
                o.area() <= a.area() + 1.0,
                "case {i} offset {d} grew\n{}",
                a.to_svg()
            );
        }
        let mut s = StrokeStyle::new(1.0 + rng.next() * 40.0);
        s.join = join;
        if i % 2 == 0 {
            s.profile = vec![
                WidthPoint {
                    at: 0.0,
                    width: 0.2,
                },
                WidthPoint {
                    at: 1.0,
                    width: 1.0,
                },
            ];
        }
        stroke::outline(&a, &s)
            .unwrap_or_else(|e| panic!("case {i} stroke {}: {e}\n{}", s.width, a.to_svg()));
    }
}

/// Results fed back into further operations, as a designer works.
#[test]
fn chained_operations() {
    let mut rng = Rng(0x5151_A0A0);
    for i in 0..60 {
        let mut acc = rng.shape();
        for step in 0..8 {
            let next = rng.shape();
            let op = [BooleanOp::Unite, BooleanOp::Subtract, BooleanOp::Exclude]
                [(rng.next() * 3.0) as usize];
            let before = acc.area();
            let out = boolean::boolean(&acc, &next, op).unwrap_or_else(|e| {
                panic!(
                    "case {i}.{step} {op:?}: {e}\n{}\n{}",
                    acc.to_svg(),
                    next.to_svg()
                )
            });
            let tol = (before + next.area()) * 0.002 + 5.0;
            let area = out.area();
            assert!(
                area <= before + next.area() + tol,
                "case {i}.{step} {op:?} grew too much"
            );
            if op == BooleanOp::Unite {
                assert!(
                    area >= before.max(next.area()) - tol,
                    "case {i}.{step} union lost area\n{}\n{}",
                    acc.to_svg(),
                    next.to_svg()
                );
            }
            acc = if out.is_empty() { next } else { out };
        }
    }
    for i in 0..60 {
        let shapes: Vec<Path> = (0..6).map(|_| rng.shape()).collect();
        let pieces = boolean::divide(&shapes).unwrap_or_else(|e| panic!("divide {i}: {e}"));
        let total: f64 = pieces.iter().map(|p| p.path.area()).sum();
        let union = boolean::unite(&shapes)
            .unwrap_or_else(|e| panic!("unite {i}: {e}"))
            .area();
        assert!(
            (total - union).abs() < union * 0.002 + 10.0,
            "divide {i}: {total} != {union}"
        );
    }
}

#[test]
fn countless_dashes_are_drawn_solid_instead() {
    let line = Path::from_svg("M0 0 L10000000 10000000").unwrap();
    let mut style = StrokeStyle::new(2.0);
    style.dashes = vec![0.001, 0.001];
    let drawn = stroke::render_outline(&line, &style).unwrap();
    assert!(drawn.elements().len() < 100);
}

/// A hand drawn shape that crosses itself came out of Unite with a corner
/// moved, when a straight edge cut through one of its long curves.
#[test]
fn a_scribble_keeps_its_area_through_unite() {
    let d = "M139,79 C182,263 229,160 379,238 C157,304 324,370 245,394 L192,365 L302,11 \
             C233,137 281,75 248,148 Z";
    let drawn = Path::from_svg(d).unwrap();
    let united = boolean::unite(std::slice::from_ref(&drawn)).unwrap();
    for x in 0..80 {
        for y in 0..80 {
            let p = Point::new(f64::from(x) * 5.0 + 1.3, f64::from(y) * 5.0 + 2.1);
            assert_eq!(united.contains(p), drawn.contains(p), "at {p:?}");
        }
    }
    // The halves the engine is fed are joined up again.
    let points: usize = united.subpaths.iter().map(|s| s.anchors.len()).sum();
    assert!(points <= 12, "{points} points: {}", united.to_svg());
}
