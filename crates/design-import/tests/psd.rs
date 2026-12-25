//! Builds small PSD files by hand, so each feature is tested on known input.

use design_import::*;

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    fn f64(&mut self, v: f64) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.0.extend_from_slice(v);
        self
    }
    fn sized(&mut self, v: &[u8]) -> &mut Self {
        self.u32(v.len() as u32).bytes(v)
    }
    fn unicode(&mut self, s: &str) -> &mut Self {
        let units: Vec<u16> = s.encode_utf16().collect();
        self.u32(units.len() as u32);
        for u in units {
            self.u16(u);
        }
        self
    }
    /// A descriptor key or class id.
    fn id(&mut self, s: &str) -> &mut Self {
        if s.len() == 4 {
            self.u32(0).bytes(s.as_bytes())
        } else {
            self.sized(s.as_bytes())
        }
    }
    fn descriptor(&mut self, items: u32) -> &mut Self {
        self.unicode("").id("null").u32(items)
    }
}

struct TestLayer {
    name: &'static str,
    rect: (i32, i32, i32, i32),
    color: Option<[u8; 4]>,
    blend: &'static [u8; 4],
    opacity: u8,
    hidden: bool,
    clipped: bool,
    blocks: Vec<(&'static [u8; 4], Vec<u8>)>,
    mask: Option<TestMask>,
}

/// A painted mask, black around its own rectangle. With settings for a vector
/// mask it stands for that mask's rendering instead.
struct TestMask {
    rect: (i32, i32, i32, i32),
    values: Vec<u8>,
    density: Option<u8>,
    feather: Option<f64>,
    vector_density: Option<u8>,
    vector_feather: Option<f64>,
}

fn layer(name: &'static str) -> TestLayer {
    TestLayer {
        name,
        rect: (0, 0, 0, 0),
        color: None,
        blend: b"norm",
        opacity: 255,
        hidden: false,
        clipped: false,
        blocks: Vec::new(),
        mask: None,
    }
}

fn pixels(name: &'static str, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) -> TestLayer {
    TestLayer {
        rect: (y, x, y + h, x + w),
        color: Some(color),
        ..layer(name)
    }
}

fn section(name: &'static str, kind: u32, blend: &[u8; 4]) -> TestLayer {
    let mut data = Out::default();
    data.u32(kind).bytes(b"8BIM").bytes(blend);
    TestLayer {
        blocks: vec![(b"lsct", data.0)],
        ..layer(name)
    }
}

/// An RGB document with the given layers, listed bottom to top.
fn psd(width: u32, height: u32, layers: &[TestLayer]) -> Vec<u8> {
    psd_with(width, height, layers, None)
}

/// The file with ruler guides, each a position and whether it lies across.
fn with_guides(file: Vec<u8>, guides: &[(i32, u8)]) -> Vec<u8> {
    let mut data = Out::default();
    data.u32(1).u32(576).u32(576).u32(guides.len() as u32);
    for &(at, direction) in guides {
        data.u32((at * 32) as u32).u8(direction);
    }
    let mut entry = Out::default();
    entry.bytes(b"8BIM").u16(1032).u16(0).sized(&data.0);
    entry.bytes(&[0][..data.0.len() % 2]);
    // The resources follow the header and the empty colour table.
    let at = 26 + 4;
    let len = u32::from_be_bytes(file[at..at + 4].try_into().unwrap());
    let mut out = file[..at].to_vec();
    out.extend((len + entry.0.len() as u32).to_be_bytes());
    out.extend(&entry.0);
    out.extend(&file[at + 4..]);
    out
}

fn psd_with(width: u32, height: u32, layers: &[TestLayer], profile: Option<&[u8]>) -> Vec<u8> {
    let mut records = Out::default();
    let mut channel_data = Out::default();
    for l in layers {
        let (top, left, bottom, right) = l.rect;
        let pixels = ((bottom - top) * (right - left)) as usize;
        for v in [top, left, bottom, right] {
            records.u32(v as u32);
        }
        records.u16(if l.mask.is_some() { 5 } else { 4 });
        for (i, id) in [-1i16, 0, 1, 2].into_iter().enumerate() {
            let value = l.color.map_or(0, |c| c[[3, 0, 1, 2][i]]);
            // Alternate raw and RLE so that both are exercised.
            let mut data = Out::default();
            if i % 2 == 0 || pixels == 0 {
                data.u16(0).bytes(&vec![value; pixels]);
            } else {
                data.u16(1);
                let (w, h) = ((right - left) as usize, (bottom - top) as usize);
                let row: Vec<u8> = std::iter::repeat_n([0, value], w).flatten().collect();
                for _ in 0..h {
                    data.u16(row.len() as u16);
                }
                for _ in 0..h {
                    data.bytes(&row);
                }
            }
            records.u16(id as u16).u32(data.0.len() as u32);
            channel_data.bytes(&data.0);
        }
        if let Some(mask) = &l.mask {
            let mut data = Out::default();
            data.u16(0).bytes(&mask.values);
            records.u16(-2i16 as u16).u32(data.0.len() as u32);
            channel_data.bytes(&data.0);
        }
        records
            .bytes(b"8BIM")
            .bytes(l.blend)
            .u8(l.opacity)
            .u8(l.clipped as u8)
            .u8(if l.hidden { 2 } else { 0 })
            .u8(0);
        let mut extra = Out::default();
        let mut mask_block = Out::default();
        if let Some(mask) = &l.mask {
            let (top, left, bottom, right) = mask.rect;
            for v in [top, left, bottom, right] {
                mask_block.u32(v as u32);
            }
            let which = u8::from(mask.density.is_some())
                | u8::from(mask.feather.is_some()) << 1
                | u8::from(mask.vector_density.is_some()) << 2
                | u8::from(mask.vector_feather.is_some()) << 3;
            let rendered = mask.vector_density.is_some() || mask.vector_feather.is_some();
            let flags = u8::from(rendered) << 3 | u8::from(which != 0) << 4;
            mask_block.u8(0).u8(flags);
            if which != 0 {
                mask_block.u8(which);
                if let Some(density) = mask.density {
                    mask_block.u8(density);
                }
                if let Some(feather) = mask.feather {
                    mask_block.f64(feather);
                }
                if let Some(density) = mask.vector_density {
                    mask_block.u8(density);
                }
                if let Some(feather) = mask.vector_feather {
                    mask_block.f64(feather);
                }
            }
            while mask_block.0.len() < 20 {
                mask_block.u8(0);
            }
        }
        extra.sized(&mask_block.0).u32(0); // No blending ranges.
        extra.u8(l.name.len() as u8).bytes(l.name.as_bytes());
        while (extra.0.len() - 8) % 4 != 0 {
            extra.u8(0);
        }
        for (key, data) in &l.blocks {
            extra.bytes(b"8BIM").bytes(*key).sized(data);
            if data.len() % 2 == 1 {
                extra.u8(0);
            }
        }
        records.sized(&extra.0);
    }
    let mut info = Out::default();
    info.u16(layers.len() as u16)
        .bytes(&records.0)
        .bytes(&channel_data.0);
    let mut layer_section = Out::default();
    layer_section.sized(&info.0).u32(0);

    let mut resolution = Out::default();
    resolution
        .u32(300 << 16)
        .u16(1)
        .u16(1)
        .u32(300 << 16)
        .u16(1)
        .u16(1);
    let mut resources = Out::default();
    resources
        .bytes(b"8BIM")
        .u16(1005)
        .u16(0)
        .sized(&resolution.0);
    if let Some(profile) = profile {
        resources
            .bytes(b"8BIM")
            .u16(1039)
            .u16(0)
            .sized(profile)
            .bytes(&[0][..profile.len() % 2]);
    }

    let mut file = Out::default();
    file.bytes(b"8BPS")
        .u16(1)
        .bytes(&[0; 6])
        .u16(3)
        .u32(height)
        .u32(width)
        .u16(8)
        .u16(3);
    file.u32(0).sized(&resources.0).sized(&layer_section.0);
    file.u16(0).bytes(&vec![255; (width * height * 3) as usize]);
    file.0
}

fn import(data: &[u8]) -> ImportedDocument {
    import_bytes(data, None, &ImportOptions::default()).unwrap()
}

#[test]
fn layers_groups_and_their_settings() {
    let mut top = pixels("top", 2, 3, 4, 5, [10, 20, 30, 40]);
    (top.opacity, top.hidden, top.clipped, top.blend) = (128, true, true, b"mul ");
    let file = psd(
        20,
        10,
        &[
            pixels("bottom", 0, 0, 20, 10, [1, 2, 3, 255]),
            section("</Layer group>", 3, b"norm"),
            top,
            section("Story", 1, b"pass"),
        ],
    );
    let doc = import(&file);
    assert_eq!((doc.width, doc.height, doc.dpi), (20.0, 10.0, Some(300.0)));
    assert_eq!(doc.layers.len(), 2);
    let LayerKind::Group(group) = &doc.layers[1].kind else {
        panic!()
    };
    assert_eq!(doc.layers[1].name, "Story");
    assert!(group.pass_through);
    let top = &group.children[0];
    assert!(!top.visible && top.clipped);
    assert_eq!(top.blend_mode, BlendMode::Multiply);
    assert!((top.opacity - 128.0 / 255.0).abs() < 1e-6);
    assert_eq!(top.transform, Transform::translate(2.0, 3.0));
    let LayerKind::Image(image) = &top.kind else {
        panic!()
    };
    assert_eq!((image.width, image.height), (4, 5));
    assert_eq!(&image.rgba[..4], [10, 20, 30, 40]);
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
}

#[test]
fn ruler_guides_are_read() {
    let file = psd(60, 40, &[pixels("a", 0, 0, 60, 40, [1, 2, 3, 255])]);
    let doc = import(&with_guides(file, &[(12, 0), (30, 1)]));
    let guides: Vec<_> = doc
        .guides
        .iter()
        .map(|g| (g.vertical, g.position))
        .collect();
    assert_eq!(guides, [(true, 12.0), (false, 30.0)]);
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
}

#[test]
fn artboards_become_separate_frames() {
    let mut board = Out::default();
    board
        .u32(16)
        .descriptor(2)
        .id("artboardRect")
        .bytes(b"Objc")
        .descriptor(4);
    for (key, value) in [
        ("Top ", 0.0),
        ("Left", 30.0),
        ("Btom", 20.0),
        ("Rght", 50.0),
    ] {
        board.id(key).bytes(b"doub").f64(value);
    }
    board.id("artboardBackgroundType").bytes(b"long").u32(2);
    let mut folder = section("Feed", 1, b"norm");
    folder.blocks.push((b"artb", board.0));
    let doc = import(&psd(60, 20, &[section("end", 3, b"norm"), folder]));
    let LayerKind::Group(group) = &doc.layers[0].kind else {
        panic!()
    };
    let artboard = group.artboard.as_ref().unwrap();
    assert_eq!(artboard.rect, Rect::new(30.0, 0.0, 20.0, 20.0));
    assert_eq!(artboard.background, Some(Color::BLACK));
}

fn type_block(text: &str, engine: &str) -> Vec<u8> {
    warped_type_block(text, engine, None)
}

/// `warp` is a warp style, its bend in percent and its direction.
fn warped_type_block(text: &str, engine: &str, warp: Option<(&str, f64, &str)>) -> Vec<u8> {
    let mut b = Out::default();
    b.u16(1);
    for v in [2.0, 0.0, 0.0, 2.0, 15.0, 40.0] {
        b.f64(v);
    }
    b.u16(50).u32(16).descriptor(2);
    b.id("Txt ").bytes(b"TEXT").unicode(text);
    b.id("EngineData").bytes(b"tdta").sized(engine.as_bytes());
    b.u16(1).u32(16);
    match warp {
        Some((style, bend, direction)) => {
            b.descriptor(3);
            b.id("warpStyle").bytes(b"enum").id("warpStyle").id(style);
            b.id("warpValue").bytes(b"doub").f64(bend);
            b.id("warpRotate").bytes(b"enum").id("Ornt").id(direction);
        }
        None => {
            b.descriptor(0);
        }
    }
    b.bytes(&[0; 16]);
    b.0
}

#[test]
fn text_stays_editable() {
    let engine = r#"<< /EngineDict <<
        /Editor << /Text (Hi there\r) >>
        /ParagraphRun << /RunArray [ << /ParagraphSheet << /Properties << /Justification 2 >> >> >> ] >>
        /StyleRun << /RunArray [
            << /StyleSheet << /StyleSheetData << /Font 0 /FontSize 12 /Tracking 100
                /AutoLeading false /Leading 18 /FillColor << /Type 1 /Values [ 1 1 0 0 ] >> >> >> >>
            << /StyleSheet << /StyleSheetData << /Font 1 /FontSize 12 >> >> >>
        ] /RunLengthArray [ 3 6 ] >> >>
        /ResourceDict << /FontSet [ << /Name (Inter-Bold) >> << /Name (Inter-Regular) >> ] >> >>"#
        .replace("\\r", "\r");
    let mut t = layer("Headline");
    t.blocks.push((b"TySh", type_block("Hi there", &engine)));
    let doc = import(&psd(100, 100, &[t]));
    let LayerKind::Text(text) = &doc.layers[0].kind else {
        panic!("{:?}", doc.warnings)
    };
    assert_eq!(text.content, "Hi there");
    assert_eq!(text.align, TextAlign::Center);
    // The layer's 200% scale is folded into the sizes.
    assert_eq!(doc.layers[0].transform, Transform::translate(15.0, 40.0));
    assert_eq!(text.line_height, Some(36.0));
    assert_eq!(text.runs.len(), 2);
    let first = &text.runs[0];
    assert_eq!((first.start, first.end), (0, 3));
    assert_eq!((first.style.size, first.style.weight), (24.0, 700));
    assert!((first.style.letter_spacing - 2.4).abs() < 1e-9);
    assert_eq!(first.style.color, Some(Color::rgb(255, 0, 0)));
    assert_eq!(text.runs[1].style.weight, 400);
}

#[test]
fn warped_text_keeps_the_bends_the_app_has() {
    let warped = |style, direction| {
        let mut t = layer("Headline");
        let engine = "<< /EngineDict << >> >>";
        let block = warped_type_block("Sale", engine, Some((style, -50.0, direction)));
        t.blocks.push((b"TySh", block));
        let doc = import(&psd(100, 100, &[t]));
        let LayerKind::Text(text) = &doc.layers[0].kind else {
            panic!("{:?}", doc.warnings)
        };
        let noted = doc.warnings.iter().any(|w| w.code == "psd.text-warp");
        (text.warp.clone(), noted)
    };
    let flag = Warp {
        shape: WarpShape::Flag,
        bend: -0.5,
    };
    assert_eq!(warped("warpFlag", "Hrzn"), (Some(flag), false));
    // Neither a fish nor a warp that runs down the text can be shown.
    assert_eq!(warped("warpFish", "Hrzn"), (None, true));
    assert_eq!(warped("warpFlag", "Vrtc"), (None, true));
    assert_eq!(warped("warpNone", "Hrzn"), (None, false));
}

#[test]
fn mask_density_and_feather_are_applied() {
    let masked = |density, feather| {
        let mut l = pixels("Photo", 0, 0, 40, 40, [255; 4]);
        l.mask = Some(TestMask {
            rect: (10, 10, 30, 30),
            values: vec![255; 400],
            density,
            feather,
            vector_density: None,
            vector_feather: None,
        });
        let doc = import(&psd(100, 100, &[l]));
        assert!(doc.warnings.iter().all(|w| w.code != "psd.mask-settings"));
        doc.layers[0].mask.clone().unwrap()
    };
    let value = |m: &Mask, x: i32, y: i32| {
        let inside =
            (0..m.width as i32).contains(&(x - m.x)) && (0..m.height as i32).contains(&(y - m.y));
        if inside {
            m.data[((y - m.y) * m.width as i32 + x - m.x) as usize]
        } else {
            m.default_value
        }
    };
    // Half density lets half of what was hidden show.
    let thinned = masked(Some(128), None);
    assert_eq!((thinned.default_value, value(&thinned, 20, 20)), (127, 255));
    // A feathered edge is half way where the paint ended, and fades out past it.
    let soft = masked(None, Some(3.0));
    assert!(soft.x < 10 && soft.width > 20, "{} {}", soft.x, soft.width);
    assert!((100..156).contains(&value(&soft, 10, 20)));
    assert!(value(&soft, 8, 20) > 0 && value(&soft, 8, 20) < value(&soft, 11, 20));
    assert_eq!((value(&soft, 20, 20), value(&soft, 0, 20)), (255, 0));
}

#[test]
fn paint_that_reaches_the_canvas_edge_is_not_faded_there() {
    let mut l = pixels("Photo", 0, 0, 40, 40, [255; 4]);
    l.mask = Some(TestMask {
        rect: (0, 0, 40, 40),
        values: vec![255; 1600],
        density: None,
        feather: Some(5.0),
        vector_density: None,
        vector_feather: None,
    });
    let doc = import(&psd(40, 40, &[l]));
    let mask = doc.layers[0].mask.as_ref().unwrap();
    assert!(mask.data.iter().all(|v| *v == 255));
}

/// The blocks of a triangle filled with orange.
fn triangle() -> (Vec<u8>, Vec<u8>) {
    let mut mask = Out::default();
    mask.u32(3).u32(0);
    let mut record = |kind: u16, count: u16| {
        mask.u16(kind).u16(count).u16(1).bytes(&[0; 20]);
    };
    record(0, 3);
    // A triangle, as fractions of the canvas in 8.24 fixed point, y first.
    for (y, x) in [(0.1, 0.5), (0.9, 0.9), (0.9, 0.1)] {
        mask.u16(1);
        for _ in 0..3 {
            mask.u32((y * f64::from(1 << 24)) as u32)
                .u32((x * f64::from(1 << 24)) as u32);
        }
    }
    let mut fill = Out::default();
    fill.u32(16)
        .descriptor(1)
        .id("Clr ")
        .bytes(b"Objc")
        .descriptor(3);
    for (key, value) in [("Rd  ", 255.0), ("Grn ", 128.0), ("Bl  ", 0.0)] {
        fill.id(key).bytes(b"doub").f64(value);
    }
    (mask.0, fill.0)
}

#[test]
fn a_feathered_shape_becomes_a_fill_with_a_soft_mask() {
    let (outline, fill) = triangle();
    let mut shape = layer("Glow");
    shape.blocks = vec![(b"vmsk", outline), (b"SoCo", fill)];
    shape.mask = Some(TestMask {
        rect: (10, 10, 90, 90),
        values: vec![255; 6400],
        density: None,
        feather: None,
        vector_density: Some(128),
        vector_feather: Some(4.0),
    });
    let doc = import(&psd(100, 100, &[shape]));
    assert!(doc.warnings.iter().all(|w| w.code != "psd.mask-settings"));
    let layer = &doc.layers[0];
    assert!(layer.clip.is_none());
    let mask = layer.mask.as_ref().unwrap();
    // Outside the outline half shows, and the fill covers all the mask does.
    assert_eq!(mask.default_value, 127);
    assert!(mask.x < 10 && mask.width > 80);
    let LayerKind::Shape(shape) = &layer.kind else {
        panic!("{:?}", doc.warnings)
    };
    let covered = shape.geometry.bounds().unwrap();
    assert_eq!(
        (covered.x, covered.width),
        (f64::from(mask.x), f64::from(mask.width))
    );
}

#[test]
fn shape_layers_stay_editable() {
    let (outline, fill) = triangle();
    let mut shape = layer("Triangle");
    shape.blocks = vec![(b"vmsk", outline), (b"SoCo", fill)];
    let doc = import(&psd(100, 100, &[shape]));
    let LayerKind::Shape(shape) = &doc.layers[0].kind else {
        panic!("{:?}", doc.warnings)
    };
    assert_eq!(shape.fill, Some(Paint::Solid(Color::rgb(255, 128, 0))));
    let Geometry::Path(path) = &shape.geometry else {
        panic!()
    };
    assert_eq!(path.len(), 5);
    let bounds = doc.layers[0].bounds.unwrap();
    assert!(
        (bounds.x - 10.0).abs() < 0.01 && (bounds.height - 80.0).abs() < 0.01,
        "{bounds:?}"
    );
}

#[test]
fn what_cannot_be_kept_is_reported() {
    let mut curves = layer("Curves 1");
    curves.blocks.push((b"curv", vec![0; 4]));
    let mut smart = pixels("Logo", 0, 0, 2, 2, [9, 9, 9, 255]);
    smart.blocks.push((b"SoLd", vec![0; 4]));
    let doc = import(&psd(10, 10, &[smart, curves]));
    assert_eq!(doc.layers.len(), 1);
    let found: Vec<_> = doc
        .warnings
        .iter()
        .map(|w| (w.code.as_str(), w.severity))
        .collect();
    assert_eq!(
        found,
        [
            ("psd.smart-object", Severity::Rasterized),
            ("psd.adjustment-layer", Severity::Dropped)
        ]
    );
    assert_eq!(doc.warnings[1].layer_path.as_deref(), Some("Curves 1"));
}

#[test]
fn adjustment_layers_are_read() {
    let adjustment = |key: &'static [u8; 4], data: Vec<u8>| {
        let mut layer = layer("adjustment");
        layer.blocks.push((key, data));
        layer
    };
    let mut levels = Out::default();
    levels.u16(2);
    for [black, white, gamma] in [[10, 245, 100], [0, 255, 100], [0, 255, 100], [0, 255, 200]] {
        levels.u16(black).u16(white).u16(0).u16(255).u16(gamma);
    }
    // A warming filter, stored in Lab.
    let mut filter = Out::default();
    filter.u16(2).u16(7).u16(6706).u16(3200).u16(12000).u16(0);
    filter.u32(25).u8(1);
    let doc = import(&psd(
        10,
        10,
        &[
            adjustment(b"nvrt", Vec::new()),
            adjustment(b"levl", levels.0),
            adjustment(b"phfl", filter.0),
            adjustment(b"thrs", vec![0, 182, 0, 0]),
        ],
    ));

