//! Windows: no display profile or accent color source yet (WCS is on the roadmap).

use std::time::Duration;

use gpui_kit::Window;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadTimes,
};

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

/// Not read on Windows yet.
pub fn resident_memory() -> Option<u64> {
    None
}

/// No Recycle Bin code yet: the file is kept.
pub fn move_to_trash(_path: &std::path::Path) -> Result<(), String> {
    Err("moving to the Recycle Bin is not supported on Windows yet".into())
}

pub fn os_version() -> String {
    "Windows".into()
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
