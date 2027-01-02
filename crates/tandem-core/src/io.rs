//! Saving, opening and exporting.

use std::borrow::Cow;
use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tandem_i18n::{tr, trf};

use serde::{Deserialize, Serialize};

use crate::asset::{AssetRef, Reading, watched};
use crate::model::Document;
use crate::props::{Brush, FillStyle, LineProfile, LineStyle, ListStyle, TextValign, TypeFeatures};
use crate::render::render_format;
use crate::review::SavedVersion;
use crate::text::TextEngine;

pub const EXTENSION: &str = "kinwell";
/// What designs were saved as while the app was called Tandem. They still open.
pub const OLD_EXTENSION: &str = "tandem";
/// Every extension a design of this app can have, the current one first.
pub const EXTENSIONS: [&str; 2] = [EXTENSION, OLD_EXTENSION];
// 2 added image edits, which older builds would silently drop. 3 added line
// widths set by hand, 4 extra fills and lines, 5 text in a shape and 6 lists and type features,
// which older builds would drop. A design is saved with the lowest version that holds what is in it, so
// that older builds can still open the rest.
// 12 added comments and saved versions, and 13 the opacity and blending of
// groups.
const VERSION: u32 = 14;

fn version_of(doc: &Document) -> u32 {
    // Text set lower in its box would jump to the top in an older app.
    let seated = |doc: &Document| {
        let lower = |v: TextValign| v != TextValign::Top;
        doc.layers.iter().any(|layer| {
            lower(layer.shared.valign)
                || layer
                    .placements
                    .values()
                    .any(|p| p.overrides.valign.is_some_and(lower))
        })
    };
    if seated(doc) || doc.versions.iter().any(|v| seated(&v.document)) {
        return 14;
    }
    let grouped_look =
        |doc: &Document| (doc.groups.iter()).any(|g| !g.look.is_plain() || !g.own_look.is_empty());
    if grouped_look(doc) || doc.versions.iter().any(|v| grouped_look(&v.document)) {
        return 13;
    }
    if !doc.comments.is_empty() || !doc.versions.is_empty() {
        return 12;
    }
    let custom = |line: LineStyle| matches!(line.profile, LineProfile::Custom(_));
    let needs_3 = doc.layers.iter().any(|layer| {
        custom(layer.shared.line)
            || layer
                .placements
                .values()
                .any(|p| p.overrides.line.is_some_and(custom))
    });
    let needs_4 = doc.layers.iter().any(|layer| {
        !layer.shared.appearance.is_empty()
            || layer.placements.values().any(|p| {
                p.overrides
                    .appearance
                    .as_ref()
                    .is_some_and(|a| !a.is_empty())
            })
    });
    let needs_5 = doc.layers.iter().any(|layer| {
        layer.shared.is_in_area()
            || layer.placements.values().any(|p| {
                p.overrides
                    .area
                    .as_ref()
                    .is_some_and(|a| !a.path.is_empty())
            })
    });
    let needs_6 = doc.layers.iter().any(|layer| {
        layer.shared.list != ListStyle::Off
            || layer.shared.features != TypeFeatures::default()
            || layer.placements.values().any(|p| {
                let own = &p.overrides;
                own.list.is_some_and(|l| l != ListStyle::Off)
                    || own.features.is_some_and(|f| f != TypeFeatures::default())
            })
    });
    let weighted = |w: u16, s: f32| w != 0 || s != 1.0;
    let needs_11 = doc.layers.iter().any(|layer| {
        weighted(layer.shared.weight, layer.shared.stretch)
            || layer.placements.values().any(|p| {
                let own = &p.overrides;
                weighted(own.weight.unwrap_or(0), own.stretch.unwrap_or(1.0))
            })
    }) || (doc.text_styles.iter()).any(|s| weighted(s.weight, s.stretch));
    if needs_11 {
        return 11;
    }
    let brushed = |line: LineStyle| line.brush != Brush::None;
    let needs_10 = doc.layers.iter().any(|layer| {
        brushed(layer.shared.line)
            || layer
                .placements
                .values()
                .any(|p| p.overrides.line.is_some_and(brushed))
    });
    if needs_10 {
        return 10;
    }
    let needs_9 = doc.layers.iter().any(|layer| {
        layer.shared.three_d.is_on()
            || layer
                .placements
                .values()
                .any(|p| p.overrides.three_d.is_some_and(|t| t.is_on()))
    });
    if needs_9 {
        return 9;
    }
    let freeform = |style: &FillStyle| matches!(style, FillStyle::Freeform(_));
    let needs_8 = doc.layers.iter().any(|layer| {
        freeform(&layer.shared.fill_style)
            || layer
                .placements
                .values()
                .any(|p| p.overrides.fill_style.as_ref().is_some_and(freeform))
    });
    if needs_8 {
        return 8;
    }
    let needs_7 = doc.layers.iter().any(|layer| {
        layer.shared.wrap.on
            || layer
                .placements
                .values()
                .any(|p| p.overrides.wrap.is_some_and(|w| w.on))
    });
    if needs_7 {
        return 7;
    }
    if needs_6 {
        return 6;
    }
    match (needs_5, needs_4, needs_3) {
        (true, ..) => 5,
        (false, true, _) => 4,
        (false, false, true) => 3,
        (false, false, false) => 2,
    }
}

