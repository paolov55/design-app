//! PSD files are read back with `design-import`, the reader the app uses.

mod common;

use common::solid;
use design_export::{
    Adjustment, Artboard, ExportRequest, LayerEffect, LayeredImage, Output, OutputSpec, PsdAlign,
    PsdBlend, PsdFolder, PsdLayer, PsdMask, PsdSettings, PsdSpan, PsdText, Raster, export,
    psd_can_adjust, psd_can_style, to_psd,
};
use design_import::{BlendMode, ImportOptions, LayerKind, import_bytes};
use raster_tools::LevelsChannel;

fn layer(name: &str, pixels: Option<Raster>) -> PsdLayer {
    PsdLayer {
        name: name.into(),
        pixels,
        left: 0,
        top: 0,
        opacity: 1.0,
        blend: PsdBlend::Normal,
        visible: true,
        clipped: false,
        text: None,
        adjustment: None,
        effects: Vec::new(),
        shape: None,
        mask: None,
    }
}

fn sample(background: [u8; 4]) -> LayeredImage {
    let mut badge = layer("Selo de café ☕", Some(solid(10, 8, [200, 30, 40, 128])));
    badge.left = 5;
    badge.top = 7;
    badge.opacity = 0.6;
    badge.blend = PsdBlend::Multiply;
    let mut shine = layer("Shine", Some(solid(4, 4, [255, 255, 255, 255])));
    shine.left = -2;
    shine.clipped = true;
    shine.visible = false;
    LayeredImage {
        folders: Vec::new(),
        composite: solid(40, 30, background),
        layers: vec![
            layer("Background", Some(solid(40, 30, background))),
            badge,
            shine,
            layer("Empty", None),
        ],
    }
}

#[test]
fn layers_come_back_with_their_names_and_settings() {
    let psd = to_psd(&sample([10, 120, 90, 255]), &PsdSettings::default()).unwrap();
    let read = import_bytes(&psd.bytes, None, &ImportOptions::default()).unwrap();
    assert_eq!((read.width, read.height), (40.0, 30.0));
    assert_eq!(read.dpi, Some(72.0));
    let names: Vec<_> = read.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Background", "Selo de café ☕", "Shine", "Empty"]);

    let badge = &read.layers[1];
    assert_eq!(badge.blend_mode, BlendMode::Multiply);
    assert!((badge.opacity - 0.6).abs() < 0.01);
    assert!(badge.visible && !badge.clipped);
    let bounds = badge.bounds.unwrap();
    assert_eq!(
        (bounds.x, bounds.y, bounds.width, bounds.height),
        (5.0, 7.0, 10.0, 8.0)
    );
    let LayerKind::Image(pixels) = &badge.kind else {
        panic!("a layer of pixels")
    };
    assert_eq!(&pixels.rgba[..4], &[200, 30, 40, 128]);

    let shine = &read.layers[2];
    assert!(shine.clipped && !shine.visible);
    assert_eq!(shine.bounds.unwrap().x, -2.0);

    let composite = read.composite.unwrap();
    assert_eq!(&composite.rgba[..4], &[10, 120, 90, 255]);
}

#[test]
fn a_see_through_picture_keeps_its_transparency() {
    let psd = to_psd(&sample([0, 0, 0, 0]), &PsdSettings::default()).unwrap();
    // Four channels, and a negative layer count to say so.
    assert_eq!(psd.bytes[12..14], [0, 4]);
    let read = import_bytes(&psd.bytes, None, &ImportOptions::default()).unwrap();
    assert_eq!(read.layers.len(), 4);
    assert_eq!(read.composite.unwrap().rgba[3], 0);
}

