//! Where the pointer is over a window, asked of the system.
//!
//! winit reports no pointer movement while files are dragged in from another
//! program, and no position when they are dropped, so the app cannot tell what
//! they were dropped on. Windows and macOS can be asked directly; elsewhere
//! [`position`] returns `None`.

use raw_window_handle::HasWindowHandle;

/// The pointer's position from the top left of the window's contents, in the
/// system's logical pixels: physical pixels divided by `scale`, the window's
/// native scale factor. `None` where the system cannot be asked.
///
/// Call it on the thread that owns the window.
pub fn position(window: &impl HasWindowHandle, scale: f32) -> Option<(f32, f32)> {
    let handle = window.window_handle().ok()?.as_raw();
    platform::position(handle, scale)
}

#[cfg(target_os = "windows")]
mod platform {
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    pub fn position(handle: RawWindowHandle, scale: f32) -> Option<(f32, f32)> {
        let RawWindowHandle::Win32(handle) = handle else {
            return None;
        };
        let window = handle.hwnd.get() as *mut core::ffi::c_void;
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: `point` is a valid place to write to, and the handle is that
        // of a window which the caller's borrow keeps alive.
        let found =
            unsafe { GetCursorPos(&mut point) != 0 && ScreenToClient(window, &mut point) != 0 };
        (found && scale > 0.0).then(|| (point.x as f32 / scale, point.y as f32 / scale))
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSView;
    use raw_window_handle::RawWindowHandle;

    /// AppKit already works in logical points, so `scale` is not needed.
    pub fn position(handle: RawWindowHandle, _scale: f32) -> Option<(f32, f32)> {
        let RawWindowHandle::AppKit(handle) = handle else {
            return None;
        };
        // Views may only be asked on the main thread.
        MainThreadMarker::new()?;
        // SAFETY: the handle holds a pointer to the window's `NSView`, which the
        // caller's borrow keeps alive, and this is the main thread.
        let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
        let window = view.window()?;
        let point = view.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None);
        // AppKit counts from the bottom unless a view says it is flipped.
        let y = if view.isFlipped() {
            point.y
        } else {
            view.bounds().size.height - point.y
        };
        Some((point.x as f32, y as f32))
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod platform {
    use raw_window_handle::RawWindowHandle;

    pub fn position(_handle: RawWindowHandle, _scale: f32) -> Option<(f32, f32)> {
        None
    }
}
