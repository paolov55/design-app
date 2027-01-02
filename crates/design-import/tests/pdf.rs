use design_import::*;

/// A PDF made of the given objects, numbered from 1. Object 1 is the catalog.
fn pdf(objects: &[String]) -> Vec<u8> {
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut table = String::new();
    for (i, body) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", file.len());
        file.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let start = file.len();
    let size = objects.len() + 1;
    file.extend_from_slice(
        format!(
            "xref\n0 {size}\n0000000000 65535 f \n{table}trailer\n\
             << /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"
        )
        .as_bytes(),
    );
    file
}

fn stream(content: &str) -> String {
    format!(
        "<< /Length {} >>\nstream\n{content}\nendstream",
        content.len() + 1
    )
}

/// One 400×500 page per content stream, all with the same resources.
fn document(contents: &[&str], resources: &str, catalog: &str, extra: &[&str]) -> Vec<u8> {
    let pages = contents.len();
    let kids: String = (0..pages).map(|i| format!("{} 0 R ", 3 + i * 2)).collect();
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"),
        format!("<< /Type /Pages /Kids [{kids}] /Count {pages} >>"),
    ];
    for (i, content) in contents.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] \
             /Resources << {resources} >> /Contents {} 0 R >>",
            4 + i * 2
        ));
        objects.push(stream(content));
    }
    objects.extend(extra.iter().map(|e| e.to_string()));
    pdf(&objects)
}

fn import(data: &[u8]) -> ImportedDocument {
    import_bytes(data, Some("test"), &ImportOptions::default()).unwrap()
}

const FONTS: &str = "/Font << \
    /R << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> \
    /B << /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >> >>";

fn text(layer: &Layer) -> &Text {
    match &layer.kind {
        LayerKind::Text(t) => t,
        other => panic!("not text: {other:?}"),
    }
}

#[test]
fn shapes_and_text_stay_editable() {
    // PDF measures upwards, so y = 400 is 100 from the top.
    let content = "1 0 0 rg 50 400 100 60 re f \
        BT /B 40 Tf 0 g 50 300 Td (Big sale) Tj ET \
        BT /R 20 Tf 50 240 Td (Every colour and) Tj 0 -26 Td (size) Tj ET";
    let doc = import(&document(&[content], FONTS, "", &[]));
    assert_eq!(doc.format, SourceFormat::Pdf);
    assert_eq!((doc.width, doc.height), (400.0, 500.0));
    assert_eq!(doc.layers.len(), 3);

    let LayerKind::Shape(shape) = &doc.layers[0].kind else {
        panic!("not a shape");
    };
    assert!(matches!(shape.geometry, Geometry::Rect { .. }));
    assert_eq!(
        doc.layers[0].bounds,
        Some(Rect::new(50.0, 40.0, 100.0, 60.0))
    );

    let title = text(&doc.layers[1]);
    assert_eq!(title.content, "Big sale");
    let style = &title.runs[0].style;
    assert_eq!((style.font_family.as_str(), style.weight), ("Arial", 700));
    assert_eq!(style.size, 40.0);
    assert_eq!(doc.layers[1].transform.f, 200.0);

    // Two lines set one under the other are one paragraph.
    let body = text(&doc.layers[2]);
    assert_eq!(body.content, "Every colour and\nsize");
    assert_eq!(body.align, TextAlign::Left);
    assert_eq!(body.line_height, Some(26.0));
}

#[test]
fn lines_that_share_a_right_edge_are_right_aligned() {
    // Helvetica digits are all 0.556 wide, so both lines end at x = 300.
    let content = "BT /R 20 Tf 1 0 0 1 255.52 300 Tm (1234) Tj \
        1 0 0 1 277.76 276 Tm (56) Tj ET";
    let doc = import(&document(&[content], FONTS, "", &[]));
    let paragraph = text(&doc.layers[0]);
    assert_eq!(paragraph.align, TextAlign::Right);
    assert!((doc.layers[0].transform.e - 300.0).abs() < 0.1);
}

#[test]
fn each_page_is_an_artboard() {
    let content = "0 0 1 rg 0 0 400 500 re f";
    let doc = import(&document(&[content, content], "", "", &[]));
    assert_eq!((doc.width, doc.height), (900.0, 500.0));
    let rects: Vec<_> = doc
        .layers
        .iter()
        .map(|l| match &l.kind {
            LayerKind::Group(g) => g.artboard.as_ref().expect("an artboard").rect,
            other => panic!("not a group: {other:?}"),
        })
        .collect();
    assert_eq!(
        rects,
        [
            Rect::new(0.0, 0.0, 400.0, 500.0),
            Rect::new(500.0, 0.0, 400.0, 500.0)
        ]
    );
}