    let read: Vec<_> = doc
        .layers
        .iter()
        .map(|l| match &l.kind {
            LayerKind::Adjustment(a) => a.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(read[0], Adjustment::Invert);
    let Adjustment::Levels { rgb, blue, .. } = &read[1] else {
        panic!("{:?}", read[1]);
    };
    assert_eq!((rgb.in_black, rgb.in_white, rgb.gamma), (10.0, 245.0, 1.0));
    assert_eq!(blue.gamma, 2.0);
    let Adjustment::PhotoFilter { color, density, .. } = read[2] else {
        panic!("{:?}", read[2]);
    };
    assert!(color[0] > 200 && color[2] < 40, "{color:?}");
    assert_eq!(density, 25.0);
    assert_eq!(read[3], Adjustment::Threshold { level: 182.0 });
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
}

#[test]
fn damaged_and_oversized_files_are_rejected() {
    let good = psd(10, 10, &[pixels("a", 0, 0, 10, 10, [1, 2, 3, 4])]);
    for cut in [5, 30, good.len() / 2] {
        assert!(
            import_bytes(&good[..cut], None, &ImportOptions::default()).is_err(),
            "cut at {cut}"
        );
    }
    let small = ImportOptions {
        max_pixels: 50,
        ..Default::default()
    };
    assert!(matches!(
        import_bytes(&good, None, &small),
        Err(ImportError::TooLarge(_))
    ));
    // One oversized layer is skipped; the rest of the file still opens.
    let mixed = psd(5, 5, &[pixels("big", 0, 0, 10, 10, [0; 4])]);
    let doc = import_bytes(&mixed, None, &small).unwrap();
    assert_eq!(doc.warnings[0].code, "psd.layer-too-large");
}

#[test]
fn the_documents_profile_converts_every_color() {
    let icc = moxcms::ColorProfile::new_display_p3().encode().unwrap();
    let layers = [pixels("photo", 0, 0, 2, 2, [200, 100, 50, 255])];
    let doc = import(&psd_with(4, 4, &layers, Some(&icc)));
    let LayerKind::Image(image) = &doc.layers[0].kind else {
        panic!()
    };
    let want = [215u8, 93, 32];
    assert!(
        image.rgba.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 2),
        "{:?}",
        &image.rgba[..4]
    );
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
}

#[test]
fn layer_styles_are_read() {
    let mut style = Out::default();
    style.u32(0).u32(16).descriptor(2);
    style.id("masterFXSwitch").bytes(b"bool").u8(1);
    style
        .id("DrSh")
        .bytes(b"Objc")
        .unicode("")
        .id("DrSh")
        .u32(8);
    style.id("enab").bytes(b"bool").u8(1);
    style.id("Md  ").bytes(b"enum").id("BlnM").id("Mltp");
    style.id("Clr ").bytes(b"Objc").descriptor(3);
    for (key, value) in [("Rd  ", 10.0), ("Grn ", 20.0), ("Bl  ", 30.0)] {
        style.id(key).bytes(b"doub").f64(value);
    }
    style.id("uglg").bytes(b"bool").u8(1);
    for (key, unit, value) in [
        ("Opct", b"#Prc", 40.0),
        ("Dstn", b"#Pxl", 12.0),
        ("Ckmt", b"#Pxl", 5.0),
        ("blur", b"#Pxl", 8.0),
    ] {
        style.id(key).bytes(b"UntF").bytes(unit).f64(value);
    }
    let mut layer = pixels("card", 0, 0, 4, 4, [200, 0, 0, 255]);
    layer.opacity = 204;
    layer.blocks = vec![(b"lfx2", style.0), (b"iOpa", vec![51, 0, 0, 0])];
    let doc = import(&psd(10, 10, &[layer]));

    let card = &doc.layers[0];
    assert!((card.opacity - 0.8).abs() < 1e-6);
    let style = card.style.as_ref().unwrap();
    assert!((style.fill_opacity - 0.2).abs() < 1e-6);
    let want = Effect::DropShadow(Shadow {
        color: Color {
            r: 10,
            g: 20,
            b: 30,
            a: 102,
        },
        blend: BlendMode::Multiply,
        // The file has no shared angle, so Photoshop's default is used.
        angle: 30.0,
        distance: 12.0,
        spread: 5.0,
        size: 8.0,
    });
    assert_eq!(style.effects, [want]);
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
}

/// The file with blocks that belong to the whole document.
fn with_global_block(file: Vec<u8>, key: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let read = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    // Past the header, the empty color table and the resources.
    let at = 26 + 4 + 4 + read(26 + 4);
    let end = at + 4 + read(at);
    let mut block = Out::default();
    block.bytes(b"8BIM").bytes(key).sized(data);
    let mut out = file[..at].to_vec();
    out.extend(((read(at) + block.0.len()) as u32).to_be_bytes());
    out.extend(&file[at + 4..end]);
    out.extend(&block.0);
    out.extend(&file[end..]);
    out
}

/// A `Patt` block with one RGB pattern, a red pixel beside a blue one.
fn pattern_block(id: &str) -> Vec<u8> {
    let mut channels = Out::default();
    channels.u32(0).u32(0).u32(1).u32(2).u32(3);
    for values in [[255, 0], [0, 0], [0, 255]] {
        let mut channel = Out::default();
        channel.u32(8).u32(0).u32(0).u32(1).u32(2).u16(8).u8(0);
        channel.bytes(&values);
        channels.u32(1).sized(&channel.0);
    }
    // The two slots for masks are empty.
    channels.u32(0).u32(0);
    let mut pattern = Out::default();
    pattern.u32(1).u32(3).u16(1).u16(2).unicode("Stripes");
    pattern.u8(id.len() as u8).bytes(id.as_bytes());
    pattern.u32(3).sized(&channels.0);
    let mut block = Out::default();
    block.sized(&pattern.0);
    while block.0.len() % 4 != 0 {
        block.u8(0);
    }
    block.0
}

#[test]
fn a_pattern_overlay_becomes_a_layer_clipped_to_its_layer() {
    let mut style = Out::default();
    style.u32(0).u32(16).descriptor(1);
    style
        .id("patternFill")
        .bytes(b"Objc")
        .unicode("")
        .id("patternFill")
        .u32(4);
    style.id("enab").bytes(b"bool").u8(1);
    style.id("Opct").bytes(b"UntF").bytes(b"#Prc").f64(100.0);
    style.id("Scl ").bytes(b"UntF").bytes(b"#Prc").f64(200.0);
    style.id("Ptrn").bytes(b"Objc").descriptor(1);
    style.id("Idnt").bytes(b"TEXT").unicode("stripes-1");
    let mut card = pixels("card", 1, 2, 4, 4, [200, 0, 0, 255]);
    card.blocks = vec![(b"lfx2", style.0), (b"iOpa", vec![0, 0, 0, 0])];
    let file = psd(10, 10, &[card]);

    let doc = import(&with_global_block(
        file.clone(),
        b"Patt",
        &pattern_block("stripes-1"),
    ));
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    let [card, pattern] = &doc.layers[..] else {
        panic!("{:?}", doc.layers)
    };
    // The pattern covers the layer, so Fill has nothing left to hide.
    assert_eq!(card.opacity, 1.0);
    assert!(pattern.clipped && !card.clipped);
    assert_eq!(pattern.name, "card pattern");
    assert_eq!(pattern.bounds, Some(Rect::new(1.0, 2.0, 4.0, 4.0)));
    let LayerKind::Shape(Shape {
        fill:
            Some(Paint::Pattern {
                layers,
                width,
                height,
                transform,
            }),
        ..
    }) = &pattern.kind
    else {
        panic!("{:?}", pattern.kind)
    };
    assert_eq!((*width, *height, transform.a), (2.0, 1.0, 2.0));
    let LayerKind::Image(tile) = &layers[0].kind else {
        panic!()
    };
    assert_eq!(tile.rgba, [255, 0, 0, 255, 0, 0, 255, 255]);

    // Without the pattern itself the effect is reported.
    let doc = import(&file);
    assert_eq!(doc.layers.len(), 1);
    assert!(!doc.warnings.is_empty());
}
