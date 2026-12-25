//! Times drawing a heavy design: ten formats with large photos, adjustment
//! layers and effects.
//!
//! `cargo run --release -p tandem-core --example heavy_design`
//!
//! With `ONCE=1` it draws one format once, to run under a profiler. Memory is
//! reported on Linux only.

use std::io::Cursor;
use std::time::Instant;

use raster_tools::effects::{Shadow, StrokeStyle};
use raster_tools::{Adjustment, Effect, Op, Step};
use tandem_core::command::{Command, Target};
use tandem_core::props::{ArtShape, Brush, Color, FillStyle, Freeform, ThreeD, Tip};
use tandem_core::render::render_format;
use tandem_core::table::Table;
use tandem_core::{Asset, Document, FormatId, LayerKind, Props, Rect, Scope, TextEngine, textwrap};
use vector_tools::Path;

/// A photo-like picture, so that no step gets off lightly on flat colour.
fn photo(width: u32, height: u32, seed: u32) -> Asset {
    let picture = image::RgbImage::from_fn(width, height, |x, y| {
        let noise = (x.wrapping_mul(73) ^ y.wrapping_mul(151) ^ seed) % 48;
        image::Rgb([
            (x * 200 / width + noise) as u8,
            (y * 200 / height + noise) as u8,
            ((x + y + seed * 40) % 200 + noise) as u8,
        ])
    });
    let mut data = Vec::new();
    picture
        .write_to(&mut Cursor::new(&mut data), image::ImageFormat::Jpeg)
        .expect("encode");
    Asset::decode("photo.jpg", data).expect("decode")
}

fn peak_memory() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|l| l.starts_with("VmHWM"));
    line.map_or_else(|| "unknown".into(), |l| l.replace('\t', " "))
}

