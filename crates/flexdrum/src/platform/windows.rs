//! Windows: Win32 through windows-sys. The display profile is the one Windows color management
//! assigns the window's monitor, the accent color DWM's, the Trash the Recycle Bin, and
//! notifications are a tray icon's balloon (a toast on Windows 10 and 11; a real toast needs a
//! registered app id, which the unpackaged app does not have).

use std::time::Duration;

use gpui_kit::Window;
use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::Foundation::{FILETIME, HWND};
use windows_sys::Win32::Graphics::Gdi::{
    CreateDCW, DEVMODEW, DeleteDC, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW,
    MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::{
    GlobalMemoryStatusEx, MEMORYSTATUSEX, OSVERSIONINFOW,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadPriority, GetThreadTimes,
    SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
};
use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows_sys::Win32::UI::ColorSystem::GetICMProfileW;
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    SHFILEOPSTRUCTW, SHFileOperationW,
};

pub const DEFAULT_APP_IN_OS_SETTINGS: bool = true;

pub const MAC: bool = false;

/// The OS always has a UI font.
pub const FALLBACK_FONTS: &[&[u8]] = &[];

/// `.SystemUIFont` is the OS's own UI font.
pub const SYSTEM_UI_FAMILY: Option<&str> = None;

/// The folder of `install.ps1`, which a `PATH` from before it does not have.
pub fn more_terminal_dirs() -> Vec<std::path::PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from);
    local
        .map(|d| d.join("Programs").join("flexctl"))
        .into_iter()
        .collect()
}

/// `install.ps1` puts its folder in the `PATH` itself.
pub fn home_bin() -> Option<std::path::PathBuf> {
    None
}

pub fn shell_finds(_name: &str) -> bool {
    true
}

pub fn flexctl_command() -> String {
    // Command Prompt runs this too.
    r#"powershell -c "irm https://github.com/narrowstacks/flexdrum/releases/latest/download/install.ps1 | iex""#.into()
}

/// The chosen program, or Explorer for the default app: `cmd /c start` would read `&` or `^` in
/// an unquoted path as shell syntax.
pub fn open_command(app: Option<&std::path::Path>) -> std::process::Command {
    std::process::Command::new(app.map_or(std::ffi::OsStr::new("explorer"), |a| a.as_os_str()))
}

/// Starts a console program (PowerShell for the done sound) with no console window: the app is
/// a GUI program, so Windows would otherwise open a new console for the child.
pub fn no_console_window(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

pub const DONE_SOUND: (&str, &[&str]) = (
    "powershell",
    &[
        "-NoProfile",
        "-Command",
        "[System.Media.SystemSounds]::Asterisk.Play(); Start-Sleep -Milliseconds 900",
    ],
);

/// GPUI's HWND for the window.
fn hwnd(window: &Window) -> Option<HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return None;
    };
    Some(h.hwnd.get() as HWND)
}

/// The device name (`\\.\DISPLAY1`) of the monitor the window is mostly on, NUL-terminated.
fn monitor_device(window: &Window) -> Option<[u16; 32]> {
    let hwnd = hwnd(window)?;
    // SAFETY: a live window handle; the struct is plain data with its size set.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let ok = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()) } != 0;
    ok.then_some(info.szDevice)
}