#[test]
fn layers_that_are_switched_off_come_in_hidden() {
    let content = "/OC /L1 BDC 1 0 0 rg 0 0 50 50 re f EMC \
        0 1 0 rg 60 0 50 50 re f";
    let doc = import(&document(
        &[content],
        "/Properties << /L1 5 0 R >>",
        "/OCProperties << /OCGs [5 0 R] /D << /OFF [5 0 R] >> >>",
        &["<< /Type /OCG /Name (Draft stamp) >>"],
    ));
    let stamp = doc
        .layers
        .iter()
        .find(|l| l.name == "Draft stamp")
        .expect("the hidden layer");
    assert!(!stamp.visible);
    assert!(doc.layers.iter().any(|l| l.visible));
}

#[test]
fn files_that_cannot_be_read_say_why() {
    let options = ImportOptions::default();
    let eps = import_bytes(b"%!PS-Adobe-3.0 EPSF-3.0\n", None, &options);
    assert!(matches!(eps, Err(ImportError::Unsupported(m)) if m.contains("PostScript")));
    let broken = import_bytes(b"%PDF-1.7\nnot really", None, &options);
    assert!(matches!(broken, Err(ImportError::Malformed(_))));
}

/// Two red boxes drawn through a mask that is white over the left half;
/// `settings` are added to the mask's dictionary.
fn faded(settings: &str) -> ImportedDocument {
    let resources =
        format!("/ExtGState << /M << /SMask << /S /Luminosity /G 5 0 R {settings} >> >> >>");
    let drawn = "1 g 0 0 200 500 re f";
    let group = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 400 500] \
         /Group << /S /Transparency /CS /DeviceGray >> /Length {} >>\nstream\n{drawn}\nendstream",
        drawn.len() + 1
    );
    let content = "/M gs 1 0 0 rg 50 50 300 100 re f 50 300 300 100 re f";
    import(&document(&[content], &resources, "", &[&group]))
}

#[test]
fn soft_masks_are_kept_as_layers_to_paint() {
    let doc = faded("");
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    // Both boxes go through the one mask together.
    assert_eq!(doc.layers.len(), 1);
    let LayerKind::Group(group) = &doc.layers[0].kind else {
        panic!("not a group");
    };
    assert_eq!(group.children.len(), 2);
    let mask = doc.layers[0].soft_mask.as_ref().expect("a mask");
    assert!(!mask.alpha);
    assert_eq!(mask.layers.len(), 1);
    assert_eq!(mask.region, Rect::new(0.0, 0.0, 200.0, 500.0));
}

#[test]
fn a_soft_mask_that_cannot_be_drawn_is_reported() {
    // Light behind the mask would show what lies outside it.
    let doc = faded("/BC [1]");
    assert_eq!(doc.layers.len(), 2);
    assert!(doc.layers.iter().all(|l| l.soft_mask.is_none()));
    assert!(doc.warnings.iter().any(|w| w.code == "pdf.soft-mask"));
}

/// A 100×100 square filled with a tiling pattern that draws `cell`, one cell
/// being `step` across and down.
fn patterned(cell: &str, step: u32) -> ImportedDocument {
    let pattern = format!(
        "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 \
         /BBox [0 0 {step} {step}] /XStep {step} /YStep {step} /Resources << >> \
         /Length {} >>\nstream\n{cell}\nendstream",
        cell.len() + 1
    );
    let content = "/Pattern cs /P scn 0 0 100 100 re f";
    let resources = "/Pattern << /P 5 0 R >>";
    import(&document(&[content], resources, "", &[&pattern]))
}

#[test]
fn a_tiling_pattern_is_a_repeated_tile() {
    let doc = patterned("1 0 0 rg 0 0 10 10 re f", 20);
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    let LayerKind::Shape(shape) = &doc.layers[0].kind else {
        panic!("{:?}", doc.layers[0].kind)
    };
    let Some(Paint::Pattern {
        layers,
        width,
        height,
        ..
    }) = &shape.fill
    else {
        panic!("{:?}", shape.fill)
    };
    assert_eq!((layers.len(), *width, *height), (1, 20.0, 20.0));
}

#[test]
fn a_photo_painted_as_a_pattern_is_a_picture() {
    let photo = "q 200 0 0 200 0 0 cm BI /W 1 /H 1 /CS /RGB /BPC 8 /F /AHx ID ff0000> EI Q";
    let doc = patterned(photo, 200);
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    assert_eq!(doc.layers.len(), 1);
    assert!(matches!(doc.layers[0].kind, LayerKind::Image(_)));
    assert!(doc.layers[0].clip.is_some());
}

