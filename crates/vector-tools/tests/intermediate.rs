use vector_tools::arrange::{self, AlignTo, Axis, Edge};
use vector_tools::boolean::{self, BooleanOp};
use vector_tools::paint::{Color, Gradient, Spread};
use vector_tools::shapes::Shape;
use vector_tools::stroke::{self, Align, ArrowKind, Arrowhead, Cap, StrokeStyle, WidthPoint};
use vector_tools::{Path, Point, Rect, Vec2};

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} != {b} (tolerance {tol})");
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Path {
    Shape::rectangle(Rect::new(x, y, x + w, y + h)).to_path()
}

fn circle(x: f64, y: f64, r: f64) -> Path {
    Shape::ellipse(Rect::new(x - r, y - r, x + r, y + r)).to_path()
}

/// Filled area of a clean boolean result (holes wound the other way).
fn area(p: &Path) -> f64 {
    p.area()
}

#[test]
fn two_squares() {
    let (a, b) = (rect(0.0, 0.0, 100.0, 100.0), rect(50.0, 50.0, 100.0, 100.0));
    for (op, expected) in [
        (BooleanOp::Unite, 17_500.0),
        (BooleanOp::Subtract, 7_500.0),
        (BooleanOp::Intersect, 2_500.0),
        (BooleanOp::Exclude, 15_000.0),
    ] {
        close(area(&boolean::boolean(&a, &b, op).unwrap()), expected, 1e-3);
    }
}

#[test]
fn unite_removes_split_points() {
    let u = boolean::unite(&[rect(0.0, 0.0, 100.0, 50.0), rect(100.0, 0.0, 100.0, 50.0)]).unwrap();
    assert_eq!(u.anchor_count(), 4, "{}", u.to_svg());
    // A circle cut in two and re-united is a circle again.
    let c = circle(0.0, 0.0, 50.0);
    let left =
        boolean::boolean(&c, &rect(-60.0, -60.0, 60.0, 120.0), BooleanOp::Intersect).unwrap();
    let right = boolean::boolean(&c, &left, BooleanOp::Subtract).unwrap();
    let back = boolean::unite(&[left, right]).unwrap();
    close(area(&back), area(&c), 0.1);
    assert!(back.anchor_count() <= 8, "{}", back.to_svg());
}

#[test]
fn holes_and_curves_survive() {
    let donut = boolean::boolean(
        &circle(0.0, 0.0, 100.0),
        &circle(0.0, 0.0, 40.0),
        BooleanOp::Subtract,
    )
    .unwrap();
    assert_eq!(donut.subpaths.len(), 2);
    assert!(!donut.contains(Point::new(0.0, 0.0)));
    assert!(donut.contains(Point::new(70.0, 0.0)));
    assert!(donut.anchor_count() <= 10, "{}", donut.to_svg());
    // Subtracting again from a shape with a hole keeps the hole.
    let cut = boolean::boolean(
        &donut,
        &rect(0.0, -200.0, 200.0, 400.0),
        BooleanOp::Subtract,
    )
    .unwrap();
    close(area(&cut), area(&donut) / 2.0, 1.0);
}

#[test]
fn many_shapes() {
    let shapes = [
        rect(0.0, 0.0, 100.0, 100.0),
        rect(20.0, 20.0, 20.0, 20.0),
        rect(80.0, 0.0, 40.0, 100.0),
    ];
    close(area(&boolean::unite(&shapes).unwrap()), 12_000.0, 1e-3);
    close(
        area(&boolean::minus_front(&shapes).unwrap()),
        10_000.0 - 400.0 - 2_000.0,
        1e-3,
    );
    close(area(&boolean::minus_back(&shapes).unwrap()), 2_000.0, 1e-3);
    close(area(&boolean::intersect(&shapes).unwrap()), 0.0, 1e-3);
    assert!(boolean::unite(&[]).unwrap().is_empty());
}

#[test]
fn divide_trim_merge_crop() {
    let shapes = [
        circle(0.0, 0.0, 60.0),
        circle(70.0, 0.0, 60.0),
        circle(35.0, 60.0, 60.0),
    ];
    let pieces = boolean::divide(&shapes).unwrap();
    assert_eq!(
        pieces.len(),
        7,
        "three overlapping circles make seven pieces"
    );
    let total: f64 = pieces.iter().map(|p| area(&p.path)).sum();
    close(total, area(&boolean::unite(&shapes).unwrap()), 0.5);
    assert!(pieces.iter().any(|p| p.sources == vec![0, 1, 2]));

    let stack = [rect(0.0, 0.0, 100.0, 100.0), rect(50.0, 0.0, 100.0, 100.0)];
    let t = boolean::trim(&stack).unwrap();
    close(area(&t[0].path), 5_000.0, 1e-3);
    close(area(&t[1].path), 10_000.0, 1e-3);
    let m = boolean::merge(&stack, &["red", "red"]).unwrap();
    assert_eq!(m.len(), 1);
    close(area(&m[0].path), 15_000.0, 1e-3);
    assert_eq!(boolean::merge(&stack, &["red", "blue"]).unwrap().len(), 2);
    assert!(boolean::merge(&stack, &["red"]).is_err());
    let c = boolean::crop(&[stack[0].clone(), rect(25.0, 25.0, 50.0, 50.0)]).unwrap();
    close(area(&c[0].path), 2_500.0, 1e-3);
}

