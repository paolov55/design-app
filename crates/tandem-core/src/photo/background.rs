//! Edited pictures drawn off the window's thread, so that a slow filter or fill
//! never freezes it. Inside [`deferred`], a picture that is not ready shows the
//! latest finished version of itself until the new one arrives.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use raster_tools::EditStack;
use tiny_skia::Pixmap;

use super::{CACHE, Cache, Key, Want, source_of};
use crate::asset::Asset;

/// How long a new edit is waited for before an older picture is shown instead,
/// so that quick edits never flash.
const PATIENCE: Duration = Duration::from_millis(40);

/// One picture being waited for: the file and the shape of its box. Zooming
/// changes the size but not the slot, so only the latest size stays queued.
type Slot = (usize, u32);

struct Job {
    slot: Slot,
    asset: Arc<Asset>,
    want: Want,
}

struct Done {
    slot: Slot,
    asset: Arc<Asset>,
    want: Want,
    pixels: Option<Arc<Pixmap>>,
}

#[derive(Default)]
struct Shared {
    queue: VecDeque<Job>,
    working: bool,
    done: Vec<Done>,
}

#[derive(Default)]
struct Worker {
    shared: Mutex<Shared>,
    /// A job was queued.
    queued: Condvar,
    /// A job was finished.
    finished: Condvar,
}

impl Worker {
    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

static GENERATION: AtomicU64 = AtomicU64::new(0);
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

thread_local! {
    static DEFERRED: Cell<bool> = const { Cell::new(false) };
    /// What was last asked for in each slot and has not come back yet.
    static ASKED: RefCell<HashMap<Slot, Want>> = RefCell::default();
}

fn worker() -> &'static Arc<Worker> {
    static WORKER: OnceLock<Arc<Worker>> = OnceLock::new();
    WORKER.get_or_init(|| {
        let worker = Arc::new(Worker::default());
        let theirs = worker.clone();
        // Without the thread everything is still drawn, just not off this one.
        let _ = std::thread::Builder::new()
            .name("pictures".into())
            .spawn(move || run(&theirs));
        worker
    })
}

fn run(worker: &Worker) {
    loop {
        let job = {
            let mut shared = worker.lock();
            loop {
                if let Some(job) = shared.queue.pop_front() {
                    shared.working = true;
                    break job;
                }
                shared = worker
                    .queued
                    .wait(shared)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        // A filter that fails must not take every later picture with it.
        let pixels = catch_unwind(AssertUnwindSafe(|| {
            CACHE.with_borrow_mut(|cache| cache.picture(&job.asset, &job.want))
        }))
        .unwrap_or_else(|_| {
            CACHE.with(|cache| cache.replace(Cache::default()));
            None
        });
        let mut shared = worker.lock();
        shared.working = false;
        shared.done.push(Done {
            slot: job.slot,
            asset: job.asset,
            want: job.want,
            pixels,
        });
        drop(shared);
        GENERATION.fetch_add(1, Ordering::Release);
        worker.finished.notify_all();
        if let Some(wake) = WAKE.get() {
            wake();
        }
    }
}

/// Runs `draw` without ever waiting long for an edited picture.
pub fn deferred<T>(draw: impl FnOnce() -> T) -> T {
    let before = DEFERRED.replace(true);
    let result = draw();
    DEFERRED.set(before);
    result
}

/// Sets what to call when a picture finishes, so the window can draw it.
pub fn on_ready(wake: impl Fn() + Send + Sync + 'static) {
    let _ = WAKE.set(Box::new(wake));
}

/// Changes each time a picture finishes.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// Whether a picture is still being worked on.
pub fn busy() -> bool {
    let shared = worker().lock();
    shared.working || !shared.queue.is_empty()
}

pub(super) fn is_deferred() -> bool {
    DEFERRED.get()
}

/// Moves finished pictures into this thread's cache.
fn collect(cache: &mut Cache) {
    let done = std::mem::take(&mut worker().lock().done);
    for done in done {
        ASKED.with_borrow_mut(|asked| {
            if done.pixels.is_some() && asked.get(&done.slot) == Some(&done.want) {
                asked.remove(&done.slot);
            }
        });
        if let Some(pixels) = done.pixels {
            let source = source_of(&done.asset).0;
            cache.insert(Key::new(source, &done.want), pixels);
        }
    }
}

/// What to show for `want` now: the picture itself if it is ready or quick,
/// else the closest one that is.
pub(super) fn picture(asset: &Arc<Asset>, want: Want) -> Option<Arc<Pixmap>> {
    CACHE.with_borrow_mut(|cache| {
        collect(cache);
        let source = source_of(asset).0;
        let key = Key::new(source, &want);
        if let Some(ready) = cache.lookup(&key) {
            return Some(ready);
        }
        let plain = Want {
            edits: EditStack::default(),
            mask: None,
            ..want.clone()
        };
        if want.edits.is_empty() && want.mask.is_none() {
            return cache.picture(asset, &want);
        }
        let shape = (want.width as f32 / want.height as f32 * 64.0).round() as u32;
        let slot = (Arc::as_ptr(asset) as usize, shape);
        let new = ASKED.with_borrow_mut(|asked| {
            (asked.get(&slot) != Some(&want))
                .then(|| asked.insert(slot, want.clone()))
                .is_some()
        });
        if new {
            submit(slot, asset.clone(), want.clone());
            collect(cache);
            if let Some(ready) = cache.lookup(&key) {
                return Some(ready);
            }
        }
        cache
            .latest(source, &want)
            .or_else(|| cache.picture(asset, &plain))
    })
}

/// Queues a picture and, when nothing else is in the way, waits briefly for it.
fn submit(slot: Slot, asset: Arc<Asset>, want: Want) {
    let worker = worker();
    let mut shared = worker.lock();
    let idle = !shared.working && shared.queue.is_empty();
    shared.queue.retain(|job| job.slot != slot);
    shared.queue.push_back(Job { slot, asset, want });
    worker.queued.notify_one();
    if !idle {
        return;
    }
    let until = Instant::now() + PATIENCE;
    while shared.working || !shared.queue.is_empty() {
        let Some(left) = until.checked_duration_since(Instant::now()) else {
            break;
        };
        shared = worker
            .finished
            .wait_timeout(shared, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

#[cfg(test)]
mod tests {
    use raster_tools::{Adjustment, Step};

    use super::*;
    use crate::props::Props;

    fn photo() -> Arc<Asset> {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(64, 32, image::Rgba([40, 90, 200, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        Arc::new(Asset::decode("photo.png", png.into_inner()).unwrap())
    }

    #[test]
    fn a_deferred_picture_arrives_and_matches_the_direct_one() {
        let asset = photo();
        let mut props = Props::default();
        props.edits.push(Step::from(Adjustment::Invert));
        let until = Instant::now() + Duration::from_secs(20);
        let shown = loop {
            let shown = deferred(|| super::super::picture(&asset, &props, 64.0, 32.0)).unwrap();
            // Until it is ready the picture shows without its edit.
            if shown.pixel(0, 0).unwrap().red() > 100 {
                break shown;
            }
            assert!(Instant::now() < until, "never finished");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(!is_deferred());
        let direct = super::super::picture(&asset, &props, 64.0, 32.0).unwrap();
        assert_eq!(shown.data(), direct.data());
    }
}
