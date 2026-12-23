use vector_tools::edit::{self, AnchorRef, HandleSide, Hit};
use vector_tools::freehand::{self, FitOptions};
use vector_tools::pen::{Pen, PenEvent, PenModifiers};
use vector_tools::shapes::{ArcKind, CornerStyle, Shape};
use vector_tools::{Anchor, AnchorKind, Path, Point, Rect, Subpath, Vec2};

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} != {b} (tolerance {tol})");
}

fn square() -> Path {
    Shape::rectangle(Rect::new(0.0, 0.0, 100.0, 100.0)).to_path()
}

fn r(anchor: usize) -> AnchorRef {
    AnchorRef { subpath: 0, anchor }
}

/// Largest distance from points on `a` to the outline of `b`.
fn deviation(a: &Path, b: &Path) -> f64 {
    use vector_tools::kurbo::ParamCurve;
    let mut worst: f64 = 0.0;
    for s in &a.subpaths {
        for seg in s.segments() {
            for i in 0..=20 {
                worst = worst.max(b.nearest(seg.eval(i as f64 / 20.0)).unwrap().distance);
            }
        }
    }
    worst
}

#[test]
fn svg_round_trip_keeps_shape() {
    let e = Shape::ellipse(Rect::new(10.0, 20.0, 210.0, 120.0)).to_path();
    let back = Path::from_svg(&e.to_svg()).unwrap();
    assert_eq!(back.subpaths[0].anchors.len(), 4);
    assert!(back.subpaths[0].closed);
    assert!(
        back.subpaths[0]
            .anchors
            .iter()
            .all(|a| a.kind == AnchorKind::Symmetric)
    );
    assert!(deviation(&e, &back) < 1e-6);
}

#[test]
fn from_bez_handles_commands_after_close() {
    let path = Path::from_svg("M0 0 L10 0 L10 10 Z L0 10").unwrap();
    assert_eq!(path.subpaths.len(), 2);
    assert_eq!(path.subpaths[1].anchors[0].pos, p(0.0, 0.0));
}

#[test]
fn shapes_have_expected_bounds_and_area() {
    let rect = Rect::new(0.0, 0.0, 100.0, 60.0);
    let pill = Shape::rounded_rectangle(rect, 999.0).to_path();
    assert_eq!(pill.bounds().unwrap(), rect);
    close(pill.area(), 40.0 * 60.0 + std::f64::consts::PI * 900.0, 2.0);
    let chamfer = Shape::Rectangle {
        rect,
        radii: [10.0; 4],
        corner: CornerStyle::Chamfer,
    }
    .to_path();
    close(chamfer.area(), 6000.0 - 200.0, 1e-6);
    let inverted = Shape::Rectangle {
        rect,
        radii: [10.0; 4],
        corner: CornerStyle::InvertedRound,
    }
    .to_path();
    close(inverted.area(), 6000.0 - std::f64::consts::PI * 100.0, 1.0);
    let ring = Shape::Ring {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        inner: 0.5,
    }
    .to_path();
    assert!(!ring.contains(p(50.0, 50.0)));
    assert!(ring.contains(p(10.0, 50.0)));
    let pie = Shape::Arc {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        start_deg: 0.0,
        sweep_deg: 90.0,
        kind: ArcKind::Pie,
    }
    .to_path();
    close(pie.area(), std::f64::consts::PI * 2500.0 / 4.0, 1.0);
    let hex = Shape::Polygon {
        center: p(0.0, 0.0),
        radius: 100.0,
        sides: 6,
        rotation_deg: 0.0,
        corner_radius: 0.0,
    }
    .to_path();
    close(hex.bounds().unwrap().y0, -100.0, 1e-9);
    assert_eq!(hex.anchor_count(), 6);
    let grid = Shape::Grid {
        rect,
        columns: 3,
        rows: 2,
    }
    .to_path();
    assert_eq!(grid.subpaths.len(), 4);
}

#[test]
fn fit_to_and_normalized_round_trip() {
    let star = Shape::Star {
        center: p(300.0, 200.0),
        outer: 80.0,
        inner: 30.0,
        points: 5,
        rotation_deg: 0.0,
        corner_radius: 4.0,
    }
    .to_path();
    let (unit, b) = star.normalized();
    close(unit.bounds().unwrap().width(), 1.0, 1e-9);
    assert!(deviation(&unit.fit_to(b), &star) < 1e-6);
    // A flat line does not blow up.
    let line = Shape::Line {
        from: p(0.0, 5.0),
        to: p(10.0, 5.0),
    }
    .to_path();
    assert!(line.normalized().0.is_finite());
}

#[test]
fn insert_anchor_keeps_shape() {
    let mut e = Shape::ellipse(Rect::new(0.0, 0.0, 200.0, 100.0)).to_path();
    let before = e.clone();
    let new = edit::insert_anchor(&mut e, 0, 3, 0.3).unwrap();
    assert_eq!(e.anchor_count(), 5);
    assert_eq!(new.anchor, 4);
    assert!(deviation(&e, &before) < 1e-3);
}