#[derive(Serialize, Deserialize)]
struct File<D> {
    version: u32,
    document: D,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    versions: Vec<StoredVersion<D>>,
    /// Pictures that only a saved version still shows.
    #[serde(default, deserialize_with = "crate::asset::decode_all")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    kept_pictures: Vec<AssetRef>,
}

#[derive(Serialize, Deserialize)]
struct StoredVersion<D> {
    name: String,
    saved_at: u64,
    /// Without pictures: each is written once, however many versions show it.
    document: D,
    /// For each of its pictures, where it is among those of the design followed
    /// by `kept_pictures`, and the id this version knows it by.
    pictures: Vec<(usize, u64)>,
}

/// `doc` without the pictures nothing in it shows any more, as one that was
/// replaced or deleted. They would make the file larger for good, and whoever
/// is sent the file would get them too.
fn without_unused_pictures(doc: &Document) -> Cow<'_, Document> {
    let used = doc.pictures_in_use();
    if doc.assets.iter().all(|a| used.contains(&a.0.id)) {
        return Cow::Borrowed(doc);
    }
    let mut kept = doc.clone();
    kept.assets.retain(|a| used.contains(&a.0.id));
    Cow::Owned(kept)
}

pub fn to_json(doc: &Document) -> Result<String, String> {
    let doc: &Document = &without_unused_pictures(doc);
    let mut pool: Vec<&AssetRef> = doc.assets.iter().collect();
    let versions: Vec<StoredVersion<Document>> = (doc.versions.iter())
        .map(|version| {
            let mut document = without_unused_pictures(&version.document).into_owned();
            let mut pictures = Vec::new();
            for asset in &version.document.assets {
                if !document.assets.iter().any(|a| a.0.id == asset.0.id) {
                    continue;
                }
                let same = |a: &&AssetRef| Arc::ptr_eq(&a.0, &asset.0) || a.0.data == asset.0.data;
                let at = pool.iter().position(same).unwrap_or_else(|| {
                    pool.push(asset);
                    pool.len() - 1
                });
                pictures.push((at, asset.0.id));
            }
            document.assets.clear();
            StoredVersion {
                name: version.name.clone(),
                saved_at: version.saved_at,
                document,
                pictures,
            }
        })
        .collect();
    serde_json::to_string(&File {
        version: version_of(doc),
        document: doc,
        versions: (versions.iter())
            .map(|v| StoredVersion {
                name: v.name.clone(),
                saved_at: v.saved_at,
                document: &v.document,
                pictures: v.pictures.clone(),
            })
            .collect(),
        kept_pictures: pool
            .split_off(doc.assets.len())
            .into_iter()
            .cloned()
            .collect(),
    })
    .map_err(|e| e.to_string())
}

/// The longest side a format can be resized to.
const MAX_SIDE: u32 = 16_000;

