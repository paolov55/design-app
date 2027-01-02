//! Images used by a document, kept inside the file so it opens on any computer.

use crate::color_profile;
use std::cell::RefCell;
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};
use tandem_i18n::tr;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use raster_tools::Image;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use tiny_skia::{IntSize, Pixmap};

#[derive(Clone)]
pub struct Asset {
    pub id: u64,
    pub name: String,
    /// The original encoded file.
    pub data: Vec<u8>,
    width: u32,
    height: u32,
    /// Successively halved copies of the picture, for drawing it smaller.
    halves: Vec<Pixmap>,
    full: Arc<Mutex<Full>>,
    /// No pixel lets anything show through, so the premultiplied pixels are
    /// the straight ones too and tools can read them where they are.
    pub opaque: bool,
    blank: bool,
}

/// The pixels of a picture at full size. A large picture takes a lot of memory
/// this way and is mostly shown smaller, so they are let go when nothing has
/// used them for a while (`trim`) and read from the file again when something
/// does.
#[derive(Default)]
struct Full {
    /// Premultiplied.
    pixels: Option<Arc<Pixmap>>,
    /// The same with straight alpha, for tools that have asked.
    straight: Option<Arc<Image>>,
    used: Option<Instant>,
}

/// A picture this small in bytes is kept as it is.
const SMALL: usize = 8 * 1024 * 1024;

/// The large pictures whose full size is in memory.
static HELD: Mutex<Vec<Weak<Mutex<Full>>>> = Mutex::new(Vec::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each holds a list or pixels that are whole after every change.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lets go of the full size of large pictures that nothing has used for
/// `after`. Returns how long until the next one is due.
pub fn trim(after: Duration) -> Option<Duration> {
    let mut next: Option<Duration> = None;
    let mut due = |wait| next = Some(next.map_or(wait, |n| n.min(wait)));
    lock(&HELD).retain(|slot| {
        let Some(slot) = slot.upgrade() else {
            return false;
        };
        // One being read right now is in use.
        let Ok(mut full) = slot.try_lock() else {
            due(after);
            return true;
        };
        let Some(used) = full.used else {
            return false;
        };
        let idle = used.elapsed();
        if idle < after {
            due(after - idle);
            return true;
        }
        *full = Full::default();
        false
    });
    next
}

/// One size of a picture: the full one, or a halved copy of it.
pub enum Level<'a> {
    Full(Arc<Pixmap>),
    Smaller(&'a Pixmap),
}

impl Deref for Level<'_> {
    type Target = Pixmap;

    fn deref(&self) -> &Pixmap {
        match self {
            Level::Full(pixels) => pixels,
            Level::Smaller(pixels) => pixels,
        }
    }
}

impl std::fmt::Debug for Asset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Asset({} {:?})", self.id, self.name)
    }
}

/// Larger images are refused to keep memory bounded.
pub const MAX_SIDE: u32 = 12_000;

/// A copy of a picture with a side over [`MAX_SIDE`], such as a phone's wide
/// panorama, made small enough to place. None for a picture that fits as it
/// is, cannot be read, or is too large even to shrink.
pub fn shrunk(data: &[u8]) -> Option<Vec<u8>> {
    /// Pixels beyond which reading the picture would take too much memory.
    const MOST: u64 = 300_000_000;
    let reader = || {
        image::ImageReader::new(std::io::Cursor::new(data))
            .with_guessed_format()
            .ok()
    };
    let (width, height) = reader()?.into_dimensions().ok()?;
    if width.max(height) <= MAX_SIDE || u64::from(width) * u64::from(height) > MOST {
        return None;
    }
    let mut reader = reader()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MOST * 8);
    reader.limits(limits);
    let photo = reader.format() == Some(image::ImageFormat::Jpeg);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = image::ImageDecoder::orientation(&mut decoder).ok();
    let profile = color_profile::of(&mut decoder);
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        picture.apply_orientation(orientation);
    }
    // The copy carries no profile, so its colours are converted now.
    if let Some(profile) = profile {
        let mut converted = picture.into_rgba8();
        profile.apply(&mut converted);
        picture = converted.into();
    }
    let picture = picture.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle);
    let mut out = std::io::Cursor::new(Vec::new());
    if photo {
        let quality = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92);
        picture.into_rgb8().write_with_encoder(quality).ok()?;
    } else {
        picture.write_to(&mut out, image::ImageFormat::Png).ok()?;
    }
    Some(out.into_inner())
}

