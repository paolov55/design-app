//! A small presentation written by hand, with the parts that pass things down
//! to a slide.

use std::io::{Cursor, Write};

use design_import::{
    Color, ImportOptions, Layer, LayerKind, Paint, SourceFormat, TextFrame, detect_format,
    import_bytes,
};
use zip::write::SimpleFileOptions;

const NS: &str = r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
    xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
    xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

fn rels(entries: &[(&str, &str, &str)]) -> String {
    let body: String = entries
        .iter()
        .map(|(id, kind, target)| {
            format!(
                r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"/>"#
            )
        })
        .collect();
    format!("<Relationships>{body}</Relationships>")
}

/// A box of 100 px placed at (x, y).
fn at(x: u32, y: u32, width: u32, height: u32) -> String {
    let emu = |v: u32| v * 9525;
    format!(
        r#"<a:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm>"#,
        emu(x),
        emu(y),
        emu(width),
        emu(height)
    )
}

fn sheet(tag: &str, inside: &str, after: &str) -> String {
    format!("<p:{tag} {NS}><p:cSld><p:spTree>{inside}</p:spTree></p:cSld>{after}</p:{tag}>")
}

fn picture() -> Vec<u8> {
    // Red on the left half, blue on the right.
    let image = image::RgbaImage::from_fn(40, 20, |x, _| {
        image::Rgba(if x < 20 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 255, 255]
        })
    });
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn deck() -> Vec<u8> {
    let title = |words: &str| {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>{words}</a:t></a:r></a:p></p:txBody></p:sp>"#
        )
    };
    let bullets = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="3" name="TextBox 2"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{}</p:spPr><p:txBody><a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0" anchor="b"/><a:p><a:pPr><a:buChar char="•"/></a:pPr><a:r><a:rPr sz="1500" b="1"/><a:t>Bread</a:t></a:r></a:p><a:p><a:pPr><a:buChar char="•"/></a:pPr><a:r><a:rPr sz="1500" b="1"/><a:t>Cake</a:t></a:r></a:p><a:p><a:pPr lvl="1"><a:buChar char="-"/></a:pPr><a:r><a:rPr sz="1500" b="1"/><a:t>Rye</a:t></a:r></a:p></p:txBody></p:sp>"#,
        at(100, 300, 400, 200)
    );
    let shape = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="4" name="Oval 3"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{}<a:prstGeom prst="ellipse"/><a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:ln w="19050"><a:solidFill><a:srgbClr val="000000"/></a:solidFill><a:custDash><a:ds d="300000" sp="100000"/></a:custDash></a:ln></p:spPr></p:sp>"#,
        at(600, 100, 200, 100)
    );
    let photo = format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="5" name="Picture 4"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId2"/><a:srcRect l="50000"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{}</p:spPr></p:pic>"#,
        at(600, 300, 100, 100)
    );
    let layout_title = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr>{}</p:spPr><p:txBody><a:bodyPr/><a:p><a:r><a:t>Click to add a title</a:t></a:r></a:p></p:txBody></p:sp>"#,
        at(50, 40, 900, 120)
    );
    let parts: Vec<(&str, Vec<u8>)> = vec![
        (
            "ppt/presentation.xml",
            format!(
                r#"<p:presentation {NS}><p:sldIdLst><p:sldId id="256" r:id="rId2"/><p:sldId id="257" r:id="rId3"/></p:sldIdLst><p:sldSz cx="9525000" cy="9525000"/></p:presentation>"#
            )
            .into(),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            rels(&[
                ("rId2", "slide", "slides/slide1.xml"),
                ("rId3", "slide", "slides/slide2.xml"),
            ])
            .into(),
        ),
        (
            "ppt/slides/slide1.xml",
            sheet("sld", &(title("Menu") + &bullets + &shape + &photo), "").into(),
        ),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            rels(&[
                ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
                ("rId2", "image", "../media/image1.png"),
            ])
            .into(),
        ),
        ("ppt/slides/slide2.xml", sheet("sld", &title("Hours"), "").into()),
        (
            "ppt/slides/_rels/slide2.xml.rels",
            rels(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")]).into(),
        ),
        (
            "ppt/slideLayouts/slideLayout1.xml",
            sheet("sldLayout", &layout_title, "").into(),
        ),
        (
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            rels(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]).into(),
        ),
        (
            "ppt/slideMasters/slideMaster1.xml",
            sheet(
                "sldMaster",
                "",
                r#"<p:clrMap bg1="lt1" tx1="dk1"/><p:txStyles><p:titleStyle><a:lvl1pPr algn="ctr"><a:defRPr sz="4800"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mj-lt"/></a:defRPr></a:lvl1pPr></p:titleStyle></p:txStyles>"#,
            )
            .into(),
        ),
        (
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            rels(&[("rId1", "theme", "../theme/theme1.xml")]).into(),
        ),
        (
            "ppt/theme/theme1.xml",
            format!(
                r#"<a:theme {NS}><a:themeElements><a:clrScheme name="x"><a:dk1><a:srgbClr val="102030"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:accent1><a:srgbClr val="20A060"/></a:accent1></a:clrScheme><a:fontScheme name="x"><a:majorFont><a:latin typeface="Inter"/></a:majorFont><a:minorFont><a:latin typeface="Lora"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#
            )
            .into(),
        ),
        ("ppt/media/image1.png", picture()),
    ];
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn children(board: &Layer) -> &[Layer] {
    let LayerKind::Group(group) = &board.kind else {
        panic!("not a slide");
    };
    &group.children
}

