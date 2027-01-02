//! What a picture file says about the photo, such as where it was taken, the
//! camera and its owner. A picture placed as it is into an export goes there
//! without any of it. The pixels are not encoded again.

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The PNG or JPEG file with only what is needed to draw it. None when the file
/// cannot be followed to its end: use its pixels then, never the file.
pub fn without_metadata(data: &[u8]) -> Option<Vec<u8>> {
    if data.starts_with(PNG) {
        png(data)
    } else if data.starts_with(&[0xFF, 0xD8]) {
        jpeg(data)
    } else {
        None
    }
}

/// Keeps the chunks that say how the pixels look. Text, EXIF, dates and private
/// chunks are left out, and so is anything after the end of the picture.
fn png(data: &[u8]) -> Option<Vec<u8>> {
    const KEPT: [&[u8; 4]; 14] = [
        b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"cHRM", b"gAMA", b"iCCP", b"sBIT", b"sRGB",
        b"cICP", b"bKGD", b"pHYs", b"hIST",
    ];
    let mut out = PNG.to_vec();
    let mut at = PNG.len();
    loop {
        let head = data.get(at..at + 8)?;
        let length = u32::from_be_bytes(head[..4].try_into().ok()?) as usize;
        // Length, kind, content and checksum.
        let end = at.checked_add(length.checked_add(12)?)?;
        let chunk = data.get(at..end)?;
        let kind = &head[4..];
        if KEPT.iter().any(|k| k.as_slice() == kind) {
            out.extend_from_slice(chunk);
        }
        if kind == b"IEND" {
            return Some(out);
        }
        at = end;
    }
}

/// Keeps what decoding needs, the JFIF header, the colour profile and Adobe's
/// note on how colours are stored. Comments and every other application segment
/// are left out, as are the further pictures some phones add after the first.
fn jpeg(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0xFF, 0xD8];
    let mut at = 2;
    loop {
        if *data.get(at)? != 0xFF {
            return None;
        }
        // A marker may be padded with more 0xFF bytes.
        while *data.get(at + 1)? == 0xFF {
            at += 1;
        }
        let marker = data[at + 1];
        match marker {
            // The end of the picture.
            0xD9 => {
                out.extend([0xFF, 0xD9]);
                return Some(out);
            }
            // Markers that stand alone.
            0x01 | 0xD0..=0xD7 => {
                out.extend([0xFF, marker]);
                at += 2;
                continue;
            }
            0x00 | 0xD8 => return None,
            _ => {}
        }
        let length = u16::from_be_bytes([*data.get(at + 2)?, *data.get(at + 3)?]) as usize;
        if length < 2 {
            return None;
        }
        let end = at + 2 + length;
        let segment = data.get(at..end)?;
        let content = &segment[4..];
        let kept = match marker {
            0xE0 => content.starts_with(b"JFIF\0"),
            0xE2 => content.starts_with(b"ICC_PROFILE\0"),
            0xEE => content.starts_with(b"Adobe"),
            0xE1..=0xEF | 0xFE => false,
            _ => true,
        };
        if kept {
            out.extend_from_slice(segment);
        }
        at = end;
        if marker == 0xDA {
            // The compressed picture runs up to the next real marker: 0xFF
            // followed by zero or a restart marker is part of it.
            let from = at;
            while !(*data.get(at)? == 0xFF && !matches!(*data.get(at + 1)?, 0 | 0xD0..=0xD7)) {
                at += 1;
            }
            out.extend_from_slice(&data[from..at]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn picture(format: image::ImageFormat) -> Vec<u8> {
        let pixels = image::RgbImage::from_fn(32, 24, |x, y| {
            image::Rgb([(x * 8) as u8, (y * 10) as u8, 90])
        });
        let mut out = Cursor::new(Vec::new());
        pixels.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn pixels(data: &[u8]) -> Vec<u8> {
        image::load_from_memory(data)
            .unwrap()
            .into_rgb8()
            .into_raw()
    }

    fn says_where(data: &[u8]) -> bool {
        data.windows(6).any(|w| w == b"secret")
    }

    fn segment(marker: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, marker];
        out.extend((content.len() as u16 + 2).to_be_bytes());
        out.extend(content);
        out
    }

    #[test]
    fn a_jpeg_loses_what_it_says_and_keeps_its_pixels() {
        let plain = picture(image::ImageFormat::Jpeg);
        let mut photo = plain[..2].to_vec();
        photo.extend(segment(0xE1, b"Exif\0\0secret place"));
        photo.extend(segment(0xE1, b"http://ns.adobe.com/xap/1.0/\0secret name"));
        photo.extend(segment(0xED, b"Photoshop 3.0\0secret caption"));
        photo.extend(segment(0xFE, b"secret comment"));
        photo.extend(segment(0xE2, b"MPF\0secret"));
        photo.extend(segment(0xE2, b"ICC_PROFILE\0\x01\x01colours"));
        photo.extend(&plain[2..]);
        // A second picture with its own data, as some phones add.
        photo.extend(b"\xFF\xD8secret\xFF\xD9");

        let clean = without_metadata(&photo).unwrap();
        assert!(!says_where(&clean));
        assert!(clean.windows(11).any(|w| w == b"ICC_PROFILE"));
        assert!(clean.ends_with(&[0xFF, 0xD9]));
        assert_eq!(pixels(&clean), pixels(&plain));
        assert_eq!(without_metadata(&clean), Some(clean.clone()));
    }

    #[test]
    fn a_png_loses_what_it_says_and_keeps_its_pixels() {
        let plain = picture(image::ImageFormat::Png);
        // After the signature and IHDR, which is always first.
        let (start, rest) = plain.split_at(8 + 25);
        let mut photo = start.to_vec();
        for kind in [b"tEXt", b"eXIf", b"iTXt", b"prVt"] {
            photo.extend(6u32.to_be_bytes());
            photo.extend(kind);
            photo.extend(b"secret");
            photo.extend([0; 4]);
        }
        photo.extend(rest);
        photo.extend(b"secret");

        let clean = without_metadata(&photo).unwrap();
        assert!(!says_where(&clean));
        assert_eq!(pixels(&clean), pixels(&plain));
    }

    #[test]
    fn a_file_that_cannot_be_followed_is_not_used() {
        for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
            let whole = picture(format);
            for cut in [2, 9, whole.len() / 2, whole.len() - 1] {
                assert_eq!(without_metadata(&whole[..cut]), None, "{format:?} {cut}");
            }
        }
        assert_eq!(without_metadata(b"GIF89a"), None);
    }
}
