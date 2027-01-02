//! Linux: no display profile or accent color source yet (colord is on the roadmap).

use gpui_kit::Window;

pub use super::posix::{
    INSTALL_FLEXCTL, become_host, claim_instance, home_bin, listen_control, path_from_bytes,
    path_to_bytes, physical_memory, process_cpu_time, shell_finds, thread_cpu_time,
};

pub const DEFAULT_APP_IN_OS_SETTINGS: bool = false;

pub const MAC: bool = false;

/// IBM Plex Sans, the family GPUI's `.SystemUIFont` names on Linux (`assets/fonts/README.md`).
/// GPUI's Linux text system names IBM Plex Sans for `.SystemUIFont`, which few desktops install.
pub const SYSTEM_UI_FAMILY: Option<&str> = Some("IBM Plex Sans");

pub const FALLBACK_FONTS: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../../assets/fonts/IBMPlexSans-SemiBold.ttf"),
];

/// The chosen program, or `xdg-open` for the default app.
pub fn open_command(app: Option<&std::path::Path>) -> std::process::Command {
    std::process::Command::new(app.map_or(std::ffi::OsStr::new("xdg-open"), |a| a.as_os_str()))
}

pub fn more_terminal_dirs() -> Vec<std::path::PathBuf> {
    Vec::new()
}

