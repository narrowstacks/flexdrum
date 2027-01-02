//! What differs per OS: the event loop that an icon needs, a message, and how Flexdrum opens.

use std::path::Path;
use std::process::Stdio;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod imp;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod imp;
#[cfg(windows)]
#[path = "windows.rs"]
mod imp;

pub use imp::{CLICK_OPENS_APP, TEMPLATE_ICON, TITLE, init, next_event, set_icon, tell, with_icon};

/// An icon that brings its own colors.
#[cfg(not(target_os = "macos"))]
mod plain {
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

    pub fn with_icon(b: TrayIconBuilder, icon: Icon) -> TrayIconBuilder {
        b.with_icon(icon)
    }

    pub fn set_icon(tray: &TrayIcon, icon: Option<Icon>) -> tray_icon::Result<()> {
        tray.set_icon(icon)
    }
}

/// Opens Flexdrum, or brings it to the front: it opens one window only.
pub fn open_app(exe: &Path) -> std::io::Result<()> {
    let mut child = imp::app_command(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// The app beside this program.
#[cfg(not(target_os = "macos"))]
fn sibling_app(exe: &Path) -> std::process::Command {
    std::process::Command::new(
        exe.with_file_name(format!("flexdrum{}", std::env::consts::EXE_SUFFIX)),
    )
}