fn main() {
    let start = Instant::now();
    let mut doc = Document::default();
    let sizes = [
        (1080, 1350),
        (1080, 1920),
        (1080, 1080),
        (1920, 1080),
        (1200, 628),
        (1200, 1200),
        (1600, 900),
        (728, 90),
        (300, 250),
        (160, 600),
    ];
    let formats: Vec<_> = sizes
        .iter()
        .map(|&(w, h)| doc.add_format(&format!("{w}x{h}"), w, h))
        .collect();
    let home = formats[0];

    let background = doc.add_asset(photo(6000, 4000, 1));
    let props = Props {
        asset: Some(background),
        ..Props::default()
    };
    doc.add_layer(
        LayerKind::Image,
        home,
        Rect::new(0.0, 0.0, 1080.0, 1350.0),
        props,
    );
    for i in 0..5 {
        let asset = doc.add_asset(photo(4000, 3000, i + 2));
        let props = Props {
            asset: Some(asset),
            effects: if i % 2 == 0 {
                vec![
                    Effect::DropShadow(Shadow {
                        distance: 12.0,
                        size: 24.0,
                        ..Shadow::default()
                    }),
                    Effect::Stroke(StrokeStyle::default()),
                ]
            } else {
                Vec::new()
            },
            ..Props::default()
        };
        let x = 60.0 + 180.0 * i as f32;
        doc.add_layer(
            LayerKind::Image,
            home,
            Rect::new(x, 200.0 + 150.0 * i as f32, 420.0, 320.0),
            props,
        );
    }
    for i in 0..6 {
        let props = Props {
            fill: [30 * i as u8, 90, 160, 220],
            corner_radius: 24.0,
            ..Props::default()
        };
        let rect = Rect::new(80.0 + 90.0 * i as f32, 900.0, 160.0, 120.0);
        doc.add_layer(LayerKind::Rect, home, rect, props);
    }
    let props = Props {
        text: "Winter blend\nfor cold days".into(),
        font_size: 96.0,
        effects: vec![Effect::DropShadow(Shadow::default())],
        ..Props::default()
    };
    doc.add_layer(
        LayerKind::Text,
        home,
        Rect::new(80.0, 80.0, 920.0, 300.0),
        props,
    );
    for adjustment in [
        Adjustment::BrightnessContrast {
            brightness: 10.0,
            contrast: 15.0,
        },
        Adjustment::HueSaturation {
            hue: 12.0,
            saturation: 10.0,
            lightness: 0.0,
            colorize: false,
            ranges: Default::default(),
        },
    ] {
        let id = doc.add_layer(
            LayerKind::Adjustment,
            home,
            Rect::new(0.0, 0.0, 1080.0, 1350.0),
            Props::default(),
        );
        Command::AddEdit {
            id,
            step: Box::new(Step::new(Op::Adjust(adjustment))),
        }
        .apply(
            &mut doc,
            Target {
                format: home,
                scope: Scope::All,
            },
        )
        .expect("adjust");
    }
    println!("built in {:?}, {}", start.elapsed(), peak_memory());

    let mut text = TextEngine::bundled_only();
    if std::env::var_os("ONCE").is_some() {
        render_format(&doc, home, &mut text, 1.0).expect("render");
        return;
    }
    // The canvas with ten formats in view draws them small; one format up
    // close is drawn at its own size.
    for (label, factor) in [("in view", 0.25), ("own size", 1.0)] {
        for pass in ["first", "again"] {
            let start = Instant::now();
            let mut each = Vec::new();
            for &format in &formats {
                let at = Instant::now();
                render_format(&doc, format, &mut text, factor).expect("render");
                each.push(at.elapsed().as_millis());
            }
            println!(
                "{label} {pass}: {:?} for all, ms each {each:?}",
                start.elapsed()
            );
        }
    }

    // What each kind of thing costs, on the home format.
    let without = |doc: &Document, keep: &dyn Fn(&tandem_core::Layer) -> bool| {
        let mut doc = doc.clone();
        doc.layers.retain(|l| keep(l));
        doc
    };
    let cases = [
        ("all", doc.clone()),
        (
            "no adjustments",
            without(&doc, &|l| l.kind != LayerKind::Adjustment),
        ),
        (
            "no effects",
            without(&doc, &|l| l.props(home).effects.is_empty()),
        ),
        ("no photos", without(&doc, &|l| l.kind != LayerKind::Image)),
    ];
    for (name, case) in &cases {
        for factor in [0.25, 1.0] {
            render_format(case, home, &mut text, factor).expect("render");
            let at = Instant::now();
            for _ in 0..3 {
                render_format(case, home, &mut text, factor).expect("render");
            }
            println!("{name} at {factor}: {:?}", at.elapsed() / 3);
        }
    }
    newest_features(&doc, home, &mut text);
    drawn_shapes(&doc, &formats[..6], &mut text);
    println!("{}", peak_memory());
}

/// What text wrap and freeform gradients add to the same design. Wrapping is
/// worked out again after every change, so it counts towards each step of a drag.
fn newest_features(doc: &Document, home: FormatId, text: &mut TextEngine) {
    let mut doc = doc.clone();
    let body = "Warm drinks, slow mornings and a table by the window. ".repeat(12);
    let props = Props {
        text: body,
        font_size: 32.0,
        ..Props::default()
    };
    let rect = Rect::new(60.0, 180.0, 960.0, 900.0);
    doc.add_layer(LayerKind::Text, home, rect, props);
    let timed = |label: &str, doc: &mut Document| {
        textwrap::refresh(doc);
        let at = Instant::now();
        for _ in 0..3 {
            textwrap::refresh(doc);
        }
        println!("{label}: wrap worked out in {:?}", at.elapsed() / 3);
    };
    timed("wrap off", &mut doc);
    for layer in &mut doc.layers {
        if layer.kind == LayerKind::Image && layer.name != "Image 1" {
            layer.shared.wrap.on = true;
        }
    }
    timed("wrap round the photos", &mut doc);
    for layer in &mut doc.layers {
        if layer.kind == LayerKind::Rect {
            layer.shared.wrap.on = true;
        }
    }
    timed("wrap round photos and shapes", &mut doc);

    let colours = Freeform::between(Color([20, 90, 80, 255]), Color([240, 120, 40, 255]));
    let props = Props {
        fill_style: FillStyle::Freeform(colours),
        ..Props::default()
    };
    let rect = Rect::new(0.0, 0.0, 1080.0, 1350.0);
    doc.add_layer(LayerKind::Rect, home, rect, props);
    for factor in [0.25, 1.0] {
        render_format(&doc, home, text, factor).expect("render");
        let at = Instant::now();
        for _ in 0..3 {
            render_format(&doc, home, text, factor).expect("render");
        }
        println!(
            "all of it with a gradient at {factor}: {:?}",
            at.elapsed() / 3
        );
    }
}

