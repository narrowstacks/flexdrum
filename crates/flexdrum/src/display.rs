//! The display profile the viewer converts to (docs/roadmap/icc-color-management.md).
//!
//! GPUI's Metal layer has no color space of its own (`CAMetalLayer.colorspace` is nil), so
//! macOS sends its pixels to the screen without matching: they must already be in the screen's
//! profile. On macOS that profile is the window's `NSWindow.colorSpace` ICC data, which follows
//! the screen the window is on. Elsewhere it is sRGB unless the user picks a profile file.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use flexdrum_imaging::icc::DisplayProfile;
use gpui_kit::Window;

/// Where the display profile came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisplayOrigin {
    /// `$FLEXDRUM_DISPLAY_PROFILE`.
    Env,
    /// A file chosen in Settings.
    File(PathBuf),
    /// The screen the window is on (macOS).
    System,
    /// No profile known: sRGB.
    Srgb,
}

impl DisplayOrigin {
    pub fn label(&self) -> String {
        match self {
            DisplayOrigin::Env => "from FLEXDRUM_DISPLAY_PROFILE".into(),
            DisplayOrigin::File(p) => format!("chosen file {}", p.display()),
            DisplayOrigin::System => "from the window's screen".into(),
            DisplayOrigin::Srgb => "sRGB (no display profile known)".into(),
        }
    }
}

/// The profile to show images in: the environment's, else the chosen file, else the window's
/// screen, else sRGB.
pub fn resolve(window: &Window, chosen: Option<&Path>) -> (Arc<DisplayProfile>, DisplayOrigin) {
    if let Some(p) = DisplayProfile::from_env() {
        return (p, DisplayOrigin::Env);
    }
    if let Some(path) = chosen {
        match DisplayProfile::from_file(path) {
            Ok(p) => return (Arc::new(p), DisplayOrigin::File(path.into())),
            Err(e) => log::warn!("display profile: {e}"),
        }
    }
    if let Some(p) = system(window) {
        return (p, DisplayOrigin::System);
    }
    (DisplayProfile::srgb(), DisplayOrigin::Srgb)
}

/// The window's screen profile, parsed once per distinct profile.
fn system(window: &Window) -> Option<Arc<DisplayProfile>> {
    use std::hash::{Hash, Hasher};
    use std::sync::Mutex;
    let icc = window_icc(window)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    icc.hash(&mut h);
    let id = h.finish();
    // Called on every window move; only a new profile is parsed.
    static LAST: Mutex<Option<(u64, Arc<DisplayProfile>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if let Some((k, p)) = last.as_ref()
        && *k == id
    {
        return Some(p.clone());
    }
    let p = DisplayProfile::from_icc(icc)
        .map_err(|e| log::warn!("screen profile: {e}"))
        .ok()
        .map(Arc::new)?;
    *last = Some((id, p.clone()));
    Some(p)
}

/// ICC data of the window's color space (that of the screen it is on).
#[cfg(target_os = "macos")]
fn window_icc(window: &Window) -> Option<Vec<u8>> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(h) = handle.as_raw() else {
        return None;
    };
    // SAFETY: GPUI hands out its live NSView, and window callbacks run on the main thread.
    let view: &NSView = unsafe { h.ns_view.cast::<NSView>().as_ref() };
    let ns_window = view.window()?;
    let data = ns_window.colorSpace()?.ICCProfileData()?;
    Some(data.to_vec())
}

#[cfg(not(target_os = "macos"))]
fn window_icc(_window: &Window) -> Option<Vec<u8>> {
    None
}

/// Refresh rate of the screen the window is on, in frames per second (60 when unknown).
pub fn refresh_rate(window: &Window) -> u32 {
    screen_fps(window).filter(|&f| f > 0).unwrap_or(60)
}

#[cfg(target_os = "macos")]
fn screen_fps(window: &Window) -> Option<u32> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(h) = handle.as_raw() else {
        return None;
    };
    // SAFETY: as in `window_icc`.
    let view: &NSView = unsafe { h.ns_view.cast::<NSView>().as_ref() };
    let screen = view.window()?.screen()?;
    u32::try_from(screen.maximumFramesPerSecond()).ok()
}

#[cfg(not(target_os = "macos"))]
fn screen_fps(_window: &Window) -> Option<u32> {
    None
}