#[test]
fn slides_become_artboards_with_what_they_inherit() {
    let data = deck();
    assert_eq!(detect_format(&data), Some(SourceFormat::Pptx));
    let doc = import_bytes(&data, None, &ImportOptions::default()).unwrap();
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    assert_eq!((doc.width, doc.height), (2100.0, 1000.0));
    let [first, second] = &doc.layers[..] else {
        panic!("two slides");
    };
    let LayerKind::Group(group) = &second.kind else {
        panic!("not a slide");
    };
    let board = group.artboard.as_ref().unwrap();
    assert_eq!(
        (board.rect.x, board.background),
        (1100.0, Some(Color::WHITE))
    );
    assert_eq!(children(second).len(), 1);

    let [title, bullets, oval, photo] = children(first) else {
        panic!("{:?}", children(first));
    };
    // Place from the layout, look from the master, color and font from the theme.
    let LayerKind::Text(text) = &title.kind else {
        panic!("not text");
    };
    assert_eq!(text.content, "Menu");
    let style = &text.runs[0].style;
    assert_eq!(style.size, 64.0);
    assert_eq!(style.color, Some(Color::rgb(0x10, 0x20, 0x30)));
    assert_eq!(style.font_family, "Inter");
    assert!(
        (title.transform.f - 44.8).abs() < 0.1,
        "{:?}",
        title.transform
    );

    let LayerKind::Text(text) = &bullets.kind else {
        panic!("not text");
    };
    assert_eq!(text.content, "• Bread\n• Cake\n    – Rye");
    assert_eq!(text.runs.len(), 1);
    assert_eq!(
        (text.runs[0].style.size, text.runs[0].style.weight),
        (20.0, 700)
    );
    assert!(matches!(text.frame, TextFrame::Area { height, .. } if height == 200.0));
    assert_eq!(text.anchor, design_import::TextAnchor::Bottom);

    let LayerKind::Shape(shape) = &oval.kind else {
        panic!("not a shape");
    };
    assert_eq!(shape.fill, Some(Paint::Solid(Color::rgb(0x20, 0xA0, 0x60))));
    // Dashes are shares of the line's width, here 2 px.
    assert_eq!(shape.stroke.as_ref().unwrap().dash, [6.0, 2.0]);

    // The right half of the picture fills its box.
    let LayerKind::Image(image) = &photo.kind else {
        panic!("not a picture");
    };
    assert_eq!((image.width, image.height), (20, 20));
    assert_eq!(&image.rgba[..4], &[0, 0, 255, 255]);
    let bounds = photo.bounds.unwrap();
    assert_eq!(
        (bounds.x, bounds.y, bounds.width, bounds.height),
        (600.0, 300.0, 100.0, 100.0)
    );
}

