use std::path::Path;
use std::process::Command;
use std::time::Duration;

use tray_icon::menu::{MenuEvent, MenuEventReceiver};

pub const TEMPLATE_ICON: bool = false;
/// Desktops list the icon by it.
pub const TITLE: Option<&str> = Some("Flexdrum");
/// A left click does not open the menu, so it opens the app.
pub const CLICK_OPENS_APP: bool = true;

pub use super::plain::{set_icon, with_icon};

pub fn init() {}

/// The icon has a thread of its own (D-Bus), so there is no loop to run.
pub fn next_event(menu: &MenuEventReceiver, time: Duration) -> Option<MenuEvent> {
    menu.recv_timeout(time).ok()
}

/// A notification, with the desktop's own tool. The menu shows the pairing code too, so a desktop
/// without the tool loses nothing.
pub fn tell(title: &str, text: &str) {
    let r = Command::new("notify-send")
        .args([
            "--app-name=Flexdrum",
            "--icon=flexdrum",
            "--expire-time=60000",
        ])
        .args(["--", title, text])
        .status();
    if let Err(e) = r {
        log::info!("notify-send: {e}");
    }
}

pub fn app_command(exe: &Path) -> Command {
    match std::env::var_os("APPIMAGE") {
        Some(image) => Command::new(image),
        None => super::sibling_app(exe),
    }
}
