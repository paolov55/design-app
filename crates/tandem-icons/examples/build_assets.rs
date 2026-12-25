//! Regenerates `app-icon/png/`, `kinwell.ico`, `kinwell.icns` and the document icons
//! from the SVG sources: `cargo run --features raster --example build_assets`.

use std::{fs, io::Write, path::Path};

use resvg::{tiny_skia, usvg};

fn png(svg: &str, size: u32) -> Vec<u8> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).expect("valid SVG");
    let mut pixmap = tiny_skia::Pixmap::new(size, size).unwrap();
    let scale = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().unwrap()
}

/// ICO with PNG-compressed entries (supported since Windows Vista).
fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0];
    out.extend((images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, data) in images {
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend([side, side, 0, 0, 1, 0, 32, 0]);
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in images {
        out.extend(data);
    }
    out
}

fn icns(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (tag, data) in entries {
        body.write_all(tag.as_bytes()).unwrap();
        body.extend((data.len() as u32 + 8).to_be_bytes());
        body.extend(data);
    }
    let mut out = b"icns".to_vec();
    out.extend((body.len() as u32 + 8).to_be_bytes());
    out.extend(body);
    out
}

fn main() -> std::io::Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("app-icon");
    fs::create_dir_all(dir.join("png"))?;
    let read = |name: &str| fs::read_to_string(dir.join(name));
    let large = read("kinwell.svg")?;
    let mac = read("kinwell-mac.svg")?;
    let doc = read("kinwell-document.svg")?;
    let small = [16, 20, 24, 32].map(|s| (s, read(&format!("kinwell-{s}.svg")).unwrap()));
    // Whole multiples of a hand-fitted drawing stay on the pixel grid.
    let fitted = |size: u32| -> Option<&str> {
        let base = match size {
            16 | 20 | 24 | 32 => size,
            40 => 20,
            48 => 24,
            64 => 32,
            _ => return None,
        };
        small
            .iter()
            .find(|(s, _)| *s == base)
            .map(|(_, svg)| svg.as_str())
    };
    let windows = |size: u32| png(fitted(size).unwrap_or(&large), size);
    // macOS keeps its margin from 64 px up; below that the fitted drawings read better.
    let apple = |size: u32| match size {
        16 | 32 => png(fitted(size).unwrap(), size),
        _ => png(&mac, size),
    };

    let sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256];
    fs::write(
        dir.join("kinwell.ico"),
        ico(&sizes.map(|s| (s, windows(s)))),
    )?;
    fs::write(
        dir.join("kinwell-document.ico"),
        ico(&[16, 32, 48, 256].map(|s| (s, png(&doc, s)))),
    )?;
    for s in [16, 32, 48, 64, 128, 256, 512, 1024] {
        fs::write(dir.join(format!("png/kinwell-{s}.png")), windows(s))?;
    }
    fs::write(dir.join("png/kinwell-mac-1024.png"), apple(1024))?;

    let tags = [
        ("icp4", 16),
        ("icp5", 32),
        ("ic11", 32),
        ("ic12", 64),
        ("ic07", 128),
        ("ic13", 256),
        ("ic08", 256),
        ("ic14", 512),
        ("ic09", 512),
        ("ic10", 1024),
    ];
    fs::write(
        dir.join("kinwell.icns"),
        icns(&tags.map(|(t, s)| (t, apple(s)))),
    )?;
    fs::write(
        dir.join("kinwell-document.icns"),
        icns(&tags.map(|(t, s)| (t, png(&doc, s)))),
    )?;
    Ok(())
}