/// The profile Windows color management assigns that monitor (Settings > Display > Color
/// profile), read from its file; each file is read once.
pub fn display_icc(window: &Window) -> Option<Vec<u8>> {
    use std::collections::HashMap;
    use std::os::windows::ffi::OsStringExt;
    use std::sync::Mutex;
    let device = monitor_device(window)?;
    // SAFETY: a NUL-terminated device name; the DC is deleted below.
    let dc = unsafe {
        CreateDCW(
            windows_sys::w!("DISPLAY"),
            device.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if dc.is_null() {
        return None;
    }
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    // SAFETY: a live DC and a buffer of `len` characters.
    let ok = unsafe { GetICMProfileW(dc, &mut len, buf.as_mut_ptr()) } != 0;
    unsafe { DeleteDC(dc) };
    if !ok {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = std::path::PathBuf::from(std::ffi::OsString::from_wide(&buf[..end]));
    // Called on every window move: keep what each profile file held.
    static READ: Mutex<Option<HashMap<std::path::PathBuf, Vec<u8>>>> = Mutex::new(None);
    let mut read = READ.lock().unwrap();
    let read = read.get_or_insert_with(HashMap::new);
    if let Some(data) = read.get(&path) {
        return Some(data.clone());
    }
    let data = std::fs::read(&path)
        .map_err(|e| log::warn!("screen profile {}: {e}", path.display()))
        .ok()?;
    read.insert(path, data.clone());
    Some(data)
}

/// The monitor's current display mode's refresh rate.
pub fn screen_fps(window: &Window) -> Option<u32> {
    let device = monitor_device(window)?;
    let mut mode: DEVMODEW = unsafe { std::mem::zeroed() };
    mode.dmSize = size_of::<DEVMODEW>() as u16;
    // SAFETY: a NUL-terminated device name and plain data with its size set.
    let ok = unsafe { EnumDisplaySettingsW(device.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) };
    // 0 and 1 mean "the hardware default".
    (ok != 0 && mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency)
}

/// DWM's accent color (Settings > Personalization > Colors), stored as 0xAABBGGRR.
pub fn system_accent() -> Option<u32> {
    let mut v: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: NUL-terminated names and a DWORD-sized buffer.
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows_sys::w!("Software\\Microsoft\\Windows\\DWM"),
            windows_sys::w!("AccentColor"),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut v).cast(),
            &mut size,
        )
    };
    (err == 0).then(|| abgr_to_rgb(v))
}

fn abgr_to_rgb(v: u32) -> u32 {
    (v & 0xff) << 16 | (v & 0xff00) | (v >> 16 & 0xff)
}

/// English key; `platform::trash_label` gives the shown name.
pub fn trash_label() -> &'static str {
    "Recycle Bin"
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

/// The Recycle Bin, through the shell. Only from local fixed drives: elsewhere (network shares,
/// most removable drives) Windows has no Recycle Bin and would delete the file outright. Should
/// Windows still want to delete it (the bin is turned off or too small), it asks the user first.
pub fn move_to_trash(path: &std::path::Path) -> Result<(), String> {
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let wide_path = wide(path.as_os_str());
    let mut root = [0u16; 260];
    // SAFETY: a NUL-terminated path and a buffer of that many characters.
    let ok =
        unsafe { GetVolumePathNameW(wide_path.as_ptr(), root.as_mut_ptr(), root.len() as u32) }
            != 0;
    if !ok || unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
        return Err("not on a local drive, which has no Recycle Bin".into());
    }
    // A list of paths, each NUL-terminated, ending with an empty one.
    let mut from = wide_path;
    from.push(0);
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags =
        (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING)
            as u16;
    // SAFETY: the struct points at the double-NUL-terminated list, which outlives the call.
    let err = unsafe { SHFileOperationW(&mut op) };
    if err != 0 {
        return Err(format!("the Recycle Bin refused it (error {err:#x})"));
    }
    if op.fAnyOperationsAborted != 0 || path.exists() {
        return Err("not moved to the Recycle Bin".into());
    }
    Ok(())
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

/// Starts the tray thread, so the first notification does not wait for it.
pub fn prepare_notifications() {
    let _ = tray::window();
}

/// A balloon from Flexdrum's tray icon, which Windows 10 and 11 show as a toast. The icon is
/// there only while a notification is.
pub fn post_notification(n: &crate::notify::Notification, sound: bool) -> super::Delivery {
    match tray::show(&n.title, &n.body, n.job, sound) {
        Ok(()) => super::Delivery::Posted,
        Err(why) => super::Delivery::Unavailable(why),
    }
}

pub fn notification_events() -> Option<async_channel::Receiver<super::NotificationEvent>> {
    Some(tray::events().1.clone())
}