impl Asset {
    pub fn decode(name: &str, data: Vec<u8>) -> Result<Asset, String> {
        let (pixels, solid) = read(name, &data)?;
        // A file without transparency, as a JPEG, needs no look at its pixels.
        let opaque = solid || pixels.data().chunks_exact(4).all(|p| p[3] == 255);
        let blank = !opaque && pixels.pixels().iter().all(|p| p.alpha() == 0);
        let (width, height) = (pixels.width(), pixels.height());
        let mut halves: Vec<Pixmap> = Vec::new();
        while halves.len() < 5 {
            let last = halves.last().unwrap_or(&pixels);
            if last.width() < 128 || last.height() < 128 {
                break;
            }
            halves.push(halved(last).ok_or(tr("image too large"))?);
        }
        let large = pixels.data().len() > SMALL;
        // Kept for now, as a picture just opened may be drawn or edited at
        // once; `trim` lets it go if nothing does.
        let full = Arc::new(Mutex::new(Full {
            pixels: Some(Arc::new(pixels)),
            straight: None,
            used: Some(Instant::now()),
        }));
        if large {
            lock(&HELD).push(Arc::downgrade(&full));
        }
        Ok(Asset {
            id: 0,
            name: name.to_string(),
            data,
            width,
            height,
            halves,
            full,
            opaque,
            blank,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// True for a picture with nothing in it, such as a new paint layer.
    pub fn is_blank(&self) -> bool {
        self.blank
    }

    /// How many sizes there are: the full one and its halves.
    pub fn levels(&self) -> usize {
        1 + self.halves.len()
    }

    /// Size `level`, from 0 for the full one; each is half the one before.
    pub fn level(&self, level: usize) -> Level<'_> {
        match level.checked_sub(1) {
            None => Level::Full(self.full()),
            Some(half) => Level::Smaller(&self.halves[half.min(self.halves.len() - 1)]),
        }
    }

    /// The largest size no wider or taller than `side`, or else the smallest.
    pub fn within(&self, side: u32) -> Level<'_> {
        let longest = self.width.max(self.height);
        let level = (0..self.levels()).find(|&i| longest >> i <= side);
        self.level(level.unwrap_or(self.levels() - 1))
    }

    /// The picture with straight alpha, about `side` pixels across or fewer
    /// where a smaller copy allows: enough to count its tones, without reading
    /// the full size again.
    pub fn sample(&self, side: u32) -> Image {
        let level = self.within(side);
        let (width, height) = (level.width(), level.height());
        Image::from_premultiplied(width, height, level.data().into())
            .expect("a pixmap holds width x height pixels")
    }

    /// The premultiplied pixels at full size, read from the file again if they
    /// have been let go.
    pub fn full(&self) -> Arc<Pixmap> {
        let (pixels, read_now) = {
            let mut full = lock(&self.full);
            full.used = Some(Instant::now());
            match &full.pixels {
                Some(pixels) => (pixels.clone(), false),
                None => {
                    let (pixels, _) = read(&self.name, &self.data)
                        .expect("a picture that was read once can be read again");
                    let pixels = Arc::new(pixels);
                    full.pixels = Some(pixels.clone());
                    (pixels, true)
                }
            }
        };
        if read_now && pixels.data().len() > SMALL {
            lock(&HELD).push(Arc::downgrade(&self.full));
        }
        pixels
    }

    /// The pixels at full size with straight alpha, for tools that look at or
    /// change the picture. Where nothing shows through they are the same bytes;
    /// otherwise a copy is made once.
    pub fn straight(&self) -> Arc<Image> {
        let pixels = self.full();
        let (width, height) = (self.width, self.height);
        let holds = "a pixmap holds width x height pixels";
        if self.opaque {
            let shared = Arc::new(Shared(pixels));
            return Arc::new(Image::shared(width, height, shared).expect(holds));
        }
        let mut full = lock(&self.full);
        full.straight
            .get_or_insert_with(|| {
                let copy = Image::from_premultiplied(width, height, pixels.data().into());
                Arc::new(copy.expect(holds))
            })
            .clone()
    }

    /// Lets go of the full size of a large picture now, as when its design is
    /// put out of sight.
    pub fn release(&self) {
        if self.width as usize * self.height as usize * 4 > SMALL {
            *lock(&self.full) = Full::default();
        }
    }

    /// True when the original file, placed as it is, looks like the decoded
    /// pixels: a PNG or JPEG with no EXIF rotation, no CMYK ink and no colour
    /// profile of its own.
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
        let converted = color_profile::of(&mut decoder).is_some();
        let color = image::ImageDecoder::original_color_type(&decoder);
        upright
            && !converted
            && !matches!(
                color,
                image::ExtendedColorType::Cmyk8 | image::ExtendedColorType::Cmyk16
            )
    }
}

