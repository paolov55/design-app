use design_import::*;
use image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use std::io::Cursor;

fn encode(img: impl Into<image::DynamicImage>, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    img.into().write_to(&mut out, format).unwrap();
    out.into_inner()
}

#[test]
fn every_listed_format_opens_as_one_image_layer() {
    let rgba = RgbaImage::from_pixel(3, 2, Rgba([200, 100, 50, 255]));
    let rgb = RgbImage::from_pixel(3, 2, Rgb([200, 100, 50]));
    let files = [
        (encode(rgba.clone(), ImageFormat::Png), SourceFormat::Png),
        (encode(rgb.clone(), ImageFormat::Jpeg), SourceFormat::Jpeg),
        (encode(rgba.clone(), ImageFormat::Gif), SourceFormat::Gif),
        (encode(rgba.clone(), ImageFormat::WebP), SourceFormat::WebP),
        (encode(rgba.clone(), ImageFormat::Tiff), SourceFormat::Tiff),
        (encode(rgb, ImageFormat::Bmp), SourceFormat::Bmp),
    ];
    for (data, format) in files {
        assert_eq!(detect_format(&data), Some(format));
        let doc = import_bytes(&data, Some("photo"), &ImportOptions::default()).unwrap();
        assert_eq!((doc.width, doc.height), (3.0, 2.0), "{format:?}");
        assert_eq!(doc.layers[0].name, "photo");
        let LayerKind::Image(image) = &doc.layers[0].kind else {
            panic!()
        };
        assert_eq!(image.rgba.len(), 24);
        assert!(image.rgba[0].abs_diff(200) < 5, "{format:?}");
    }
}

#[test]
fn unknown_and_truncated_data_are_errors() {
    let options = ImportOptions::default();
    assert!(matches!(
        import_bytes(b"hello", None, &options),
        Err(ImportError::UnsupportedFormat)
    ));
    let png = encode(RgbaImage::new(8, 8), ImageFormat::Png);
    assert!(matches!(
        import_bytes(&png[..20], None, &options),
        Err(ImportError::Malformed(_))
    ));
}

#[test]
fn losses_are_reported() {
    let deep = image::ImageBuffer::<Rgb<u16>, _>::from_pixel(2, 2, Rgb([1000u16, 2000, 3000]));
    let doc = import_bytes(
        &encode(deep, ImageFormat::Png),
        None,
        &ImportOptions::default(),
    )
    .unwrap();
    assert_eq!(doc.warnings[0].code, "image.bit-depth");
}

fn assert_near(got: &[u8], want: [u8; 3]) {
    assert!(
        got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 2),
        "{got:?} is not {want:?}"
    );
}

#[test]
fn an_embedded_profile_is_applied() {
    let icc = moxcms::ColorProfile::new_display_p3().encode().unwrap();
    let mut png = Vec::new();
    let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
    image::ImageEncoder::set_icc_profile(&mut encoder, icc).unwrap();
    image::ImageEncoder::write_image(
        encoder,
        &[200, 100, 50, 255],
        1,
        1,
        image::ExtendedColorType::Rgba8,
    )
    .unwrap();

    let doc = import_bytes(&png, None, &ImportOptions::default()).unwrap();
    let LayerKind::Image(image) = &doc.layers[0].kind else {
        panic!()
    };
    assert_near(&image.rgba[..3], [215, 93, 32]);
    assert_eq!(image.rgba[3], 255);
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
}

/// The fixture holds patches of cyan, magenta, black and a brown, with a
/// press profile (CC0, from saucecontrol's Compact-ICC-Profiles). The expected
/// colors are what LittleCMS makes of them.
#[test]
fn cmyk_jpegs_are_converted_through_their_profile() {
    let doc = import_bytes(
        include_bytes!("fixtures/cmyk.jpg"),
        None,
        &ImportOptions::default(),
    )
    .unwrap();
    let LayerKind::Image(image) = &doc.layers[0].kind else {
        panic!()
    };
    let patch = |n: usize| &image.rgba[(4 * image.width as usize + n * 8 + 4) * 4..][..3];
    assert_near(patch(0), [0, 174, 239]);
    assert_near(patch(1), [236, 0, 140]);
    assert_near(patch(2), [35, 31, 32]);
    assert_near(patch(3), [173, 123, 77]);
    assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
}
