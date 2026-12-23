use std::time::Duration;

use ai_bridge::HostHandle;
use ai_bridge::stub::StubDocument;

/// A stand-in UI thread that owns the document.
pub fn app() -> HostHandle {
    let (handle, mut pump) = ai_bridge::host::channel(|| {});
    std::thread::spawn(move || {
        let mut document = StubDocument::new();
        loop {
            pump.pump(&mut document);
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    handle
}
