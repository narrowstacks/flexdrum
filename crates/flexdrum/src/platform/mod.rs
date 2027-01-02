//! The app's per-OS code, laid out like `flextight-transport`: this file names the interface,
//! one file per OS implements it. Nothing outside this module checks the target OS; labels and
//! key choices read [`MAC`].
//!
//! The interface is the list of wrappers below, each calling `imp::<name>`, so a function that
//! is missing from an OS file, or has a different signature there, fails to compile on that OS.
//! There is no glob re-export: a function an OS file adds is not reachable until it is declared
//! here. `free_bytes` is one file for every OS (`disk.rs`). `tools/check-platform.sh` type-checks
//! this module for Windows and Linux from a Mac, where the app crate itself cannot be.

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
/// The UI test runner's app context (GPUI has its visual test context on macOS only).
#[cfg(feature = "ui-test")]
pub mod uitest;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux as imp;
#[cfg(target_os = "macos")]
use macos as imp;
#[cfg(target_os = "windows")]
use windows as imp;

pub use disk::free_bytes;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use gpui_kit::Window;

use crate::notify::Notification;

/// True on macOS, false on Windows and Linux. The one place the rest of the app learns which:
/// Cmd or Ctrl as the command modifier, Mac key symbols, the system's reserved keys, and the
/// display profile and accent color the OS provides.
pub const MAC: bool = imp::MAC;

/// The app's reverse-DNS id. Windows carry it (the Wayland app id, the X11 window class), so a
/// Linux desktop finds `org.flexdrum.Flexdrum.desktop`, with the app's name and icon, for them.
pub const APP_ID: &str = "org.flexdrum.Flexdrum";

/// ICC data of the screen the window is on.
pub fn display_icc(window: &Window) -> Option<Vec<u8>> {
    imp::display_icc(window)
}

/// Refresh rate of the screen the window is on.
pub fn screen_fps(window: &Window) -> Option<u32> {
    imp::screen_fps(window)
}

/// Font files the app carries for a system with none of GPUI's UI font families installed (a
/// bare container, a minimal window-manager install). Empty where the OS always has one.
pub const FALLBACK_FONTS: &[&[u8]] = imp::FALLBACK_FONTS;

/// The family GPUI's `.SystemUIFont` stands for, where it may not be installed (Linux names a
/// fixed family). None where it is always the OS's own UI font.
pub const SYSTEM_UI_FAMILY: Option<&str> = imp::SYSTEM_UI_FAMILY;

/// The OS accent color as 0xRRGGBB.
pub fn system_accent() -> Option<u32> {
    imp::system_accent()
}

/// What the performance profile is chosen from: installed memory, cores and CPU architecture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Machine {
    /// Installed RAM in bytes, when the OS says.
    pub ram: Option<u64>,
    /// CPU threads that run at once (logical cores).
    pub cores: usize,
    /// The CPU is ARM (Apple silicon on a Mac), whose GPU draws the blurred live effects and
    /// redraws the window with room to spare; an Intel Mac's integrated GPU may not.
    pub arm: bool,
}

/// This machine's memory, cores and architecture. The app reads it once, at startup. Cores and
/// architecture are the same on every OS (the standard library's count, the build's
/// architecture), so only the memory comes from the OS files.
pub fn machine() -> Machine {
    Machine {
        ram: imp::physical_memory(),
        cores: std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get),
        arm: cfg!(target_arch = "aarch64"),
    }
}

/// The app's resident memory in bytes, for the performance overlay.
pub fn resident_memory() -> Option<u64> {
    imp::resident_memory()
}

/// The OS name and version, for diagnostics.
pub fn os_version() -> String {
    imp::os_version()
}

/// What the user calls the Trash, as an English key: "Recycle Bin" on Windows, "Trash"
/// elsewhere. `i18n::trash_label` gives the shown name.
pub fn trash_label() -> &'static str {
    imp::trash_label()
}

/// Moves a file to the Trash (Finder's on macOS, `gio trash` on Linux, the Recycle Bin on
/// Windows), where the user can put it back; never deletes without asking. Windows refuses
/// files off local drives, which have no Recycle Bin.
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    imp::move_to_trash(path)
}

/// CPU time of the calling thread, for the UI test bench.
pub fn thread_cpu_time() -> Duration {
    imp::thread_cpu_time()
}

/// CPU time of the whole process, for the UI test bench.
pub fn process_cpu_time() -> Duration {
    imp::process_cpu_time()
}

/// Lowers the calling thread to background priority (`true`), or puts it back (`false`) to the
/// priority it had before it was lowered (normal for a thread never lowered). macOS uses the
/// utility QoS class, Windows below-normal priority. A no-op on Linux, where a thread cannot
/// raise its priority again without privileges. The worker pool calls it (see `main`).
pub fn set_thread_background(on: bool) {
    imp::set_thread_background(on)
}