#[test]
fn a_picture_too_large_to_hold_is_refused() {
    let picture = |side: u32, more: &str| {
        format!(
            "<< /Type /XObject /Subtype /Image /Width {side} /Height {side} \
             /ColorSpace /DeviceGray /BitsPerComponent 8 {more} /Length 4 >>\n\
             stream\nabcd\nendstream"
        )
    };
    // A two-pixel picture whose transparency claims to be ten billion.
    let small = picture(2, "/SMask 6 0 R");
    let huge = picture(100_000, "");
    let data = document(
        &["q 50 0 0 50 0 0 cm /I Do Q"],
        "/XObject << /I 5 0 R >>",
        "",
        &[&small, &huge],
    );
    let opened = import_bytes(&data, Some("test"), &ImportOptions::default());
    assert!(
        matches!(opened, Err(ImportError::TooLarge(_))),
        "{opened:?}"
    );
}

#[test]
fn spaced_letters_are_not_read_as_separate_words() {
    // 8 points more after each letter, which alone is wider than a space.
    let content = "BT /R 20 Tf 8 Tc 50 300 Td (WIDE SET) Tj ET";
    let doc = import(&document(&[content], FONTS, "", &[]));
    let words = text(&doc.layers[0]);
    assert_eq!(words.content, "WIDE SET");
    assert!(words.runs[0].style.letter_spacing > 7.0);
}

#[test]
fn a_long_heavy_document_stops_before_it_gets_too_big() {
    // Each page becomes a format, and every format places every layer.
    let busy = "0 g 10 10 5 5 re f ".repeat(20_000);
    let few = import(&document(&["0 g 10 10 5 5 re f"; 3], "", "", &[]));
    assert_eq!(few.layers.len(), 3);
    assert!(few.warnings.is_empty(), "{:?}", few.warnings);

    let mut pages = vec![busy.as_str()];
    pages.resize(9, "");
    let doc = import(&document(&pages, "", "", &[]));
    // 20 000 layers in 7 formats fit the limit of places; in 8 they don't.
    assert_eq!(doc.layers.len(), 7);
    assert!(
        doc.warnings.iter().any(|w| w.code == "pdf.pages"),
        "{:?}",
        doc.warnings
    );
}

#[test]
fn form_fields_are_drawn_and_comments_are_not() {
    // The drawing of a field, which is stretched to the field's box.
    let look = |content: &str| {
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 100 20] \
             /Resources << {FONTS} >> /Length {} >>\nstream\n{content}\nendstream",
            content.len() + 1
        )
    };
    let field =
        |rect: &str, more: &str| format!("<< /Type /Annot /Subtype /Widget /Rect {rect} {more} >>");
    let page = "0 0 1 rg 0 0 400 500 re f";
    let data = pdf(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] /Contents 4 0 R \
         /Annots [5 0 R 7 0 R 8 0 R 9 0 R] >>"
            .into(),
        stream(page),
        field("[50 400 250 440]", "/FT /Tx /V (Ana) /AP << /N 6 0 R >>"),
        look("1 g 0 0 100 20 re f BT /B 12 Tf 0 g 4 6 Td (Ana) Tj 300 0 Td (cut off) Tj ET"),
        // Hidden.
        field("[50 300 250 340]", "/F 2 /AP << /N 6 0 R >>"),
        // A comment.
        "<< /Type /Annot /Subtype /Square /Rect [50 200 250 240] /AP << /N 6 0 R >> >>".into(),
        // Filled in, but left for the viewer to draw.
        field("[50 100 250 140]", "/FT /Tx /V (Bia)"),
    ]);
    let doc = import(&data);
    assert_eq!(doc.layers.len(), 3, "{:#?}", doc.layers);
    let box_ = doc.layers[1].bounds.unwrap();
    assert_eq!(
        (box_.x, box_.y, box_.width, box_.height),
        (50.0, 60.0, 200.0, 40.0)
    );
    // The part outside the field's box is not there to see.
    let words = text(&doc.layers[2]);
    assert_eq!(words.content, "Ana");
    assert_eq!(words.runs[0].style.weight, 700);
    let codes: Vec<&str> = doc.warnings.iter().map(|w| w.code.as_str()).collect();
    assert!(codes.contains(&"pdf.fields"), "{codes:?}");
    assert!(codes.contains(&"pdf.annotations"), "{codes:?}");
}