#[test]
fn knife_splits() {
    let square = rect(0.0, 0.0, 100.0, 100.0);
    let blade = Path::from_svg("M -10 50 C 30 20 70 80 110 50").unwrap();
    let parts = boolean::knife(&square, &blade).unwrap();
    assert_eq!(parts.len(), 2);
    close(parts.iter().map(area).sum(), 10_000.0, 5.0);
    let short = Path::from_svg("M -10 50 L 50 50").unwrap();
    assert_eq!(boolean::knife(&square, &short).unwrap().len(), 1);
}

#[test]
fn self_intersecting_input() {
    let bow = Path::from_svg("M0 0 L100 100 L100 0 L0 100 Z").unwrap();
    let u = boolean::unite(&[bow]).unwrap();
    close(area(&u), 5_000.0, 1e-3);
    assert_eq!(boolean::split_areas(&u).unwrap().len(), 2);
}

#[test]
fn outline_stroke_areas() {
    let line = Path::from_svg("M0 0 L100 0").unwrap();
    let mut s = StrokeStyle::new(10.0);
    close(area(&stroke::outline(&line, &s).unwrap()), 1_000.0, 0.1);
    s.cap = Cap::Square;
    close(area(&stroke::outline(&line, &s).unwrap()), 1_100.0, 0.1);
    s.cap = Cap::Butt;
    s.dashes = vec![10.0, 10.0];
    let dashed = stroke::outline(&line, &s).unwrap();
    assert_eq!(dashed.subpaths.len(), 5);
    close(area(&dashed), 500.0, 0.1);

    let square = rect(0.0, 0.0, 100.0, 100.0);
    let mut s = StrokeStyle::new(10.0);
    close(area(&stroke::outline(&square, &s).unwrap()), 4_000.0, 0.1);
    s.align = Align::Inside;
    let inside = stroke::outline(&square, &s).unwrap();
    close(area(&inside), 10_000.0 - 6_400.0, 0.1);
    assert_eq!(inside.bounds().unwrap(), square.bounds().unwrap());
    s.align = Align::Outside;
    let outside = stroke::outline(&square, &s).unwrap();
    close(area(&outside), 14_400.0 - 10_000.0, 0.1);
}

#[test]
fn arrowheads_add_area_without_holes() {
    for dir in [
        "M0 0 L200 0",
        "M200 0 L0 0",
        "M0 0 L0 200",
        "M0 0 C50 -80 150 80 200 0",
    ] {
        let line = Path::from_svg(dir).unwrap();
        for kind in [
            ArrowKind::Triangle,
            ArrowKind::Chevron,
            ArrowKind::Circle,
            ArrowKind::Square,
            ArrowKind::Diamond,
            ArrowKind::Bar,
        ] {
            let mut s = StrokeStyle::new(6.0);
            s.start_arrow = Some(Arrowhead { kind, scale: 1.0 });
            s.end_arrow = Some(Arrowhead { kind, scale: 1.0 });
            let raw = stroke::render_outline(&line, &s).unwrap();
            let clean = stroke::outline(&line, &s).unwrap();
            assert!(!clean.is_empty(), "{kind:?} {dir}");
            assert_eq!(clean.subpaths.len(), 1, "{kind:?} {dir} {}", clean.to_svg());
            // Where pieces overlap, non-zero filling must not punch holes.
            use vector_tools::kurbo::{ParamCurve, Shape as _};
            for seg in line.subpaths[0].segments() {
                for i in 1..400 {
                    let q = seg.eval(i as f64 / 400.0) + Vec2::new(0.011, 0.013);
                    assert!(raw.winding(q) != 0, "{kind:?} {dir} hole at {q:?}");
                }
            }
        }
    }
}

