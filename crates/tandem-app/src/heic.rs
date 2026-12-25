//! HEIC photos, as iPhones take them, and AVIF pictures. They are read with the
//! codecs that come with macOS or Windows and handed on as JPEG or PNG.

use std::path::Path;

/// What a picture the app cannot decode itself is turned into.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Into {
    /// HEIC holds photos.
    Jpeg,
    /// AVIF pictures are often see-through, which JPEG would lose.
    Png,
}

fn converted_into(path: &Path) -> Option<Into> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "heic" | "heif" => Some(Into::Jpeg),
        "avif" => Some(Into::Png),
        _ => None,
    }
}

/// Whether the system's codecs are needed to read this picture.
pub fn needs_system_codec(path: &Path) -> bool {
    converted_into(path).is_some()
}

/// The picture in a file, in a form the app can decode.
pub fn read_picture(path: &Path) -> Result<Vec<u8>, String> {
    match converted_into(path) {
        Some(into) => convert(path, into),
        None => std::fs::read(path).map_err(|e| e.to_string()),
    }
}

/// Runs a converter that writes the picture to the file it is given.
#[cfg(any(windows, target_os = "macos"))]
fn through(converter: impl FnOnce(&Path) -> std::process::Command) -> Option<Vec<u8>> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let out = std::env::temp_dir().join(format!(
        "kinwell-photo-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let done = converter(&out).output().is_ok_and(|o| o.status.success());
    let data = done.then(|| std::fs::read(&out).ok()).flatten();
    let _ = std::fs::remove_file(&out);
    data.filter(|d| !d.is_empty())
}

#[cfg(target_os = "macos")]
fn convert(path: &Path, into: Into) -> Result<Vec<u8>, String> {
    use tandem_i18n::tr;
    /// iPhone photos are in Display P3, which the app does not manage.
    const SRGB: &str = "/System/Library/ColorSync/Profiles/sRGB Profile.icc";
    through(|out| {
        let mut sips = std::process::Command::new("/usr/bin/sips");
        match into {
            Into::Jpeg => sips.args(["-s", "format", "jpeg", "-s", "formatOptions", "92"]),
            Into::Png => sips.args(["-s", "format", "png"]),
        };
        sips.args(["-m", SRGB]).arg(path).arg("--out").arg(out);
        sips
    })
    .ok_or_else(|| tr("This photo could not be read.").into())
}

#[cfg(windows)]
fn convert(path: &Path, into: Into) -> Result<Vec<u8>, String> {
    use std::os::windows::process::CommandExt;
    use tandem_i18n::tr;
    /// Keeps a console window from flashing up.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // The paths travel in the environment, so nothing in a file name is run.
    const SCRIPT: &str = include_str!("heic.ps1");
    through(|out| {
        let mut shell = std::process::Command::new("powershell");
        shell
            .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
            .env("KINWELL_FROM", path)
            .env("KINWELL_TO", out)
            .env("KINWELL_PNG", if into == Into::Png { "1" } else { "" })
            .creation_flags(CREATE_NO_WINDOW);
        shell
    })
    .ok_or_else(|| {
        match into {
            Into::Jpeg => tr(
                "This photo could not be read. Windows needs the HEIF and HEVC \
                extensions from the Microsoft Store.",
            ),
            Into::Png => tr(
                "This photo could not be read. Windows needs the HEIF and AV1 \
                extensions from the Microsoft Store.",
            ),
        }
        .into()
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn convert(_: &Path, _: Into) -> Result<Vec<u8>, String> {
    Err(tandem_i18n::tr("This photo could not be read.").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_pictures_are_read_as_they_are() {
        assert_eq!(converted_into(Path::new("a/IMG_1.HEIC")), Some(Into::Jpeg));
        assert!(needs_system_codec(Path::new("a/logo.avif")));
        assert!(!needs_system_codec(Path::new("a/heic.jpg")));
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert_eq!(read_picture(&file).unwrap(), std::fs::read(&file).unwrap());
    }

    /// A 128 × 64 photo taken sideways, with its rotation stored both ways,
    /// as iPhones do.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_heic_photo_comes_out_upright() {
        let path = std::env::temp_dir().join(format!("kinwell-test-{}.heic", std::process::id()));
        std::fs::write(&path, include_bytes!("heic-test.heic")).unwrap();
        let data = read_picture(&path);
        std::fs::remove_file(&path).unwrap();
        let photo = tandem_core::Asset::decode("photo", data.unwrap()).unwrap();
        assert_eq!((photo.width(), photo.height()), (64, 128));
    }

    /// Its right half is see-through, which must survive.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_avif_picture_keeps_its_see_through_parts() {
        let path = std::env::temp_dir().join(format!("kinwell-test-{}.avif", std::process::id()));
        std::fs::write(&path, include_bytes!("avif-test.avif")).unwrap();
        let data = read_picture(&path);
        std::fs::remove_file(&path).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(data.unwrap()))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((frame.width, frame.height), (64, 32));
        assert_eq!(frame.color_type, png::ColorType::Rgba);
        let bytes = frame.line_size / 64;
        // The alpha of the first and last pixel of the top row.
        assert_eq!(pixels[bytes - 1], 255);
        assert_eq!(pixels[64 * bytes - 1], 0);
    }

    /// GitHub's Windows has no HEVC codec, but its decoder tells pictures
    /// apart by their contents, so a PNG goes through the same steps.
    #[cfg(windows)]
    #[test]
    fn the_windows_decoder_is_reached() {
        let path = std::env::temp_dir().join(format!("kinwell test {}.heic", std::process::id()));
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 3, 2);
            encoder.set_color(png::ColorType::Rgb);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[200; 18]).unwrap();
        }
        std::fs::write(&path, png).unwrap();
        let data = read_picture(&path);
        std::fs::remove_file(&path).unwrap();
        let photo = tandem_core::Asset::decode("photo", data.unwrap()).unwrap();
        assert_eq!((photo.width(), photo.height()), (3, 2));
    }
}
