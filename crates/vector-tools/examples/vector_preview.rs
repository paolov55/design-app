//! Renders one picture of the crate's tools: `cargo run --example vector_preview -- out.png`.

use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, PremultipliedColorU8, Transform};
use vector_tools::boolean::{self, BooleanOp};
use vector_tools::effects::{self, Warp};
use vector_tools::kurbo::Shape as _;
use vector_tools::offset::offset;
use vector_tools::shapes::Shape;
use vector_tools::stroke::{self, Align, ArrowKind, Arrowhead, Cap, Join, StrokeStyle, WidthPoint};
use vector_tools::text_path::{self, TextPathOptions};
use vector_tools::{Affine, BezPath, Color, Gradient, Path, PathEl, Point, Rect, Vec2, clip};

const BLUE: Color = Color([76, 141, 255, 255]);
const ORANGE: Color = Color([255, 159, 67, 255]);
const PINK: Color = Color([255, 79, 163, 255]);
const INK: Color = Color([230, 231, 234, 255]);

fn skia(path: &BezPath) -> Option<tiny_skia::Path> {
    let mut b = PathBuilder::new();
    let f = |p: Point| (p.x as f32, p.y as f32);
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => b.move_to(f(p).0, f(p).1),
            PathEl::LineTo(p) => b.line_to(f(p).0, f(p).1),
            PathEl::QuadTo(c, p) => b.quad_to(f(c).0, f(c).1, f(p).0, f(p).1),
            PathEl::CurveTo(c, d, p) => b.cubic_to(f(c).0, f(c).1, f(d).0, f(d).1, f(p).0, f(p).1),
            PathEl::ClosePath => b.close(),
        }
    }
    b.finish()
}

struct Canvas(Pixmap);

