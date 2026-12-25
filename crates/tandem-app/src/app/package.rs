//! "Package", as in Illustrator: one folder with everything a colleague needs to
//! carry on with a design. It holds the design, the pictures in it and the
//! fonts whose licence lets them be passed on, and says which ones it left out.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use tandem_core::{Document, LayerKind, TextEngine, io};
use tandem_i18n::{tr, trf};

use super::*;

/// What a font's own description says when anyone may pass the file on.
const OPEN_LICENCES: [&str; 6] = [
    "open font license",
    "openfontlicense.org",
    "scripts.sil.org/ofl",
    "apache license",
    "apache.org/licenses",
    "ubuntu font licence",
];

/// The name of the list of what is and isn't in the folder.
const NOTES: &str = "package-notes.txt";

#[derive(Debug, Default)]
pub(crate) struct Package {
    pub folder: PathBuf,
    pub pictures: usize,
    /// Families whose files are in the folder.
    pub fonts: Vec<String>,
    /// Families the colleague has to get, each with why.
    pub left_out: Vec<(String, String)>,
}

impl Package {
    pub fn summary(&self) -> String {
        let folder = self.folder.display();
        match self.left_out.len() {
            0 => trf!("Packaged into {folder}.", folder),
            count => trf!(
                "Packaged into {folder}. Fonts left out: {count}. See {file}.",
                folder,
                count,
                file = NOTES
            ),
        }
    }
}

/// `name` as a file name that Windows and macOS both take.
fn safe_name(name: &str, otherwise: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .take(80)
        .collect();
    let cleaned = cleaned.trim_matches([' ', '.']);
    // Windows keeps these for itself, with any extension.
    let first = cleaned.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&first.as_str())
        || (first.len() == 4
            && (first.starts_with("COM") || first.starts_with("LPT"))
            && first.ends_with(|c: char| c.is_ascii_digit()));
    match cleaned {
        "" => otherwise.to_string(),
        cleaned if reserved => format!("_{cleaned}"),
        cleaned => cleaned.to_string(),
    }
}

/// The extension of a picture, from its first bytes.
fn extension(data: &[u8]) -> &'static str {
    match data {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xff, 0xd8, ..] => "jpg",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "webp",
        [b'B', b'M', ..] => "bmp",
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => "tif",
        _ => "img",
    }
}

/// A name for `stem.extension` that `taken` lacks, whatever the case of letters.
fn unused(taken: &mut BTreeSet<String>, stem: &str, extension: &str) -> String {
    let mut name = format!("{stem}.{extension}");
    let mut number = 2;
    while !taken.insert(name.to_lowercase()) {
        name = format!("{stem} {number}.{extension}");
        number += 1;
    }
    name
}

/// Whether the font file says that it may be copied for someone else.
fn may_share(data: &[u8], index: u32) -> bool {
    let Ok(face) = ttf_parser::Face::parse(data, index) else {
        return false;
    };
    if face.permissions() == Some(ttf_parser::Permissions::Restricted) {
        return false;
    }
    // Copyright, licence text and licence address.
    face.names()
        .into_iter()
        .filter(|name| [0, 13, 14].contains(&name.name_id))
        .filter_map(|name| name.to_string())
        .any(|text| {
            let text = text.to_lowercase();
            OPEN_LICENCES.iter().any(|licence| text.contains(licence))
        })
}

/// A new folder in `parent`, never one that is already there.
fn new_folder(parent: &Path, stem: &str) -> Result<PathBuf, String> {
    let mut number = 1;
    loop {
        let name = match number {
            1 => format!("{stem} package"),
            n => format!("{stem} package {n}"),
        };
        let folder = parent.join(name);
        match fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && number < 1000 => {
                number += 1;
            }
            Err(e) => return Err(format!("{}: {e}", folder.display())),
        }
    }
}

fn write(path: PathBuf, data: &[u8]) -> Result<(), String> {
    fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))
}

fn subfolder(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let path = folder.join(name);
    fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// The families that any text of the design asks for.
fn families(doc: &Document) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for layer in doc.layers.iter().filter(|l| l.kind == LayerKind::Text) {
        let formats = doc.formats.iter().map(|f| layer.props(f.id));
        for props in formats.chain([layer.shared.clone()]) {
            found.extend(props.runs.iter().filter_map(|run| run.font.clone()));
            found.insert(props.font_family);
        }
    }
    found
}