/// The notification icon: a hidden window on its own thread owns it and hears its clicks.
mod tray {
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_MESSAGE, NIIF_NOSOUND, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NIM_SETVERSION, NIN_BALLOONHIDE, NIN_BALLOONTIMEOUT, NIN_BALLOONUSERCLICK,
        NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetSystemMetrics, HICON,
        IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, LoadIconW, LoadImageW, MSG, RegisterClassW,
        SM_CXSMICON, SM_CYSMICON, TranslateMessage, WM_APP, WNDCLASSW,
    };

    use crate::platform::NotificationEvent;

    const CALLBACK: u32 = WM_APP + 1;
    const ICON_ID: u32 = 1;

    type Channel = (
        async_channel::Sender<NotificationEvent>,
        async_channel::Receiver<NotificationEvent>,
    );

    pub fn events() -> &'static Channel {
        static CH: OnceLock<Channel> = OnceLock::new();
        CH.get_or_init(async_channel::unbounded)
    }

    /// The job of the notification showing now.
    static JOB: Mutex<Option<u64>> = Mutex::new(None);

    /// The tray window (as an address: HWND is not Send), made once on its own thread.
    pub fn window() -> Option<HWND> {
        static HWND_: OnceLock<Option<usize>> = OnceLock::new();
        HWND_
            .get_or_init(|| {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::Builder::new()
                    .name("notifications".into())
                    .spawn(move || run(tx))
                    .ok()?;
                rx.recv().ok().flatten()
            })
            .map(|h| h as HWND)
    }

    /// Makes the window, reports it, then runs its message loop for the life of the app.
    fn run(tx: std::sync::mpsc::Sender<Option<usize>>) {
        let class = windows_sys::w!("FlexdrumNotifications");
        // SAFETY: the class and window are made and used on this thread; the names are
        // static NUL-terminated strings.
        unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(proc_);
            wc.hInstance = module;
            wc.lpszClassName = class;
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                class,
                class,
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                module,
                std::ptr::null(),
            );
            let _ = tx.send((!hwnd.is_null()).then_some(hwnd as usize));
            if hwnd.is_null() {
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == CALLBACK {
            // NOTIFYICON_VERSION_4: the event is lParam's low word.
            match (lp & 0xffff) as u32 {
                NIN_BALLOONUSERCLICK => {
                    let job = *JOB.lock().unwrap();
                    let _ = events().0.try_send(NotificationEvent::Clicked(job));
                    remove(hwnd);
                }
                NIN_BALLOONTIMEOUT | NIN_BALLOONHIDE => remove(hwnd),
                _ => {}
            }
            return 0;
        }
        // SAFETY: the arguments Windows passed in.
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    fn data(hwnd: HWND) -> NOTIFYICONDATAW {
        // SAFETY: plain data; the size is set below.
        let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = hwnd;
        d.uID = ICON_ID;
        d
    }

    fn remove(hwnd: HWND) {
        let d = data(hwnd);
        // SAFETY: a filled-in struct for our own icon.
        unsafe { Shell_NotifyIconW(NIM_DELETE, &d) };
    }

    /// The program icon (resource 1, `windows/flexdrum.rc`), or Windows' generic one.
    fn icon() -> HICON {
        // SAFETY: loads a shared icon from our own module or the system; nothing is freed.
        unsafe {
            let (w, h) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
            let module = GetModuleHandleW(std::ptr::null());
            let own = LoadImageW(module, 1 as _, IMAGE_ICON, w, h, LR_DEFAULTCOLOR);
            if own.is_null() {
                LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
            } else {
                own
            }
        }
    }

    /// Copies `s` into a fixed buffer, cut to fit with its NUL.
    fn fill(dst: &mut [u16], s: &str) {
        let n = dst.len() - 1;
        for (d, c) in dst.iter_mut().zip(s.encode_utf16().take(n)) {
            *d = c;
        }
    }

    pub fn show(title: &str, body: &str, job: Option<u64>, sound: bool) -> Result<(), String> {
        let hwnd = window().ok_or("could not start the notification icon")?;
        *JOB.lock().unwrap() = job;
        let mut d = data(hwnd);
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_INFO;
        d.uCallbackMessage = CALLBACK;
        d.hIcon = icon();
        fill(&mut d.szTip, "Flexdrum");
        fill(&mut d.szInfoTitle, title);
        // An empty body shows no balloon at all.
        fill(&mut d.szInfo, if body.is_empty() { " " } else { body });
        // NIIF_USER shows the program icon; a separate small hBalloonIcon makes the call fail.
        d.dwInfoFlags = NIIF_USER | if sound { 0 } else { NIIF_NOSOUND };
        // SAFETY: a filled-in struct for our own icon, on a live window.
        unsafe {
            if Shell_NotifyIconW(NIM_MODIFY, &d) == 0 {
                if Shell_NotifyIconW(NIM_ADD, &d) == 0 {
                    return Err("Windows refused the notification icon".into());
                }
                d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn text_is_cut_to_fit_with_its_nul() {
            let mut b = [7u16; 4];
            super::fill(&mut b, "abcdef");
            assert_eq!(b, [97, 98, 99, 7]);
            let mut b = [0u16; 4];
            super::fill(&mut b, "ab");
            assert_eq!(b, [97, 98, 0, 0]);
        }
    }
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

/// The OS always has its credential store.
pub fn secret_store_state() -> super::SecretStoreState {
    super::SecretStoreState::Ready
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

    use super::super::UpdaterEvent;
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
        pub set_did_find_update_callback: unsafe extern "C" fn(extern "C" fn()),
        pub set_did_not_find_update_callback: unsafe extern "C" fn(extern "C" fn()),
        pub set_update_skipped_callback: unsafe extern "C" fn(extern "C" fn()),
        pub check_update_with_ui: unsafe extern "C" fn(),
    }

    static API: OnceLock<Option<Api>> = OnceLock::new();
    static TELL: OnceLock<fn(UpdaterEvent)> = OnceLock::new();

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
            set_did_find_update_callback: f!("win_sparkle_set_did_find_update_callback"),
            set_did_not_find_update_callback: f!("win_sparkle_set_did_not_find_update_callback"),
            set_update_skipped_callback: f!("win_sparkle_set_update_skipped_callback"),
            check_update_with_ui: f!("win_sparkle_check_update_with_ui"),
        })
    }

    /// The installer is ready: the app's own quit (with its unsaved-work guard) decides.
    extern "C" fn can_shutdown() -> c_int {
        1
    }

    fn tell(event: UpdaterEvent) {
        if let Some(tell) = TELL.get() {
            tell(event);
        }
    }

    extern "C" fn shutdown_request() {
        tell(UpdaterEvent::Quit);
    }

    extern "C" fn found() {
        tell(UpdaterEvent::Found);
    }

    /// Also after Skip this version.
    extern "C" fn not_found() {
        tell(UpdaterEvent::NotFound);
    }

    pub fn start(api: &Api, feed: &str, key: &str, auto: bool, tell: fn(UpdaterEvent)) -> bool {
        let (Ok(feed), Ok(key)) = (CString::new(feed), CString::new(key)) else {
            return false;
        };
        let _ = TELL.set(tell);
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
            (api.set_did_find_update_callback)(found);
            (api.set_did_not_find_update_callback)(not_found);
            (api.set_update_skipped_callback)(not_found);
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

pub fn updater_start(
    feed: &str,
    public_key: &str,
    auto: bool,
    tell: fn(super::UpdaterEvent),
) -> bool {
    if winsparkle().is_some() {
        return true;
    }
    let Some(api) = winsparkle::api() else {
        return false;
    };
    let ok = winsparkle::start(api, feed, public_key, auto, tell);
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

/// WinSparkle installs after the app has quit, so it never waits on the quit.
pub fn updater_install_now() -> bool {
    false
}

pub fn updater_stop() {
    if let Some(api) = winsparkle() {
        // SAFETY: called once, at quit, after `init`.
        unsafe { (api.cleanup)() }
    }
}

// The application for 3F scans. Windows 10 and 11 do not let an application set a default
// (Settings keeps it, behind a hash that only Settings writes). So Flexdrum registers as an
// application for .fff and .3f (the installer does it, see packaging/windows/flexdrum.iss; a build
// without the installer does it here, for the user) and opens Settings > Default apps at its own
// page, where the user selects it. Windows 11 opens that page from the link; Windows 10 opens
// Default apps.

const SCAN_PROGID: &str = "Flexdrum.Scan";
const SCAN_EXTENSIONS: [&str; 2] = [".fff", ".3f"];
const CAPABILITIES: &str = "Software\\Flexdrum\\Capabilities";
const REGISTERED_APPS: &str = "Software\\RegisteredApplications";
/// The value name under RegisteredApplications, and the Settings page's name for the app.
const REGISTERED_NAME: &str = "Flexdrum";

fn reg_string(
    root: windows_sys::Win32::System::Registry::HKEY,
    key: &str,
    value: Option<&str>,
) -> Option<String> {
    use windows_sys::Win32::System::Registry::RRF_RT_REG_SZ;
    let key = wide(key.as_ref());
    let value = value.map(|v| wide(v.as_ref()));
    let value_ptr = value.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: NUL-terminated names and a buffer of `size` bytes.
    let err = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value_ptr,
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if err != 0 {
        return None;
    }
    let len = (size as usize / 2).min(buf.len());
    let end = buf[..len].iter().position(|&c| c == 0).unwrap_or(len);
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// Sets a string value under HKEY_CURRENT_USER, making the key when it is missing.
fn reg_set_user(key: &str, value: Option<&str>, data: &str) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{REG_SZ, RegSetKeyValueW};
    let k = wide(key.as_ref());
    let v = value.map(|v| wide(v.as_ref()));
    let d = wide(data.as_ref());
    // SAFETY: NUL-terminated strings; the size counts the data's bytes with its NUL.
    let err = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            v.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            REG_SZ,
            d.as_ptr().cast(),
            (d.len() * 2) as u32,
        )
    };
    if err == 0 {
        Ok(())
    } else {
        Err(format!("registry error {err} at {key}"))
    }
}