/// The pixels of an image file, upright and premultiplied, and whether the
/// file has no transparency at all.
fn read(name: &str, data: &[u8]) -> Result<(Pixmap, bool), String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| format!("{name}: {e}"))?;
    // Phone photos carry their rotation in EXIF.
    let orientation = image::ImageDecoder::orientation(&mut decoder).ok();
    let profile = color_profile::of(&mut decoder);
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|e| format!("{name}: {e}"))?;
    if let Some(orientation) = orientation {
        img.apply_orientation(orientation);
    }
    let solid = !img.color().has_alpha();
    // `into` frees the decoded picture as soon as its copy is made.
    let mut img = img.into_rgba8();
    if let Some(profile) = profile {
        profile.apply(&mut img);
    }
    Ok((premultiplied(img, solid)?, solid))
}

/// Lends full-size pixels to a photo tool's picture.
struct Shared(Arc<Pixmap>);

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        self.0.data()
    }
}

fn premultiplied(img: image::RgbaImage, solid: bool) -> Result<Pixmap, String> {
    let size = IntSize::from_wh(img.width(), img.height()).ok_or(tr("empty image"))?;
    let mut data = img.into_raw();
    let faded = if solid { 0 } else { data.len() };
    for px in data[..faded].chunks_exact_mut(4) {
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
        // All but an odd last row or column stand for a square of four, done
        // without the bookkeeping: opening a photo spends much of its time here.
        let squares = if rows.len() == 2 { w - width % 2 } else { 0 };
        if squares > 0 {
            let line = |y: usize| data[y * width * 4..][..squares * 8].chunks_exact(8);
            let pairs = line(rows.start).zip(line(rows.start + 1));
            for (pixel, (a, b)) in row.chunks_exact_mut(4).zip(pairs) {
                for i in 0..4 {
                    let top = u16::from(a[i]) + u16::from(a[i + 4]);
                    let sum = top + u16::from(b[i]) + u16::from(b[i + 4]);
                    pixel[i] = ((sum + 2) / 4) as u8;
                }
            }
        }
        for (x, pixel) in row.chunks_exact_mut(4).enumerate().skip(squares) {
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

/// The same picture, not merely an equal one: its bytes are never changed in
/// place, and comparing them would cost as much as the picture is large.
impl PartialEq for AssetRef {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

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

/// How far the pictures of a design being opened have got, for a window that
/// shows it and offers to give up.
#[derive(Default)]
pub struct Reading {
    done: AtomicUsize,
    total: AtomicUsize,
    stop: AtomicBool,
}

impl Reading {
    /// Pictures read and pictures to read. Both are zero until the file has
    /// been looked through.
    pub fn counts(&self) -> (usize, usize) {
        let done = self.done.load(Ordering::Relaxed);
        (done, self.total.load(Ordering::Relaxed))
    }

    /// No more pictures are read, and opening the design fails.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

thread_local! {
    static WATCHING: RefCell<Option<Arc<Reading>>> = const { RefCell::new(None) };
}

/// Runs `read`, telling `reading` of the pictures it decodes on this thread.
pub(crate) fn watched<T>(reading: &Arc<Reading>, read: impl FnOnce() -> T) -> T {
    WATCHING.with(|w| *w.borrow_mut() = Some(reading.clone()));
    let result = read();
    WATCHING.with(|w| w.borrow_mut().take());
    result
}

/// Reads a document's images side by side, one per processor core, because
/// decoding large photos is most of the time it takes to open a design.
pub(crate) fn decode_all<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<AssetRef>, D::Error> {
    use serde::de::Error;
    let stored = Vec::<Stored>::deserialize(d)?;
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut waiting = stored.into_iter().peekable();
    let mut decoded = Vec::new();
    let watching = WATCHING.with(|w| w.borrow().clone());
    let watching = watching.as_deref();
    if let Some(reading) = watching {
        reading.total.fetch_add(waiting.len(), Ordering::Relaxed);
    }
    while waiting.peek().is_some() {
        if watching.is_some_and(|r| r.stop.load(Ordering::Relaxed)) {
            return Err(D::Error::custom("stopped"));
        }
        let batch: Vec<Result<AssetRef, String>> = std::thread::scope(|scope| {
            let started: Vec<_> = waiting
                .by_ref()
                .take(cores)
                .map(|stored| {
                    scope.spawn(move || {
                        let asset = stored.decode();
                        if let Some(reading) = watching {
                            reading.done.fetch_add(1, Ordering::Relaxed);
                        }
                        asset
                    })
                })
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

    #[test]
    fn a_large_picture_is_read_again_as_it_was_once_let_go() {
        let file = |width, height| {
            let picture = image::RgbaImage::from_fn(width, height, |x, y| {
                image::Rgba([x as u8, y as u8, 90, (x / 7) as u8])
            });
            let mut bytes = std::io::Cursor::new(Vec::new());
            picture
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            Asset::decode("p.png", bytes.into_inner()).unwrap()
        };
        let large = file(1600, 1400);
        let first = large.full();
        assert_eq!(large.straight().data.len(), first.data().len());
        large.release();
        // Counting tones does not bring the full size back.
        let sample = large.sample(800);
        assert_eq!((sample.width, sample.height), (800, 700));
        assert!(lock(&large.full).pixels.is_none());
        let again = large.full();
        assert!(!Arc::ptr_eq(&first, &again));
        assert_eq!(first.data(), again.data());
        assert_eq!((large.levels(), large.within(800).width()), (5, 800));

        // Nothing is let go before its time.
        trim(Duration::from_secs(3600));
        assert!(Arc::ptr_eq(&again, &large.full()));
        trim(Duration::ZERO);
        assert!(!Arc::ptr_eq(&again, &large.full()));

        // A small one is not worth reading twice.
        let small = file(64, 64);
        let kept = small.full();
        small.release();
        trim(Duration::ZERO);
        assert!(Arc::ptr_eq(&kept, &small.full()));
    }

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

        // A window watching the read is told of every picture, and can give up.
        let reading = Arc::new(Reading::default());
        let read = || serde_json::from_str::<Images>(&json);
        assert!(watched(&reading, read).is_ok());
        assert_eq!(reading.counts(), (count, count));
        reading.stop();
        assert!(watched(&reading, read).is_err());
        assert_eq!(reading.counts().0, count);
        // Nobody watches afterwards.
        assert!(read().is_ok());
        assert_eq!(reading.counts().0, count);
    }
}

#[cfg(test)]
mod shrink_tests {
    use super::*;

    #[test]
    fn a_picture_over_the_limit_is_made_small_enough_to_place() {
        let png = |width, height| {
            let mut data = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(width, height)
                .write_to(&mut data, image::ImageFormat::Png)
                .unwrap();
            data.into_inner()
        };
        assert!(shrunk(&png(200, 100)).is_none());
        let wide = png(MAX_SIDE + 4000, 400);
        assert!(Asset::decode("wide.png", wide.clone()).is_err());
        let fitted = Asset::decode("wide.png", shrunk(&wide).unwrap()).unwrap();
        assert_eq!((fitted.width(), fitted.height()), (MAX_SIDE, 300));
    }
}
