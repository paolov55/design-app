//! Images used by a document, kept inside the file so it opens on any computer.

use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use tiny_skia::{IntSize, Pixmap};

#[derive(Clone)]
pub struct Asset {
    pub id: u64,
    pub name: String,
    /// The original encoded file.
    pub data: Vec<u8>,
    /// Premultiplied pixels, then successively halved copies for zoomed out drawing.
    pub mips: Vec<Pixmap>,
}

impl std::fmt::Debug for Asset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Asset({} {:?})", self.id, self.name)
    }
}

/// Larger images are refused to keep memory bounded.
const MAX_SIDE: u32 = 12_000;

impl Asset {
    pub fn decode(name: &str, data: Vec<u8>) -> Result<Asset, String> {
        let mut reader = image::ImageReader::new(std::io::Cursor::new(&data))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().map_err(|e| format!("{name}: {e}"))?;
        // Phone photos carry their rotation in EXIF.
        let orientation = image::ImageDecoder::orientation(&mut decoder).ok();
        let mut img =
            image::DynamicImage::from_decoder(decoder).map_err(|e| format!("{name}: {e}"))?;
        if let Some(orientation) = orientation {
            img.apply_orientation(orientation);
        }

        let mut mips = vec![premultiplied(img.to_rgba8())?];
        while mips.len() < 6 {
            let last = mips.last().expect("not empty");
            let (w, h) = (last.width() / 2, last.height() / 2);
            if w < 64 || h < 64 {
                break;
            }
            img = img.thumbnail_exact(w, h);
            mips.push(premultiplied(img.to_rgba8())?);
        }
        Ok(Asset {
            id: 0,
            name: name.to_string(),
            data,
            mips,
        })
    }

    pub fn width(&self) -> u32 {
        self.mips[0].width()
    }

    pub fn height(&self) -> u32 {
        self.mips[0].height()
    }

    /// True when the original file, placed as it is, looks like the decoded
    /// pixels: a PNG or JPEG with no EXIF rotation and no CMYK ink.
    pub fn original_is_faithful(&self) -> bool {
        let Ok(reader) =
            image::ImageReader::new(std::io::Cursor::new(&self.data)).with_guessed_format()
        else {
            return false;
        };
        if !matches!(
            reader.format(),
            Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
        ) {
            return false;
        }
        let Ok(mut decoder) = reader.into_decoder() else {
            return false;
        };
        let upright = image::ImageDecoder::orientation(&mut decoder)
            .is_ok_and(|o| o == image::metadata::Orientation::NoTransforms);
        let color = image::ImageDecoder::original_color_type(&decoder);
        upright
            && !matches!(
                color,
                image::ExtendedColorType::Cmyk8 | image::ExtendedColorType::Cmyk16
            )
    }
}

fn premultiplied(img: image::RgbaImage) -> Result<Pixmap, String> {
    let size = IntSize::from_wh(img.width(), img.height()).ok_or("empty image")?;
    let mut data = img.into_raw();
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as u16;
        for c in &mut px[..3] {
            *c = ((*c as u16 * a + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(data, size).ok_or_else(|| "image too large".to_string())
}

/// Shared handle, so undo snapshots do not copy image data.
#[derive(Clone, Debug)]
pub struct AssetRef(pub Arc<Asset>);

#[derive(Serialize, Deserialize)]
struct Stored {
    id: u64,
    name: String,
    data: String,
}

impl Serialize for AssetRef {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        Stored {
            id: self.0.id,
            name: self.0.name.clone(),
            data: STANDARD.encode(&self.0.data),
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for AssetRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let stored = Stored::deserialize(d)?;
        let data = STANDARD.decode(stored.data).map_err(D::Error::custom)?;
        let mut asset = Asset::decode(&stored.name, data).map_err(D::Error::custom)?;
        asset.id = stored.id;
        Ok(AssetRef(Arc::new(asset)))
    }
}