/// True when the user's choice for `ext` is Flexdrum. The choice is in UserChoiceLatest on
/// newer Windows 11 builds and UserChoice before them.
fn user_choice_is_flexdrum(ext: &str) -> Option<bool> {
    let base = format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\{ext}");
    let prog = ["UserChoiceLatest", "UserChoice"]
        .iter()
        .find_map(|k| reg_string(HKEY_CURRENT_USER, &format!("{base}\\{k}"), Some("ProgId")))?;
    Some(
        prog.eq_ignore_ascii_case(SCAN_PROGID)
            || prog.eq_ignore_ascii_case("Applications\\flexdrum.exe"),
    )
}

pub fn opens_scans() -> Option<bool> {
    use windows_sys::Win32::System::Registry::HKEY_CLASSES_ROOT;
    Some(SCAN_EXTENSIONS.iter().all(|ext| {
        user_choice_is_flexdrum(ext).unwrap_or_else(|| {
            // No choice made: the extension's own class decides.
            reg_string(HKEY_CLASSES_ROOT, ext, None)
                .is_some_and(|p| p.eq_ignore_ascii_case(SCAN_PROGID))
        })
    }))
}

/// Registers Flexdrum for 3F scans for this user, as the installer does for the machine.
fn register_for_user() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find the program file: {e}"))?;
    let command = format!("\"{}\" \"%1\"", exe.display());
    let classes = "Software\\Classes";
    reg_set_user(&format!("{classes}\\{SCAN_PROGID}"), None, "3F scan")?;
    reg_set_user(
        &format!("{classes}\\{SCAN_PROGID}\\shell\\open\\command"),
        None,
        &command,
    )?;
    for ext in SCAN_EXTENSIONS {
        reg_set_user(
            &format!("{classes}\\{ext}\\OpenWithProgids"),
            Some(SCAN_PROGID),
            "",
        )?;
        reg_set_user(
            &format!("{CAPABILITIES}\\FileAssociations"),
            Some(ext),
            SCAN_PROGID,
        )?;
    }
    reg_set_user(CAPABILITIES, Some("ApplicationName"), "Flexdrum")?;
    reg_set_user(
        CAPABILITIES,
        Some("ApplicationDescription"),
        "Scanning and film conversion for Flextight scanners",
    )?;
    reg_set_user(REGISTERED_APPS, Some(REGISTERED_NAME), CAPABILITIES)?;
    // SAFETY: SHCNE_ASSOCCHANGED takes no items.
    unsafe {
        windows_sys::Win32::UI::Shell::SHChangeNotify(
            windows_sys::Win32::UI::Shell::SHCNE_ASSOCCHANGED as i32,
            windows_sys::Win32::UI::Shell::SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    Ok(())
}

pub fn open_scans_here() -> Result<super::ScanDefault, String> {
    use windows_sys::Win32::System::Registry::{HKEY_CLASSES_ROOT, HKEY_LOCAL_MACHINE};
    let machine = reg_string(HKEY_LOCAL_MACHINE, REGISTERED_APPS, Some(REGISTERED_NAME)).is_some();
    let user = reg_string(HKEY_CURRENT_USER, REGISTERED_APPS, Some(REGISTERED_NAME)).is_some();
    let class = reg_string(
        HKEY_CLASSES_ROOT,
        &format!("{SCAN_PROGID}\\shell\\open\\command"),
        None,
    )
    .is_some();
    let per_user = if machine && class {
        false
    } else {
        register_for_user()?;
        true
    };
    let param = if per_user || user {
        "registeredAppUser"
    } else {
        "registeredAppMachine"
    };
    std::process::Command::new("explorer")
        .arg(format!("ms-settings:defaultapps?{param}={REGISTERED_NAME}"))
        .spawn()
        .map_err(|e| format!("cannot open Settings: {e}"))?;
    Ok(super::ScanDefault::UserMustChoose)
}

// One running copy: the first instance of the named pipe `\\.\pipe\<name>` is the claim
// (FILE_FLAG_FIRST_PIPE_INSTANCE), held until the process exits. Only this user can write to it
// (the default pipe DACL gives others read access only), and remote clients are refused.

pub fn claim_instance(
    name: &str,
    _dir: &std::path::Path,
    message: &[u8],
    on_message: Box<dyn Fn(Vec<u8>) + Send + Sync>,
) -> super::InstanceClaim {
    use super::InstanceClaim;
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, GetLastError, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::Pipes::{
        CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    let pipe = pipe_name(name);
    let wide = wide(std::ffi::OsStr::new(&pipe));
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call.
    let handle = unsafe {
        CreateNamedPipeW(
            wide.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            64 * 1024,
            0,
            std::ptr::null(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        // SAFETY: reads this thread's last error.
        let code = unsafe { GetLastError() };
        // Another copy has the pipe: access denied for the first-instance flag, or busy when its
        // one instance already exists (Windows checks the instance count first).
        if code != ERROR_ACCESS_DENIED && code != ERROR_PIPE_BUSY {
            return InstanceClaim::Unavailable(format!("{pipe}: Windows error {code}"));
        }
        return match send(&pipe, message) {
            Ok(()) => InstanceClaim::Forwarded,
            Err(e) => InstanceClaim::Unavailable(format!("{pipe}: {e}")),
        };
    }
    // The handle crosses to the listener thread as an integer (a raw pointer is not Send).
    let handle = handle as usize;
    std::thread::Builder::new()
        .name("one-copy".into())
        .spawn(move || listen(handle as _, on_message))
        .map_or_else(
            |e| InstanceClaim::Unavailable(format!("listener thread: {e}")),
            |_| InstanceClaim::First,
        )
}

pub fn listen_control(
    name: &str,
    _dir: &std::path::Path,
    on_client: std::sync::Arc<dyn Fn(super::ControlClient) + Send + Sync>,
) -> std::io::Result<String> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{
        ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };

    let pipe = pipe_name(name);
    let wide = wide(std::ffi::OsStr::new(&pipe));
    // One instance of the pipe serves one client. The first fails when another copy has the pipe.
    let instance = move |first: bool| -> std::io::Result<OwnedHandle> {
        let first = if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
        // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call.
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | first,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                std::ptr::null(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a valid handle that nothing else owns.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    };
    let mut next = instance(true)?;
    std::thread::Builder::new()
        .name("control".into())
        .spawn(move || {
            loop {
                use std::os::windows::io::AsRawHandle;
                // SAFETY: a synchronous pipe handle that `next` keeps open, no OVERLAPPED.
                let connected =
                    unsafe { ConnectNamedPipe(next.as_raw_handle(), std::ptr::null_mut()) } != 0
                        // SAFETY: reads this thread's last error.
                        || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
                // The next instance first: with none left, a client finds no pipe at all.
                let following = loop {
                    match instance(false) {
                        Ok(i) => break i,
                        Err(e) => {
                            log::warn!("control: pipe: {e}");
                            std::thread::sleep(Duration::from_secs(1));
                        }
                    }
                };
                let client = std::mem::replace(&mut next, following);
                if !connected {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                let write = std::fs::File::from(client);
                let Ok(read) = write.try_clone() else {
                    continue;
                };
                let (read, write) = (Box::new(read), Box::new(write));
                let on_client = on_client.clone();
                let thread = std::thread::Builder::new().name("control-client".into());
                if let Err(e) =
                    thread.spawn(move || on_client(super::ControlClient { read, write }))
                {
                    log::warn!("control: client thread: {e}");
                }
            }
        })?;
    Ok(pipe)
}

/// Serves the pipe instance `handle` for the life of the process: one client at a time, read to
/// the end, then disconnected for the next.
fn listen(
    handle: windows_sys::Win32::Foundation::HANDLE,
    on_message: Box<dyn Fn(Vec<u8>) + Send + Sync>,
) {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_PIPE_CONNECTED, GetLastError};
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, DisconnectNamedPipe};

    // Reads through std; ManuallyDrop keeps the handle open after each client.
    // SAFETY: `handle` is a valid pipe handle this thread owns for the life of the process.
    let mut pipe = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(handle) });
    loop {
        // SAFETY: a synchronous pipe handle, no OVERLAPPED.
        let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) } != 0
            // SAFETY: reads this thread's last error.
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if connected {
            match read_request(&mut pipe) {
                Ok(msg) => on_message(msg),
                Err(e) => log::warn!("one running copy: read a launch request: {e}"),
            }
        } else {
            log::warn!("one running copy: {}", std::io::Error::last_os_error());
            std::thread::sleep(Duration::from_millis(200));
        }
        // SAFETY: disconnects the client (if any) from a handle this thread owns.
        unsafe { DisconnectNamedPipe(handle) };
    }
}

