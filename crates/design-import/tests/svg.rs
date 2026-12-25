use design_import::*;

fn fixture(name: &str) -> ImportedDocument {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    import_path(path, &ImportOptions::default()).unwrap()
}

fn svg(body: &str) -> ImportedDocument {
    let text =
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">{body}</svg>"#);
    import_bytes(text.as_bytes(), None, &ImportOptions::default()).unwrap()
}

fn find<'a>(doc: &'a ImportedDocument, name: &str) -> &'a Layer {
    fn go<'a>(layers: &'a [Layer], name: &str) -> Option<&'a Layer> {
        layers.iter().find_map(|l| {
            if l.name == name {
                return Some(l);
            }
            match &l.kind {
                LayerKind::Group(g) => go(&g.children, name),
                _ => None,
            }
        })
    }
    go(&doc.layers, name).unwrap_or_else(|| panic!("no layer called {name}"))
}

fn text(layer: &Layer) -> &Text {
    match &layer.kind {
        LayerKind::Text(t) => t,
        other => panic!("not text: {other:?}"),
    }
}

fn codes(doc: &ImportedDocument) -> Vec<&str> {
    doc.warnings.iter().map(|w| w.code.as_str()).collect()
}

#[test]
fn figma_export_keeps_frame_names_text_and_photo() {
    let doc = fixture("figma.svg");
    assert_eq!((doc.width, doc.height), (1080.0, 1350.0));
    // The canvas-sized clip Figma adds around a frame is not a real clip.
    assert!(find(&doc, "Feed card").clip.is_none());

    let photo = find(&doc, "Photo");
    assert!(matches!(&photo.kind, LayerKind::Image(r) if (r.width, r.height) == (4, 2)));
    assert_eq!(photo.bounds, Some(Rect::new(90.0, 120.0, 900.0, 600.0)));
    assert!(photo.clip.is_some(), "rounded corners come from the clip");

    let title = text(find(&doc, "Title"));
    assert_eq!(title.content, "Summer sale \nstarts Friday");
    assert_eq!(title.line_height, Some(90.0));
    let style = &title.runs[0].style;
    assert_eq!(
        (style.font_family.as_str(), style.size, style.weight),
        ("Inter", 72.0, 700)
    );

    assert_eq!(find(&doc, "Rotated").blend_mode, BlendMode::Multiply);
    assert_eq!(find(&doc, "Badge").opacity, 0.8);
    assert_eq!(codes(&doc), ["svg.filter"]);
}

#[test]
fn illustrator_export_keeps_classes_hidden_layers_and_positions() {
    let doc = fixture("illustrator.svg");
    assert!(!find(&doc, "Hidden notes").visible);
    let background = find(&doc, "Story background");
    let LayerKind::Group(g) = &background.kind else {
        panic!()
    };
    let LayerKind::Shape(rect) = &g.children[0].kind else {
        panic!()
    };
    assert_eq!(rect.fill, Some(Paint::Solid(Color::rgb(0x1A, 0x1A, 0x2E))));

    let big = find(&doc, "BIG NEWS");
    assert_eq!(big.transform, Transform::translate(60.0, 640.0));
    let style = &text(big).runs[0].style;
    assert_eq!(
        (style.font_family.as_str(), style.weight),
        ("Montserrat", 800)
    );
    assert_eq!(
        style.postscript_name.as_deref(),
        Some("Montserrat-ExtraBold")
    );
    // Lines centered by hand stay where they were.
    assert_eq!(
        find(&doc, "by hand").transform,
        Transform::translate(180.5, 778.0)
    );
    assert_eq!(codes(&doc), ["svg.text-split-lines"]);
}

#[test]
fn inkscape_export_keeps_labels_locks_and_copies() {
    let doc = fixture("inkscape.svg");
    let art = find(&doc, "Art");
    assert!(art.locked);
    let text = text(find(&doc, "Line one"));
    assert_eq!(text.content, "Line one\nLine two");
    assert_eq!(text.align, TextAlign::Center);
    assert_eq!(text.runs.len(), 2);
    assert_eq!(&text.content[text.runs[1].start..text.runs[1].end], "two");
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
}

