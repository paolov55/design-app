use vector_tools::effects::{self, Warp};
use vector_tools::kurbo::ParamCurve;
use vector_tools::offset::offset;
use vector_tools::shapes::Shape;
use vector_tools::simplify::{self, SimplifyOptions};
use vector_tools::stroke::Join;
use vector_tools::text_path::{self, TextAlign, TextPathOptions};
use vector_tools::{Affine, Path, Point, Rect, Subpath, Vec2, clip};

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} != {b} (tolerance {tol})");
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Path {
    Shape::rectangle(Rect::new(x, y, x + w, y + h)).to_path()
}

fn circle(x: f64, y: f64, r: f64) -> Path {
    Shape::ellipse(Rect::new(x - r, y - r, x + r, y + r)).to_path()
}

const PI: f64 = std::f64::consts::PI;

#[test]
fn offset_grows_and_shrinks_exactly() {
    let r = rect(0.0, 0.0, 100.0, 60.0);
    close(
        offset(&r, 10.0, Join::Miter, 4.0).unwrap().area(),
        120.0 * 80.0,
        0.1,
    );
    close(
        offset(&r, -10.0, Join::Miter, 4.0).unwrap().area(),
        80.0 * 40.0,
        0.1,
    );
    assert!(offset(&r, -30.0, Join::Miter, 4.0).unwrap().is_empty());
    assert!(offset(&r, -500.0, Join::Round, 4.0).unwrap().is_empty());
    // Far larger than the shape, where one-step stroking would leave holes.
    let big = offset(&r, 200.0, Join::Round, 4.0).unwrap();
    close(
        big.area(),
        6000.0 + 2.0 * 200.0 * 160.0 + PI * 40_000.0,
        60.0,
    );
    assert_eq!(big.subpaths.len(), 1, "{}", big.to_svg());
    let c = circle(0.0, 0.0, 80.0);
    close(
        offset(&c, 200.0, Join::Round, 4.0).unwrap().area(),
        PI * 280.0 * 280.0,
        150.0,
    );
    assert!(offset(&c, -200.0, Join::Round, 4.0).unwrap().is_empty());
    close(
        offset(&c, -30.0, Join::Round, 4.0).unwrap().area(),
        PI * 2500.0,
        10.0,
    );
}

#[test]
fn offset_with_holes_open_paths_and_parts() {
    let donut = Shape::Ring {
        rect: Rect::new(0.0, 0.0, 200.0, 200.0),
        inner: 0.5,
    }
    .to_path();
    let grown = offset(&donut, 10.0, Join::Round, 4.0).unwrap();
    close(
        grown.area(),
        PI * (110.0f64.powi(2) - 40.0f64.powi(2)),
        15.0,
    );
    let filled = offset(&donut, 80.0, Join::Round, 4.0).unwrap();
    assert_eq!(filled.subpaths.len(), 1, "{}", filled.to_svg());
    let thin = offset(&donut, -10.0, Join::Round, 4.0).unwrap();
    close(thin.area(), PI * (90.0f64.powi(2) - 60.0f64.powi(2)), 15.0);

    let line = Path::from_svg("M0 0 L100 0").unwrap();
    close(
        offset(&line, 5.0, Join::Miter, 4.0).unwrap().area(),
        1000.0,
        0.1,
    );

    let mut two = rect(0.0, 0.0, 10.0, 10.0);
    two.append(&rect(100.0, 0.0, 10.0, 10.0));
    assert_eq!(
        offset(&two, 5.0, Join::Miter, 4.0).unwrap().subpaths.len(),
        2
    );
    assert_eq!(
        offset(&two, 60.0, Join::Miter, 4.0).unwrap().subpaths.len(),
        1
    );
}

#[test]
fn simplify_reduces_anchors_and_keeps_corners() {
    let n = 400;
    let dense = Path::new(vec![Subpath::polyline(
        (0..n).map(|i| {
            let a = i as f64 / n as f64 * 2.0 * PI;
            Point::new(100.0 * a.cos(), 100.0 * a.sin())
        }),
        true,
    )]);
    let s = simplify::simplify(&dense, SimplifyOptions::default());
    assert!(s.anchor_count() <= 10, "{}", s.anchor_count());
    assert!(s.subpaths[0].closed);
    close(s.area(), PI * 10_000.0, 200.0);

    // Extra points on straight sides disappear; the corners do not move.
    let mut sq = rect(0.0, 0.0, 100.0, 100.0);
    simplify::add_midpoints(&mut sq);
    simplify::add_midpoints(&mut sq);
    assert_eq!(sq.anchor_count(), 16);
    let s = simplify::simplify(&sq, SimplifyOptions::default());
    assert_eq!(s.anchor_count(), 4, "{}", s.to_svg());
    close(s.area(), 10_000.0, 1e-6);
}