pub fn from_json(json: &str) -> Result<Document, String> {
    // The version first, without building the rest: a design with photos is
    // large, and a second copy of it in memory is worth avoiding.
    #[derive(Deserialize)]
    struct Head {
        version: u32,
        #[serde(rename = "document")]
        _document: serde::de::IgnoredAny,
    }
    let file: Head = serde_json::from_str(json)
        .map_err(|e| trf!("Not a Kinwell Design file: {error}", error = e))?;
    if file.version > VERSION {
        return Err(tr("This file was made with a newer version of Kinwell Design.").into());
    }
    let file = serde_json::from_str::<File<Document>>(json)
        .map_err(|e| trf!("The file is damaged: {error}", error = e))?;
    let mut doc = file.document;
    if doc.formats.is_empty() {
        return Err(tr("The file has no formats.").into());
    }
    repair(&mut doc);
    let mut pool = doc.assets.clone();
    pool.extend(file.kept_pictures);
    for stored in file.versions {
        let mut version = stored.document;
        // A version that cannot be drawn is left out; the design still opens.
        if version.formats.is_empty() {
            continue;
        }
        for (at, id) in stored.pictures {
            let Some(picture) = pool.get(at) else {
                continue;
            };
            version.assets.push(if picture.0.id == id {
                picture.clone()
            } else {
                let mut own = (*picture.0).clone();
                own.id = id;
                AssetRef(Arc::new(own))
            });
        }
        repair(&mut version);
        doc.versions.push(SavedVersion {
            name: stored.name,
            saved_at: stored.saved_at,
            document: Arc::new(version),
        });
    }
    Ok(doc)
}

/// Pulls in what a damaged or hand-made file asks for beyond what can be drawn.
fn repair(doc: &mut Document) {
    // A damaged file must not ask for more memory than there is, which would
    // end the app and everything open in it.
    for format in &mut doc.formats {
        format.width = format.width.clamp(1, MAX_SIDE);
        format.height = format.height.clamp(1, MAX_SIDE);
    }
    // Widths and weights outside what letters can be drawn at are pulled in.
    let width = |v: f32| v.clamp(0.5, 2.0);
    for layer in &mut doc.layers {
        layer.shared.stretch = width(layer.shared.stretch);
        layer.shared.weight = layer.shared.weight.min(1000);
        for p in layer.placements.values_mut() {
            p.overrides.stretch = p.overrides.stretch.map(width);
            p.overrides.weight = p.overrides.weight.map(|w| w.min(1000));
        }
    }
    for style in &mut doc.text_styles {
        style.stretch = width(style.stretch);
        style.weight = style.weight.min(1000);
    }
    crate::textwrap::refresh(doc);
}

/// Writes next to the target first, so a failed save keeps the old file.
pub fn save(doc: &Document, path: &Path) -> Result<(), String> {
    check_reads_back(doc)?;
    // Renaming over a locked file works on macOS and Linux, though not on
    // Windows. A file someone locked is left alone on all of them.
    if fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().readonly()) {
        return Err(save_problem(&ErrorKind::PermissionDenied.into()));
    }
    let temp = path.with_extension("kinwell.tmp");
    let json = to_json(doc)?;
    let written = write_through(&temp, json.as_bytes()).and_then(|()| replace(&temp, path));
    written.map_err(|e| {
        // A half-written copy is of no use to anyone, and takes up room.
        let _ = fs::remove_file(&temp);
        save_problem(&e)
    })
}

/// Why a design could not be saved, with what to do about it where that is
/// known. The system's own words say neither.
fn save_problem(e: &std::io::Error) -> String {
    let what = match e.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
            tr("The disk is full. Free some space, or save somewhere else.")
        }
        ErrorKind::PermissionDenied => tr(
            "The file is locked, or there is no permission to write here. Save under another name \
             or in another folder.",
        ),
        ErrorKind::ReadOnlyFilesystem => tr("This disk can only be read. Save somewhere else."),
        ErrorKind::NotFound => tr("The folder is gone. Was a disk unplugged? Save somewhere else."),
        _ => return e.to_string(),
    };
    what.into()
}

