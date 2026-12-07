//! Free space on the volume holding a folder, for the disk space check before scans and saves.

use std::path::Path;

/// Bytes free to this user on the volume holding `dir` (its nearest existing ancestor when it
/// does not exist yet). None when it cannot be read. `$FLEXDRUM_FREE_BYTES` overrides it, so UI
/// tests can run out of room.
pub fn free_bytes(dir: &Path) -> Option<u64> {
    if let Some(v) = std::env::var_os("FLEXDRUM_FREE_BYTES") {
        return v.to_str()?.parse().ok();
    }
    let existing = dir.ancestors().find(|p| p.exists())?;
    os_free_bytes(existing)
}

#[cfg(unix)]
fn os_free_bytes(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL-terminated path and `s` a writable statvfs.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    // f_bavail: blocks free to an unprivileged user; f_frsize: their size.
    #[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
    Some(u64::from(s.f_bavail as u64) * u64::from(s.f_frsize as u64))
}

#[cfg(windows)]
fn os_free_bytes(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut avail: u64 = 0;
    // SAFETY: `wide` is NUL-terminated; the out pointer is valid, the others may be null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut avail,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    // Bytes free to the calling user (quotas applied).
    (ok != 0).then_some(avail)
}

#[cfg(not(any(unix, windows)))]
fn os_free_bytes(_dir: &Path) -> Option<u64> {
    None
}
