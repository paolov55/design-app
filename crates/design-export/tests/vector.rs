mod common;

use std::sync::Arc;

use common::*;
use design_export::scene::*;
use design_export::*;

fn count(haystack: &[u8], needle: &str) -> usize {
    haystack
        .windows(needle.len())
        .filter(|w| *w == needle.as_bytes())
        .count()
}

fn pdf(scene: &Scene, settings: &PdfSettings) -> Pdf {
    let out = to_pdf(&[scene], "Test", settings).unwrap();
    assert!(out.bytes.starts_with(b"%PDF-"));
    out
}

#[test]
fn svg_keeps_names_shapes_and_text() {
    let out = to_svg(&scene(), &SvgSettings::default()).unwrap();
    for wanted in [
        r##"<rect x="10" y="10" width="180" height="80" rx="8" fill="#c8dcff"/>"##,
        r#"inkscape:label="Title &lt;&amp;&gt;""#,
        ">Hello &amp; goodbye</tspan></text>",
        r#"font-family="'Test Sans'""#,
    ] {
        assert!(
            out.text.contains(wanted),
            "missing {wanted} in\n{}",
            out.text
        );
    }
    assert!(
        out.notes
            .iter()
            .any(|n| n.kind == NoteKind::Font && n.message.contains("Test Sans"))
    );
    assert!(!out.text.contains("@font-face"));
}

