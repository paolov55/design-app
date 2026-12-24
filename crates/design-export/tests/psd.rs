//! PSD files are read back with `design-import`, the reader the app uses.

mod common;

use common::solid;
use design_export::{
    Artboard, ExportRequest, LayeredImage, Output, OutputSpec, PsdAlign, PsdBlend, PsdLayer,
    PsdSettings, PsdText, Raster, export, to_psd,
};
use design_import::{BlendMode, ImportOptions, LayerKind, import_bytes};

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
        color: [10, 20, 30],
        align: PsdAlign::Center,
        transform: [1.0, 0.0, 0.0, 1.0, 20.0, 12.0],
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
    let color = style.color.unwrap();
    assert_eq!((color.r, color.g, color.b), (10, 20, 30));
}
