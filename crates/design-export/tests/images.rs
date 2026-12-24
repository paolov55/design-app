mod common;

use common::*;
use design_export::*;

fn decode_png(bytes: &[u8]) -> (png::ColorType, u32, u32, Vec<u8>, bool) {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().unwrap();
    let srgb = reader.info().srgb.is_some();
    let stored = reader.info().color_type;
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut buf).unwrap();
    buf.truncate(frame.buffer_size());
    (stored, frame.width, frame.height, buf, srgb)
}

fn webp_pixels(bytes: &[u8]) -> (u32, u32, Vec<u8>, Option<Vec<u8>>) {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).unwrap();
    let (w, h) = decoder.dimensions();
    let icc = decoder.icc_profile().unwrap();
    let mut buf = vec![0; decoder.output_buffer_size().unwrap()];
    decoder.read_image(&mut buf).unwrap();
    (w, h, buf, icc)
}

#[test]
fn png_keeps_every_pixel_and_is_tagged_srgb() {
    let source = noise(31, 17);
    let out = encode_image(&source, &ImageSettings::png()).unwrap();
    let (stored, w, h, pixels, srgb) = decode_png(&out.bytes);
    assert_eq!((w, h, srgb), (31, 17, true));
    assert_eq!(
        stored,
        png::ColorType::Rgb,
        "opaque images drop the alpha channel"
    );
    assert_eq!(pixels, source.data());
}

#[test]
fn flat_art_uses_a_palette_without_loss() {
    let mut data = [255, 0, 0, 255].repeat(100 * 50);
    data.extend([0, 0, 255, 128].repeat(100 * 50));
    let source = Raster::from_rgba8(100, 100, data).unwrap();
    let out = encode_image(&source, &ImageSettings::png()).unwrap();
    let (stored, _, _, pixels, _) = decode_png(&out.bytes);
    assert_eq!(stored, png::ColorType::Indexed);
    assert_eq!(pixels, source.data());
    assert!(out.reduced_colors.is_none());
}

#[test]
fn png_records_dpi() {
    let settings = ImageSettings {
        dpi: Some(300.0),
        ..ImageSettings::png()
    };
    let out = encode_image(&solid(4, 4, [1, 2, 3, 255]), &settings).unwrap();
    let reader = png::Decoder::new(std::io::Cursor::new(&out.bytes))
        .read_info()
        .unwrap();
    assert_eq!(reader.info().pixel_dims.unwrap().xppu, 11811);
}

#[test]
fn jpg_says_it_dropped_transparency_and_fills_with_the_matte() {
    let settings = ImageSettings {
        matte: [0, 128, 0],
        ..ImageSettings::jpeg(95)
    };
    let out = encode_image(&solid(16, 16, [255, 0, 0, 0]), &settings).unwrap();
    assert!(
        out.notes
            .iter()
            .any(|n| n.kind == NoteKind::Transparency && n.severity == Severity::Lost)
    );
    let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(&out.bytes));
    let pixels = decoder.decode().unwrap();
    assert!(
        pixels[0] < 8 && (120..136).contains(&pixels[1]) && pixels[2] < 8,
        "{:?}",
        &pixels[..3]
    );
    assert!(decoder.icc_profile().is_some());
}

#[test]
fn opaque_jpg_has_no_transparency_note() {
    let out = encode_image(&solid(8, 8, [9, 9, 9, 255]), &ImageSettings::jpeg(90)).unwrap();
    assert!(out.notes.is_empty(), "{:?}", out.notes);
}

#[test]
fn size_target_lowers_quality_only_as_far_as_needed() {
    let source = noise(200, 200);
    let full = encode_image(&source, &ImageSettings::jpeg(95)).unwrap();
    let limit = full.bytes.len() as u64 * 7 / 10;
    for settings in [ImageSettings::jpeg(95), ImageSettings::webp(95)] {
        let settings = ImageSettings {
            max_bytes: Some(limit),
            min_quality: 1,
            ..settings
        };
        let out = encode_image(&source, &settings).unwrap();
        assert!(
            out.met_target && out.bytes.len() as u64 <= limit,
            "{:?}",
            settings.format
        );
        assert_eq!((out.width, out.height), (200, 200));
    }
}

