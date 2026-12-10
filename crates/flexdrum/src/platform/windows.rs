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
    GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadPriority, GetThreadTimes,
    SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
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

/// Credential Manager entries are named `Flexdrum/<account>`, as generic credentials.
fn credential_target(account: &str) -> Vec<u16> {
    format!("Flexdrum/{account}\0").encode_utf16().collect()
}

pub fn secret_get(account: &str) -> Result<Option<String>, String> {
    use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
    use windows_sys::Win32::Security::Credentials::{
        CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW,
    };
    let target = credential_target(account);
    let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `target` is NUL-terminated; on success `cred` points to a credential that is
    // read before it is freed with CredFree.
    unsafe {
        if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) == 0 {
            let e = GetLastError();
            return if e == ERROR_NOT_FOUND {
                Ok(None)
            } else {
                Err(format!("credential manager: error {e}"))
            };
        }
        let c = &*cred;
        let bytes = if c.CredentialBlob.is_null() {
            &[][..]
        } else {
            std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize)
        };
        let out = String::from_utf8(bytes.to_vec()).map_err(|e| format!("credential manager: {e}"));
        CredFree(cred.cast());
        out.map(Some)
    }
}

pub fn secret_set(account: &str, secret: &str) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredWriteW,
    };
    let mut target = credential_target(account);
    let mut blob = secret.as_bytes().to_vec();
    // SAFETY: plain data; the target and blob outlive the call, which copies them.
    let mut cred: CREDENTIALW = unsafe { std::mem::zeroed() };
    cred.Type = CRED_TYPE_GENERIC;
    cred.TargetName = target.as_mut_ptr();
    cred.CredentialBlobSize = blob.len() as u32;
    cred.CredentialBlob = blob.as_mut_ptr();
    cred.Persist = CRED_PERSIST_LOCAL_MACHINE;
    if unsafe { CredWriteW(&cred, 0) } == 0 {
        return Err(format!("credential manager: error {}", unsafe {
            GetLastError()
        }));
    }
    Ok(())
}

pub fn secret_delete(account: &str) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
    use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW};
    let target = credential_target(account);
    // SAFETY: `target` is NUL-terminated.
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        let e = unsafe { GetLastError() };
        if e != ERROR_NOT_FOUND {
            return Err(format!("credential manager: error {e}"));
        }
    }
    Ok(())
}