pub fn flexctl_command() -> String {
    INSTALL_FLEXCTL.into()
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

// Secrets live in the freedesktop Secret Service (GNOME Keyring, KWallet, KeePassXC) over D-Bus,
// through oo7 as GPUI uses it. Items are found by the `service` and `account` attributes, the
// names the macOS Keychain uses, in the store's default collection. The calls block the caller,
// as the Keychain's do, and the store may ask to be unlocked first.
//
// Only saving makes a default collection when the store has none. Reading and removing never
// do: on a store with no default keyring (GNOME Keyring started without PAM, KeePassXC with no
// exposed group) that shows a "new keyring" or "new database" dialog, and reading happens at
// start (#469).

use oo7::dbus::{Collection, Service};

const SECRET_SERVICE: &str = "Flexdrum";

fn secret_attributes(account: &str) -> [(&'static str, &str); 2] {
    [("service", SECRET_SERVICE), ("account", account)]
}

/// The Secret Service; Err when none answers on the session bus.
async fn service() -> Result<Service, String> {
    Service::new()
        .await
        .map_err(|e| format!("no Secret Service is running: {e}"))
}

/// The store's default collection, None when it has none.
async fn default_collection(service: &Service) -> Result<Option<Collection>, String> {
    service
        .with_alias(Service::DEFAULT_COLLECTION)
        .await
        .map_err(|e| format!("Secret Service: {e}"))
}

/// Unlocks `c` when it is locked, which may show the store's unlock prompt.
async fn unlock(c: &Collection) -> Result<(), String> {
    if c.is_locked().await.unwrap_or(true) {
        c.unlock(None)
            .await
            .map_err(|e| format!("the keyring is locked: {e}"))?;
    }
    Ok(())
}

/// None when the secret is not stored, and also when no Secret Service is running or it has no
/// default collection: nothing can be stored then, and a machine without one (a minimal
/// desktop) should not warn at every start. Saving reports it instead.
pub fn secret_get(account: &str) -> Result<Option<String>, String> {
    futures_lite::future::block_on(async {
        let service = match service().await {
            Ok(s) => s,
            Err(e) => {
                log::info!("secrets last for the session: {e}");
                return Ok(None);
            }
        };
        let Some(c) = default_collection(&service).await? else {
            log::info!("secrets last for the session: the Secret Service has no default keyring");
            return Ok(None);
        };
        // A keyring left locked (its prompt dismissed) is an error, not an empty store.
        unlock(&c).await?;
        let items = c
            .search_items(&secret_attributes(account))
            .await
            .map_err(|e| format!("Secret Service: {e}"))?;
        let Some(item) = items.first() else {
            return Ok(None);
        };
        if item.is_locked().await.unwrap_or(true) {
            item.unlock(None)
                .await
                .map_err(|e| format!("Secret Service: {e}"))?;
        }
        let secret = item
            .secret()
            .await
            .map_err(|e| format!("Secret Service: {e}"))?;
        String::from_utf8(secret.to_vec())
            .map(Some)
            .map_err(|e| format!("Secret Service: {e}"))
    })
}

/// Whether a Secret Service answers on the session bus, and whether it has a default
/// collection to save in (locked or not).
pub fn secret_store_state() -> super::SecretStoreState {
    futures_lite::future::block_on(async {
        let Ok(service) = service().await else {
            return super::SecretStoreState::Missing;
        };
        match default_collection(&service).await {
            Ok(Some(_)) => super::SecretStoreState::Ready,
            _ => super::SecretStoreState::NoDefault,
        }
    })
}

/// Makes the default collection first when the store has none, which shows the store's own
/// dialog for it.
pub fn secret_set(account: &str, secret: &str) -> Result<(), String> {
    futures_lite::future::block_on(async {
        let service = service().await?;
        let c = service
            .default_collection()
            .await
            .map_err(|e| format!("no default keyring: {e}"))?;
        unlock(&c).await?;
        c.create_item(
            &format!("{SECRET_SERVICE} ({account})"),
            &secret_attributes(account),
            secret.as_bytes(),
            true,
            None,
        )
        .await
        .map(|_| ())
        .map_err(|e| format!("Secret Service: {e}"))
    })
}

/// With no Secret Service running, or no default collection, nothing can be stored, so there
/// is nothing to remove.
pub fn secret_delete(account: &str) -> Result<(), String> {
    futures_lite::future::block_on(async {
        let Ok(service) = service().await else {
            return Ok(());
        };
        let Some(c) = default_collection(&service).await? else {
            return Ok(());
        };
        unlock(&c).await?;
        for item in c
            .search_items(&secret_attributes(account))
            .await
            .map_err(|e| format!("Secret Service: {e}"))?
        {
            item.delete(None)
                .await
                .map_err(|e| format!("Secret Service: {e}"))?;
        }
        Ok(())
    })
}

/// Not on Linux: lowering a thread's nice value cannot be undone without privileges.
pub fn set_thread_background(_on: bool) {}

// No updater on Linux: `crate::updates` checks the appcast and says how to update.
pub const APPCAST: &str = "appcast-linux.xml";

pub fn updater_start(
    _feed: &str,
    _public_key: &str,
    _auto: bool,
    _tell: fn(super::UpdaterEvent),
) -> bool {
    false
}

pub fn updater_check() {}

pub fn updater_set_auto(_on: bool) {}

pub fn updater_install_now() -> bool {
    false
}

pub fn updater_stop() {}

// The application for 3F scans: the freedesktop way, as `xdg-mime default` does it, without
// needing xdg-utils. The scan type comes from packaging/linux/org.flexdrum.Flexdrum.xml (the
// .deb installs it for everyone, this code for the user), the default from the user's
// mimeapps.list, and the application from org.flexdrum.Flexdrum.desktop (the .deb's, or one this
// code writes for an AppImage or a build from source).

use std::path::{Path, PathBuf};

const SCAN_MIME: &str = "image/x-hasselblad-3f";
const MIME_PACKAGE: &str = include_str!("../../../../packaging/linux/org.flexdrum.Flexdrum.xml");
const MIME_FILE: &str = "org.flexdrum.Flexdrum.xml";
const DESKTOP_ID: &str = "org.flexdrum.Flexdrum.desktop";
/// The icon the desktop file names (`Icon=flexdrum`), as the packages install it.
const ICONS: [(&str, &[u8]); 2] = [
    (
        "icons/hicolor/scalable/apps/flexdrum.svg",
        include_bytes!("../../../../packaging/icons/flexdrum.svg"),
    ),
    (
        "icons/hicolor/512x512/apps/flexdrum.png",
        include_bytes!("../../../../packaging/icons/flexdrum.png"),
    ),
];
const DEFAULTS: &str = "Default Applications";
const ADDED: &str = "Added Associations";

fn home_dir(var: &str, fallback: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(fallback)))
}

fn data_home() -> Option<PathBuf> {
    home_dir("XDG_DATA_HOME", ".local/share")
}

fn mimeapps_list() -> Option<PathBuf> {
    home_dir("XDG_CONFIG_HOME", ".config").map(|c| c.join("mimeapps.list"))
}