#[test]
fn size_target_shrinks_only_when_allowed() {
    let source = noise(300, 200);
    let settings = ImageSettings {
        max_bytes: Some(4_000),
        ..ImageSettings::jpeg(90)
    };
    let kept = encode_image(&source, &settings).unwrap();
    assert!(!kept.met_target);
    assert_eq!((kept.width, kept.quality), (300, Some(40)));
    assert!(
        kept.notes
            .iter()
            .any(|n| n.kind == NoteKind::SizeTarget && n.severity == Severity::Lost)
    );

    let shrunk = encode_image(
        &source,
        &ImageSettings {
            allow_downscale: true,
            ..settings
        },
    )
    .unwrap();
    assert!(shrunk.met_target, "{} bytes", shrunk.bytes.len());
    assert!(shrunk.width < 300);
    assert!(shrunk.notes.iter().any(|n| n.kind == NoteKind::Resolution));
}

#[test]
fn png_size_target_reduces_colors() {
    let noisy = noise(64, 64);
    let limit = encode_image(&noisy, &ImageSettings::png())
        .unwrap()
        .bytes
        .len() as u64
        * 2
        / 3;
    let out = encode_image(
        &noisy,
        &ImageSettings {
            max_bytes: Some(limit),
            ..ImageSettings::png()
        },
    )
    .unwrap();
    assert!(out.met_target);
    assert!(out.reduced_colors.is_some());
}

#[test]
fn lossless_webp_round_trips_with_alpha_and_profile() {
    let mut data = noise(20, 10).data().to_vec();
    data.chunks_exact_mut(4).step_by(3).for_each(|p| p[3] = 100);
    let source = Raster::from_rgba8(20, 10, data).unwrap();
    let settings = ImageSettings {
        lossless: true,
        ..ImageSettings::webp(80)
    };
    let out = encode_image(&source, &settings).unwrap();
    let (w, h, pixels, icc) = webp_pixels(&out.bytes);
    assert_eq!((w, h), (20, 10));
    assert_eq!(pixels, source.data());
    assert!(icc.is_some());
}

#[test]
fn lossy_webp_with_and_without_alpha_stays_readable() {
    for alpha in [255u8, 90] {
        for color in [ColorProfile::Srgb, ColorProfile::Untagged] {
            let tagged = color == ColorProfile::Srgb;
            let settings = ImageSettings {
                color,
                ..ImageSettings::webp(90)
            };
            let out = encode_image(&solid(33, 21, [200, 40, 40, alpha]), &settings).unwrap();
            let (w, h, pixels, icc) = webp_pixels(&out.bytes);
            assert_eq!((w, h, icc.is_some()), (33, 21, tagged));
            assert!(pixels[0].abs_diff(200) < 6);
            if alpha != 255 {
                assert_eq!(pixels[3], alpha);
            }
        }
    }
}

#[test]
fn display_p3_converts_the_numbers_not_the_color() {
    let settings = ImageSettings {
        color: ColorProfile::DisplayP3,
        ..ImageSettings::png()
    };
    let out = encode_image(&solid(2, 2, [255, 0, 0, 255]), &settings).unwrap();
    let (_, _, _, pixels, srgb) = decode_png(&out.bytes);
    assert!(!srgb);
    // sRGB red is about (234, 51, 35) in Display P3.
    assert!(
        pixels[0].abs_diff(234) <= 2 && pixels[1].abs_diff(51) <= 2 && pixels[2].abs_diff(35) <= 2,
        "{:?}",
        &pixels[..3]
    );
}