#[test]
fn damaged_presentations_are_refused() {
    let data = deck();
    let options = ImportOptions::default();
    // Cut anywhere, it is an error and nothing worse.
    for length in (0..data.len()).step_by(97) {
        assert!(import_bytes(&data[..length], None, &options).is_err());
    }
    // Any byte changed, it opens or says why not.
    for i in (0..data.len()).step_by(13) {
        let mut broken = data.clone();
        broken[i] ^= 0x55;
        let _ = import_bytes(&broken, None, &options);
    }
    let small = ImportOptions {
        max_file_bytes: data.len() as u64,
        ..ImportOptions::default()
    };
    assert!(
        import_bytes(&data, None, &small).is_err(),
        "unpacks to more"
    );
}

/// A one-slide presentation holding one text box with these runs.
fn text_box(runs: &str) -> Vec<u8> {
    let shape = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="TextBox 1"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{}</p:spPr><p:txBody><a:bodyPr/><a:p>{runs}</a:p></p:txBody></p:sp>"#,
        at(100, 100, 600, 100)
    );
    let parts: [(&str, String); 3] = [
        (
            "ppt/presentation.xml",
            format!(
                r#"<p:presentation {NS}><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="9525000" cy="9525000"/></p:presentation>"#
            ),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            rels(&[("rId2", "slide", "slides/slide1.xml")]),
        ),
        ("ppt/slides/slide1.xml", sheet("sld", &shape, "")),
    ];
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_gradient_over_all_the_words_is_kept_and_any_other_is_reported() {
    let run =
        |words: &str, fill: &str| format!(r#"<a:r><a:rPr>{fill}</a:rPr><a:t>{words}</a:t></a:r>"#);
    let gradient = r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs></a:gsLst><a:lin ang="0"/></a:gradFill>"#;
    let solid = r#"<a:solidFill><a:srgbClr val="000000"/></a:solidFill>"#;
    let open = |runs: String| {
        let doc = import_bytes(&text_box(&runs), None, &ImportOptions::default()).unwrap();
        let LayerKind::Text(text) = &children(&doc.layers[0])[0].kind else {
            panic!("not text");
        };
        (text.gradient.clone(), doc.warnings)
    };

    let (kept, warnings) = open(run("Big ", gradient) + &run("sale", gradient));
    assert!(matches!(kept.unwrap().paint, Paint::LinearGradient { .. }));
    assert!(warnings.is_empty(), "{warnings:?}");

    let (kept, warnings) = open(run("Big ", gradient) + &run("sale", solid));
    assert!(kept.is_none());
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

fn package(parts: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let start = [
        (
            "ppt/presentation.xml",
            format!(
                r#"<p:presentation {NS}><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="9525000" cy="9525000"/></p:presentation>"#
            )
            .into_bytes(),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            rels(&[("rId2", "slide", "slides/slide1.xml")]).into_bytes(),
        ),
    ];
    for (name, data) in start.into_iter().chain(parts) {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn shape(properties: &str, holder: &str, attributes: &str) -> String {
    format!(
        r#"<p:sp {attributes}><p:nvSpPr><p:cNvPr id="2" name="Shape"/><p:cNvSpPr/><p:nvPr>{holder}</p:nvPr></p:nvSpPr><p:spPr>{properties}</p:spPr></p:sp>"#
    )
}

#[test]
fn a_diagram_opens_from_its_drawing() {
    let frame = format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="3" name="Diagram"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>{}<a:graphic><a:graphicData><dgm:relIds xmlns:dgm="urn:dgm" r:dm="rId1"/></a:graphicData></a:graphic></p:graphicFrame>"#,
        at(100, 200, 600, 400).replace("a:xfrm", "p:xfrm")
    );
    let data = format!(
        r#"<dgm:dataModel xmlns:dgm="urn:dgm" {NS}><dgm:bg><a:solidFill><a:srgbClr val="339933"/></a:solidFill></dgm:bg><dgm:extLst><dsp:dataModelExt xmlns:dsp="urn:dsp" relId="rId2"/></dgm:extLst></dgm:dataModel>"#
    );
    let drawing = format!(
        r#"<dsp:drawing xmlns:dsp="urn:dsp" {NS}><dsp:spTree><dsp:sp><dsp:nvSpPr><dsp:cNvPr id="0" name="Step"/><dsp:cNvSpPr/></dsp:nvSpPr><dsp:spPr>{}<a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="0000FF"/></a:solidFill></dsp:spPr><dsp:txBody><a:bodyPr/><a:p><a:r><a:t>First</a:t></a:r></a:p></dsp:txBody>{}</dsp:sp></dsp:spTree></dsp:drawing>"#,
        at(10, 20, 100, 50),
        at(15, 25, 90, 40).replace("a:xfrm", "dsp:txXfrm")
    );
    let file = package(vec![
        ("ppt/slides/slide1.xml", sheet("sld", &frame, "").into()),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            rels(&[
                ("rId1", "diagramData", "../diagrams/data1.xml"),
                ("rId2", "diagramDrawing", "../diagrams/drawing1.xml"),
            ])
            .into(),
        ),
        ("ppt/diagrams/data1.xml", data.into()),
        ("ppt/diagrams/drawing1.xml", drawing.into()),
    ]);
    let doc = import_bytes(&file, None, &ImportOptions::default()).unwrap();
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    let [diagram] = children(&doc.layers[0]) else {
        panic!("one diagram");
    };
    // The color behind it, then the step and its words, from the frame's corner.
    let [behind, step] = children(diagram) else {
        panic!("{:?}", children(diagram));
    };
    let [step, words] = children(step) else {
        panic!("{:?}", children(step));
    };
    let LayerKind::Shape(shape) = &behind.kind else {
        panic!("not a shape");
    };
    assert_eq!(shape.fill, Some(Paint::Solid(Color::rgb(0x33, 0x99, 0x33))));
    let bounds = step.bounds.unwrap();
    assert!((bounds.x - 110.0).abs() < 0.1 && (bounds.y - 220.0).abs() < 0.1);
    assert!(matches!(&words.kind, LayerKind::Text(t) if t.content == "First"));
}

#[test]
fn shapes_take_the_slide_background_and_empty_places_are_hidden() {
    let background = r#"<p:bg><p:bgPr><a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="000000"/></a:gs><a:gs pos="100000"><a:srgbClr val="FFFFFF"/></a:gs></a:gsLst><a:lin ang="0"/></a:gradFill></p:bgPr></p:bg>"#;
    let through = shape(&at(500, 0, 100, 100), "", r#"useBgFill="1""#);
    let pattern = shape(
        &format!(
            r#"{}<a:pattFill prst="pct50"><a:fgClr><a:srgbClr val="000000"/></a:fgClr><a:bgClr><a:srgbClr val="FFFFFF"/></a:bgClr></a:pattFill>"#,
            at(0, 200, 100, 100)
        ),
        "",
        "",
    );
    let empty = shape(
        &format!(
            r#"{}<a:solidFill><a:srgbClr val="FF0000"/></a:solidFill>"#,
            at(0, 400, 100, 100)
        ),
        r#"<p:ph type="pic" idx="3"/>"#,
        "",
    );
    let inside = through + &pattern + &empty;
    let slide = sheet("sld", &inside, "").replace("<p:spTree>", &format!("{background}<p:spTree>"));
    let file = package(vec![("ppt/slides/slide1.xml", slide.into())]);
    let doc = import_bytes(&file, None, &ImportOptions::default()).unwrap();
    let [_, through, pattern, empty] = children(&doc.layers[0]) else {
        panic!("{:?}", children(&doc.layers[0]));
    };
    let LayerKind::Shape(shape) = &through.kind else {
        panic!("not a shape");
    };
    // The slide's gradient, still starting at the slide's left edge.
    let Some(Paint::LinearGradient { transform, .. }) = &shape.fill else {
        panic!("{:?}", shape.fill);
    };
    assert!((transform.e + 500.0).abs() < 0.1, "{transform:?}");
    let LayerKind::Shape(shape) = &pattern.kind else {
        panic!("not a shape");
    };
    assert_eq!(shape.fill, Some(Paint::Solid(Color::rgb(127, 127, 127))));
    assert!(!empty.visible);
    assert!(through.visible && pattern.visible);
}

#[test]
fn a_themes_picture_background_is_drawn_in_its_two_colors() {
    let reference = r#"<p:bg><p:bgRef idx="1001"><a:schemeClr val="accent1"/></p:bgRef></p:bg>"#;
    let theme = format!(
        r#"<a:theme {NS}><a:themeElements><a:clrScheme name="x"><a:accent1><a:srgbClr val="20A060"/></a:accent1></a:clrScheme><a:fmtScheme name="x"><a:bgFillStyleLst><a:blipFill><a:blip r:embed="rId1"><a:duotone><a:schemeClr val="phClr"/><a:prstClr val="white"/></a:duotone></a:blip><a:stretch/></a:blipFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
    );
    let slide = sheet("sld", "", "").replace("<p:spTree>", &format!("{reference}<p:spTree>"));
    let file = package(vec![
        ("ppt/slides/slide1.xml", slide.into()),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            rels(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")]).into(),
        ),
        (
            "ppt/slideLayouts/slideLayout1.xml",
            sheet("sldLayout", "", "").into(),
        ),
        (
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            rels(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]).into(),
        ),
        (
            "ppt/slideMasters/slideMaster1.xml",
            sheet("sldMaster", "", "").into(),
        ),
        (
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            rels(&[("rId1", "theme", "../theme/theme1.xml")]).into(),
        ),
        ("ppt/theme/theme1.xml", theme.into()),
        (
            "ppt/theme/_rels/theme1.xml.rels",
            rels(&[("rId1", "image", "../media/image1.png")]).into(),
        ),
        ("ppt/media/image1.png", picture()),
    ]);
    let doc = import_bytes(&file, None, &ImportOptions::default()).unwrap();
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    let [background] = children(&doc.layers[0]) else {
        panic!("{:?}", children(&doc.layers[0]));
    };
    let LayerKind::Image(image) = &background.kind else {
        panic!("not a picture");
    };
    // Red is darker than white and lighter than the accent it is drawn from.
    let [r, g, b, _] = image.rgba[..4].try_into().unwrap();
    assert!(r > 0x20 && g > 0xA0 && b > 0x60 && r < 255, "{r} {g} {b}");
}

#[test]
fn the_usual_line_spacing_is_kept_and_wide_gaps_become_empty_lines() {
    let line = |points: u32, size: u32, words: &str| {
        format!(
            r#"<a:p><a:pPr><a:lnSpc><a:spcPts val="{points}"/></a:lnSpc></a:pPr><a:r><a:rPr sz="{size}"/><a:t>{words}</a:t></a:r></a:p>"#
        )
    };
    // The first gap is that of the larger heading; the last skips a line.
    let runs = [
        line(6000, 4000, "Big"),
        line(6000, 2000, "one"),
        line(3000, 2000, "two"),
        line(6000, 2000, "three"),
    ]
    .concat();
    let shape = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Box"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{}</p:spPr><p:txBody><a:bodyPr/>{runs}</p:txBody></p:sp>"#,
        at(100, 100, 600, 400)
    );
    let file = package(vec![(
        "ppt/slides/slide1.xml",
        sheet("sld", &shape, "").into(),
    )]);
    let doc = import_bytes(&file, None, &ImportOptions::default()).unwrap();
    let [layer] = children(&doc.layers[0]) else {
        panic!("one box of text");
    };
    let LayerKind::Text(text) = &layer.kind else {
        panic!("not text: {layer:?}");
    };
    assert_eq!(text.content, "Big\none\ntwo\n\nthree");
    // 30 points, in pixels of a slide.
    assert_eq!(text.line_height, Some(40.0));
}

/// A slide holding one chart, with `plot` as the chart's plot area.
fn chart_deck(plot: &str) -> Vec<u8> {
    let frame = format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="3" name="Sales"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>{}<a:graphic><a:graphicData><c:chart xmlns:c="urn:c" r:id="rId1"/></a:graphicData></a:graphic></p:graphicFrame>"#,
        at(100, 100, 600, 400).replace("a:xfrm", "p:xfrm")
    );
    let chart = format!(
        r#"<c:chartSpace xmlns:c="urn:c" {NS}><c:chart><c:plotArea>{plot}</c:plotArea></c:chart></c:chartSpace>"#
    );
    package(vec![
        ("ppt/slides/slide1.xml", sheet("sld", &frame, "").into()),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            rels(&[("rId1", "chart", "../charts/chart1.xml")]).into(),
        ),
        ("ppt/charts/chart1.xml", chart.into()),
    ])
}

