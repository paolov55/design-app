//! Images used by a document, kept inside the file so it opens on any computer.

use std::sync::Arc;
use tandem_i18n::tr;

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
    /// No pixel lets anything show through, so the premultiplied pixels are
    /// the straight ones too and tools can read them where they are.
    pub opaque: bool,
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

        // `into` frees the decoded picture as soon as its copy is made.
        let mut mips = vec![premultiplied(img.into_rgba8())?];
        let opaque = mips[0].data().chunks_exact(4).all(|p| p[3] == 255);
        while mips.len() < 6 {
            let last = mips.last().expect("not empty");
            if last.width() < 128 || last.height() < 128 {
                break;
            }
            mips.push(halved(last).ok_or(tr("image too large"))?);
        }
        Ok(Asset {
            id: 0,
            name: name.to_string(),
            data,
            mips,
            opaque,
        })
    }

    pub fn width(&self) -> u32 {
        self.mips[0].width()
    }

    pub fn height(&self) -> u32 {
        self.mips[0].height()
    }

    /// True for a picture with nothing in it, such as a new paint layer.
    pub fn is_blank(&self) -> bool {
        self.mips[0].pixels().iter().all(|p| p.alpha() == 0)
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
    let size = IntSize::from_wh(img.width(), img.height()).ok_or(tr("empty image"))?;
    let mut data = img.into_raw();
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as u16;
        // Photos are opaque, and there is nothing to work out for those.
        if a == 255 {
            continue;
        }
        for c in &mut px[..3] {
            *c = ((*c as u16 * a + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(data, size).ok_or_else(|| tr("image too large").to_string())
}

/// `from` at half its width and height, each pixel the average of the ones it
/// stands for. An odd last row or column goes into the pixel before it.
fn halved(from: &Pixmap) -> Option<Pixmap> {
    let (width, height) = (from.width() as usize, from.height() as usize);
    let mut to = Pixmap::new(from.width() / 2, from.height() / 2)?;
    let (w, h) = (to.width() as usize, to.height() as usize);
    let span = |i: usize, count: usize, full: usize| {
        let end = if i + 1 == count { full } else { 2 * i + 2 };
        2 * i..end
    };
    let data = from.data();
    for (y, row) in to.data_mut().chunks_exact_mut(w * 4).enumerate() {
        let rows = span(y, h, height);
        for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
            let columns = span(x, w, width);
            let mut sum = [0u32; 4];
            for source in rows.clone() {
                let start = (source * width + columns.start) * 4;
                let end = (source * width + columns.end) * 4;
                for p in data[start..end].chunks_exact(4) {
                    for (s, v) in sum.iter_mut().zip(p) {
                        *s += u32::from(*v);
                    }
                }
            }
            let count = (rows.len() * columns.len()) as u32;
            for (to, s) in pixel.iter_mut().zip(sum) {
                *to = ((s + count / 2) / count) as u8;
            }
        }
    }
    Some(to)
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
        Stored::deserialize(d)?.decode().map_err(D::Error::custom)
    }
}

impl Stored {
    fn decode(self) -> Result<AssetRef, String> {
        let data = STANDARD.decode(self.data).map_err(|e| e.to_string())?;
        let mut asset = Asset::decode(&self.name, data)?;
        asset.id = self.id;
        Ok(AssetRef(Arc::new(asset)))
    }
}

/// Reads a document's images side by side, one per processor core, because
/// decoding large photos is most of the time it takes to open a design.
pub(crate) fn decode_all<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<AssetRef>, D::Error> {
    use serde::de::Error;
    let stored = Vec::<Stored>::deserialize(d)?;
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut waiting = stored.into_iter().peekable();
    let mut decoded = Vec::new();
    while waiting.peek().is_some() {
        let batch: Vec<Result<AssetRef, String>> = std::thread::scope(|scope| {
            let started: Vec<_> = waiting
                .by_ref()
                .take(cores)
                .map(|stored| scope.spawn(|| stored.decode()))
                .collect();
            started
                .into_iter()
                .map(|t| {
                    t.join()
                        .unwrap_or_else(|_| Err(tr("an image is damaged").into()))
                })
                .collect()
        });
        for asset in batch {
            decoded.push(asset.map_err(D::Error::custom)?);
        }
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Images(#[serde(deserialize_with = "decode_all")] Vec<AssetRef>);

    fn png(side: u32) -> String {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(side, side)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        STANDARD.encode(bytes.into_inner())
    }

    #[test]
    fn a_smaller_copy_is_the_average_of_what_it_stands_for() {
        // Five pixels wide, so the last one takes in the odd column.
        let mut from = Pixmap::new(5, 2).unwrap();
        for (i, pixel) in from.data_mut().chunks_exact_mut(4).enumerate() {
            let v = (i % 5) as u8 * 10;
            pixel.copy_from_slice(&[v, v, v, 255]);
        }
        let to = halved(&from).unwrap();
        assert_eq!((to.width(), to.height()), (2, 1));
        assert_eq!(to.data(), [5, 5, 5, 255, 30, 30, 30, 255]);
    }

    #[test]
    fn images_decoded_side_by_side_keep_their_order() {
        // More than any machine has cores, so several batches run.
        let count = 2 * std::thread::available_parallelism().map_or(1, |n| n.get()) + 1;
        let stored: Vec<Stored> = (1..=count)
            .map(|i| Stored {
                id: i as u64,
                name: format!("{i}.png"),
                data: png(i as u32),
            })
            .collect();
        let json = serde_json::to_string(&stored).unwrap();
        let Images(images) = serde_json::from_str(&json).unwrap();
        for (i, image) in images.iter().enumerate() {
            assert_eq!((image.0.id, image.0.width()), (i as u64 + 1, i as u32 + 1));
        }
        assert_eq!(images.len(), count);
        let broken = json.replacen(&stored[count - 1].data, "AAAA", 1);
        assert!(serde_json::from_str::<Images>(&broken).is_err());
    }
}
