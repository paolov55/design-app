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
