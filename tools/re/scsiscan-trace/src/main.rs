//! Loads the trace hook into a running process so its scanner commands are logged.
//!
//! Usage: `scsiscan-trace [PROCESS_NAME_OR_PID]` (default `HasDeviceLinkMFC64.exe`, the 64-bit
//! helper that Windows FlexColor 4.8.9.1 uses to talk to scsiscan.sys). Start FlexColor first so
//! the helper is running, then run this, then preview or scan in FlexColor. The log is written
//! to `scsiscan-trace.log` next to `scsiscan_trace_hook.dll`. The hook stays until the helper
//! exits (quit FlexColor). Nothing is changed on disk.

#[cfg(not(windows))]
fn main() {
    eprintln!("scsiscan-trace only runs on Windows");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    if let Err(e) = win::run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod win {
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
    };
    use windows_sys::Win32::System::Threading::{
        CreateRemoteThread, GetExitCodeThread, OpenProcess, PROCESS_CREATE_THREAD,
        PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
        WaitForSingleObject,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn find_pid(name: &str) -> Result<u32, String> {
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE {
            return Err("process snapshot failed".into());
        }
        let mut e: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        let mut ok = unsafe { Process32FirstW(snap, &mut e) } != 0;
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            if String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case(name) {
                found = Some(e.th32ProcessID);
                break;
            }
            ok = unsafe { Process32NextW(snap, &mut e) } != 0;
        }
        unsafe { CloseHandle(snap) };
        found.ok_or_else(|| format!("{name} is not running (start FlexColor first)"))
    }

    pub fn run() -> Result<(), String> {
        let target = std::env::args()
            .nth(1)
            .unwrap_or_else(|| "HasDeviceLinkMFC64.exe".into());
        let pid = match target.parse::<u32>() {
            Ok(p) => p,
            Err(_) => find_pid(&target)?,
        };
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dll: PathBuf = exe.with_file_name("scsiscan_trace_hook.dll");
        if !dll.exists() {
            return Err(format!(
                "{} not found (build the whole package)",
                dll.display()
            ));
        }
        let dll_w = wide(&dll.to_string_lossy());
        let bytes = dll_w.len() * 2;

        let proc_ = unsafe {
            OpenProcess(
                PROCESS_CREATE_THREAD
                    | PROCESS_QUERY_INFORMATION
                    | PROCESS_VM_OPERATION
                    | PROCESS_VM_WRITE
                    | PROCESS_VM_READ,
                0,
                pid,
            )
        };
        if proc_.is_null() {
            return Err(format!("cannot open process {pid} (error {})", unsafe {
                GetLastError()
            }));
        }
        let remote = unsafe {
            VirtualAllocEx(
                proc_,
                std::ptr::null(),
                bytes,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        if remote.is_null() {
            return Err("VirtualAllocEx failed".into());
        }
        let mut written = 0;
        if unsafe { WriteProcessMemory(proc_, remote, dll_w.as_ptr().cast(), bytes, &mut written) }
            == 0
        {
            return Err("WriteProcessMemory failed".into());
        }
        // kernel32 is mapped at the same address in every process of a boot session.
        let k32 = unsafe { GetModuleHandleW(wide("kernel32.dll").as_ptr()) };
        let load = unsafe { GetProcAddress(k32, c"LoadLibraryW".as_ptr().cast()) }
            .ok_or("LoadLibraryW not found")?;
        let thread = unsafe {
            CreateRemoteThread(
                proc_,
                std::ptr::null(),
                0,
                Some(std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
                >(load)),
                remote,
                0,
                std::ptr::null_mut(),
            )
        };
        if thread.is_null() {
            return Err(format!("CreateRemoteThread failed (error {})", unsafe {
                GetLastError()
            }));
        }
        unsafe { WaitForSingleObject(thread, 10_000) };
        let mut code = 0u32;
        unsafe { GetExitCodeThread(thread, &mut code) };
        unsafe {
            VirtualFreeEx(proc_, remote, 0, MEM_RELEASE);
            CloseHandle(thread);
            CloseHandle(proc_);
        }
        if code == 0 {
            return Err("the hook DLL did not load in the target".into());
        }
        println!(
            "hooked {target} (pid {pid}); log: {}",
            dll.with_file_name("scsiscan-trace.log").display()
        );
        Ok(())
    }
}