#[test]
fn a_broken_profile_is_an_error() {
    let color = ColorProfile::Custom {
        name: "junk".into(),
        icc: vec![1, 2, 3],
    };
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

#[test]
fn resizing_keeps_flat_color_and_makes_no_dark_fringe() {
    let flat = solid(40, 30, [10, 200, 90, 255]).resized(97, 13).unwrap();
    assert!(flat.data().chunks_exact(4).all(|p| p == [10, 200, 90, 255]));

    // Opaque white next to fully transparent black.
    let mut data = [255, 255, 255, 255].repeat(8);
    data.extend([0, 0, 0, 0].repeat(8));
    let edge = Raster::from_rgba8(8, 2, data)
        .unwrap()
        .resized(16, 16)
        .unwrap();
    assert!(
        edge.data()
            .chunks_exact(4)
            .filter(|p| p[3] > 0)
            .all(|p| p[0] > 250),
        "dark fringe"
    );
}

#[test]
fn premultiplied_input_is_undone() {
    let r = Raster::from_premultiplied_rgba8(1, 1, vec![64, 0, 128, 128]).unwrap();
    assert_eq!(r.data(), [128, 0, 255, 128]);
}

#[test]
fn bad_sizes_are_rejected() {
    assert!(Raster::from_rgba8(0, 1, vec![]).is_err());
    assert!(Raster::from_rgba8(2, 2, vec![0; 15]).is_err());
}

#[test]
fn tiny_images_survive_impossible_size_targets() {
    for settings in [
        ImageSettings::png(),
        ImageSettings::jpeg(90),
        ImageSettings::webp(90),
    ] {
        let settings = ImageSettings {
            max_bytes: Some(1),
            allow_downscale: true,
            ..settings
        };
        for source in [noise(1, 1), noise(3, 3), noise(40, 1)] {
            let out = encode_image(&source, &settings).unwrap();
            assert!(!out.met_target && !out.bytes.is_empty());
        }
    }
}

#[test]
fn tiff_keeps_every_pixel() {
    let settings = ImageSettings {
        format: ImageFormat::Tiff,
        dpi: Some(300.0),
        ..ImageSettings::default()
    };
    for alpha in [255, 90] {
        let raster = common::solid(37, 21, [200, 40, 90, alpha]);
        let file = encode_image(&raster, &settings).unwrap();
        let read = image::load_from_memory_with_format(&file.bytes, image::ImageFormat::Tiff)
            .unwrap()
            .to_rgba8();
        assert_eq!(read.dimensions(), (37, 21));
        assert_eq!(read.get_pixel(36, 20).0, [200, 40, 90, alpha]);
        assert!(file.notes.iter().all(|n| n.severity != Severity::Lost));
    }
}

#[test]
fn cmyk_tiff_says_when_transparency_is_filled() {
    // Needs a CMYK profile at hand, which not every machine has.
    let Ok(icc) = std::fs::read("/usr/share/color/icc/ghostscript/default_cmyk.icc") else {
        return;
    };
    let settings = ImageSettings {
        format: ImageFormat::Tiff,
        color: ColorProfile::Custom {
            name: "CMYK".into(),
            icc,
        },
        ..ImageSettings::default()
    };
    let file = encode_image(&common::solid(8, 8, [200, 40, 90, 90]), &settings).unwrap();
    assert!(file.notes.iter().any(|n| n.severity == Severity::Lost));
}

fn read_gif(bytes: &[u8]) -> image::RgbaImage {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Gif)
        .unwrap()
        .to_rgba8()
}

#[test]
fn gif_keeps_a_flat_picture_exactly() {
    let settings = ImageSettings {
        format: ImageFormat::Gif,
        ..ImageSettings::default()
    };
    let file = encode_image(&common::solid(30, 20, [200, 40, 90, 255]), &settings).unwrap();
    assert_eq!(
        read_gif(&file.bytes).get_pixel(29, 19).0,
        [200, 40, 90, 255]
    );
    assert!(file.reduced_colors.is_none() && file.notes.is_empty());

    let file = encode_image(&common::solid(8, 8, [200, 40, 90, 40]), &settings).unwrap();
    assert_eq!(read_gif(&file.bytes).get_pixel(0, 0).0[3], 0);
    assert!(file.notes.iter().any(|n| n.severity == Severity::Lost));
}

#[test]
fn gif_dithers_a_picture_with_many_colors() {
    let (w, h) = (128u32, 96u32);
    let data: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [(x * 2) as u8, (y * 2) as u8, (x + y) as u8, 255]
        })
        .collect();
    let raster = Raster::from_rgba8(w, h, data.clone()).unwrap();
    let settings = ImageSettings {
        format: ImageFormat::Gif,
        ..ImageSettings::default()
    };
    let file = encode_image(&raster, &settings).unwrap();
    assert_eq!(file.reduced_colors, Some(256));
    let read = read_gif(&file.bytes);
    // Close to the original on average, whatever the dots do.
    let off: u64 = read
        .as_raw()
        .iter()
        .zip(&data)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    assert!(off / (u64::from(w * h) * 3) < 8, "{off}");
}

#[test]
fn avif_is_written_and_a_size_limit_lowers_its_quality() {
    let mut settings = ImageSettings {
        format: ImageFormat::Avif,
        ..ImageSettings::default()
    };
    let raster = common::solid(64, 48, [200, 40, 90, 255]);
    let file = encode_image(&raster, &settings).unwrap();
    assert_eq!(&file.bytes[4..12], b"ftypavif");
    assert_eq!(file.quality, Some(90));

    settings.color = ColorProfile::DisplayP3;
    let converted = encode_image(&raster, &settings).unwrap();
    assert!(converted.notes.iter().any(|n| n.message.contains("sRGB")));

    settings.max_bytes = Some(1);
    settings.min_quality = 30;
    let small = encode_image(&raster, &settings).unwrap();
    assert_eq!(small.quality, Some(30));
    assert!(!small.met_target);
}