// Job notifications (see `crate::notify`). macOS posts through `UNUserNotificationCenter`;
// without an app bundle (a dev binary) it bounces the Dock icon instead. Windows shows a tray
// icon's balloon (a toast on Windows 10 and 11). Linux has no desktop notification code yet: it
// reports [`Delivery::Unavailable`] and the app shows the text in its status line.

/// Asks for permission to notify, when the first batch starts.
pub fn prepare_notifications() {
    imp::prepare_notifications()
}

/// Shows one notification and says how it went.
pub fn post_notification(n: &Notification, sound: bool) -> Delivery {
    imp::post_notification(n, sound)
}

/// Clicks on notifications and delivery problems, where the OS reports them.
pub fn notification_events() -> Option<async_channel::Receiver<NotificationEvent>> {
    imp::notification_events()
}

/// Puts the failed-job count on the app icon; 0 clears it.
pub fn set_badge(failed: u32) {
    imp::set_badge(failed)
}

/// Opens `file` in `app` (an application the user chose in Settings > Export: a bundle on macOS,
/// a program elsewhere), or in the file's default application when `app` is None. Returns
/// once the program has been started.
pub fn open_in_app(app: Option<&Path>, file: &Path) -> Result<(), String> {
    let mut cmd = imp::open_command(app);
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
    let (program, args): (&str, &[&str]) = imp::DONE_SOUND;
    std::thread::spawn(move || {
        let mut cmd = Command::new(program);
        imp::no_console_window(&mut cmd);
        let status = cmd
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

/// The folders where a new terminal looks for a program. The app's own `PATH` is not enough: macOS
/// starts it with a short one, and Windows keeps the one from its start.
pub fn terminal_dirs() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    dirs.extend(imp::more_terminal_dirs());
    dirs.retain(|d| d.is_absolute());
    dirs
}

/// The folder of one user's programs, which not every shell has in its `PATH`.
pub fn home_bin() -> Option<PathBuf> {
    imp::home_bin()
}

/// Whether a new terminal finds the program `name`. Blocking.
pub fn shell_finds(name: &str) -> bool {
    imp::shell_finds(name)
}

/// The command that puts `flexctl` where a terminal finds it.
pub fn flexctl_command() -> String {
    imp::flexctl_command()
}

/// The program behind Share this scanner (`crates/flexdrum-host`), called `name`, as it comes with
/// this copy of the app. On macOS it is an application inside this one.
pub fn host_program(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    imp::host_program(&exe, &format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// Starts the host program `path` so that it stays when the app ends.
pub fn start_host(path: &Path, args: &[String]) -> Result<(), String> {
    let mut cmd = imp::host_command(path);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Becomes the host program: for the AppImage, whose one entry point is the app. Returns only when
/// that failed.
pub fn become_host(path: &Path) -> std::io::Error {
    imp::become_host(path)
}

/// The desktop shows no tray icons (GNOME without an extension). Blocking.
pub fn tray_missing() -> bool {
    imp::tray_missing()
}

/// What `program arg` prints; None when it does not run or fails.
pub fn output_of(program: &Path, arg: &str) -> Option<String> {
    let mut cmd = Command::new(program);
    imp::no_console_window(&mut cmd);
    let out = cmd.arg(arg).stdin(Stdio::null()).output().ok()?;
    (out.status.success()).then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The secret stored under `account` in the OS credential store (macOS Keychain, Windows
/// Credential Manager, the Secret Service on Linux), or None when there is none. Secrets are
/// keyed by an account name such as `network-host`; the app name is the service.
pub fn secret_get(account: &str) -> Result<Option<String>, String> {
    imp::secret_get(account)
}

/// What the OS credential store can do, asked after a failed save so the message can say what
/// to install or set up. Always `Ready` on macOS and Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretStoreState {
    /// No store answers (Linux with no Secret Service provider running or installed).
    Missing,
    /// A store runs but has no default keyring to save in, and could not make one.
    NoDefault,
    Ready,
}

pub fn secret_store_state() -> SecretStoreState {
    imp::secret_store_state()
}

/// Stores `secret` under `account`, replacing any earlier one.
pub fn secret_set(account: &str, secret: &str) -> Result<(), String> {
    imp::secret_set(account, secret)
}

/// Removes the secret under `account`. Removing one that is not there is not an error.
pub fn secret_delete(account: &str) -> Result<(), String> {
    imp::secret_delete(account)
}

// Software updates (see `crate::updates`). macOS hands them to Sparkle and Windows to WinSparkle.
// Both are loaded at run time from the installed app (`Contents/Frameworks/Sparkle.framework`,
// `WinSparkle.dll` beside the program), so a build without them has no updater and still runs.
// Linux has no updater: the app reads the appcast itself and says how to update.

/// What the OS's updater tells the app, from any thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// Linux has no updater to send them.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub enum UpdaterEvent {
    /// It has started an installer, and the app must quit.
    Quit,
    /// A check found an update.
    Found,
    /// A check found none, or the person skipped the one it found.
    NotFound,
}

/// This OS's appcast file beside each release: `appcast.xml` (macOS, Sparkle's usual name),
/// `appcast-windows.xml`, `appcast-linux.xml`.
pub const APPCAST: &str = imp::APPCAST;

/// Starts the OS's updater with the appcast at `feed`, verified with the base64 Ed25519
/// `public_key`, checking once a day when `auto`. `tell` gets its events, from any thread. False
/// when there is no updater.
pub fn updater_start(feed: &str, public_key: &str, auto: bool, tell: fn(UpdaterEvent)) -> bool {
    imp::updater_start(feed, public_key, auto, tell)
}

/// Checks for updates now, with the updater's own window. Does nothing without one.
pub fn updater_check() {
    imp::updater_check()
}

/// Turns the updater's daily check on or off.
pub fn updater_set_auto(on: bool) {
    imp::updater_set_auto(on)
}

/// The quit guard has let the app quit: when the updater was waiting on that to install (Sparkle's
/// Install and Relaunch), hands over to it, and it quits and relaunches the app itself. False
/// when nothing waits, and the caller quits as usual.
pub fn updater_install_now() -> bool {
    imp::updater_install_now()
}

/// Shuts the updater down, at quit (WinSparkle asks for it; the others need nothing).
pub fn updater_stop() {
    imp::updater_stop()
}

// The app that opens 3F scans (.fff and .3f) when the user double-clicks one. macOS lets an app
// set it (LaunchServices). Windows 10 and 11 do not: the app registers itself and opens Settings
// > Default apps, where the user picks it. Linux writes the user's mimeapps.list.

/// What [`open_scans_here`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanDefault {
    /// The OS now opens 3F scans in Flexdrum.
    Set,
    /// The OS lets only the user choose: its settings are open, and the user must pick Flexdrum.
    UserMustChoose,
}

/// True where the OS lets only the user set the default (Windows): [`open_scans_here`] opens
/// the OS settings, and the button says so.
pub const DEFAULT_APP_IN_OS_SETTINGS: bool = imp::DEFAULT_APP_IN_OS_SETTINGS;

/// True when the OS opens 3F scans in Flexdrum, false when it opens them in another app or in
/// none, None when it cannot tell (for example a build that does not run from its app bundle).
pub fn opens_scans() -> Option<bool> {
    imp::opens_scans()
}

/// Makes Flexdrum the app that opens 3F scans, or, where the OS lets only the user choose,
/// registers it and opens the OS's settings for the user. It can wait on a child process or the
/// OS for a moment, so call it off the UI thread.
pub fn open_scans_here() -> Result<ScanDefault, String> {
    imp::open_scans_here()
}

// One running copy (see `crate::single_instance`). macOS and Linux use a Unix socket beside a
// lock file (`posix.rs`), in `$XDG_RUNTIME_DIR` when it is set and otherwise in the config
// folder. Windows uses a named pipe; the pipe itself is the claim.

/// How this process's claim to be the one running copy went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstanceClaim {
    /// No other copy runs. This one now listens, and calls `on_message` for each later launch.
    First,
    /// Another copy runs and took the message: this process should exit.
    Forwarded,
    /// Neither worked (the reason says why): run as usual, without listening.
    Unavailable(String),
}

/// Largest message the running copy reads from a later launch.
pub const MAX_INSTANCE_MESSAGE: usize = 1 << 20;

/// Claims the one running copy called `name`, or sends `message` to the copy that has the claim.
/// `dir` is a folder of the user's own for the socket where the OS needs one. `on_message` is
/// called on a background thread with each message a later launch sends, at most
/// [`MAX_INSTANCE_MESSAGE`] bytes.
pub fn claim_instance(
    name: &str,
    dir: &Path,
    message: &[u8],
    on_message: Box<dyn Fn(Vec<u8>) + Send + Sync>,
) -> InstanceClaim {
    imp::claim_instance(name, dir, message, on_message)
}

/// The two directions of a program connected to [`listen_control`]. On Windows a write waits for
/// a read under way on the same connection, so read and write in turns.
pub struct ControlClient {
    pub read: Box<dyn std::io::Read + Send>,
    pub write: Box<dyn std::io::Write + Send>,
}

/// Listens for programs of the same user on this computer, next to [`claim_instance`]'s own
/// socket or pipe and by the same rules, and calls `on_client` on a thread of its own for each.
/// Returns the address that they connect to. Fails when another copy already listens.
pub fn listen_control(
    name: &str,
    dir: &Path,
    on_client: std::sync::Arc<dyn Fn(ControlClient) + Send + Sync>,
) -> std::io::Result<String> {
    imp::listen_control(name, dir, on_client)
}

/// A path as bytes that [`path_from_bytes`] turns back into the same path on this OS, including
/// names that are not valid Unicode.
pub fn path_to_bytes(path: &Path) -> Vec<u8> {
    imp::path_to_bytes(path)
}

/// The path [`path_to_bytes`] gave `bytes`, or None when they cannot be one.
pub fn path_from_bytes(bytes: &[u8]) -> Option<std::path::PathBuf> {
    imp::path_from_bytes(bytes)
}
