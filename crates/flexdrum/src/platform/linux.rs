//! Linux: no display profile or accent color source yet (colord is on the roadmap).

use gpui_kit::Window;

pub use super::posix::{physical_memory, process_cpu_time, thread_cpu_time};

pub const MAC: bool = false;

/// The chosen program, or `xdg-open` for the default app.
pub fn open_command(app: Option<&std::path::Path>) -> std::process::Command {
    std::process::Command::new(app.map_or(std::ffi::OsStr::new("xdg-open"), |a| a.as_os_str()))
}

pub const DONE_SOUND: (&str, &[&str]) = ("canberra-gtk-play", &["-i", "complete"]);

pub fn resident_memory() -> Option<u64> {
    // statm: total and resident pages.
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: sysconf only reads system configuration.
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    (size > 0).then(|| pages * size as u64)
}

/// Moves `path` to the desktop's Trash with `gio trash` (GLib's freedesktop Trash).
pub fn move_to_trash(path: &std::path::Path) -> Result<(), String> {
    let out = std::process::Command::new("gio")
        .arg("trash")
        .arg(path)
        .output()
        .map_err(|e| format!("gio trash: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn os_version() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                .map(|v| v.trim_matches('"').to_string())
        })
        .unwrap_or_else(|| "Linux".into())
}

pub fn display_icc(_window: &Window) -> Option<Vec<u8>> {
    None
}

pub fn screen_fps(_window: &Window) -> Option<u32> {
    None
}

pub fn system_accent() -> Option<u32> {
    None
}

pub fn reveal_label() -> &'static str {
    "Show in folder"
}

pub fn trash_label() -> &'static str {
    "Trash"
}

pub fn prepare_notifications() {}

/// No desktop notification code on Linux yet.
pub fn post_notification(_n: &crate::notify::Notification, _sound: bool) -> super::Delivery {
    super::Delivery::Unavailable("desktop notifications are not available on Linux yet".into())
}

pub fn notification_events() -> Option<async_channel::Receiver<super::NotificationEvent>> {
    None
}

pub fn set_badge(_failed: u32) {}

/// No credential store code on Linux (no common one to rely on): secrets are not kept between
/// runs, the app holds them in memory for the session.
pub fn secret_get(_account: &str) -> Result<Option<String>, String> {
    Err("no credential store on Linux".into())
}

pub fn secret_set(_account: &str, _secret: &str) -> Result<(), String> {
    Err("Flexdrum has no credential store on Linux yet".into())
}

/// Nothing can be stored, so there is nothing to remove.
pub fn secret_delete(_account: &str) -> Result<(), String> {
    Ok(())
}

/// Not on Linux: lowering a thread's nice value cannot be undone without privileges.
pub fn set_thread_background(_on: bool) {}

// No updater on Linux: `crate::updates` checks the appcast and links to the release page.
pub const APPCAST: &str = "appcast-linux.xml";

pub fn updater_start(_feed: &str, _public_key: &str, _auto: bool, _quit: fn()) -> bool {
    false
}

pub fn updater_check() {}

pub fn updater_set_auto(_on: bool) {}

pub fn updater_install_now() -> bool {
    false
}

pub fn updater_stop() {}