#[test]
fn delete_anchor_can_keep_the_shape() {
    let mut e = Shape::ellipse(Rect::new(0.0, 0.0, 200.0, 200.0)).to_path();
    let before = e.clone();
    let new = edit::insert_anchor(&mut e, 0, 0, 0.5).unwrap();
    edit::remove_anchor(&mut e, new, true).unwrap();
    assert_eq!(e.anchor_count(), 4);
    assert!(deviation(&e, &before) < 0.5, "{}", deviation(&e, &before));
    let mut sq = square();
    edit::remove_anchor(&mut sq, r(0), true).unwrap();
    assert_eq!(sq.anchor_count(), 3);
    close(sq.area(), 5000.0, 1e-6);
}

#[test]
fn convert_and_move_handles() {
    let mut sq = square();
    edit::set_kind(&mut sq, r(1), AnchorKind::Symmetric).unwrap();
    let a = sq.subpaths[0].anchors[1];
    assert!(a.handle_in.is_some() && a.handle_out.is_some());
    edit::move_handle(
        &mut sq,
        r(1),
        HandleSide::Out,
        a.pos + Vec2::new(0.0, 40.0),
        false,
    )
    .unwrap();
    let a = sq.subpaths[0].anchors[1];
    assert_eq!(a.handle_in.unwrap(), a.pos - Vec2::new(0.0, 40.0));
    edit::move_handle(
        &mut sq,
        r(1),
        HandleSide::Out,
        a.pos + Vec2::new(9.0, 0.0),
        true,
    )
    .unwrap();
    let a = sq.subpaths[0].anchors[1];
    assert_eq!(a.kind, AnchorKind::Corner);
    assert_eq!(a.handle_in.unwrap(), a.pos - Vec2::new(0.0, 40.0));
}

#[test]
fn dragging_a_segment_moves_the_grabbed_point() {
    use vector_tools::kurbo::ParamCurve;
    let mut sq = square();
    edit::drag_segment(&mut sq, 0, 0, 0.5, Vec2::new(0.0, -30.0)).unwrap();
    let mid = sq.subpaths[0].segment(0).unwrap().eval(0.5);
    close(mid.y, -30.0, 1e-9);
    close(mid.x, 50.0, 1e-9);
}

#[test]
fn hit_testing_order() {
    let mut sq = square();
    assert_eq!(
        edit::hit_test(&sq, p(1.0, 1.0), 4.0, &[]),
        Some(Hit::Anchor(r(0)))
    );
    assert!(matches!(
        edit::hit_test(&sq, p(50.0, 1.0), 4.0, &[]),
        Some(Hit::Segment { segment: 0, .. })
    ));
    assert_eq!(
        edit::hit_test(&sq, p(50.0, 50.0), 4.0, &[]),
        Some(Hit::Fill)
    );
    assert_eq!(edit::hit_test(&sq, p(500.0, 50.0), 4.0, &[]), None);
    edit::set_kind(&mut sq, r(0), AnchorKind::Smooth).unwrap();
    let h = sq.subpaths[0].anchors[0].handle_out.unwrap();
    assert_eq!(
        edit::hit_test(&sq, h, 4.0, &[r(0)]),
        Some(Hit::Handle(r(0), HandleSide::Out))
    );
    assert_eq!(
        edit::anchors_in_rect(&sq, Rect::new(90.0, -10.0, 110.0, 110.0)),
        vec![r(1), r(2)]
    );
}

#[test]
fn scissors_and_join() {
    let mut sq = square();
    edit::cut_at_anchor(&mut sq, r(2)).unwrap();
    assert!(!sq.subpaths[0].closed);
    assert_eq!(sq.anchor_count(), 5);
    close(sq.length(), 400.0, 1e-6);
    edit::join(&mut sq, r(0), r(4)).unwrap();
    assert!(sq.subpaths[0].closed);
    assert_eq!(sq.anchor_count(), 4);

    let mut open = Path::new(vec![Subpath::polyline(
        [(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)],
        false,
    )]);
    edit::cut_at_anchor(&mut open, r(1)).unwrap();
    assert_eq!(open.subpaths.len(), 2);
    let a = AnchorRef {
        subpath: 0,
        anchor: 1,
    };
    let b = AnchorRef {
        subpath: 1,
        anchor: 0,
    };
    edit::join(&mut open, a, b).unwrap();
    assert_eq!(open.subpaths.len(), 1);
    assert_eq!(open.anchor_count(), 3);
    assert!(edit::join(&mut square(), r(0), r(1)).is_err());

    let mut sq = square();
    edit::cut_at_point(&mut sq, 0, 0, 0.5).unwrap();
    assert_eq!(sq.subpaths[0].anchors[0].pos, p(50.0, 0.0));
    close(sq.length(), 400.0, 1e-6);
}

