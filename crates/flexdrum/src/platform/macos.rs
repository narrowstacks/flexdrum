//! macOS: the window's screen via AppKit (objc2), the system accent color.

use gpui_kit::Window;
use objc2_app_kit::{NSColor, NSColorSpace, NSView};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub use super::posix::{physical_memory, process_cpu_time, thread_cpu_time};

/// GPUI's live NSView for the window.
fn ns_view(window: &Window) -> Option<&NSView> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(h) = handle.as_raw() else {
        return None;
    };
    // SAFETY: GPUI hands out its live NSView, and window callbacks run on the main thread.
    // The view lives as long as the window the borrow comes from.
    Some(unsafe { h.ns_view.cast::<NSView>().as_ref() })
}

/// ICC data of the window's color space (that of the screen it is on).
pub fn display_icc(window: &Window) -> Option<Vec<u8>> {
    let data = ns_view(window)?.window()?.colorSpace()?.ICCProfileData()?;
    Some(data.to_vec())
}

pub fn screen_fps(window: &Window) -> Option<u32> {
    let screen = ns_view(window)?.window()?.screen()?;
    u32::try_from(screen.maximumFramesPerSecond()).ok()
}

/// `NSColor.controlAccentColor` in sRGB.
pub fn system_accent() -> Option<u32> {
    let c = NSColor::controlAccentColor();
    let c = c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let ch = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    Some(ch(c.redComponent()) << 16 | ch(c.greenComponent()) << 8 | ch(c.blueComponent()))
}

pub fn reveal_label() -> &'static str {
    "Show in Finder"
}