const SERIES: &str = r#"<c:ser><c:spPr><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></c:spPr><c:cat><c:strLit><c:pt idx="0"><c:v>North</c:v></c:pt><c:pt idx="1"><c:v>South</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:pt idx="0"><c:v>2</c:v></c:pt><c:pt idx="1"><c:v>4</c:v></c:pt></c:numLit></c:val></c:ser>"#;

fn all<'a>(layer: &'a Layer, into: &mut Vec<&'a Layer>) {
    into.push(layer);
    if let LayerKind::Group(group) = &layer.kind {
        for child in &group.children {
            all(child, into);
        }
    }
}

#[test]
fn a_chart_is_drawn_as_shapes_and_words() {
    let plot = format!(
        r#"<c:barChart><c:barDir val="col"/>{SERIES}<c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/></c:catAx><c:valAx><c:axId val="2"/></c:valAx>"#
    );
    let doc = import_bytes(&chart_deck(&plot), None, &ImportOptions::default()).unwrap();
    let said: Vec<&str> = doc.warnings.iter().map(|w| w.message.as_str()).collect();
    assert_eq!(
        said,
        ["Charts were drawn as shapes and text. Their numbers cannot be edited."]
    );
    let mut layers = Vec::new();
    all(&doc.layers[0], &mut layers);
    let words: Vec<&str> = layers
        .iter()
        .filter_map(|l| match &l.kind {
            LayerKind::Text(t) => Some(t.content.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        words.contains(&"North") && words.contains(&"South"),
        "{words:?}"
    );
    // The second column is twice as tall as the first, inside the frame.
    let accent = Some(Paint::Solid(Color::rgb(0x44, 0x72, 0xC4)));
    let bars: Vec<_> = layers
        .iter()
        .filter(|l| matches!(&l.kind, LayerKind::Shape(s) if s.fill == accent))
        .map(|l| l.bounds.unwrap())
        .collect();
    let [north, south] = bars[..] else {
        panic!("two columns: {bars:?}");
    };
    assert!((south.height - north.height * 2.0).abs() < 1.0, "{bars:?}");
    assert!(
        north.x >= 100.0 && south.x + south.width <= 700.0,
        "{bars:?}"
    );
}

#[test]
fn a_chart_of_a_kind_not_drawn_is_said_to_be_left_out() {
    let plot = format!(r#"<c:stockChart>{SERIES}</c:stockChart>"#);
    let doc = import_bytes(&chart_deck(&plot), None, &ImportOptions::default()).unwrap();
    let said: Vec<&str> = doc.warnings.iter().map(|w| w.message.as_str()).collect();
    assert_eq!(
        said,
        ["Charts, diagrams and embedded files were not opened."]
    );
}
