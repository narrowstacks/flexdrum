//! Windows: finds and registers the driver package for a Flextight (`driver.rs`).

use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_AUTHENTICODE_PUBLISHER_NOT_TRUSTED,
    ERROR_AUTHENTICODE_TRUST_NOT_ESTABLISHED, ERROR_CANCELLED, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS,
    ERROR_SUCCESS_REBOOT_INITIATED, ERROR_SUCCESS_REBOOT_REQUIRED, GetLastError,
};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::SystemInformation::{
    GetSystemDirectoryW, IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, INFINITE, IsWow64Process2, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_HIDE};

use crate::driver::{Install, flextight_ids};
use crate::{Result, TransportError};

/// The processor Windows runs on, also when this program runs emulated on ARM64.
pub fn supported() -> bool {
    let (mut process, mut native): (IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE) = (0, 0);
    // SAFETY: the current process, and two values to write to.
    let ok = unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, &mut native) } != 0;
    ok && native == IMAGE_FILE_MACHINE_AMD64
}

/// `C:\Windows\System32`, from Windows itself: a program that runs as an administrator must not
/// come from a folder that an environment variable names.
fn system_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    // SAFETY: a buffer of the length given.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (len > 0 && len < buf.len()).then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..len])))
}

/// Windows keeps an unchanged copy of the INF of each added package as `C:\Windows\INF\oem<n>.inf`.
pub fn missing() -> bool {
    if !supported() {
        return false;
    }
    let Some(dir) = system_dir().and_then(|d| Some(d.parent()?.join("INF"))) else {
        return false;
    };
    // Unreadable: no reason to send the person to the driver.
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    !entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_lowercase();
        name.starts_with("oem")
            && name.ends_with(".inf")
            && std::fs::read(e.path()).is_ok_and(|inf| flextight_ids(&inf) > 0)
    })
}

pub fn install(inf: &Path) -> Result<Install> {
    if !supported() {
        return Err(TransportError::Unsupported(
            "Hasselblad has no scanner driver for this processor",
        ));
    }
    let inf = std::path::absolute(inf).map_err(|e| TransportError::Io(e.to_string()))?;
    // Its own thread: the shell needs COM in a mode that the caller's thread may not have.
    std::thread::spawn(move || add_driver(&inf))
        .join()
        .unwrap_or_else(|_| Err(TransportError::Io("the driver setup stopped".into())))
}

/// Runs Windows' `pnputil /add-driver <inf> /install` as an administrator.
fn add_driver(inf: &Path) -> Result<Install> {
    let pnputil = system_dir()
        .ok_or_else(|| TransportError::Io("Windows did not give its system folder".into()))?
        .join("pnputil.exe");
    let wide = |s: &std::ffi::OsStr| -> Vec<u16> { s.encode_wide().chain([0]).collect() };
    let file = wide(pnputil.as_os_str());
    let mut args = std::ffi::OsString::from("/add-driver \"");
    args.push(inf);
    args.push("\" /install");
    let args = wide(&args);
    // SAFETY: plain data, filled in below.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    // Without a window in front the permission prompt can stay in the taskbar.
    info.hwnd = unsafe { GetForegroundWindow() };
    info.lpVerb = windows_sys::w!("runas");
    info.lpFile = file.as_ptr();
    info.lpParameters = args.as_ptr();
    info.nShow = SW_HIDE;
    let com = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32;
    // SAFETY: the strings live until the call returns, and COM is closed only if it was opened.
    let started = unsafe {
        let com = CoInitializeEx(std::ptr::null(), com) >= 0;
        let ok = ShellExecuteExW(&mut info) != 0;
        let error = GetLastError();
        if com {
            CoUninitialize();
        }
        if ok { Ok(()) } else { Err(error) }
    };
    match started {
        Err(ERROR_CANCELLED) => return Ok(Install::Refused),
        Err(e) => return Err(failed(e)),
        Ok(()) if info.hProcess.is_null() => {
            return Err(TransportError::Io("pnputil did not start".into()));
        }
        Ok(()) => {}
    }
    let mut code = 0u32;
    // SAFETY: the handle that SEE_MASK_NOCLOSEPROCESS gave, closed once.
    let known = unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        let ok = GetExitCodeProcess(info.hProcess, &mut code) != 0;
        CloseHandle(info.hProcess);
        ok
    };
    if !known {
        return Err(TransportError::Io("pnputil gave no result".into()));
    }
    outcome(code)
}

fn failed(code: u32) -> TransportError {
    let why = std::io::Error::from_raw_os_error(code as i32);
    TransportError::Io(format!("{why} [{code:#x}]"))
}

/// What the exit code of pnputil says.
fn outcome(code: u32) -> Result<Install> {
    match code {
        // "No more items": the driver is added, and no connected device needed it.
        ERROR_SUCCESS | ERROR_NO_MORE_ITEMS => Ok(Install::Done),
        ERROR_SUCCESS_REBOOT_REQUIRED | ERROR_SUCCESS_REBOOT_INITIATED => {
            Ok(Install::RestartNeeded)
        }
        ERROR_CANCELLED => Ok(Install::Refused),
        // Hasselblad signed the package, not Microsoft, so Windows also asks whether to trust
        // Hasselblad.
        ERROR_AUTHENTICODE_TRUST_NOT_ESTABLISHED | ERROR_AUTHENTICODE_PUBLISHER_NOT_TRUSTED => {
            Ok(Install::NotTrusted)
        }
        code => Err(failed(code)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_of_pnputil() {
        assert_eq!(outcome(0).unwrap(), Install::Done);
        assert_eq!(outcome(259).unwrap(), Install::Done);
        assert_eq!(outcome(3010).unwrap(), Install::RestartNeeded);
        assert_eq!(outcome(0xE000_0243).unwrap(), Install::NotTrusted);
        assert!(outcome(5).is_err());
    }

    #[test]
    fn the_system_folder_has_pnputil() {
        assert!(system_dir().unwrap().join("pnputil.exe").exists());
        // Reads the real INF folder. A CI computer has no Flextight driver.
        assert_eq!(missing(), supported());
    }
}