#[test]
fn svg_can_embed_fonts_or_draw_outlines() {
    let embedded = to_svg(
        &scene(),
        &SvgSettings {
            embed_fonts: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(embedded.text.contains("@font-face"));
    assert!(embedded.notes.is_empty(), "{:?}", embedded.notes);

    let outlined = to_svg(
        &scene(),
        &SvgSettings {
            text: TextMode::Outlines,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!outlined.text.contains("<text"));
    assert!(
        outlined
            .text
            .contains(r#"<path aria-label="Hello &amp; goodbye" d="M"#)
    );
}

#[test]
fn centered_text_is_anchored_at_its_middle() {
    let mut s = scene();
    let mut centered = run("Hi", 50.0, 80.0);
    centered.width = Some(100.0);
    s.nodes = vec![Node::new(
        "T",
        Content::Text(Text {
            align: Align::Center,
            runs: vec![centered],
        }),
    )];
    let out = to_svg(&s, &SvgSettings::default()).unwrap();
    assert!(
        out.text.contains(r#"x="100" y="80" text-anchor="middle""#),
        "{}",
        out.text
    );
}

#[test]
fn svg_reports_effects_and_blend_modes() {
    let mut s = scene();
    s.nodes[0].blend = Blend::Multiply;
    s.nodes[0].effects = vec![Effect::DropShadow {
        dx: 2.0,
        dy: 3.0,
        blur: 4.0,
        color: [0, 0, 0, 128],
    }];
    let out = to_svg(&s, &SvgSettings::default()).unwrap();
    assert!(out.text.contains("mix-blend-mode:multiply") && out.text.contains("<feDropShadow"));
    assert!(
        out.notes
            .iter()
            .any(|n| n.kind == NoteKind::Effect && n.severity == Severity::Changed)
    );
    assert!(out.notes.iter().any(|n| n.kind == NoteKind::BlendMode));
}

#[test]
fn pdf_embeds_the_font_and_one_page_per_scene() {
    let s = scene();
    let out = to_pdf(&[&s, &s, &s], "Test", &PdfSettings::default()).unwrap();
    assert_eq!(count(&out.bytes, "/MediaBox"), 3);
    assert!(count(&out.bytes, "/FontFile") > 0);
}

#[test]
fn pdf_outlines_need_no_font() {
    let out = pdf(
        &scene(),
        &PdfSettings {
            text: TextMode::Outlines,
            ..Default::default()
        },
    );
    assert_eq!(count(&out.bytes, "/FontFile"), 0);
}

#[test]
fn pdf_page_size_follows_dpi() {
    let out = pdf(
        &scene(),
        &PdfSettings {
            dpi: 144.0,
            ..Default::default()
        },
    );
    assert_eq!(count(&out.bytes, "/MediaBox[0 0 100 50]"), 1);
}

#[test]
fn a_font_that_forbids_embedding_becomes_shapes() {
    let mut data = font_bytes();
    // Find the OS/2 table in the font directory and set fsType to "restricted".
    let tables = u16::from_be_bytes([data[4], data[5]]) as usize;
    let os2 = (0..tables)
        .map(|i| 12 + i * 16)
        .find(|at| &data[*at..*at + 4] == b"OS/2")
        .unwrap();
    let offset = u32::from_be_bytes(data[os2 + 8..os2 + 12].try_into().unwrap()) as usize;
    data[offset + 8..offset + 10].copy_from_slice(&2u16.to_be_bytes());

    let mut s = scene();
    s.fonts = vec![face(data)];
    let out = pdf(&s, &PdfSettings::default());
    assert_eq!(count(&out.bytes, "/FontFile"), 0);
    assert!(
        out.notes
            .iter()
            .any(|n| n.kind == NoteKind::Font && n.message.contains("forbids"))
    );
    let svg = to_svg(
        &s,
        &SvgSettings {
            embed_fonts: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!svg.text.contains("@font-face") && !svg.text.contains("<text"));
}

#[test]
fn characters_the_font_lacks_are_reported() {
    let mut s = scene();
    s.nodes = vec![Node::new(
        "T",
        Content::Text(Text {
            align: Align::Left,
            runs: vec![run("ok \u{10FFFD}", 0.0, 30.0)],
        }),
    )];
    let out = pdf(&s, &PdfSettings::default());
    assert!(
        out.notes
            .iter()
            .any(|n| n.kind == NoteKind::Glyphs && n.severity == Severity::Lost)
    );
}

#[test]
fn pdf_effects_are_reported_or_taken_from_the_fallback() {
    let mut s = scene();
    s.nodes[0].effects = vec![Effect::Blur { radius: 4.0 }];
    let dropped = pdf(&s, &PdfSettings::default());
    assert!(
        dropped
            .notes
            .iter()
            .any(|n| n.severity == Severity::Lost && n.message.contains("blur"))
    );
    assert_eq!(count(&dropped.bytes, "/Subtype/Image"), 0);

    s.nodes[0].fallback = Some(Fallback {
        mode: FallbackMode::Replace,
        image: Arc::new(solid(10, 10, [1, 2, 3, 200])),
        x: 0.0,
        y: 0.0,
        w: 200.0,
        h: 100.0,
    });
    let kept = pdf(&s, &PdfSettings::default());
    assert!(!kept.notes.iter().any(|n| n.severity == Severity::Lost));
    assert!(count(&kept.bytes, "/Subtype/Image") > 0);
}

#[test]
fn gradients_blends_clips_dashes_and_images_render_in_both() {
    let png = encode_image(&solid(6, 6, [255, 0, 0, 120]), &ImageSettings::png())
        .unwrap()
        .bytes;
    let jpg = encode_image(&solid(6, 6, [0, 255, 0, 255]), &ImageSettings::jpeg(80))
        .unwrap()
        .bytes;
    let stops = vec![
        Stop {
            offset: 0.0,
            color: [255, 0, 0, 255],
        },
        Stop {
            offset: 1.0,
            color: [0, 0, 255, 0],
        },
    ];
    let linear = Node::shape(
        "Wedge",
        Shape::Path(vec![
            PathCmd::MoveTo(0.0, 0.0),
            PathCmd::QuadTo(50.0, 90.0, 100.0, 0.0),
            PathCmd::Close,
        ]),
        Paint::Linear {
            from: (0.0, 0.0),
            to: (100.0, 0.0),
            stops: stops.clone(),
        },
    );
    let radial = Node::new(
        "Oval",
        Content::Shape {
            shape: Shape::Ellipse {
                cx: 50.0,
                cy: 50.0,
                rx: 40.0,
                ry: 30.0,
            },
            fill: Some(Paint::Radial {
                center: (50.0, 50.0),
                radius: 40.0,
                stops,
            }),
            even_odd: true,
            stroke: Some(Stroke {
                dash: vec![4.0, 2.0],
                ..Stroke::new([0, 0, 0, 255], 2.0)
            }),
        },
    );
    let image = |data| {
        Node::new(
            "I",
            Content::Image(ImageBox {
                data,
                x: 5.0,
                y: 5.0,
                w: 40.0,
                h: 40.0,
            }),
        )
    };
    let mut group = Node::new(
        "Group",
        Content::Group(vec![
            linear,
            radial,
            image(ImageData::Png(Arc::new(png))),
            image(ImageData::Jpeg(Arc::new(jpg))),
            image(ImageData::Pixels(Arc::new(solid(3, 3, [0, 0, 0, 255])))),
        ]),
    );
    group.blend = Blend::Overlay;
    group.opacity = 0.5;
    group.transform = Transform::rotate_about(30.0, 50.0, 50.0);
    group.clip = Some(Shape::Rect {
        x: 0.0,
        y: 0.0,
        w: 90.0,
        h: 90.0,
        radius: 0.0,
    });
    let mut s = scene();
    s.nodes.push(group);

    let out = pdf(&s, &PdfSettings::default());
    assert!(
        out.notes.iter().all(|n| n.severity == Severity::Info),
        "{:?}",
        out.notes
    );
    let svg = to_svg(&s, &SvgSettings::default()).unwrap();
    for wanted in [
        "linearGradient",
        "radialGradient",
        "<clipPath",
        "stroke-dasharray=\"4 2\"",
        "data:image/jpeg;base64,",
        "fill-rule=\"evenodd\"",
    ] {
        assert!(svg.text.contains(wanted), "missing {wanted}");
    }

    // The same scene for print, if a CMYK profile is at hand.
    if let Ok(icc) = std::fs::read("/usr/share/color/icc/ghostscript/default_cmyk.icc") {
        let color = ColorProfile::Custom {
            name: "CMYK".into(),
            icc: icc.clone(),
        };
        let out = pdf(
            &s,
            &PdfSettings {
                color: color.clone(),
                ..Default::default()
            },
        );
        assert!(out.notes.iter().any(|n| n.kind == NoteKind::Color));
        let settings = ImageSettings {
            color: color.clone(),
            ..ImageSettings::jpeg(90)
        };
        let jpg = encode_image(&solid(8, 8, [0, 0, 0, 255]), &settings).unwrap();
        let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(&jpg.bytes));
        decoder.decode_headers().unwrap();
        assert_eq!(decoder.info().unwrap().components, 4);
        assert!(
            encode_image(
                &solid(2, 2, [0; 4]),
                &ImageSettings {
                    color,
                    ..ImageSettings::png()
                }
            )
            .is_err()
        );
    }
}

#[test]
fn broken_scenes_are_errors_not_panics() {
    let mut s = scene();
    s.fonts.clear();
    assert!(to_svg(&s, &SvgSettings::default()).is_err());
    let mut s = scene();
    s.width = f32::NAN;
    assert!(to_pdf(&[&s], "x", &PdfSettings::default()).is_err());

    let mut s = scene();
    s.fonts = vec![face(vec![0; 40])];
    let out = pdf(&s, &PdfSettings::default());
    assert!(
        out.notes
            .iter()
            .any(|n| n.kind == NoteKind::Font && n.severity == Severity::Lost)
    );
    assert!(to_svg(&s, &SvgSettings::default()).is_ok());
}

#[test]
fn bleed_and_crop_marks_make_the_page_larger() {
    let scene = common::scene();
    let settings = PdfSettings {
        bleed_mm: 3.0,
        crop_marks: true,
        ..PdfSettings::default()
    };
    let pdf = to_pdf(&[&scene], "Print", &settings).unwrap();
    let text = String::from_utf8_lossy(&pdf.bytes);
    assert!(text.contains("/TrimBox[") && text.contains("/BleedBox["));
    // 3 mm from the cut and 5 mm of mark on every side, in points.
    let width = scene.width + 2.0 * 8.0 * 72.0 / 25.4;
    let box_start = text.find("/MediaBox[").unwrap() + "/MediaBox[".len();
    let written: Vec<f32> = text[box_start..]
        .split(']')
        .next()
        .unwrap()
        .split_whitespace()
        .map(|v| v.parse().unwrap())
        .collect();
    assert!((written[2] - width).abs() < 0.1, "{written:?} {width}");
}

#[test]
fn a_picture_used_many_times_is_written_into_svg_once() {
    let logo = || ImageData::Pixels(Arc::new(solid(3, 3, [200, 0, 0, 255])));
    let other = ImageData::Pixels(Arc::new(solid(3, 3, [0, 0, 200, 255])));
    let at = |data, x, w| {
        Node::new(
            "Logo",
            Content::Image(ImageBox {
                data,
                x,
                y: 5.0,
                w,
                h: w,
            }),
        )
    };
    let mut s = scene();
    s.nodes = vec![
        at(logo(), 0.0, 40.0),
        Node::new("Group", Content::Group(vec![at(logo(), 50.0, 10.0)])),
        at(other, 80.0, 10.0),
    ];
    let out = to_svg(&s, &SvgSettings::default()).unwrap().text;

    // The repeated logo once, and the picture used once where it stands.
    assert_eq!(out.matches("base64,").count(), 2, "{out}");
    assert_eq!(out.matches("<use ").count(), 2, "{out}");
    let (defs, body) = out.split_once("</defs>").unwrap();
    assert!(defs.contains(r#"width="40" height="40""#), "{defs}");
    assert!(body.contains("matrix(1 0 0 1 0 5)"), "{body}");
    assert!(body.contains("matrix(0.25 0 0 0.25 50 5)"), "{body}");
    assert!(body.contains(r#"<image x="80""#), "{body}");
}