/// What brushes, 3D and a table add to six formats open together.
fn drawn_shapes(doc: &Document, formats: &[FormatId], text: &mut TextEngine) {
    let home = formats[0];
    let timed = |label: &str, doc: &Document, text: &mut TextEngine| {
        for factor in [0.25, 0.5] {
            let mut draw = || {
                for &format in formats {
                    render_format(doc, format, text, factor).expect("render");
                }
            };
            draw();
            let at = Instant::now();
            for _ in 0..3 {
                draw();
            }
            println!("six formats at {factor}, {label}: {:?}", at.elapsed() / 3);
        }
    };
    timed("as above", doc, text);

    let mut brushes = doc.clone();
    let wave = Path::from_svg("M0 0.5 C0.2 0 0.3 1 0.5 0.5 S0.8 0 1 0.5").expect("path");
    let tips = [
        Brush::Calligraphic {
            angle: 40.0,
            roundness: 0.2,
        },
        Brush::Art {
            shape: ArtShape::DryBrush,
        },
        Brush::Scatter {
            tip: Tip::Star,
            spacing: 0.4,
            jitter: 0.8,
        },
        Brush::Scatter {
            tip: Tip::Leaf,
            spacing: 0.4,
            jitter: 0.8,
        },
    ];
    for (i, brush) in tips.into_iter().enumerate() {
        let mut props = Props {
            outline: Some(wave.clone()),
            fill: [0, 0, 0, 0],
            stroke: [30, 60, 90, 255],
            stroke_width: 36.0,
            ..Props::default()
        };
        props.line.brush = brush;
        let rect = Rect::new(60.0, 240.0 + 220.0 * i as f32, 960.0, 160.0);
        brushes.add_layer(LayerKind::Path, home, rect, props);
    }
    timed("with four brush lines", &brushes, text);

    let mut solid = doc.clone();
    for (kind, y) in [(LayerKind::Rect, 420.0), (LayerKind::Ellipse, 700.0)] {
        let props = Props {
            fill: [240, 120, 40, 255],
            three_d: ThreeD::START,
            ..Props::default()
        };
        solid.add_layer(kind, home, Rect::new(300.0, y, 420.0, 220.0), props);
    }
    let props = Props {
        text: "SALE 50%".into(),
        font_size: 160.0,
        three_d: ThreeD::START,
        ..Props::default()
    };
    solid.add_layer(
        LayerKind::Text,
        home,
        Rect::new(100.0, 1000.0, 880.0, 240.0),
        props,
    );
    timed("with three 3D layers", &solid, text);

    let mut tabled = doc.clone();
    let rows = (0..9)
        .map(|row| (0..5).map(|c| format!("Item {row}.{c}")).collect())
        .collect();
    let table = Table {
        rows,
        header: true,
        style: Default::default(),
        fit: Default::default(),
        color: None,
        text_color: None,
    };
    let area = Rect::new(60.0, 500.0, 960.0, 700.0);
    tabled
        .add_table(&table, area, home, Scope::All, text)
        .expect("table");
    timed("with a 9 by 5 table", &tabled, text);
}
