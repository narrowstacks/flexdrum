//! Linux: no display profile or accent color source yet (colord is on the roadmap).

use gpui_kit::Window;

pub use super::posix::{physical_memory, process_cpu_time, thread_cpu_time};

pub const MAC: bool = false;

/// The chosen program, or `xdg-open` for the default app.
pub fn open_command(app: Option<&std::path::Path>) -> std::process::Command {
    std::process::Command::new(app.map_or(std::ffi::OsStr::new("xdg-open"), |a| a.as_os_str()))
}

/// Child programs open no window here; nothing to do.
pub fn no_console_window(_cmd: &mut std::process::Command) {}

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

/// English key; `platform::trash_label` gives the shown name.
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

// Secrets live in the freedesktop Secret Service (GNOME Keyring, KWallet) over D-Bus, through
// oo7 as GPUI uses it. Items are found by the `service` and `account` attributes, the names the
// macOS Keychain uses. The calls block the caller, as the Keychain's do, and the keyring may ask
// to be unlocked first.

const SECRET_SERVICE: &str = "Flexdrum";

fn secret_attributes(account: &str) -> [(&'static str, &str); 2] {
    [("service", SECRET_SERVICE), ("account", account)]
}

/// The default collection; Err when no Secret Service is running.
async fn connect() -> Result<oo7::Keyring, String> {
    oo7::Keyring::new()
        .await
        .map_err(|e| format!("no Secret Service (GNOME Keyring or KWallet) is running: {e}"))
}

/// Unlocks it, which may show the desktop's unlock prompt.
async fn unlock(keyring: &oo7::Keyring) -> Result<(), String> {
    keyring
        .unlock()
        .await
        .map_err(|e| format!("the keyring is locked: {e}"))
}

/// The default collection, unlocked; Err says why there is none to use.
async fn keyring() -> Result<oo7::Keyring, String> {
    let keyring = connect().await?;
    unlock(&keyring).await?;
    Ok(keyring)
}

/// None when the secret is not stored, and also when no Secret Service is running: nothing can
/// be stored then, and a machine without one (a minimal desktop) should not warn at every start.
/// Saving reports it instead.
pub fn secret_get(account: &str) -> Result<Option<String>, String> {
    futures_lite::future::block_on(async {
        let keyring = match connect().await {
            Ok(k) => k,
            Err(e) => {
                log::info!("secrets last for the session: {e}");
                return Ok(None);
            }
        };
        // A keyring left locked (its prompt dismissed) is an error, not an empty store.
        unlock(&keyring).await?;
        let items = keyring
            .search_items(&secret_attributes(account))
            .await
            .map_err(|e| format!("Secret Service: {e}"))?;
        let Some(item) = items.first() else {
            return Ok(None);
        };
        item.unlock()
            .await
            .map_err(|e| format!("Secret Service: {e}"))?;
        let secret = item
            .secret()
            .await
            .map_err(|e| format!("Secret Service: {e}"))?;
        String::from_utf8(secret.to_vec())
            .map(Some)
            .map_err(|e| format!("Secret Service: {e}"))
    })
}

pub fn secret_set(account: &str, secret: &str) -> Result<(), String> {
    futures_lite::future::block_on(async {
        keyring()
            .await?
            .create_item(
                &format!("{SECRET_SERVICE} ({account})"),
                &secret_attributes(account),
                secret.as_bytes(),
                true,
            )
            .await
            .map_err(|e| format!("Secret Service: {e}"))
    })
}

/// With no Secret Service running nothing can be stored, so there is nothing to remove.
pub fn secret_delete(account: &str) -> Result<(), String> {
    futures_lite::future::block_on(async {
        let Ok(keyring) = connect().await else {
            return Ok(());
        };
        unlock(&keyring).await?;
        keyring
            .delete(&secret_attributes(account))
            .await
            .map_err(|e| format!("Secret Service: {e}"))
    })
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
