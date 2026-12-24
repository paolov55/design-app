use std::path::PathBuf;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, ffi, sel};
use objc2_app_kit::{NSApplication, NSApplicationWillFinishLaunchingNotification};
use objc2_foundation::{NSArray, NSNotification, NSNotificationCenter, NSURL};

/// winit sets its delegate when the event loop is created, and AppKit sends the
/// first "open" request between `willFinishLaunching` and
/// `didFinishLaunching`. Hooking the former catches both.
pub(crate) fn install() {
    let block = RcBlock::new(|_: NonNull<NSNotification>| add_open_urls_to_delegate());
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: the notification is posted on the main thread and no queue is
    // given, so the block runs there.
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSApplicationWillFinishLaunchingNotification),
            None,
            None,
            &block,
        )
    };
    // The observer lives as long as the process.
    std::mem::forget(observer);
}

fn add_open_urls_to_delegate() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(delegate) = app.delegate() else {
        eprintln!("tandem: no application delegate, files opened from Finder are ignored");
        return;
    };

    let object: &AnyObject = (*delegate).as_ref();
    let class: *const AnyClass = object.class();
    let function: unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>) =
        open_urls;
    // SAFETY: the function matches the signature of `application:openURLs:`
    // and the type string "v@:@@" (void; self, _cmd, application, urls).
    let added = unsafe {
        let imp: Imp = std::mem::transmute(function);
        ffi::class_addMethod(
            class.cast_mut(),
            sel!(application:openURLs:),
            imp,
            c"v@:@@".as_ptr(),
        )
    };
    if added.as_bool() {
        // AppKit notes which methods a delegate has when it is set.
        app.setDelegate(None);
        app.setDelegate(Some(&delegate));
    } else {
        eprintln!("tandem: the delegate already handles openURLs, not replacing it");
    }
}

unsafe extern "C-unwind" fn open_urls(
    _this: &AnyObject,
    _cmd: Sel,
    _app: &AnyObject,
    urls: &NSArray<NSURL>,
) {
    let paths = urls
        .iter()
        .filter(|url| url.isFileURL())
        .filter_map(|url| url.path())
        .map(|path| PathBuf::from(path.to_string()))
        .collect();
    crate::deliver(paths);
}