#[test]
fn variable_width() {
    let line = Path::from_svg("M0 0 L200 0").unwrap();
    let mut s = StrokeStyle::new(20.0);
    s.profile = vec![
        WidthPoint {
            at: 0.0,
            width: 0.0,
        },
        WidthPoint {
            at: 0.5,
            width: 1.0,
        },
        WidthPoint {
            at: 1.0,
            width: 0.0,
        },
    ];
    let o = stroke::outline(&line, &s).unwrap();
    close(area(&o), 2_000.0, 20.0);
    assert_eq!(o.subpaths.len(), 1);
    let curve = circle(0.0, 0.0, 30.0);
    let o = stroke::outline(&curve, &s).unwrap();
    assert!(area(&o) > 500.0);
}

#[test]
fn gradients() {
    let b = Rect::new(100.0, 100.0, 300.0, 200.0);
    let mut g = Gradient::linear(0.0, Color::BLACK, Color::WHITE);
    assert_eq!(g.color_at(Point::new(100.0, 150.0), b), Color::BLACK);
    assert_eq!(g.color_at(Point::new(300.0, 150.0), b), Color::WHITE);
    close(g.position(Point::new(200.0, 199.0), b), 0.5, 1e-9);
    let i = g.split_at(0.5);
    assert_eq!(i, 1);
    assert_eq!(g.stops.len(), 3);
    assert!(g.remove_stop(1) && !g.remove_stop(0));
    g.spread = Spread::Reflect;
    close(g.position(Point::new(400.0, 150.0), b), 0.5, 1e-9);
    let r = Gradient::radial(Color::WHITE, Color::BLACK);
    assert_eq!(r.color_at(Point::new(200.0, 150.0), b), Color::WHITE);
    assert_eq!(r.color_at(Point::new(100.0, 100.0), b), Color::BLACK);
    let c = Gradient::conic(0.0, Color::BLACK, Color::WHITE);
    close(c.position(Point::new(200.0, 190.0), b), 0.25, 1e-9);
    assert_eq!(r.rasterize(4, 3).len(), 48);
    let fade = Color([255, 0, 0, 255]).lerp(Color([0, 0, 0, 0]), 0.5);
    assert_eq!(fade, Color([255, 0, 0, 128]));
    assert_eq!(Color::from_hex("#4C8DFF").unwrap().to_hex(), "#4c8dff");
    assert_eq!(Color::from_hex("é1"), None);
}

#[test]
fn align_and_distribute() {
    let items = [
        Rect::new(0.0, 0.0, 10.0, 10.0),
        Rect::new(20.0, 30.0, 50.0, 40.0),
        Rect::new(90.0, 5.0, 100.0, 25.0),
    ];
    let moved = |d: Vec<Vec2>| -> Vec<Rect> { items.iter().zip(d).map(|(r, v)| *r + v).collect() };
    assert!(
        moved(arrange::align(&items, Edge::Left, AlignTo::Selection))
            .iter()
            .all(|r| r.x0 == 0.0)
    );
    assert!(
        moved(arrange::align(&items, Edge::Bottom, AlignTo::Selection))
            .iter()
            .all(|r| r.y1 == 40.0)
    );
    let art = Rect::new(0.0, 0.0, 1000.0, 1000.0);
    assert!(
        moved(arrange::align(
            &items,
            Edge::HCenter,
            AlignTo::Artboard(art)
        ))
        .iter()
        .all(|r| r.center().x == 500.0)
    );
    assert_eq!(
        arrange::align(&items, Edge::Top, AlignTo::Key(1))[1],
        Vec2::ZERO
    );

    let d = moved(arrange::distribute(&items, Edge::HCenter));
    close(d[1].center().x, 50.0, 1e-9);
    let d = moved(arrange::distribute_spacing(
        &items,
        Axis::Horizontal,
        None,
        None,
    ));
    close(d[1].x0 - d[0].x1, d[2].x0 - d[1].x1, 1e-9);
    assert_eq!(d[2], items[2]);
    let d = moved(arrange::distribute_spacing(
        &items,
        Axis::Horizontal,
        Some(8.0),
        Some(1),
    ));
    assert_eq!(d[1], items[1]);
    close(d[1].x0 - d[0].x1, 8.0, 1e-9);
    close(d[2].x0 - d[1].x1, 8.0, 1e-9);
}

#[test]
fn transform_tools() {
    let p = Point::new(10.0, 0.0);
    let o = Point::ZERO;
    let q = arrange::rotate(90.0, o) * p;
    close(q.y, 10.0, 1e-9);
    let q = arrange::reflect(90.0, o) * p;
    close(q.x, -10.0, 1e-9);
    let q = arrange::reflect(0.0, Point::new(0.0, 5.0)) * p;
    close(q.y, 10.0, 1e-9);
    let q = arrange::shear(45.0, 0.0, o) * Point::new(0.0, 10.0);
    close(q.x, 10.0, 1e-9);
    assert_eq!(arrange::scale(2.0, 3.0, p) * p, p);
}