#[test]
fn unsupported_content_is_reported_not_ignored() {
    let doc = svg(r##"<foreignObject width="5" height="5"/>
        <rect width="10" height="10" fill="url(#p)" mask="url(#m)"/>
        <pattern id="p" width="2" height="2"/>
        <image href="https://example.com/a.png" width="5" height="5"/>
        <animate attributeName="x"/>"##);
    let codes = codes(&doc);
    for expected in [
        "svg.element.foreignObject",
        "svg.mask",
        "svg.pattern",
        "svg.linked-image",
        "svg.animation",
    ] {
        assert!(codes.contains(&expected), "missing {expected} in {codes:?}");
    }
}

#[test]
fn linked_images_cannot_leave_the_folder() {
    let dir = std::env::temp_dir().join(format!("design-import-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("inner")).unwrap();
    let png = {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(2, 2)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    };
    std::fs::write(dir.join("secret.png"), &png).unwrap();
    std::fs::write(dir.join("inner/ok picture.png"), &png).unwrap();
    let absolute = dir.join("secret.png").display().to_string();
    let file = dir.join("inner/card.svg");
    std::fs::write(
        &file,
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">
            <image id="ok" href="ok%20picture.png"/><image id="up" href="../secret.png"/>
            <image id="abs" href="{absolute}"/></svg>"#
        ),
    )
    .unwrap();
    let doc = import_path(&file, &ImportOptions::default()).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        doc.layers
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["ok"]
    );
    assert_eq!(doc.warnings.len(), 2);
}

#[test]
fn hostile_files_fail_cleanly() {
    let options = ImportOptions::default();
    let import = |s: String| import_bytes(s.as_bytes(), None, &options);
    let open = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="http://www.w3.org/1999/xlink" width="9" height="9">"#;

    let deep = format!(
        "{open}{}{}</svg>",
        "<g>".repeat(100_000),
        "</g>".repeat(100_000)
    );
    assert!(matches!(import(deep), Err(ImportError::Malformed(_))));

    // Each level copies the previous one ten times.
    let mut bomb = format!(r##"{open}<defs><g id="a0"><rect width="1" height="1"/></g>"##);
    for i in 1..12 {
        let uses = format!(r##"<use x:href="#a{}"/>"##, i - 1).repeat(10);
        bomb.push_str(&format!(r#"<g id="a{i}">{uses}</g>"#));
    }
    bomb.push_str(r##"</defs><use x:href="#a11"/></svg>"##);
    assert!(matches!(import(bomb), Err(ImportError::TooLarge(_))));

    let cycle = format!(
        r##"{open}<g id="a"><use x:href="#b"/></g><g id="b"><use x:href="#a"/></g></svg>"##
    );
    assert!(import(cycle).is_ok());

    let huge = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1e9" height="1e9"/>"#;
    assert!(matches!(import(huge.into()), Err(ImportError::TooLarge(_))));
}

/// Windows gives the main thread only 1 MB of stack.
#[test]
fn deepest_allowed_nesting_fits_in_a_small_stack() {
    let run = || {
        let doc = svg(&format!(
            "{}<text>x</text>{}",
            r#"<g id="g">"#.repeat(250),
            "</g>".repeat(250)
        ));
        assert!(doc.warnings.iter().any(|w| w.code == "svg.nesting"));
    };
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn shadow_filters_become_layer_effects() {
    let doc = svg(r##"
<defs>
  <filter id="figma" filterUnits="userSpaceOnUse">
    <feFlood flood-opacity="0" result="BackgroundImageFix"/>
    <feColorMatrix in="SourceAlpha" type="matrix" values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 127 0" result="hardAlpha"/>
    <feMorphology radius="4" operator="dilate" in="SourceAlpha"/>
    <feOffset dy="12"/>
    <feGaussianBlur stdDeviation="8"/>
    <feComposite in2="hardAlpha" operator="out"/>
    <feColorMatrix type="matrix" values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 1 0 0 0 0.4 0"/>
    <feBlend mode="multiply" in2="BackgroundImageFix"/>
    <feBlend mode="normal" in="SourceGraphic" result="shape"/>
    <feColorMatrix in="SourceAlpha" type="matrix" values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 127 0" result="hardAlpha"/>
    <feOffset dx="-3"/>
    <feGaussianBlur stdDeviation="2"/>
    <feComposite in2="hardAlpha" operator="arithmetic" k2="-1" k3="1"/>
    <feColorMatrix type="matrix" values="0 0 0 0 1 0 0 0 0 1 0 0 0 0 1 0 0 0 0.5 0"/>
    <feBlend mode="normal" in2="shape"/>
  </filter>
  <filter id="soft"><feGaussianBlur stdDeviation="4"/></filter>
</defs>
<g transform="scale(2)"><rect id="Card" width="20" height="20" filter="url(#figma)"/></g>
<rect id="Css" width="20" height="20" style="filter: drop-shadow(0px 10px 5px rgba(0, 0, 0, 0.2))"/>
<rect id="Soft" width="20" height="20" filter="url(#soft)"/>
"##);

    let effects = |name| find(&doc, name).style.clone().map(|s| s.effects);
    let [Effect::DropShadow(drop), Effect::InnerShadow(inner)] = &effects("Card").unwrap()[..]
    else {
        panic!("wrong effects");
    };
    // Twice the size in the document: a 4px spread and a blur of 16.
    assert_eq!((drop.distance, drop.angle), (24.0, 90.0));
    assert_eq!((drop.size, drop.spread), (40.0, 20.0));
    assert_eq!(drop.blend, BlendMode::Multiply);
    assert_eq!((drop.color.b, drop.color.a), (255, 102));
    // Falling to the left means the light is on the right.
    assert_eq!((inner.distance, inner.angle, inner.size), (6.0, 0.0, 8.0));

    let [Effect::DropShadow(css)] = &effects("Css").unwrap()[..] else {
        panic!("wrong effects");
    };
    assert_eq!((css.distance, css.size, css.color.a), (10.0, 10.0, 51));

    // A blur of the drawing itself is no shadow, and is kept as a blur.
    assert_eq!(effects("Soft"), None);
    assert_eq!(find(&doc, "Soft").blur, 4.0);
    assert!(codes(&doc).is_empty());
}

/// Masks as Figma writes them.
#[test]
fn masks_of_solid_shapes_become_clips_and_stroke_sides() {
    let doc = svg(
        r##"<mask id="round" style="mask-type:alpha" maskUnits="userSpaceOnUse">
            <circle cx="30" cy="30" r="20" fill="#D9D9D9"/>
        </mask>
        <g id="Masked" mask="url(#round)"><rect width="60" height="60" fill="red"/></g>
        <mask id="in" fill="white"><path d="M10 10H90V50H10Z"/></mask>
        <path id="Inside" d="M10 10H90V50H10Z" fill="none" stroke="black" stroke-width="8" mask="url(#in)"/>
        <mask id="out" maskUnits="userSpaceOnUse" fill="black">
            <rect fill="white" x="5" y="55" width="90" height="40"/>
            <path d="M10 60H90V90H10Z"/>
        </mask>
        <path id="Outside" d="M10 60H90V90H10Z" fill="none" stroke="black" stroke-width="6" mask="url(#out)"/>"##,
    );
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    let clip = find(&doc, "Masked").clip.as_ref().unwrap();
    assert!(matches!(
        clip.shapes[..],
        [ClipShape {
            geometry: Geometry::Ellipse { .. },
            ..
        }]
    ));
    for (name, align, width) in [
        ("Inside", StrokeAlign::Inside, 4.0),
        ("Outside", StrokeAlign::Outside, 3.0),
    ] {
        let layer = find(&doc, name);
        let LayerKind::Shape(shape) = &layer.kind else {
            panic!("{name} is not a shape");
        };
        let stroke = shape.stroke.as_ref().unwrap();
        assert_eq!((stroke.align, stroke.width), (align, width), "{name}");
        assert!(layer.clip.is_none());
    }
}

#[test]
fn other_masks_are_kept_as_layers_to_paint() {
    let doc = svg(
        r##"<linearGradient id="g"><stop stop-color="white"/><stop offset="1" stop-color="black"/></linearGradient>
        <mask id="fade"><rect width="100" height="100" fill="url(#g)"/></mask>
        <rect id="Faded" width="50" height="50" mask="url(#fade)"/>
        <mask id="loop"><rect width="5" height="5" fill="gray" mask="url(#loop)"/></mask>
        <rect width="50" height="50" mask="url(#loop)"/>"##,
    );
    let mask = find(&doc, "Faded").soft_mask.as_ref().unwrap();
    assert_eq!(mask.layers.len(), 1);
    assert!(!mask.alpha);
    assert_eq!(mask.region, Rect::new(-5.0, -5.0, 60.0, 60.0));
}

#[test]
fn markers_are_drawn_on_the_points_of_lines() {
    let doc = svg(r##"
<marker id="tip" viewBox="0 0 10 10" refX="10" refY="5" markerWidth="4" markerHeight="4" orient="auto">
  <path d="M0 0L10 5L0 10z" fill="context-stroke"/>
</marker>
<path id="Arrow" d="M10 10H110V60" fill="none" stroke="#ff0000" stroke-width="5" marker-end="url(#tip)"/>
<rect id="Box" width="20" height="20" marker-end="url(#tip)"/>
"##);
    assert!(codes(&doc).is_empty(), "{:?}", codes(&doc));
    let LayerKind::Group(group) = &find(&doc, "Arrow").kind else {
        panic!("the line and its head are one group");
    };
    let [line, head] = &group.children[..] else {
        panic!("{} layers", group.children.len());
    };
    assert!(matches!(line.kind, LayerKind::Shape(_)));
    let LayerKind::Shape(shape) = &head.kind else {
        panic!("a head");
    };
    assert!(matches!(shape.fill, Some(Paint::Solid(c)) if (c.r, c.g) == (255, 0)));
    // The tip rests on the end of the line, pointing down, at four line widths.
    let bounds = head.bounds.unwrap();
    assert!(
        (bounds.x - 100.0).abs() < 0.01 && (bounds.y - 40.0).abs() < 0.01,
        "{bounds:?}"
    );
    assert!((bounds.width - 20.0).abs() < 0.01 && (bounds.height - 20.0).abs() < 0.01);
    // Rectangles take none.
    assert!(matches!(find(&doc, "Box").kind, LayerKind::Shape(_)));
}

#[test]
fn a_pattern_of_drawings_is_a_repeated_tile() {
    let doc = svg(
        r##"<defs><pattern id="p" width="20" height="10" patternUnits="userSpaceOnUse">
            <rect width="10" height="10" fill="#f00"/></pattern></defs>
            <rect width="100" height="100" fill="url(#p)"/>"##,
    );
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    let LayerKind::Shape(shape) = &doc.layers[0].kind else {
        panic!()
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
    assert_eq!((layers.len(), *width, *height), (1, 20.0, 10.0));
}
