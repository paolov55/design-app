//! Layer styles and shapes written into a PSD come back through the importer.

use design_export::scene::{LineCap, LineJoin};
use design_export::{
    LayeredImage, PsdBlend, PsdLayer, PsdLine, PsdLineAlign, PsdSettings, PsdShape, PsdSubpath,
    Raster, to_psd,
};
use design_import::{
    Effect, Geometry, ImportOptions, LayerKind, Paint, PathSegment, StrokeAlign, import_bytes,
};
use raster_tools::effects::{
    Bevel, BevelDirection, ColorOverlay, Glow, GlowSource, GradientOverlay, GradientStyle, Shadow,
    StrokePosition, StrokeStyle,
};
use raster_tools::{BlendMode, Effect as Style};

fn raster() -> Raster {
    Raster::from_rgba8(4, 4, [10, 20, 30, 255].repeat(16)).unwrap()
}

/// The layer the importer finds in place of `layer`.
fn read_back(effects: Vec<Style>, shape: Option<PsdShape>) -> design_import::Layer {
    let image = LayeredImage {
        folders: Vec::new(),
        composite: raster(),
        layers: vec![PsdLayer {
            name: "Styled".into(),
            pixels: Some(raster()),
            left: 0,
            top: 0,
            opacity: 1.0,
            blend: PsdBlend::Normal,
            visible: true,
            clipped: false,
            text: None,
            adjustment: None,
            mask: None,
            effects,
            shape,
        }],
    };
    let psd = to_psd(&image, &PsdSettings::default()).unwrap();
    let doc = import_bytes(&psd.bytes, None, &ImportOptions::default()).unwrap();
    doc.layers[0].clone()
}

/// The effects the importer finds on a layer written with `effects`.
fn written(effects: Vec<Style>) -> Vec<Effect> {
    read_back(effects, None)
        .style
        .expect("a layer style")
        .effects
}

/// A corner: both handles at the point.
fn corner(x: f32, y: f32) -> [(f32, f32); 3] {
    [(x, y); 3]
}

#[test]
fn a_shape_comes_back_with_its_outline_and_paint() {
    let triangle = PsdShape {
        subpaths: vec![PsdSubpath {
            closed: true,
            knots: vec![
                corner(1.0, 3.0),
                [(1.0, 1.0), (2.0, 0.0), (3.0, 1.0)],
                corner(3.0, 3.0),
            ],
        }],
        even_odd: false,
        fill: Some([200, 100, 50]),
        line: None,
    };
    let layer = read_back(Vec::new(), Some(triangle.clone()));
    let LayerKind::Shape(shape) = layer.kind else {
        panic!("{:?}", layer.kind);
    };
    let Geometry::Path(segments) = shape.geometry else {
        panic!("{:?}", shape.geometry);
    };
    let [
        PathSegment::MoveTo(start),
        PathSegment::CubicTo(_, _, top),
        PathSegment::CubicTo(..),
        PathSegment::LineTo(_),
        PathSegment::Close,
    ] = segments[..]
    else {
        panic!("{segments:?}");
    };
    assert_eq!((start.x, start.y, top.x, top.y), (1.0, 3.0, 2.0, 0.0));
    let Some(Paint::Solid(fill)) = shape.fill else {
        panic!("{:?}", shape.fill);
    };
    assert_eq!((fill.r, fill.g, fill.b), (200, 100, 50));
    assert!(shape.stroke.is_none());

    // With a line and no fill.
    let outlined = PsdShape {
        fill: None,
        line: Some(PsdLine {
            color: [10, 200, 30],
            opacity: 1.0,
            width: 2.0,
            cap: LineCap::Round,
            join: LineJoin::Bevel,
            align: PsdLineAlign::Outside,
            dash: Some((4.0, 2.0)),
        }),
        ..triangle
    };
    let layer = read_back(Vec::new(), Some(outlined));
    let LayerKind::Shape(shape) = layer.kind else {
        panic!("{:?}", layer.kind);
    };
    assert!(shape.fill.is_none());
    let stroke = shape.stroke.expect("a line");
    assert_eq!((stroke.width, stroke.align), (2.0, StrokeAlign::Outside));
    assert_eq!(stroke.dash, [4.0, 2.0]);
    assert_eq!(stroke.cap, design_import::LineCap::Round);
    assert_eq!(stroke.join, design_import::LineJoin::Bevel);
}

#[test]
fn every_kind_of_effect_comes_back() {
    let shadow = |distance| Shadow {
        distance,
        angle: -45.0,
        spread: 25.0,
        ..Shadow::default()
    };
    let effects = written(vec![
        Style::DropShadow(shadow(7.0)),
        Style::DropShadow(shadow(12.0)),
        Style::InnerShadow(shadow(3.0)),
        Style::OuterGlow(Glow {
            size: 9.0,
            blend: BlendMode::Screen,
            ..Glow::default()
        }),
        Style::InnerGlow(Glow {
            source: GlowSource::Center,
            ..Glow::default()
        }),
        Style::Stroke(StrokeStyle {
            width: 6.0,
            position: StrokePosition::Center,
            color: [200, 100, 50],
            ..StrokeStyle::default()
        }),
        Style::ColorOverlay(ColorOverlay {
            blend: BlendMode::Multiply,
            opacity: 0.5,
            ..ColorOverlay::default()
        }),
        Style::GradientOverlay(GradientOverlay {
            stops: vec![(0.0, [255, 0, 0]), (1.0, [0, 0, 255])],
            angle: 45.0,
            scale: 120.0,
            style: GradientStyle::Radial,
            reverse: true,
            ..GradientOverlay::default()
        }),
        Style::BevelEmboss(Bevel {
            direction: BevelDirection::Down,
            size: 8.0,
            ..Bevel::default()
        }),
    ]);
    let mut shadows = Vec::new();
    let mut kinds = 0;
    for effect in &effects {
        kinds += 1;
        match effect {
            Effect::DropShadow(s) => {
                assert_eq!((s.angle, s.spread), (-45.0, 25.0));
                shadows.push(s.distance);
            }
            Effect::InnerShadow(s) => assert_eq!(s.distance, 3.0),
            Effect::OuterGlow(g) => assert_eq!((g.size, g.from_center), (9.0, false)),
            Effect::InnerGlow(g) => assert!(g.from_center),
            Effect::Stroke(s) => {
                assert_eq!((s.width, s.position), (6.0, StrokeAlign::Center));
                assert_eq!((s.color.r, s.color.g, s.color.b), (200, 100, 50));
            }
            Effect::ColorOverlay(o) => assert_eq!(o.color.a, 128),
            Effect::GradientOverlay(g) => {
                assert_eq!((g.angle, g.scale), (45.0, 120.0));
                assert!(g.radial && g.reverse);
                assert_eq!(g.stops.len(), 2);
            }
            Effect::Bevel(b) => assert!(b.down && b.size == 8.0),
        }
    }
    // The two shadows are still in the order they are drawn.
    assert_eq!(shadows, [7.0, 12.0]);
    assert_eq!(kinds, 9);
}