/// Makes sure what is about to be written can be opened again. A number that
/// is not one, such as the result of dividing by nothing, is written as an
/// empty value that no version of the app can read. Saying so now keeps the
/// file as it was.
fn check_reads_back(doc: &Document) -> Result<(), String> {
    // Without the pictures, which are large and hold no such numbers.
    let reads = |doc: &Document| {
        let mut light = doc.clone();
        light.assets.clear();
        light.versions.clear();
        serde_json::to_string(&light)
            .and_then(|json| serde_json::from_str::<Document>(&json))
            .is_ok()
    };
    if reads(doc) && doc.versions.iter().all(|v| reads(&v.document)) {
        Ok(())
    } else {
        Err(tr(
            "The design holds a number that cannot be saved. Undo the last change and try again.",
        )
        .into())
    }
}

/// Writes a file and waits until it is on the disk, so that losing power
/// right after does not leave it empty.
fn write_through(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(data)?;
    file.sync_all()
}

/// Puts the new file in the old one's place. On Windows a virus scanner or a
/// folder-syncing program may hold the old one open for a moment.
fn replace(new: &Path, old: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(new, old) {
            Err(e)
                if cfg!(windows)
                    && e.kind() == std::io::ErrorKind::PermissionDenied
                    && tries < 5 =>
            {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

pub fn open(path: &Path) -> Result<Document, String> {
    from_json(&fs::read_to_string(path).map_err(|e| e.to_string())?)
}

/// `open`, counting the pictures as they are read, so that a long wait can be
/// shown and given up.
pub fn open_watched(path: &Path, reading: &Arc<Reading>) -> Result<Document, String> {
    watched(reading, || open(path))
}

/// Makes a format name usable as part of a file name on Windows and macOS.
fn slug(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let joined = cleaned
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if joined.is_empty() {
        "format".into()
    } else {
        joined.to_lowercase()
    }
}

/// Writes one PNG per format into `folder` and returns the paths.
pub fn export_png(
    doc: &Document,
    text: &mut TextEngine,
    folder: &Path,
    name: &str,
    factor: f32,
) -> Result<Vec<PathBuf>, String> {
    let mut written: Vec<PathBuf> = Vec::new();
    for format in &doc.formats {
        let pixmap = render_format(doc, format.id, text, factor)
            .ok_or_else(|| trf!("{name} is too large to export", name = format.name))?;
        let base = format!("{name}-{}", slug(&format.name));
        let mut path = folder.join(format!("{base}.png"));
        let mut n = 2;
        // Two formats may share a name.
        while written.contains(&path) {
            path = folder.join(format!("{base}-{n}.png"));
            n += 1;
        }
        pixmap.save_png(&path).map_err(|e| e.to_string())?;
        written.push(path);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::model::LayerKind;
    use crate::props::Widths;

    #[test]
    fn pictures_nothing_shows_are_left_out_of_the_file() {
        let picture = |shade: u8| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(4, 4, image::Rgba([shade, 0, 0, 255]))
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            crate::asset::Asset::decode("p.png", bytes.into_inner()).unwrap()
        };
        let mut doc = Document::new_social();
        let kept = doc.add_asset(picture(1));
        let replaced = doc.add_asset(picture(2));
        let format = doc.formats[0].id;
        let layer = crate::command::Command::AddImage {
            asset: std::sync::Arc::new(picture(3)),
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            name: None,
        };
        let target = crate::command::Target {
            format,
            scope: crate::model::Scope::All,
        };
        let id = layer.apply(&mut doc, target).unwrap()[0];
        let shown = doc.layer(id).unwrap().shared.asset.unwrap();
        // The layer only shows `kept` in one format, and a version had the other.
        doc.set_prop(
            id,
            format,
            crate::model::Scope::Format,
            crate::props::Value::Asset(Some(kept)),
        );
        doc.save_version("draft", 1);
        let ids = |d: &Document| d.assets.iter().map(|a| a.0.id).collect::<Vec<_>>();

        let opened = from_json(&to_json(&doc).unwrap()).unwrap();
        assert_eq!(ids(&opened), [kept, shown]);
        assert_eq!(ids(&opened.versions[0].document), [kept, shown]);
        assert!(!ids(&opened).contains(&replaced));
        // The design being worked on keeps everything, for undo.
        assert_eq!(doc.assets.len(), 3);

        // Once deleted, the layer's pictures go, but not from the version.
        doc.remove_layers(&[id]);
        let opened = from_json(&to_json(&doc).unwrap()).unwrap();
        assert!(ids(&opened).is_empty());
        assert_eq!(ids(&opened.versions[0].document), [kept, shown]);
    }

    #[test]
    fn a_save_that_fails_leaves_no_copy_behind() {
        let folder = std::env::temp_dir().join(format!("tandem-save-{}", std::process::id()));
        // A folder where the file should go makes the last step fail.
        let target = folder.join("design.kinwell");
        fs::create_dir_all(target.join("in the way")).unwrap();
        assert!(save(&Document::new_social(), &target).is_err());
        let left: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(left, ["design.kinwell"]);
    }

    #[test]
    fn a_number_that_cannot_be_read_back_is_not_saved_over_the_file() {
        let folder = std::env::temp_dir().join(format!("tandem-nan-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let target = folder.join("design.kinwell");
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let rect = Rect::new(0.0, 0.0, 10.0, 10.0);
        let id = doc.add_layer(LayerKind::Rect, feed, rect, Default::default());
        save(&doc, &target).unwrap();
        let before = fs::read_to_string(&target).unwrap();
        let layer = doc.layers.iter_mut().find(|l| l.id == id).unwrap();
        layer.placements.get_mut(&feed).unwrap().rect.x = f32::NAN;
        assert!(save(&doc, &target).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), before);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn impossible_format_sizes_are_brought_within_reach() {
        let mut doc = Document::new_social();
        (doc.formats[0].width, doc.formats[0].height) = (4_000_000, 0);
        let opened = from_json(&to_json(&doc).unwrap()).unwrap();
        assert_eq!(opened.formats[0].size(), (MAX_SIDE as f32, 1.0));
        assert_eq!(opened.formats[1].size(), doc.formats[1].size());
    }

    #[test]
    fn only_designs_with_hand_set_widths_need_the_newer_version() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
        };
        let id = doc.add_layer(LayerKind::Rect, feed, rect, Default::default());
        assert!(to_json(&doc).unwrap().starts_with("{\"version\":2,"));
        // In one format only.
        let line = LineStyle {
            profile: LineProfile::Custom(Widths::from(vec![(1.0, 0.0), (0.0, 2.5)])),
            ..LineStyle::default()
        };
        let layer = doc.layers.iter_mut().find(|l| l.id == id).unwrap();
        layer.placements.get_mut(&story).unwrap().overrides.line = Some(line);
        let json = to_json(&doc).unwrap();
        assert!(json.starts_with("{\"version\":3,"));
        assert!(json.contains("{\"Custom\":[[0.0,2.5],[1.0,0.0]]}"));
        assert_eq!(from_json(&json).unwrap().layers, doc.layers);
        // Extra fills and lines need the version after.
        let layer = doc.layers.iter_mut().find(|l| l.id == id).unwrap();
        layer.shared.appearance = vec![Default::default()];
        let json = to_json(&doc).unwrap();
        assert!(json.starts_with("{\"version\":4,"));
        assert_eq!(from_json(&json).unwrap().layers, doc.layers);
        // Letter weight and width.
        let layer = doc.layers.iter_mut().find(|l| l.id == id).unwrap();
        layer.placements.get_mut(&story).unwrap().overrides.stretch = Some(1.4);
        let json = to_json(&doc).unwrap();
        assert!(json.starts_with("{\"version\":11,"));
        assert_eq!(from_json(&json).unwrap().layers, doc.layers);
        // A width out of range is pulled back in as the file is read.
        let open = from_json(&json.replace("1.4", "40.0")).unwrap();
        let layer = open.layers.iter().find(|l| l.id == id).unwrap();
        assert_eq!(layer.placements[&story].overrides.stretch, Some(2.0));
    }
}