#[test]
fn smooth_and_midpoints() {
    let sq = rect(0.0, 0.0, 100.0, 100.0);
    assert_eq!(simplify::smooth(&sq, 0.0), sq);
    let soft = simplify::smooth(&sq, 1.0);
    assert!(soft.area() > 11_000.0);
    assert!(
        soft.subpaths[0]
            .anchors
            .iter()
            .all(|a| a.handle_in.is_some())
    );
}

#[test]
fn clipping() {
    let mask = circle(0.0, 0.0, 50.0);
    let filled = clip::fill(&rect(0.0, 0.0, 100.0, 100.0), &mask).unwrap();
    close(filled.area(), PI * 625.0, 2.0);

    let line = Path::from_svg("M-100 0 L100 0").unwrap();
    let inside = clip::open(&line, &mask);
    assert_eq!(inside.subpaths.len(), 1);
    close(inside.length(), 100.0, 1e-3);
    assert!(clip::open(&line, &circle(0.0, 500.0, 10.0)).is_empty());

    let m = clip::coverage(&mask, 100, 100, Affine::translate((50.0, 50.0)));
    assert_eq!(m.len(), 10_000);
    assert_eq!(m[50 * 100 + 50], 255);
    assert_eq!(m[0], 0);
    let area: f64 = m.iter().map(|&v| f64::from(v) / 255.0).sum();
    close(area, PI * 2500.0, 15.0);
    // Partly off-canvas and empty masks are fine.
    assert_eq!(clip::coverage(&mask, 0, 10, Affine::IDENTITY).len(), 0);
    let q = clip::coverage(&mask, 100, 100, Affine::IDENTITY);
    close(
        q.iter().map(|&v| f64::from(v) / 255.0).sum(),
        PI * 625.0,
        8.0,
    );
}

#[test]
fn text_follows_a_path() {
    let line = Subpath::polyline([(0.0, 100.0), (200.0, 100.0)], false);
    let adv = [20.0; 5];
    let mut o = TextPathOptions {
        align: TextAlign::Center,
        ..Default::default()
    };
    let g = text_path::layout(&line, &adv, o);
    assert_eq!(g.len(), 5);
    assert_eq!(g[0].transform * Point::ZERO, Point::new(50.0, 100.0));
    o.baseline_shift = 10.0;
    assert_eq!(
        text_path::layout(&line, &adv, o)[0].transform * Point::ZERO,
        Point::new(50.0, 90.0)
    );
    // Overflowing glyphs are dropped.
    assert_eq!(
        text_path::layout(&line, &[60.0; 10], TextPathOptions::default()).len(),
        3
    );
    let flipped = text_path::layout(
        &line,
        &adv,
        TextPathOptions {
            flip: true,
            ..Default::default()
        },
    );
    close(flipped[0].angle_deg.abs(), 180.0, 1e-9);
    close((flipped[0].transform * Point::ZERO).x, 200.0, 1e-9);

    // On a circle, glyphs sit on the outside and turn with it.
    let ring = circle(0.0, 0.0, 100.0).subpaths.remove(0);
    for g in text_path::layout(&ring, &adv, TextPathOptions::default()) {
        let base = g.transform * Point::new(10.0, 0.0);
        let top = g.transform * Point::new(10.0, -10.0);
        close(base.to_vec2().hypot(), 100.0, 0.1);
        assert!(top.to_vec2().hypot() > 105.0);
    }

    let glyph = Path::from_svg("M0 0 L20 0 L20 -10 L0 -10 Z")
        .unwrap()
        .to_bez();
    let warped = text_path::warp(&glyph, &ring, 0.0, 20.0, TextPathOptions::default());
    let warped = Path::from_bez(&warped);
    for a in &warped.subpaths[0].anchors {
        let r = a.pos.to_vec2().hypot();
        assert!((r - 100.0).abs() < 0.2 || (r - 110.0).abs() < 0.2, "{r}");
    }
    close(
        text_path::distance_at(&line, Point::new(30.0, 0.0)),
        30.0,
        1e-6,
    );
    assert!(text_path::layout(&Subpath::default(), &adv, o).is_empty());
}