/// One request: a little-endian u32 length and the message, answered with one byte. The sender
/// waits for that byte before it closes its end: a client that closes before the listener has
/// called `ConnectNamedPipe` would otherwise lose its message (ERROR_NO_DATA).
fn read_request(pipe: &mut std::fs::File) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Write};
    let mut len = [0u8; 4];
    pipe.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > super::MAX_INSTANCE_MESSAGE {
        return Err(std::io::Error::other(format!("{len} bytes is too long")));
    }
    let mut msg = vec![0; len];
    pipe.read_exact(&mut msg)?;
    pipe.write_all(&[1])?;
    pipe.flush()?;
    Ok(msg)
}

/// Writes `message` to the running copy, and lets it take the foreground (Windows gives focus
/// only to the process the user started, which is this one). The one pipe instance serves one
/// launch at a time, so a busy pipe is waited for.
fn send(pipe: &str, message: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;
    use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

    // SAFETY: no pointers.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    let wide = wide(std::ffi::OsStr::new(pipe));
    let mut tries = 0;
    let mut file = loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(pipe)
        {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && tries < 10 => {
                tries += 1;
                // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call.
                unsafe { WaitNamedPipeW(wide.as_ptr(), 500) };
            }
            Err(e) => return Err(e),
        }
    };
    file.write_all(&(message.len() as u32).to_le_bytes())?;
    file.write_all(message)?;
    file.flush()?;
    // Wait for the running copy to say it has the message (see `read_request`).
    let mut ack = [0u8; 1];
    std::io::Read::read_exact(&mut file, &mut ack)
}

/// `\\.\pipe\<name>`, with the user's name so two users on one PC each have their own copy.
fn pipe_name(name: &str) -> String {
    let user: String = std::env::var("USERNAME")
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    format!(r"\\.\pipe\{name}-{user}")
}

/// UTF-16 code units, little-endian: Windows paths can hold unpaired surrogates.
pub fn path_to_bytes(path: &std::path::Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

pub fn path_from_bytes(bytes: &[u8]) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let (pairs, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|&c| u16::from_le_bytes(c)).collect();
    Some(std::ffi::OsString::from_wide(&units).into())
}

pub fn host_program(exe: &std::path::Path, name: &str) -> std::path::PathBuf {
    exe.with_file_name(name)
}

pub fn host_command(path: &std::path::Path) -> std::process::Command {
    let mut c = std::process::Command::new(path);
    no_console_window(&mut c);
    c
}

pub fn become_host(_path: &std::path::Path) -> std::io::Error {
    std::io::ErrorKind::Unsupported.into()
}

pub fn tray_missing() -> bool {
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn dwm_colors_are_abgr() {
        assert_eq!(super::abgr_to_rgb(0xff_d7_78_00), 0x00_78_d7);
    }
}