#[test]
fn one_file_is_written_for_each_format_and_size() {
    let folder = common::temp_dir("psd");
    let board = Artboard::new("Feed", 40, 30).with_layers(|size| {
        let composite = solid(size.width, size.height, [1, 2, 3, 255]);
        Ok(LayeredImage {
            folders: Vec::new(),
            layers: vec![layer("Background", Some(composite.clone()))],
            composite,
        })
    });
    let mut spec = OutputSpec::new(Output::Psd(PsdSettings::default()));
    spec.scales = vec![design_export::Scale::Factor(2.0)];
    let request = ExportRequest::new("design", vec![spec]);
    let report = export(&[board], &request, &folder, Default::default()).unwrap();
    assert_eq!(report.written(), 1);
    assert!(!report.lost_anything());
    let bytes = std::fs::read(&report.files[0].location).unwrap();
    let read = import_bytes(&bytes, None, &ImportOptions::default()).unwrap();
    assert_eq!((read.width, read.height), (80.0, 60.0));
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn every_blend_mode_is_read_back() {
    macro_rules! modes {
        ($($mode:ident),+) => {
            [$((PsdBlend::$mode, BlendMode::$mode)),+]
        };
    }
    let modes = modes!(
        Normal,
        Dissolve,
        Darken,
        Multiply,
        ColorBurn,
        LinearBurn,
        DarkerColor,
        Lighten,
        Screen,
        ColorDodge,
        LinearDodge,
        LighterColor,
        Overlay,
        SoftLight,
        HardLight,
        VividLight,
        LinearLight,
        PinLight,
        HardMix,
        Difference,
        Exclusion,
        Subtract,
        Divide,
        Hue,
        Saturation,
        Color,
        Luminosity
    );
    let mut image = sample([10, 120, 90, 255]);
    image.layers = modes
        .iter()
        .map(|&(blend, _)| {
            let mut l = layer("mode", Some(solid(2, 2, [1, 2, 3, 255])));
            l.blend = blend;
            l
        })
        .collect();
    let psd = to_psd(&image, &PsdSettings::default()).unwrap();
    let read = import_bytes(&psd.bytes, None, &ImportOptions::default()).unwrap();
    let got: Vec<_> = read.layers.iter().map(|l| l.blend_mode).collect();
    let want: Vec<_> = modes.iter().map(|&(_, mode)| mode).collect();
    assert_eq!(got, want);
}

#[test]
fn text_comes_back_as_text_when_asked_for() {
    let mut title = layer("Title", Some(solid(20, 10, [10, 20, 30, 255])));
    title.text = Some(PsdText {
        content: "Açaí (50% off)\n\nhoje\\".into(),
        font: "Inter-Bold".into(),
        size: 24.0,
        leading: 30.0,
        tracking: 20.0,
        underline: false,
        strikethrough: true,
        color: [10, 20, 30],
        align: PsdAlign::Center,
        transform: [1.0, 0.0, 0.0, 1.0, 20.0, 12.0],
        spans: Vec::new(),
    });
    let mut image = sample([255, 255, 255, 255]);
    image.layers = vec![title];
    let kept = |editable_text| {
        let settings = PsdSettings {
            editable_text,
            ..PsdSettings::default()
        };
        let psd = to_psd(&image, &settings).unwrap();
        import_bytes(&psd.bytes, None, &ImportOptions::default()).unwrap()
    };
    assert!(matches!(kept(false).layers[0].kind, LayerKind::Image(_)));

    let read = kept(true);
    let LayerKind::Text(text) = &read.layers[0].kind else {
        panic!("editable text, not {:?}", read.layers[0].kind)
    };
    assert_eq!(text.content, "Açaí (50% off)\n\nhoje\\");
    assert_eq!(text.line_height, Some(30.0));
    assert_eq!(text.align, design_import::TextAlign::Center);
    let style = &text.runs[0].style;
    assert_eq!(style.postscript_name.as_deref(), Some("Inter-Bold"));
    assert_eq!((style.size, style.weight), (24.0, 700));
    assert!((style.letter_spacing - 0.48).abs() < 1e-6);
    assert_eq!((style.underline, style.strikethrough), (false, true));
    let color = style.color.unwrap();
    assert_eq!((color.r, color.g, color.b), (10, 20, 30));
}

#[test]
fn adjustment_layers_come_back_with_their_settings_and_masks() {
    let channel = |in_black, gamma| LevelsChannel {
        in_black,
        in_white: 240.0,
        gamma,
        out_black: 5.0,
        out_white: 250.0,
    };
    let all = [
        Adjustment::Invert,
        Adjustment::BrightnessContrast {
            brightness: -30.0,
            contrast: 45.0,
        },
        Adjustment::Exposure {
            exposure: 1.5,
            offset: -0.125,
            gamma: 0.75,
        },
        Adjustment::Levels {
            rgb: channel(10.0, 1.25),
            red: channel(20.0, 0.5),
            green: channel(30.0, 2.0),
            blue: channel(40.0, 1.0),
        },
        Adjustment::Curves {
            rgb: vec![(0.0, 10.0), (128.0, 160.0), (255.0, 250.0)],
            red: Vec::new(),
            green: vec![(0.0, 0.0), (255.0, 200.0)],
            blue: vec![(20.0, 0.0), (255.0, 255.0)],
        },
        Adjustment::HueSaturation {
            hue: -40.0,
            saturation: 25.0,
            lightness: -10.0,
            colorize: false,
            ranges: [
                [10.0, -20.0, 0.0],
                [0.0; 3],
                [-30.0, 40.0, -5.0],
                [0.0; 3],
                [0.0, 0.0, 15.0],
                [0.0; 3],
            ],
        },
        Adjustment::HueSaturation {
            hue: 40.0,
            saturation: 60.0,
            lightness: 5.0,
            colorize: true,
            ranges: Default::default(),
        },
        Adjustment::Vibrance {
            vibrance: 35.0,
            saturation: -15.0,
        },
        Adjustment::ColorBalance {
            shadows: [10.0, -20.0, 30.0],
            midtones: [-40.0, 50.0, -60.0],
            highlights: [70.0, -80.0, 90.0],
            preserve_luminosity: false,
        },
        Adjustment::BlackAndWhite {
            reds: 41.0,
            yellows: 62.0,
            greens: -13.0,
            cyans: 64.0,
            blues: 215.0,
            magentas: 86.0,
            tint: Some([200, 150, 100]),
        },
        Adjustment::PhotoFilter {
            color: [236, 138, 0],
            density: 35.0,
            preserve_luminosity: true,
        },
        Adjustment::ChannelMixer {
            red: [80.0, 30.0, -10.0, 5.0],
            green: [0.0, 100.0, 0.0, -5.0],
            blue: [10.0, -20.0, 110.0, 0.0],
            monochrome: false,
        },
        Adjustment::ChannelMixer {
            red: [40.0, 40.0, 20.0, 0.0],
            green: [40.0, 40.0, 20.0, 0.0],
            blue: [40.0, 40.0, 20.0, 0.0],
            monochrome: true,
        },
        Adjustment::Posterize { levels: 5 },
        Adjustment::Threshold { level: 99.0 },
        Adjustment::GradientMap {
            stops: vec![
                (0.0, [10, 0, 60]),
                (0.25, [200, 40, 90]),
                (1.0, [255, 240, 200]),
            ],
            reverse: true,
        },
    ];
    let mut image = sample([255, 255, 255, 255]);
    image.layers.truncate(1);
    for (i, adjustment) in all.iter().enumerate() {
        assert!(psd_can_adjust(adjustment), "{adjustment:?}");
        let mut added = layer(&format!("Adjustment {i}"), None);
        added.adjustment = Some(adjustment.clone());
        added.opacity = 0.6;
        added.mask = Some(PsdMask {
            left: 3,
            top: 4,
            width: 2,
            height: 2,
            values: vec![255, 128, 64, 0],
        });
        image.layers.push(added);
    }
    let psd = to_psd(&image, &PsdSettings::default()).unwrap();
    let read = import_bytes(&psd.bytes, None, &ImportOptions::default()).unwrap();
    assert_eq!(read.layers.len(), all.len() + 1);
    for (got, want) in read.layers[1..].iter().zip(&all) {
        let LayerKind::Adjustment(adjustment) = &got.kind else {
            panic!("an adjustment layer for {want:?}, not {:?}", got.kind)
        };
        assert_eq!(adjustment, want);
        assert!((got.opacity - 0.6).abs() < 0.01);
        let mask = got.mask.as_ref().unwrap();
        assert_eq!(mask.default_value, 0);
        assert_eq!(mask.data, [255, 128, 64, 0]);
        assert_eq!((mask.x, mask.y, mask.width, mask.height), (3, 4, 2, 2));
    }
}

#[test]
fn adjustments_photoshop_cannot_hold_are_refused() {
    let none = [
        Adjustment::Temperature {
            temperature: 20.0,
            tint: 0.0,
        },
        Adjustment::BrightnessContrast {
            brightness: 0.0,
            contrast: -80.0,
        },
        Adjustment::Curves {
            rgb: vec![(128.0, 30.0)],
            red: Vec::new(),
            green: Vec::new(),
            blue: Vec::new(),
        },
        Adjustment::Exposure {
            exposure: f32::NAN,
            offset: 0.0,
            gamma: 1.0,
        },
    ];
    for adjustment in none {
        assert!(!psd_can_adjust(&adjustment), "{adjustment:?}");
        let mut image = sample([255, 255, 255, 255]);
        image.layers[0].adjustment = Some(adjustment);
        assert!(to_psd(&image, &PsdSettings::default()).is_err());
    }
}

#[test]
fn words_with_their_own_font_and_color_come_back_as_runs() {
    let span = |chars, font: &str, color| PsdSpan {
        chars,
        font: font.into(),
        color,
    };
    let mut title = layer("Sale", Some(solid(10, 8, [0, 0, 0, 255])));
    title.text = Some(PsdText {
        content: "Big 🎉 sale\ntoday".into(),
        font: "Inter-Regular".into(),
        size: 24.0,
        leading: 30.0,
        tracking: 0.0,
        underline: false,
        strikethrough: false,
        color: [10, 20, 30],
        align: PsdAlign::Left,
        transform: [1.0, 0.0, 0.0, 1.0, 0.0, 24.0],
        // "Big ", "🎉 sale" in bold red, then the rest as the layer is.
        spans: vec![
            span(4, "Inter-Regular", [10, 20, 30]),
            span(6, "Inter-Bold", [200, 0, 0]),
        ],
    });
    let mut image = sample([255, 255, 255, 255]);
    image.layers = vec![title];
    let settings = PsdSettings {
        editable_text: true,
        ..PsdSettings::default()
    };
    let psd = to_psd(&image, &settings).unwrap();
    let read = import_bytes(&psd.bytes, None, &ImportOptions::default()).unwrap();
    let LayerKind::Text(text) = &read.layers[0].kind else {
        panic!("editable text, not {:?}", read.layers[0].kind)
    };
    let runs: Vec<_> = text
        .runs
        .iter()
        .map(|r| {
            let color = r.style.color.unwrap();
            (
                &text.content[r.start..r.end],
                r.style.postscript_name.as_deref().unwrap(),
                [color.r, color.g, color.b],
            )
        })
        .collect();
    assert_eq!(
        runs,
        [
            ("Big ", "Inter-Regular", [10, 20, 30]),
            ("🎉 sale", "Inter-Bold", [200, 0, 0]),
            ("\ntoday", "Inter-Regular", [10, 20, 30]),
        ]
    );
}

#[test]
fn layer_effects_are_written_as_layer_styles() {
    let shadow = LayerEffect::DropShadow(Default::default());
    let styled = |effects: Vec<LayerEffect>| {
        let mut image = sample([10, 120, 90, 255]);
        image.layers[1].effects = effects;
        to_psd(&image, &PsdSettings::default())
    };
    let has = |bytes: &[u8], key: &[u8]| bytes.windows(key.len()).any(|w| w == key);

    let one = styled(vec![shadow.clone()]).unwrap();
    assert!(has(&one.bytes, b"8BIMlfx2") && has(&one.bytes, b"DrSh"));
    assert!(
        one.notes
            .iter()
            .any(|n| n.message.contains("layer effects"))
    );
    // Two of a kind go in a list, under the block that has lists.
    let two = styled(vec![shadow.clone(), shadow]).unwrap();
    assert!(has(&two.bytes, b"8BIMlmfx") && has(&two.bytes, b"dropShadowMulti"));

    // Photoshop sizes stop at 250 pixels, and it has one bevel to a layer.
    let wide = raster_tools::effects::StrokeStyle {
        width: 300.0,
        ..Default::default()
    };
    let bevel = LayerEffect::BevelEmboss(Default::default());
    for effects in [vec![LayerEffect::Stroke(wide)], vec![bevel.clone(), bevel]] {
        assert!(!psd_can_style(&effects));
        assert!(styled(effects).is_err());
    }
    assert!(!psd_can_style(&[]));
}

#[test]
fn folders_are_written_around_their_layers() {
    let folder = |name: &str, layers, visible| PsdFolder {
        opacity: 1.0,
        blend: None,
        name: name.into(),
        layers,
        visible,
    };
    let mut image = sample([10, 120, 90, 255]);
    image.folders = vec![
        folder("Dentro", 1..2, true),
        folder("Fora ☕", 1..3, false),
        // These cross the others or the end, so they are left out.
        folder("crossing", 2..4, true),
        folder("past the end", 3..9, true),
    ];
    let psd = to_psd(&image, &PsdSettings::default()).unwrap();
    let read = import_bytes(&psd.bytes, None, &ImportOptions::default()).unwrap();

    let [back, outer, last] = &read.layers[..] else {
        panic!("{} layers", read.layers.len());
    };
    assert_eq!(last.name, "Empty");
    assert_eq!(back.name, "Background");
    assert_eq!((outer.name.as_str(), outer.visible), ("Fora ☕", false));
    let LayerKind::Group(group) = &outer.kind else {
        panic!("not a folder");
    };
    assert!(group.pass_through);
    let names: Vec<_> = group.children.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Dentro", "Shine"]);
    let LayerKind::Group(inner) = &group.children[0].kind else {
        panic!("not a folder");
    };
    assert_eq!(inner.children[0].name, "Selo de café ☕");
}