pub(crate) fn package(
    doc: &Document,
    engine: &TextEngine,
    stem: &str,
    parent: &Path,
) -> Result<Package, String> {
    let stem = safe_name(stem, "design");
    let folder = new_folder(parent, &stem)?;
    let mut package = Package {
        folder: folder.clone(),
        ..Package::default()
    };
    let mut notes = Vec::new();

    // Only the pictures that a layer shows: ones replaced along the way stay
    // behind, both as files and inside the copy of the design.
    let layers: Vec<_> = doc.layers.iter().map(|l| l.id).collect();
    let mut copy = doc.clone();
    copy.assets = doc.copy(&layers).assets;
    // What was said while making it stays with the designer's own file.
    copy.comments.clear();
    copy.versions.clear();
    io::save(&copy, &folder.join(format!("{stem}.{}", io::EXTENSION)))?;

    let mut taken = BTreeSet::new();
    for asset in &copy.assets {
        let pictures = subfolder(&folder, "Pictures")?;
        let name = safe_name(&asset.0.name, "picture");
        let kind = extension(&asset.0.data);
        // The name often ends in the extension already.
        let stem = match name.rsplit_once('.') {
            Some((stem, end)) if end.len() <= 4 && !stem.is_empty() => stem,
            _ => &name,
        };
        write(pictures.join(unused(&mut taken, stem, kind)), &asset.0.data)?;
        package.pictures += 1;
    }

    let mut taken = BTreeSet::new();
    for family in families(doc) {
        let found = engine.family_files(&family);
        if found.built_in {
            notes.push(trf!("{font}: comes with Kinwell Design.", font = family));
            continue;
        }
        let (mut copied, mut held) = (false, false);
        for (path, index) in &found.files {
            let Ok(data) = fs::read(path) else {
                continue;
            };
            if !may_share(&data, *index) {
                held = true;
                continue;
            }
            let fonts = subfolder(&folder, "Fonts")?;
            let stem = path.file_stem().map(|s| s.to_string_lossy());
            let stem = safe_name(&stem.unwrap_or_default(), "font");
            let kind = path.extension().map(|e| e.to_string_lossy().to_lowercase());
            let name = unused(&mut taken, &stem, kind.as_deref().unwrap_or("ttf"));
            write(fonts.join(name), &data)?;
            copied = true;
        }
        if copied {
            package.fonts.push(family.clone());
            notes.push(trf!("{font}: in the Fonts folder.", font = family));
        }
        if held || !copied {
            let why = if found.files.is_empty() {
                tr("it isn't installed on this computer.")
            } else {
                tr("its licence doesn't say that the file may be passed on.")
            };
            notes.push(trf!("{font}: not included, {why}", font = family, why));
            package.left_out.push((family, why.to_string()));
        }
    }

    let mut text = format!("{stem}.{}\r\n\r\n", io::EXTENSION);
    for line in &notes {
        text.push_str(line);
        text.push_str("\r\n");
    }
    write(folder.join(NOTES), text.as_bytes())?;
    Ok(package)
}

impl TandemApp {
    pub(super) fn pick_package_folder(&mut self) {
        let Some(parent) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let stem = self.editor.stem();
        match package(&self.editor.doc, &self.editor.text, &stem, &parent) {
            Ok(made) => self.editor.say(made.summary()),
            Err(error) => self.editor.say(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    #[test]
    fn the_folder_holds_the_design_and_says_where_each_font_is() {
        let parent = std::env::temp_dir().join(format!("kinwell-package-{}", std::process::id()));
        let _ = fs::remove_dir_all(&parent);
        fs::create_dir_all(&parent).unwrap();
        let mut doc = sample::document();
        let engine = TextEngine::bundled_only();
        let headline = doc.layers.iter_mut().find(|l| l.name == "Headline");
        headline.unwrap().shared.font_family = "Nowhere Sans".into();

        let made = package(&doc, &engine, "Summer: sale?", &parent).unwrap();
        assert_eq!(made.folder, parent.join("Summer- sale- package"));
        assert_eq!(made.fonts, Vec::<String>::new());
        assert_eq!(made.left_out.len(), 1);
        assert_eq!(made.left_out[0].0, "Nowhere Sans");
        let saved = io::open(&made.folder.join("Summer- sale-.kinwell")).unwrap();
        assert_eq!(saved.layers.len(), doc.layers.len());
        let notes = fs::read_to_string(made.folder.join(NOTES)).unwrap();
        assert!(notes.contains("Nowhere Sans: not included"), "{notes}");
        assert!(notes.contains("comes with Kinwell Design"), "{notes}");

        // A second time goes beside the first, which is left alone.
        let again = package(&doc, &engine, "Summer: sale?", &parent).unwrap();
        assert_eq!(again.folder, parent.join("Summer- sale- package 2"));
        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn only_pictures_in_use_are_packaged() {
        let parent = std::env::temp_dir().join(format!("kinwell-pictures-{}", std::process::id()));
        let _ = fs::remove_dir_all(&parent);
        fs::create_dir_all(&parent).unwrap();
        let picture = |shade: u8| {
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, 4, 4);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[shade; 64]).unwrap();
            writer.finish().unwrap();
            tandem_core::Asset::decode("CON.png", bytes).unwrap()
        };
        let mut doc = sample::document();
        let shown = doc.add_asset(picture(1));
        doc.add_asset(picture(2));
        let layer = doc.layers.iter_mut().find(|l| l.name == "Cup rim").unwrap();
        layer.kind = LayerKind::Image;
        layer.shared.asset = Some(shown);
        let format = doc.formats[0].id;
        doc.add_comment(format, 1.0, 1.0, "only for us").unwrap();
        doc.save_version("draft", 1);

        let engine = TextEngine::bundled_only();
        let made = package(&doc, &engine, "card", &parent).unwrap();
        assert_eq!(made.pictures, 1);
        assert!(made.folder.join("Pictures/_CON.png").is_file());
        let saved = io::open(&made.folder.join("card.kinwell")).unwrap();
        assert_eq!(saved.assets.len(), 1);
        assert!(saved.comments.is_empty() && saved.versions.is_empty());
        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn a_font_is_passed_on_only_when_it_says_it_may_be() {
        let open = include_bytes!("../../../../assets/fonts/Poppins-Regular.ttf");
        assert!(may_share(open, 0));
        assert!(!may_share(b"not a font", 0));
        assert_eq!(unused(&mut BTreeSet::new(), "a", "png"), "a.png");
        let mut taken = BTreeSet::from(["a.png".to_string()]);
        assert_eq!(unused(&mut taken, "A", "png"), "A 2.png");
    }
}