#[test]
fn round_corners_on_square() {
    let mut sq = square();
    edit::round_corners(&mut sq, 20.0, None);
    assert_eq!(sq.anchor_count(), 8);
    close(
        sq.area(),
        10_000.0 - (4.0 - std::f64::consts::PI) * 400.0,
        1.0,
    );
    let mut sq = square();
    edit::round_corners(&mut sq, 500.0, None);
    assert_eq!(sq.anchor_count(), 4);
    close(sq.area(), std::f64::consts::PI * 2500.0, 5.0);
}

#[test]
fn pen_draws_and_closes() {
    let m = PenModifiers::default();
    let mut pen = Pen::new();
    assert_eq!(pen.press(p(0.0, 0.0), 5.0, m), PenEvent::Started);
    pen.release();
    assert_eq!(pen.press(p(100.0, 0.0), 5.0, m), PenEvent::Added);
    pen.drag(p(130.0, 0.0), m);
    pen.release();
    assert_eq!(pen.anchors()[1].kind, AnchorKind::Symmetric);
    assert_eq!(pen.anchors()[1].handle_in, Some(p(70.0, 0.0)));
    pen.press(
        p(100.0, 100.0),
        5.0,
        PenModifiers {
            constrain: true,
            ..m
        },
    );
    pen.release();
    assert_eq!(pen.press(p(2.0, 1.0), 5.0, m), PenEvent::Closed);
    let path = pen.release().unwrap();
    assert!(path.subpaths[0].closed);
    assert_eq!(path.anchor_count(), 3);
    assert!(!pen.is_active());
}

#[test]
fn pen_retracts_and_constrains() {
    let m = PenModifiers::default();
    let mut pen = Pen::new();
    pen.press(p(0.0, 0.0), 5.0, m);
    pen.drag(p(0.0, 50.0), m);
    pen.release();
    assert_eq!(pen.press(p(0.0, 0.0), 5.0, m), PenEvent::Retracted);
    pen.release();
    assert_eq!(pen.anchors()[0].handle_out, None);
    pen.press(
        p(100.0, 4.0),
        5.0,
        PenModifiers {
            constrain: true,
            ..m
        },
    );
    pen.release();
    close(pen.anchors()[1].pos.y, 0.0, 1e-9);
    let path = pen.finish().unwrap();
    assert!(!path.subpaths[0].closed);
    assert!(Pen::new().finish().is_none());
}

#[test]
fn freehand_circle_becomes_few_curves() {
    let pts: Vec<Point> = (0..=200)
        .map(|i| {
            let a = i as f64 / 200.0 * std::f64::consts::TAU;
            p(200.0 + 100.0 * a.cos(), 200.0 + 100.0 * a.sin())
        })
        .collect();
    let path = freehand::fit(&pts, FitOptions::default()).unwrap();
    assert!(path.subpaths[0].closed);
    assert!(path.anchor_count() <= 8, "{}", path.anchor_count());
    for &q in &pts {
        assert!(path.nearest(q).unwrap().distance <= 2.6);
    }
}

#[test]
fn freehand_keeps_corners() {
    let mut pts = Vec::new();
    for i in 0..50 {
        pts.push(p(i as f64 * 2.0, 0.0));
    }
    for i in 0..=50 {
        pts.push(p(100.0, i as f64 * 2.0));
    }
    let path = freehand::fit(&pts, FitOptions::default()).unwrap();
    assert_eq!(path.anchor_count(), 3, "{}", path.to_svg());
    assert!(path.subpaths[0].anchors[1].pos.distance(p(100.0, 0.0)) < 3.0);
    assert!(freehand::fit(&[p(1.0, 1.0)], FitOptions::default()).is_none());
}

#[test]
fn degenerate_input_does_not_panic() {
    let mut empty = Path::default();
    assert!(empty.bounds().is_none());
    assert!(edit::insert_anchor(&mut empty, 0, 0, 0.5).is_err());
    assert!(edit::remove_anchor(&mut empty, r(0), true).is_err());
    let mut dot = Path::new(vec![Subpath::new(vec![Anchor::corner((1.0, 1.0))], true)]);
    edit::round_corners(&mut dot, 5.0, None);
    assert_eq!(dot.anchor_count(), 1);
    assert!(edit::drag_segment(&mut dot, 0, 0, 0.5, Vec2::new(1.0, 1.0)).is_err());
}

#[cfg(feature = "serde")]
#[test]
fn paths_and_shapes_serialize() {
    let e = Shape::ellipse(Rect::new(0.0, 0.0, 10.0, 10.0));
    let json = serde_json::to_string(&e).unwrap();
    assert_eq!(serde_json::from_str::<Shape>(&json).unwrap(), e);
    let path = e.to_path();
    let json = serde_json::to_string(&path).unwrap();
    assert_eq!(serde_json::from_str::<Path>(&json).unwrap(), path);
}