thread_local! {
    /// The priority this thread had before it was lowered.
    static PRIORITY_BEFORE: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

pub fn set_thread_background(on: bool) {
    // SAFETY: the pseudo handle of the calling thread, always valid.
    let me = unsafe { GetCurrentThread() };
    let priority = if on {
        if PRIORITY_BEFORE.get().is_none() {
            // SAFETY: as above.
            PRIORITY_BEFORE.set(Some(unsafe { GetThreadPriority(me) }));
        }
        THREAD_PRIORITY_BELOW_NORMAL
    } else {
        PRIORITY_BEFORE.take().unwrap_or(THREAD_PRIORITY_NORMAL)
    };
    // SAFETY: as above; a refusal leaves the priority as it was.
    unsafe { SetThreadPriority(me, priority) };
}

// WinSparkle (https://winsparkle.org), loaded from `WinSparkle.dll` beside the program at run
// time, so the binary does not link it (a dev build has no DLL and no updater). Its API is plain
// C; the functions used are all in 0.9 (EdDSA keys).

mod winsparkle {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::sync::OnceLock;

    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    };

    pub struct Api {
        pub init: unsafe extern "C" fn(),
        pub cleanup: unsafe extern "C" fn(),
        pub set_appcast_url: unsafe extern "C" fn(*const c_char),
        pub set_eddsa_public_key: unsafe extern "C" fn(*const c_char) -> c_int,
        pub set_app_details: unsafe extern "C" fn(*const u16, *const u16, *const u16),
        pub set_automatic_check_for_updates: unsafe extern "C" fn(c_int),
        pub set_can_shutdown_callback: unsafe extern "C" fn(extern "C" fn() -> c_int),
        pub set_shutdown_request_callback: unsafe extern "C" fn(extern "C" fn()),
        pub check_update_with_ui: unsafe extern "C" fn(),
    }

    static API: OnceLock<Option<Api>> = OnceLock::new();
    static QUIT: OnceLock<fn()> = OnceLock::new();

    /// The DLL's functions, when it is installed beside the program.
    pub fn api() -> Option<&'static Api> {
        API.get_or_init(load).as_ref()
    }

    // The target type is each `Api` field's own fn type, which the `f!` macro cannot name.
    #[allow(clippy::missing_transmute_annotations)]
    fn load() -> Option<Api> {
        // That file, with its own dependencies only from its folder and System32, so nothing
        // else on the search path can stand in.
        let dll = std::env::current_exe()
            .ok()?
            .with_file_name("WinSparkle.dll");
        if !dll.exists() {
            return None;
        }
        let wide = super::wide(dll.as_os_str());
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
        // SAFETY: a NUL-terminated wide path; no file handle is passed.
        let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), flags) };
        if module.is_null() {
            log::warn!("updates: could not load {}", dll.display());
            return None;
        }
        let sym = |name: &str| -> Option<*const c_void> {
            let c = CString::new(name).ok()?;
            // SAFETY: a loaded module and a NUL-terminated name.
            let p = unsafe { GetProcAddress(module, c.as_ptr().cast()) }?;
            Some(p as *const c_void)
        };
        macro_rules! f {
            ($name:literal) => {
                // SAFETY: the symbol is WinSparkle's function of that name; the field's type is
                // its signature from winsparkle.h (all __cdecl, which is "C" on x64 and arm64).
                unsafe { std::mem::transmute::<*const c_void, _>(sym($name)?) }
            };
        }
        Some(Api {
            init: f!("win_sparkle_init"),
            cleanup: f!("win_sparkle_cleanup"),
            set_appcast_url: f!("win_sparkle_set_appcast_url"),
            set_eddsa_public_key: f!("win_sparkle_set_eddsa_public_key"),
            set_app_details: f!("win_sparkle_set_app_details"),
            set_automatic_check_for_updates: f!("win_sparkle_set_automatic_check_for_updates"),
            set_can_shutdown_callback: f!("win_sparkle_set_can_shutdown_callback"),
            set_shutdown_request_callback: f!("win_sparkle_set_shutdown_request_callback"),
            check_update_with_ui: f!("win_sparkle_check_update_with_ui"),
        })
    }

    /// The installer is ready: the app's own quit (with its unsaved-work guard) decides.
    extern "C" fn can_shutdown() -> c_int {
        1
    }

    extern "C" fn shutdown_request() {
        if let Some(quit) = QUIT.get() {
            quit();
        }
    }

    pub fn start(api: &Api, feed: &str, key: &str, auto: bool, quit: fn()) -> bool {
        let (Ok(feed), Ok(key)) = (CString::new(feed), CString::new(key)) else {
            return false;
        };
        let _ = QUIT.set(quit);
        let name = super::wide("Flexdrum".as_ref());
        let version = super::wide(env!("CARGO_PKG_VERSION").as_ref());
        // SAFETY: WinSparkle's setup calls with NUL-terminated strings it copies, made on the
        // main thread before `init`, as its documentation asks.
        unsafe {
            (api.set_appcast_url)(feed.as_ptr());
            if (api.set_eddsa_public_key)(key.as_ptr()) == 0 {
                log::warn!("updates: WinSparkle refused the public key");
                return false;
            }
            (api.set_app_details)(name.as_ptr(), name.as_ptr(), version.as_ptr());
            (api.set_automatic_check_for_updates)(auto as c_int);
            (api.set_can_shutdown_callback)(can_shutdown);
            (api.set_shutdown_request_callback)(shutdown_request);
            (api.init)();
        }
        true
    }
}

static WINSPARKLE_STARTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn winsparkle() -> Option<&'static winsparkle::Api> {
    if WINSPARKLE_STARTED.load(std::sync::atomic::Ordering::Relaxed) {
        winsparkle::api()
    } else {
        None
    }
}

/// `s` as a NUL-terminated UTF-16 string.
fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(Some(0)).collect()
}

pub const APPCAST: &str = "appcast-windows.xml";

pub fn updater_start(feed: &str, public_key: &str, auto: bool, quit: fn()) -> bool {
    if winsparkle().is_some() {
        return true;
    }
    let Some(api) = winsparkle::api() else {
        return false;
    };
    let ok = winsparkle::start(api, feed, public_key, auto, quit);
    WINSPARKLE_STARTED.store(ok, std::sync::atomic::Ordering::Relaxed);
    ok
}

pub fn updater_check() {
    if let Some(api) = winsparkle() {
        // SAFETY: WinSparkle is initialized; the call returns at once and shows its own window.
        unsafe { (api.check_update_with_ui)() }
    }
}

pub fn updater_set_auto(on: bool) {
    if let Some(api) = winsparkle() {
        // SAFETY: WinSparkle is initialized; this only stores the setting.
        unsafe { (api.set_automatic_check_for_updates)(on as std::ffi::c_int) }
    }
}

pub fn updater_stop() {
    if let Some(api) = winsparkle() {
        // SAFETY: called once, at quit, after `init`.
        unsafe { (api.cleanup)() }
    }
}