#[test]
fn distort_keeps_shape_under_identity() {
    let c = circle(10.0, 20.0, 40.0);
    let same = effects::distort(&c, |p| p);
    for s in &same.subpaths {
        for g in s.segments() {
            assert!(c.nearest(g.eval(0.5)).unwrap().distance < 1e-3);
        }
    }
    let moved = effects::distort(&c, |p| p + Vec2::new(5.0, 0.0));
    close(moved.bounds().unwrap().x0, -25.0, 1e-6);
}

#[test]
fn effects_produce_sane_shapes() {
    let sq = rect(0.0, 0.0, 100.0, 100.0);
    for kind in [
        Warp::Arc,
        Warp::ArcLower,
        Warp::ArcUpper,
        Warp::Bulge,
        Warp::Flag,
        Warp::Wave,
        Warp::Rise,
        Warp::Squeeze,
    ] {
        let w = effects::warp(&sq, kind, 0.5);
        assert!(w.is_finite() && w.area() > 1000.0, "{kind:?}");
        let flat = effects::warp(&sq, kind, 0.0);
        close(flat.area(), 10_000.0, 1e-6);
    }
    close(effects::twirl(&sq, 0.0).area(), 10_000.0, 1e-6);
    assert!(effects::twirl(&sq, 90.0).is_finite());
    assert!(effects::pucker_bloat(&sq, 0.5).area() > 10_000.0);
    assert!(effects::pucker_bloat(&sq, -0.5).area() < 10_000.0);
    let z = effects::zig_zag(&sq, 5.0, 4, false);
    assert_eq!(z.anchor_count(), 20);
    let a = effects::roughen(&sq, 3.0, 10.0, 7, true);
    assert_eq!(a, effects::roughen(&sq, 3.0, 10.0, 7, true));
    assert_ne!(a, effects::roughen(&sq, 3.0, 10.0, 8, true));
}

#[test]
fn blend_and_repeat() {
    let a = rect(0.0, 0.0, 100.0, 100.0);
    let b = circle(350.0, 50.0, 50.0);
    let steps = effects::blend(&a, &b, 3);
    assert_eq!(steps.len(), 3);
    close(steps[1].bounds().unwrap().center().x, 200.0, 1.0);
    let areas: Vec<f64> = steps.iter().map(Path::area).collect();
    assert!(areas[0] > areas[1] && areas[1] > areas[2], "{areas:?}");
    assert!(
        areas[0] < 10_000.0 && areas[2] > PI * 2500.0 * 0.98,
        "{areas:?}"
    );
    // Blending a shape with its translated copy just moves it.
    let moved = a.transformed(Affine::translate((100.0, 0.0)));
    close(effects::blend(&a, &moved, 1)[0].area(), 10_000.0, 1e-6);

    let radial = effects::repeat_radial(&a, 4, Point::new(0.0, 0.0));
    close(radial[2].bounds().unwrap().x1, 0.0, 1e-9);
    let grid = effects::repeat_grid(&a, 3, 2, Vec2::new(10.0, 20.0));
    assert_eq!(grid.len(), 6);
    close(grid[5].bounds().unwrap().x0, 220.0, 1e-9);
    close(grid[5].bounds().unwrap().y0, 120.0, 1e-9);
    close(
        effects::mirror(&a, 90.0, Point::ZERO).bounds().unwrap().x0,
        -100.0,
        1e-9,
    );
}

#[test]
fn hostile_numbers_are_rejected_or_ignored() {
    let mut p = rect(0.0, 0.0, 10.0, 10.0);
    p.subpaths[0].anchors[0].pos.x = f64::NAN;
    assert!(vector_tools::boolean::unite(std::slice::from_ref(&p)).is_err());
    assert!(offset(&p, 5.0, Join::Miter, 4.0).is_err());
    assert!(offset(&rect(0.0, 0.0, 10.0, 10.0), f64::INFINITY, Join::Miter, 4.0).is_err());
    let empty = Path::default();
    assert!(offset(&empty, 5.0, Join::Miter, 4.0).unwrap().is_empty());
    assert!(effects::warp(&empty, Warp::Arc, 1.0).is_empty());
    assert!(clip::open(&empty, &empty).is_empty());
}