/// The system data folders, where a package puts its desktop file.
fn data_dirs() -> Vec<PathBuf> {
    let dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.split(':')
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// The first application in `list`'s `section` for `mime`.
fn mimeapps_first(list: &str, section: &str, mime: &str) -> Option<String> {
    let mut inside = false;
    for line in list.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == format!("[{section}]");
        } else if inside
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == mime
        {
            return value
                .split(';')
                .map(str::trim)
                .find(|v| !v.is_empty())
                .map(str::to_string);
        }
    }
    None
}

/// `list` with `app` first for `mime` in `section`, keeping the other entries and the other
/// applications for that type.
fn mimeapps_put_first(list: &str, section: &str, mime: &str, app: &str) -> String {
    let header = format!("[{section}]");
    let mut out: Vec<String> = Vec::new();
    let mut inside = false;
    let mut seen_section = false;
    let mut done = false;
    let entry = |rest: &[&str]| {
        let mut apps = vec![app];
        apps.extend(rest.iter().copied().filter(|a| !a.is_empty() && *a != app));
        format!("{mime}={};", apps.join(";"))
    };
    for raw in list.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            if inside && !done {
                out.push(entry(&[]));
                done = true;
            }
            inside = line == header;
            seen_section |= inside;
        } else if inside
            && !done
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == mime
        {
            let rest: Vec<&str> = value.split(';').map(str::trim).collect();
            out.push(entry(&rest));
            done = true;
            continue;
        }
        out.push(raw.to_string());
    }
    if inside && !done {
        out.push(entry(&[]));
    } else if !seen_section {
        if out.last().is_some_and(|l| !l.trim().is_empty()) {
            out.push(String::new());
        }
        out.push(header);
        out.push(entry(&[]));
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// The desktop file for this program when no package installed one: the AppImage itself when
/// running from one, otherwise this executable.
fn desktop_entry(exec: &Path) -> String {
    let template = include_str!("../../../../packaging/linux/flexdrum.desktop");
    let exec = exec.display().to_string();
    // The Exec key quotes its program (Desktop Entry spec, "The Exec key").
    let quoted = format!(
        "\"{}\"",
        exec.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('`', "\\`")
            .replace('$', "\\$")
    );
    template
        .lines()
        .map(|l| {
            if l.starts_with("Exec=") {
                format!("Exec={quoted} %F")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub fn opens_scans() -> Option<bool> {
    let list = std::fs::read_to_string(mimeapps_list()?).unwrap_or_default();
    Some(mimeapps_first(&list, DEFAULTS, SCAN_MIME).as_deref() == Some(DESKTOP_ID))
}

pub fn open_scans_here() -> Result<super::ScanDefault, String> {
    let data = data_home().ok_or("HOME is not set")?;
    // The scan type, for this user.
    let mime_dir = data.join("mime");
    let package = mime_dir.join("packages").join(MIME_FILE);
    write_file(&package, MIME_PACKAGE)?;
    match std::process::Command::new("update-mime-database")
        .arg(&mime_dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(s) if !s.success() => log::warn!("update-mime-database: {s}"),
        Err(e) => log::warn!("update-mime-database: {e}"),
        Ok(_) => {}
    }
    // The application: a package's desktop file, or one for this program.
    let apps = data.join("applications");
    let user_desktop = apps.join(DESKTOP_ID);
    let packaged = data_dirs()
        .iter()
        .any(|d| d.join("applications").join(DESKTOP_ID).is_file());
    if !packaged || user_desktop.is_file() {
        let exec = std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .or_else(|| std::env::current_exe().ok())
            .ok_or("cannot find the program file")?;
        write_file(&user_desktop, &desktop_entry(&exec))?;
        // Its icon: without it the desktop shows a generic one for the window and the file type.
        for (path, bytes) in ICONS {
            write_bytes(&data.join(path), bytes)?;
        }
    }
    // The default.
    let list_path = mimeapps_list().ok_or("HOME is not set")?;
    let list = match std::fs::read_to_string(&list_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", list_path.display())),
    };
    let list = mimeapps_put_first(&list, ADDED, SCAN_MIME, DESKTOP_ID);
    let list = mimeapps_put_first(&list, DEFAULTS, SCAN_MIME, DESKTOP_ID);
    write_file(&list_path, &list)?;
    Ok(super::ScanDefault::Set)
}

fn write_file(path: &Path, text: &str) -> Result<(), String> {
    write_bytes(path, text.as_bytes())
}

fn write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn host_program(exe: &std::path::Path, name: &str) -> std::path::PathBuf {
    exe.with_file_name(name)
}

/// In a process group of its own, so Ctrl+C in the terminal of the app does not end it.
pub fn host_command(path: &std::path::Path) -> std::process::Command {
    use std::os::unix::process::CommandExt as _;
    let mut c = std::process::Command::new(path);
    c.process_group(0);
    c
}

/// Whether something on the desktop takes tray icons. Without an answer, as if it does.
pub fn tray_missing() -> bool {
    let out = std::process::Command::new("gdbus")
        .args(["call", "--session", "--dest", "org.freedesktop.DBus"])
        .args(["--object-path", "/org/freedesktop/DBus"])
        .args(["--method", "org.freedesktop.DBus.NameHasOwner"])
        .arg("org.kde.StatusNotifierWatcher")
        .stdin(std::process::Stdio::null())
        .output();
    out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("false"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_file_is_named_for_the_app_id() {
        // A Linux desktop matches a window to its desktop file by the window's app id.
        assert_eq!(DESKTOP_ID, format!("{}.desktop", crate::platform::APP_ID));
        let entry = include_str!("../../../../packaging/linux/flexdrum.desktop");
        assert!(entry.lines().any(|l| l == "Icon=flexdrum"));
        assert!(
            ICONS
                .iter()
                .all(|(p, _)| p.ends_with("/flexdrum.svg") || p.ends_with("/flexdrum.png"))
        );
    }

    #[test]
    fn an_empty_list_gets_the_section_and_the_default() {
        let s = mimeapps_put_first("", DEFAULTS, SCAN_MIME, DESKTOP_ID);
        assert_eq!(
            s,
            "[Default Applications]\nimage/x-hasselblad-3f=org.flexdrum.Flexdrum.desktop;\n"
        );
        assert_eq!(
            mimeapps_first(&s, DEFAULTS, SCAN_MIME).as_deref(),
            Some(DESKTOP_ID)
        );
    }

    #[test]
    fn flexdrum_goes_first_and_the_other_entries_stay() {
        let list = "[Added Associations]\ntext/plain=a.desktop;\n\n[Default Applications]\nimage/png=b.desktop;\nimage/x-hasselblad-3f=other.desktop;org.flexdrum.Flexdrum.desktop;\n\n[Removed Associations]\nx/y=c.desktop;\n";
        let s = mimeapps_put_first(list, DEFAULTS, SCAN_MIME, DESKTOP_ID);
        assert!(s.contains("image/png=b.desktop;\n"));
        assert!(s.contains("image/x-hasselblad-3f=org.flexdrum.Flexdrum.desktop;other.desktop;\n"));
        assert!(s.contains("[Removed Associations]\nx/y=c.desktop;"));
        assert!(s.contains("text/plain=a.desktop;"));
        assert_eq!(
            mimeapps_first(&s, DEFAULTS, SCAN_MIME).as_deref(),
            Some(DESKTOP_ID)
        );
        // Only the section asked for changes.
        assert_eq!(mimeapps_first(&s, ADDED, SCAN_MIME), None);
    }

    #[test]
    fn a_missing_entry_goes_at_the_end_of_its_section() {
        let list = "[Default Applications]\nimage/png=b.desktop;\n[Removed Associations]\nx/y=c.desktop;\n";
        let s = mimeapps_put_first(list, DEFAULTS, SCAN_MIME, DESKTOP_ID);
        assert_eq!(
            s,
            "[Default Applications]\nimage/png=b.desktop;\nimage/x-hasselblad-3f=org.flexdrum.Flexdrum.desktop;\n[Removed Associations]\nx/y=c.desktop;\n"
        );
    }

    #[test]
    fn the_desktop_entry_quotes_the_program() {
        let e = desktop_entry(Path::new("/home/a b/Flexdrum.AppImage"));
        assert!(e.contains("\nExec=\"/home/a b/Flexdrum.AppImage\" %F\n"));
        assert!(e.contains("MimeType=image/x-hasselblad-3f;"));
    }

    #[test]
    fn the_mime_package_covers_both_extensions() {
        assert!(MIME_PACKAGE.contains(SCAN_MIME));
        assert!(MIME_PACKAGE.contains("*.fff") && MIME_PACKAGE.contains("*.3f"));
    }
}
