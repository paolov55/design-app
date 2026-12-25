//! One ZIP of the files an export wrote, ready to send to someone.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tandem_i18n::trf;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// A new file called after the design, never replacing one that is there.
fn create(folder: &Path, stem: &str) -> io::Result<(PathBuf, File)> {
    let stem: String = stem
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let mut number = 1;
    loop {
        let name = match number {
            1 => format!("{stem}.zip"),
            n => trf!("{stem} {n}.zip", stem, n),
        };
        let path = folder.join(name);
        match File::create_new(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && number < 1000 => number += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Packs `files`, each a name in the ZIP and where it is on disk.
pub(super) fn zip_files(
    folder: &Path,
    stem: &str,
    files: &[(&str, &Path)],
) -> Result<PathBuf, String> {
    let (path, file) = create(folder, stem).map_err(|e| e.to_string())?;
    let pack = || -> Result<(), String> {
        let mut zip = ZipWriter::new(file);
        for (name, from) in files {
            // Pictures are compressed already; packing them again only takes time.
            let squeezed = ["png", "jpg", "webp", "gif", "avif", "tif"]
                .iter()
                .any(|ext| name.to_ascii_lowercase().ends_with(&format!(".{ext}")));
            let method = if squeezed {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            let options = SimpleFileOptions::default().compression_method(method);
            zip.start_file(*name, options).map_err(|e| e.to_string())?;
            let bytes = std::fs::read(from).map_err(|e| trf!("{name}: {e}", name, e))?;
            zip.write_all(&bytes).map_err(|e| e.to_string())?;
        }
        zip.finish().map_err(|e| e.to_string())?;
        Ok(())
    };
    match pack() {
        Ok(()) => Ok(path),
        Err(why) => {
            // Half a ZIP is of no use to anyone.
            let _ = std::fs::remove_file(&path);
            Err(why)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn the_files_come_back_out_and_nothing_is_replaced() {
        let folder = std::env::temp_dir().join(format!("tandem-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("print")).unwrap();
        std::fs::write(folder.join("Feed.png"), b"not really a png").unwrap();
        std::fs::write(folder.join("print/Feed.svg"), "<svg/>".repeat(100)).unwrap();
        let (png, svg) = (folder.join("Feed.png"), folder.join("print/Feed.svg"));
        let files = [
            ("Feed.png", png.as_path()),
            ("print/Feed.svg", svg.as_path()),
        ];

        let first = zip_files(&folder, "Sale: 50%/off", &files).unwrap();
        assert_eq!(first, folder.join("Sale- 50%-off.zip"));
        let second = zip_files(&folder, "Sale: 50%/off", &files).unwrap();
        assert_eq!(second, folder.join("Sale- 50%-off 2.zip"));

        let mut zip = zip::ZipArchive::new(File::open(first).unwrap()).unwrap();
        assert_eq!(zip.len(), 2);
        let mut text = String::new();
        zip.by_name("print/Feed.svg")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "<svg/>".repeat(100));

        // A file that cannot be read leaves no half-made ZIP behind.
        let missing = folder.join("gone.png");
        assert!(zip_files(&folder, "broken", &[("gone.png", missing.as_path())]).is_err());
        assert!(!folder.join("broken.zip").exists());
        let _ = std::fs::remove_dir_all(folder);
    }
}
