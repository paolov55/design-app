//! Export a three-format design in every file type.
//!
//! cargo run --release --example export_demo -- <out-folder> <regular.ttf|otf> <bold.ttf|otf> [cmyk.icc]

use std::path::PathBuf;
use std::sync::Arc;

use design_export::scene::*;
use design_export::*;

fn photo(w: u32, h: u32, scale: f32) -> Raster {
    let data = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x as f32 / scale, y as f32 / scale)))
        .flat_map(|(x, y)| {
            let wave = ((x / 37.0).sin() * (y / 53.0).cos() * 40.0) as i32;
            let c = |v: f32| (v as i32 + wave).clamp(0, 255) as u8;
            [
                c(30.0 + x * 0.18),
                c(90.0 + y * 0.08),
                c(200.0 - x * 0.1),
                255,
            ]
        })
        .collect();
    Raster::from_rgba8(w, h, data).unwrap()
}

fn text(font: usize, s: &str, x: f32, y: f32, width: f32, size: f32, color: Color) -> TextRun {
    TextRun {
        text: s.into(),
        x,
        y,
        width: Some(width),
        font,
        size,
        fill: color.into(),
        stroke: None,
        letter_spacing: 0.0,
        underline: false,
        strikethrough: false,
    }
}

fn scene(w: f32, h: f32, fonts: Vec<FontFace>) -> Scene {
    let white = [255, 255, 255, 255];
    let mid = w / 2.0;

    let mut backdrop = Node::new(
        "Backdrop",
        Content::Shape {
            shape: Shape::Rect {
                x: 0.0,
                y: 0.0,
                w,
                h,
                radius: 0.0,
            },
            fill: Some(Paint::Linear {
                from: (0.0, 0.0),
                to: (w, h),
                stops: vec![
                    Stop {
                        offset: 0.0,
                        color: [24, 28, 66, 255],
                    },
                    Stop {
                        offset: 1.0,
                        color: [120, 40, 130, 255],
                    },
                ],
            }),
            even_odd: false,
            stroke: None,
        },
    );
    backdrop.opacity = 1.0;

    let mut glow = Node::shape(
        "Glow",
        Shape::Ellipse {
            cx: w * 0.82,
            cy: h * 0.16,
            rx: 260.0,
            ry: 260.0,
        },
        Paint::Radial {
            center: (w * 0.82, h * 0.16),
            radius: 260.0,
            stops: vec![
                Stop {
                    offset: 0.0,
                    color: [255, 190, 80, 230],
                },
                Stop {
                    offset: 1.0,
                    color: [255, 190, 80, 0],
                },
            ],
        },
    );
    glow.blend = Blend::Screen;

    let mut picture = Node::new(
        "Photo",
        Content::Image(ImageBox {
            data: ImageData::Pixels(Arc::new(photo(900, 700, 1.0))),
            x: mid - 420.0,
            y: h * 0.14,
            w: 840.0,
            h: h * 0.44,
        }),
    );
    picture.clip = Some(Shape::Rect {
        x: mid - 420.0,
        y: h * 0.14,
        w: 840.0,
        h: h * 0.44,
        radius: 36.0,
    });
    picture.effects = vec![Effect::DropShadow {
        dx: 0.0,
        dy: 18.0,
        blur: 24.0,
        color: [0, 0, 0, 140],
    }];

    let title_y = h * 0.14 + h * 0.44 + 120.0;
    let title = Node::new(
        "Headline",
        Content::Text(Text {
            align: Align::Center,
            runs: vec![
                text(
                    1,
                    "Summer collection",
                    mid - 420.0,
                    title_y,
                    840.0,
                    82.0,
                    white,
                ),
                text(
                    1,
                    "is here — ação já!",
                    mid - 420.0,
                    title_y + 96.0,
                    840.0,
                    82.0,
                    white,
                ),
            ],
        }),
    );

    let mut button = Node::new(
        "Button",
        Content::Shape {
            shape: Shape::Rect {
                x: mid - 180.0,
                y: title_y + 150.0,
                w: 360.0,
                h: 92.0,
                radius: 46.0,
            },
            fill: Some([255, 159, 67, 255].into()),
            even_odd: false,
            stroke: Some(Stroke::new([255, 255, 255, 180], 4.0)),
        },
    );
    button.opacity = 0.95;

    let mut label = text(
        0,
        "SHOP NOW",
        mid - 180.0,
        title_y + 208.0,
        360.0,
        34.0,
        [17, 17, 17, 255],
    );
    label.letter_spacing = 4.0;
    let label = Node::new(
        "Button label",
        Content::Text(Text {
            align: Align::Center,
            runs: vec![label],
        }),
    );

    let mut badge = Node::new(
        "Badge",
        Content::Group(vec![
            Node::new(
                "Ring",
                Content::Shape {
                    shape: Shape::Ellipse {
                        cx: 140.0,
                        cy: 140.0,
                        rx: 88.0,
                        ry: 88.0,
                    },
                    fill: Some([229, 83, 75, 255].into()),
                    even_odd: false,
                    stroke: Some(Stroke {
                        dash: vec![14.0, 8.0],
                        ..Stroke::new(white, 6.0)
                    }),
                },
            ),
            Node::new(
                "Discount",
                Content::Text(Text {
                    align: Align::Center,
                    runs: vec![text(1, "-30%", 60.0, 158.0, 160.0, 52.0, white)],
                }),
            ),
        ]),
    );
    badge.transform = Transform::rotate_about(-14.0, 140.0, 140.0);

    let mut handle = text(
        0,
        "@tandem.studio",
        60.0,
        h - 60.0,
        400.0,
        30.0,
        [255, 255, 255, 190],
    );
    handle.underline = true;
    let handle = Node::new(
        "Handle",
        Content::Text(Text {
            align: Align::Left,
            runs: vec![handle],
        }),
    );

    Scene {
        width: w,
        height: h,
        background: Some([24, 28, 66, 255]),
        fonts,
        nodes: vec![backdrop, glow, picture, title, button, label, badge, handle],
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, regular, bold, rest @ ..] = args.as_slice() else {
        eprintln!("usage: export_demo <out-folder> <regular font> <bold font> [cmyk.icc]");
        std::process::exit(2);
    };
    let face = |path: &str, weight| FontFace {
        family: std::env::var("DEMO_FAMILY").unwrap_or_else(|_| "Inter".into()),
        weight,
        italic: false,
        data: Arc::new(std::fs::read(path).expect("font file")),
        index: 0,
    };
    let fonts = vec![face(regular, 400), face(bold, 700)];

    let formats = [
        ("Feed", 1080, 1350),
        ("Story", 1080, 1920),
        ("Square", 1080, 1080),
    ];
    let artboards: Vec<Artboard> = formats
        .iter()
        .map(|&(name, w, h)| {
            Artboard::new(name, w, h)
                .with_renderer(move |size| Ok(photo(size.width, size.height, size.scale)))
                .with_scene(scene(w as f32, h as f32, fonts.clone()))
        })
        .collect();

    let mut outputs = vec![
        OutputSpec::image(ImageSettings::png(), &[1.0, 2.0]),
        OutputSpec::image(
            ImageSettings {
                max_bytes: Some(150_000),
                ..ImageSettings::jpeg(92)
            },
            &[1.0],
        ),
        OutputSpec::image(
            ImageSettings {
                color: ColorProfile::DisplayP3,
                ..ImageSettings::webp(85)
            },
            &[1.0],
        ),
        OutputSpec::new(Output::Pdf(PdfSettings {
            combine: true,
            ..PdfSettings::default()
        })),
        OutputSpec::new(Output::Svg(SvgSettings::default())),
    ];
    if let Some(icc) = rest.first() {
        outputs.push(OutputSpec::new(Output::Pdf(PdfSettings {
            color: ColorProfile::Custom {
                name: "CMYK".into(),
                icc: std::fs::read(icc).expect("ICC file"),
            },
            text: TextMode::Outlines,
            dpi: 300.0,
            combine: true,
            bleed_mm: 3.0,
            crop_marks: true,
        })));
    }
    let mut request = ExportRequest::new("Summer campaign", outputs);
    request.on_existing = OnExisting::Replace;
    request.name_pattern = "{type}/{name:slug}-{format:lower}{at_scale}".into();

    let started = std::time::Instant::now();
    // The CMYK PDF would take the sRGB one's name, so the planner numbers it.
    let report = export(
        &artboards,
        &request,
        &PathBuf::from(out),
        Control::default(),
    )
    .expect("export");
    println!(
        "{} of {} files in {:.1?}",
        report.written(),
        report.files.len(),
        started.elapsed()
    );
    for file in &report.files {
        match &file.outcome {
            Outcome::Written { bytes, quality } => println!(
                "  {:44} {:>9} bytes  {}x{} {}",
                file.file.path,
                bytes,
                file.file.width,
                file.file.height,
                quality.map(|q| format!("q{q}")).unwrap_or_default()
            ),
            other => println!("  {:44} {other:?}", file.file.path),
        }
    }
    println!("Notes:");
    for (note, files) in report.summary() {
        println!(
            "  [{:?}] {}{} ({} files)",
            note.severity,
            note.layer.map(|l| format!("{l}: ")).unwrap_or_default(),
            note.message,
            files.len()
        );
    }
}