impl Canvas {
    fn fill(&mut self, path: &BezPath, c: Color) {
        let mut paint = Paint::default();
        let [r, g, b, a] = c.0;
        paint.set_color_rgba8(r, g, b, a);
        paint.anti_alias = true;
        if let Some(p) = skia(path) {
            self.0
                .fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    fn line(&mut self, path: &Path, width: f64, c: Color) {
        let out = stroke::render_outline(path, &StrokeStyle::new(width)).unwrap();
        self.fill(&out, c);
    }

    fn gradient(&mut self, path: &Path, g: &Gradient) {
        let b = path.bounds().unwrap();
        let cover = clip::coverage(path, self.0.width(), self.0.height(), Affine::IDENTITY);
        let w = self.0.width() as usize;
        for (i, (px, a)) in self.0.pixels_mut().iter_mut().zip(cover).enumerate() {
            if a == 0 {
                continue;
            }
            let p = Point::new((i % w) as f64 + 0.5, (i / w) as f64 + 0.5);
            let c = g.color_at(p, b).0;
            let t = f64::from(a) / 255.0 * f64::from(c[3]) / 255.0;
            let mix = |s: u8, d: u8| (f64::from(s) * t + f64::from(d) * (1.0 - t)).round() as u8;
            *px = PremultipliedColorU8::from_rgba(
                mix(c[0], px.red()),
                mix(c[1], px.green()),
                mix(c[2], px.blue()),
                255,
            )
            .unwrap();
        }
    }
}

fn square(x: f64, y: f64, s: f64) -> Path {
    Shape::rectangle(Rect::new(x, y, x + s, y + s)).to_path()
}

fn circle(x: f64, y: f64, r: f64) -> Path {
    Shape::ellipse(Rect::new(x - r, y - r, x + r, y + r)).to_path()
}

fn main() {
    let mut c = Canvas(Pixmap::new(1200, 900).unwrap());
    c.0.fill(tiny_skia::Color::from_rgba8(30, 31, 34, 255));

    // Row 1: live shapes.
    let shapes = [
        Shape::rounded_rectangle(Rect::new(40.0, 40.0, 180.0, 160.0), 28.0),
        Shape::Star {
            center: Point::new(290.0, 105.0),
            outer: 72.0,
            inner: 32.0,
            points: 5,
            rotation_deg: 0.0,
            corner_radius: 8.0,
        },
        Shape::Polygon {
            center: Point::new(460.0, 105.0),
            radius: 70.0,
            sides: 6,
            rotation_deg: 0.0,
            corner_radius: 10.0,
        },
        Shape::Ring {
            rect: Rect::new(560.0, 35.0, 700.0, 175.0),
            inner: 0.55,
        },
    ];
    for s in &shapes {
        c.fill(&s.to_path().to_bez(), BLUE);
    }
    c.line(
        &Shape::Spiral {
            center: Point::new(800.0, 105.0),
            radius: 70.0,
            turns: 3.0,
            decay: 0.85,
        }
        .to_path(),
        4.0,
        INK,
    );
    let grad = Shape::ellipse(Rect::new(900.0, 40.0, 1030.0, 170.0)).to_path();
    c.gradient(&grad, &Gradient::linear(45.0, BLUE, PINK));
    let conic = Shape::ellipse(Rect::new(1050.0, 40.0, 1170.0, 170.0)).to_path();
    c.gradient(&conic, &Gradient::conic(-90.0, ORANGE, BLUE));

    // Row 2: pathfinder.
    for (i, op) in [
        BooleanOp::Unite,
        BooleanOp::Subtract,
        BooleanOp::Intersect,
        BooleanOp::Exclude,
    ]
    .into_iter()
    .enumerate()
    {
        let x = 40.0 + i as f64 * 180.0;
        let r = boolean::boolean(
            &square(x, 220.0, 100.0),
            &circle(x + 100.0, 320.0, 55.0),
            op,
        )
        .unwrap();
        c.fill(&r.to_bez(), ORANGE);
        c.line(&r, 2.0, INK);
    }
    let three = [
        circle(850.0, 270.0, 60.0),
        circle(920.0, 270.0, 60.0),
        circle(885.0, 330.0, 60.0),
    ];
    let colors = [
        BLUE,
        ORANGE,
        PINK,
        INK,
        Color([96, 200, 140, 255]),
        Color([160, 120, 255, 255]),
        Color([255, 220, 90, 255]),
    ];
    for (piece, col) in boolean::divide(&three).unwrap().iter().zip(colors) {
        c.fill(&piece.path.to_bez(), col);
    }
    let cut = boolean::knife(
        &square(1030.0, 230.0, 130.0),
        &Path::from_svg("M1010 280 C1070 230 1120 380 1180 300").unwrap(),
    )
    .unwrap();
    for (i, p) in cut.iter().enumerate() {
        let moved = p.transformed(Affine::translate(Vec2::new(0.0, i as f64 * 8.0)));
        c.fill(&moved.to_bez(), if i == 0 { BLUE } else { PINK });
    }

    // Row 3: strokes and offset.
    let wave = Path::from_svg("M50 480 C110 400 170 560 260 470").unwrap();
    let mut s = StrokeStyle::new(10.0);
    s.cap = Cap::Round;
    s.start_arrow = Some(Arrowhead {
        kind: ArrowKind::Circle,
        scale: 1.0,
    });
    s.end_arrow = Some(Arrowhead {
        kind: ArrowKind::Triangle,
        scale: 1.0,
    });
    c.fill(&stroke::render_outline(&wave, &s).unwrap(), INK);
    s.start_arrow = None;
    s.end_arrow = None;
    s.dashes = vec![18.0, 16.0];
    c.fill(
        &stroke::render_outline(&wave.transformed(Affine::translate((0.0, 50.0))), &s).unwrap(),
        ORANGE,
    );
    let brush = StrokeStyle {
        width: 30.0,
        cap: Cap::Round,
        profile: vec![
            WidthPoint {
                at: 0.0,
                width: 0.05,
            },
            WidthPoint {
                at: 0.5,
                width: 1.0,
            },
            WidthPoint {
                at: 1.0,
                width: 0.05,
            },
        ],
        ..Default::default()
    };
    c.fill(
        &stroke::render_outline(&wave.transformed(Affine::translate((0.0, 110.0))), &brush)
            .unwrap(),
        BLUE,
    );
    for (i, align) in [Align::Inside, Align::Center, Align::Outside]
        .into_iter()
        .enumerate()
    {
        let sq = square(320.0 + i as f64 * 130.0, 430.0, 90.0);
        c.fill(&sq.to_bez(), Color([58, 61, 68, 255]));
        let st = StrokeStyle {
            width: 14.0,
            align,
            join: Join::Round,
            ..Default::default()
        };
        c.fill(&stroke::render_outline(&sq, &st).unwrap(), PINK);
    }
    let star = Shape::Star {
        center: Point::new(810.0, 510.0),
        outer: 60.0,
        inner: 26.0,
        points: 5,
        rotation_deg: 0.0,
        corner_radius: 0.0,
    }
    .to_path();
    for d in [36.0, 24.0, 12.0] {
        let o = offset(&star, d, Join::Round, 4.0).unwrap();
        c.line(&o, 2.5, BLUE);
    }
    c.fill(&star.to_bez(), ORANGE);
    c.line(&offset(&star, -9.0, Join::Miter, 4.0).unwrap(), 2.0, INK);
    // Clipping: stripes inside a circle.
    let mask = circle(1060.0, 510.0, 80.0);
    for i in 0..9 {
        let y = 430.0 + i as f64 * 20.0;
        let bar = Shape::rectangle(Rect::new(960.0, y, 1170.0, y + 10.0)).to_path();
        c.fill(
            &clip::fill(&bar, &mask).unwrap().to_bez(),
            if i % 2 == 0 { BLUE } else { ORANGE },
        );
    }

    // Row 4: blend, warp, effects, text on a path (boxes stand in for glyphs).
    let (a, b) = (square(40.0, 690.0, 70.0), circle(380.0, 725.0, 35.0));
    c.fill(&a.to_bez(), BLUE);
    c.fill(&b.to_bez(), PINK);
    for (i, step) in effects::blend(&a, &b, 3).iter().enumerate() {
        c.fill(&step.to_bez(), BLUE.lerp(PINK, (i + 1) as f64 / 4.0));
    }
    let banner = Shape::rectangle(Rect::new(440.0, 640.0, 640.0, 690.0)).to_path();
    c.fill(&effects::warp(&banner, Warp::Arc, 0.8).to_bez(), ORANGE);
    c.fill(
        &effects::warp(
            &banner.transformed(Affine::translate((0.0, 80.0))),
            Warp::Flag,
            0.8,
        )
        .to_bez(),
        BLUE,
    );
    c.fill(
        &effects::zig_zag(&circle(440.0 + 40.0, 830.0, 40.0), 6.0, 5, true).to_bez(),
        PINK,
    );
    c.fill(
        &effects::pucker_bloat(&square(560.0, 795.0, 70.0), -0.6).to_bez(),
        INK,
    );

    let arc = Path::from_svg("M680 820 C720 620 1000 620 1140 800").unwrap();
    c.line(&arc, 1.5, PINK);
    let advances: Vec<f64> = (0..16).map(|i| 18.0 + f64::from(i % 3) * 5.0).collect();
    let opts = TextPathOptions {
        align: text_path::TextAlign::Center,
        baseline_shift: 8.0,
        letter_spacing: 5.0,
        ..Default::default()
    };
    for g in text_path::layout(&arc.subpaths[0], &advances, opts) {
        let glyph = Rect::new(0.0, -34.0, advances[g.index], 0.0).to_path(0.1);
        c.fill(&(g.transform * glyph), INK);
    }

    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "preview.png".into());
    c.0.save_png(out).unwrap();
}
