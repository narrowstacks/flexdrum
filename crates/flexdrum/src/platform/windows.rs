//! Windows: no display profile or accent color source yet (WCS is on the roadmap).

use std::time::Duration;

use gpui_kit::Window;
use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::SystemInformation::{
    GlobalMemoryStatusEx, MEMORYSTATUSEX, OSVERSIONINFOW,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadTimes,
};

pub const MAC: bool = false;

/// The chosen program, or Explorer for the default app: `cmd /c start` would read `&` or `^` in
/// an unquoted path as shell syntax.
pub fn open_command(app: Option<&std::path::Path>) -> std::process::Command {
    std::process::Command::new(app.map_or(std::ffi::OsStr::new("explorer"), |a| a.as_os_str()))
}

pub const DONE_SOUND: (&str, &[&str]) = (
    "powershell",
    &[
        "-NoProfile",
        "-Command",
        "[System.Media.SystemSounds]::Asterisk.Play(); Start-Sleep -Milliseconds 900",
    ],
);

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

pub fn physical_memory() -> Option<u64> {
    // SAFETY: the struct is plain data with its length set, as the call requires.
    let mut s: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    s.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    let ok = unsafe { GlobalMemoryStatusEx(&mut s) } != 0;
    (ok && s.ullTotalPhys > 0).then_some(s.ullTotalPhys)
}

/// FILETIME ticks are 100 ns.
fn filetime(t: FILETIME) -> Duration {
    let ticks = (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Duration::from_nanos(ticks * 100)
}

pub fn thread_cpu_time() -> Duration {
    let z = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut c, mut e, mut k, mut u) = (z, z, z, z);
    // SAFETY: the pseudo handle is always valid and the out pointers are live.
    unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) };
    filetime(k) + filetime(u)
}

pub fn process_cpu_time() -> Duration {
    let z = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut c, mut e, mut k, mut u) = (z, z, z, z);
    // SAFETY: as in `thread_cpu_time`.
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) };
    filetime(k) + filetime(u)
}

/// The working set, Windows' resident memory.
pub fn resident_memory() -> Option<u64> {
    // SAFETY: plain data with its size passed; the pseudo handle is always valid.
    let mut c: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    let cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    c.cb = cb;
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, cb) } != 0;
    ok.then_some(c.WorkingSetSize as u64)
}

/// No Recycle Bin code yet: the file is kept.
pub fn move_to_trash(_path: &std::path::Path) -> Result<(), String> {
    Err("moving to the Recycle Bin is not supported on Windows yet".into())
}

/// From `RtlGetVersion`, which unlike `GetVersionEx` is not capped by the app manifest. Windows
/// 11 still reports 10.0; its builds start at 22000.
pub fn os_version() -> String {
    // SAFETY: plain data with its size set, as the call requires.
    let mut v: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
    v.dwOSVersionInfoSize = size_of::<OSVERSIONINFOW>() as u32;
    if unsafe { RtlGetVersion(&mut v) } != 0 {
        return "Windows".into();
    }
    let name = match (v.dwMajorVersion, v.dwBuildNumber) {
        (10, b) if b >= 22000 => "Windows 11".to_string(),
        (10, _) => "Windows 10".to_string(),
        (major, _) => format!("Windows {major}.{}", v.dwMinorVersion),
    };
    format!("{name} (build {})", v.dwBuildNumber)
}

pub fn prepare_notifications() {}

/// No desktop notification code on Windows yet.
pub fn post_notification(_n: &crate::notify::Notification, _sound: bool) -> super::Delivery {
    super::Delivery::Unavailable("desktop notifications are not available on Windows yet".into())
}

pub fn notification_events() -> Option<async_channel::Receiver<super::NotificationEvent>> {
    None
}

pub fn set_badge(_failed: u32) {}
