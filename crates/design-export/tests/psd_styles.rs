//! Layer styles written into a PSD come back through the importer.

use design_export::{LayeredImage, PsdBlend, PsdLayer, PsdSettings, Raster, to_psd};
use design_import::{Effect, ImportOptions, StrokeAlign, import_bytes};
use raster_tools::effects::{
    Bevel, BevelDirection, ColorOverlay, Glow, GlowSource, GradientOverlay, GradientStyle, Shadow,
    StrokePosition, StrokeStyle,
};
use raster_tools::{BlendMode, Effect as Style};

fn raster() -> Raster {
    Raster::from_rgba8(4, 4, [10, 20, 30, 255].repeat(16)).unwrap()
}

/// The effects the importer finds on a layer written with `effects`.
fn written(effects: Vec<Style>) -> Vec<Effect> {
    let image = LayeredImage {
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
        }],
    };
    let psd = to_psd(&image, &PsdSettings::default()).unwrap();
    let doc = import_bytes(&psd.bytes, None, &ImportOptions::default()).unwrap();
    let layer = &doc.layers[0];
    layer.style.clone().expect("a layer style").effects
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
