//! The app's per-OS code, laid out like `flextight-transport`: this file names the interface,
//! one file per OS implements it. Nothing outside this module checks the target OS for code
//! (only for labels and key choices).
//!
//! Each OS file provides:
//! - `display_icc(window)`: ICC data of the screen the window is on.
//! - `screen_fps(window)`: refresh rate of that screen.
//! - `system_accent()`: the OS accent color as 0xRRGGBB.
//! - `physical_memory()`: installed RAM in bytes.
//! - `resident_memory()`: the app's resident memory in bytes, for the performance overlay.
//! - `os_version()`: the OS name and version, for diagnostics.
//! - `reveal_label()`: the file manager's name in the "Show in ..." button.
//! - `move_to_trash(path)`: moves a file to the Trash (Finder's on macOS, `gio trash` on Linux),
//!   where the user can put it back; never deletes. Windows has no Trash code yet and refuses.
//! - `free_bytes(dir)`: space free to the user on the volume holding a folder (`statvfs` on
//!   Unix, `GetDiskFreeSpaceExW` on Windows), for the disk space check. One file for every OS
//!   (`disk.rs`), so it can be checked for Windows on its own.
//! - `thread_cpu_time()` / `process_cpu_time()`: CPU clocks for the UI test bench.
//! - Job notifications (see `crate::notify`): `prepare_notifications()` asks for permission when
//!   the first batch starts, `post_notification(..)` shows one and says how it went
//!   ([`Delivery`]), `notification_events()` yields clicks and delivery problems, and
//!   `set_badge(n)` puts the failed-job count on the app icon. macOS posts through
//!   `UNUserNotificationCenter`; without an app bundle (a dev binary) it bounces the Dock icon
//!   instead. Linux and Windows have no desktop notification code yet: they report
//!   [`Delivery::Unavailable`] and the app shows the text in its status line.

/// How a notification was delivered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Handed to the OS notification center (it may still be refused there; see
    /// [`NotificationEvent::Problem`]).
    Posted,
    /// Not a real notification, but the user was nudged some other way (the reason says how).
    Fallback(String),
    /// Nothing was shown (the reason says why).
    Unavailable(String),
}

/// Something the OS told us about our notifications.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationEvent {
    /// The user clicked a notification: the job it was about, or None for the queue.
    Clicked(Option<u64>),
    /// The OS refused or could not show notifications (turned off in System Settings, ...).
    Problem(String),
}

mod disk;
#[cfg(unix)]
mod posix;

pub use disk::free_bytes;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(target_os = "windows")]
pub use windows::*;

use std::path::Path;
use std::process::{Command, Stdio};

/// Opens `file` in `app` (an application the user chose in Settings > Output: a bundle on macOS,
/// a program elsewhere), or in the file's default application when `app` is None. Returns
/// once the program has been started.
pub fn open_in_app(app: Option<&Path>, file: &Path) -> Result<(), String> {
    let mut cmd = match (app, cfg!(target_os = "macos"), cfg!(target_os = "windows")) {
        (Some(app), true, _) => {
            let mut c = Command::new("open");
            c.arg("-a").arg(app);
            c
        }
        (Some(app), false, _) => Command::new(app),
        (None, true, _) => Command::new("open"),
        // Explorer opens a file in its default app; `cmd /c start` would read `&` or `^` in
        // an unquoted path as shell syntax.
        (None, false, true) => Command::new("explorer"),
        (None, false, false) => Command::new("xdg-open"),
    };
    cmd.arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn()
        .map(|mut child| {
            // Reap it without blocking the UI.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        })
        .map_err(|e| {
            format!(
                "could not start {}: {e}",
                app.map_or("the default app".into(), |a| a.display().to_string())
            )
        })
}

/// Plays the system's "done" sound in the background; failures only reach the log.
pub fn play_done_sound() {
    let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("afplay", &["/System/Library/Sounds/Glass.aiff"])
    } else if cfg!(target_os = "windows") {
        (
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "[System.Media.SystemSounds]::Asterisk.Play(); Start-Sleep -Milliseconds 900",
            ],
        )
    } else {
        ("canberra-gtk-play", &["-i", "complete"])
    };
    std::thread::spawn(move || {
        let status = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if let Err(e) = status {
            log::debug!("done sound: {program}: {e}");
        }
    });
}
