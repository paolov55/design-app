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
