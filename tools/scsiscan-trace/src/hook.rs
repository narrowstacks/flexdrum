//! Loaded into a running process (by `scsiscan-trace`), this logs every `DeviceIoControl` the
//! process makes, decoding `IOCTL_SCSISCAN_CMD` (scsiscan.sys) requests: CDB, direction, length,
//! data-out bytes, and on completion the bytes moved, SRB status, sense and the start of any
//! data read. It hooks by rewriting import address tables, so only calls made through the
//! imports of modules already loaded are seen.
//!
//! The log goes to `scsiscan-trace.log` next to this DLL. Only for observing how another program
//! drives the scanner (for interoperability); nothing it records is sent anywhere.

#![cfg(windows)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows_sys::Win32::Foundation::{ERROR_IO_PENDING, GetLastError, HANDLE, HMODULE};
use windows_sys::Win32::System::IO::OVERLAPPED;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleW, GetProcAddress,
};
use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::ProcessStatus::EnumProcessModules;
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId};
use windows_sys::core::BOOL;

const IOCTL_SCSISCAN_CMD: u32 = 0x0019_0012;
/// Data-in reads up to this size are logged in full (status, mode pages); longer ones (image
/// lines) only by their first bytes.
const FULL_DUMP: usize = 256;
const HEAD_DUMP: usize = 32;

/// `SCSISCAN_CMD` from scsiscan.h, 64-bit layout.
#[repr(C)]
struct ScsiScanCmd {
    reserved1: u32,
    size: u32,
    srb_flags: u32,
    cdb_length: u8,
    sense_length: u8,
    reserved2: u8,
    reserved3: u8,
    transfer_length: u32,
    cdb: [u8; 16],
    srb_status: *mut u8,
    sense_buffer: *mut u8,
}

type DeviceIoControlFn = unsafe extern "system" fn(
    HANDLE,
    u32,
    *const c_void,
    u32,
    *mut c_void,
    u32,
    *mut u32,
    *mut OVERLAPPED,
) -> BOOL;
type GetOverlappedResultFn =
    unsafe extern "system" fn(HANDLE, *const OVERLAPPED, *mut u32, BOOL) -> BOOL;
type GetOverlappedResultExFn =
    unsafe extern "system" fn(HANDLE, *const OVERLAPPED, *mut u32, u32, BOOL) -> BOOL;

struct State {
    log: Mutex<File>,
    start: Instant,
    real_ioctl: DeviceIoControlFn,
    real_gor: Option<GetOverlappedResultFn>,
    real_gorex: Option<GetOverlappedResultExFn>,
    /// Outstanding overlapped commands: OVERLAPPED address -> (sequence, command, data buffer,
    /// data length, data-in).
    pending: Mutex<HashMap<usize, Pending>>,
    seq: Mutex<u64>,
}

#[derive(Clone, Copy)]
struct Pending {
    seq: u64,
    cmd: usize,
    buf: usize,
    len: usize,
    data_in: bool,
}

static STATE: OnceLock<State> = OnceLock::new();

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 3);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn log(line: &str) {
    if let Some(st) = STATE.get() {
        let t = st.start.elapsed().as_secs_f64();
        let tid = unsafe { GetCurrentThreadId() };
        if let Ok(mut f) = st.log.lock() {
            let _ = writeln!(f, "{t:10.4} t{tid:<6} {line}");
            let _ = f.flush();
        }
    }
}

/// Describes a command's completion: bytes moved, SRB status, sense and data read.
unsafe fn completion(p: Pending, ok: bool, returned: u32, err: u32) -> String {
    let cmd = unsafe { &*(p.cmd as *const ScsiScanCmd) };
    let srb = if cmd.srb_status.is_null() {
        None
    } else {
        Some(unsafe { *cmd.srb_status })
    };
    let mut s = format!(
        "#{} done ok={} err={} returned={} srb={}",
        p.seq,
        ok,
        err,
        returned,
        srb.map_or("-".into(), |v| format!("{v:#04x}"))
    );
    if !cmd.sense_buffer.is_null() && cmd.sense_length > 0 {
        let sense =
            unsafe { std::slice::from_raw_parts(cmd.sense_buffer, usize::from(cmd.sense_length)) };
        if sense.iter().any(|&b| b != 0) {
            let _ = write!(s, " sense=[{}]", hex(&sense[..sense.len().min(18)]));
        }
    }
    if p.data_in && p.buf != 0 {
        let n = (returned as usize).min(p.len);
        let show = if n <= FULL_DUMP { n } else { HEAD_DUMP };
        let data = unsafe { std::slice::from_raw_parts(p.buf as *const u8, show) };
        let _ = write!(
            s,
            " in=[{}]{}",
            hex(data),
            if show < n { " ..." } else { "" }
        );
    }
    s
}

unsafe extern "system" fn hook_ioctl(
    dev: HANDLE,
    code: u32,
    inbuf: *const c_void,
    inlen: u32,
    outbuf: *mut c_void,
    outlen: u32,
    returned: *mut u32,
    ov: *mut OVERLAPPED,
) -> BOOL {
    let st = STATE.get().expect("hook installed without state");
    if code != IOCTL_SCSISCAN_CMD || (inlen as usize) < size_of::<ScsiScanCmd>() || inbuf.is_null()
    {
        let r = unsafe { (st.real_ioctl)(dev, code, inbuf, inlen, outbuf, outlen, returned, ov) };
        log(&format!(
            "ioctl {code:#010x} in={inlen} out={outlen} -> {r} err={}",
            if r == 0 { unsafe { GetLastError() } } else { 0 }
        ));
        return r;
    }
    let cmd = unsafe { &*(inbuf as *const ScsiScanCmd) };
    let seq = {
        let mut s = st.seq.lock().unwrap();
        *s += 1;
        *s
    };
    let cdb = &cmd.cdb[..usize::from(cmd.cdb_length).min(16)];
    let dir = match cmd.srb_flags & 0xC0 {
        0x40 => "in",
        0x80 => "out",
        0 => "none",
        _ => "both",
    };
    let mut line = format!(
        "#{seq} cdb=[{}] {dir} len={} flags={:#x} sense_len={}",
        hex(cdb),
        cmd.transfer_length,
        cmd.srb_flags,
        cmd.sense_length
    );
    if dir == "out" && !outbuf.is_null() {
        let n = (outlen as usize).min(cmd.transfer_length as usize);
        let show = n.min(FULL_DUMP);
        let data = unsafe { std::slice::from_raw_parts(outbuf as *const u8, show) };
        let _ = write!(
            line,
            " out=[{}]{}",
            hex(data),
            if show < n { " ..." } else { "" }
        );
    }
    if !ov.is_null() {
        line.push_str(" overlapped");
    }
    log(&line);

    let p = Pending {
        seq,
        cmd: inbuf as usize,
        buf: outbuf as usize,
        len: outlen as usize,
        data_in: dir == "in",
    };
    let r = unsafe { (st.real_ioctl)(dev, code, inbuf, inlen, outbuf, outlen, returned, ov) };
    let err = if r == 0 { unsafe { GetLastError() } } else { 0 };
    if r == 0 && err == ERROR_IO_PENDING && !ov.is_null() {
        st.pending.lock().unwrap().insert(ov as usize, p);
        log(&format!("#{seq} pending"));
    } else {
        let n = if returned.is_null() {
            0
        } else {
            unsafe { *returned }
        };
        log(&unsafe { completion(p, r != 0, n, err) });
    }
    // Logging must not change what the caller sees.
    unsafe { windows_sys::Win32::Foundation::SetLastError(err) };
    r
}

fn finish_overlapped(ov: *const OVERLAPPED, r: BOOL, returned: *mut u32) {
    let st = STATE.get().unwrap();
    let err = if r == 0 { unsafe { GetLastError() } } else { 0 };
    // Still running: leave it pending.
    if r == 0 && (err == ERROR_IO_PENDING || err == 996 /* ERROR_IO_INCOMPLETE */ || err == 258) {
        unsafe { windows_sys::Win32::Foundation::SetLastError(err) };
        return;
    }
    if let Some(p) = st.pending.lock().unwrap().remove(&(ov as usize)) {
        let n = if returned.is_null() {
            0
        } else {
            unsafe { *returned }
        };
        log(&unsafe { completion(p, r != 0, n, err) });
    }
    unsafe { windows_sys::Win32::Foundation::SetLastError(err) };
}

unsafe extern "system" fn hook_gor(
    dev: HANDLE,
    ov: *const OVERLAPPED,
    returned: *mut u32,
    wait: BOOL,
) -> BOOL {
    let st = STATE.get().unwrap();
    let r = unsafe { (st.real_gor.unwrap())(dev, ov, returned, wait) };
    finish_overlapped(ov, r, returned);
    r
}

unsafe extern "system" fn hook_gorex(
    dev: HANDLE,
    ov: *const OVERLAPPED,
    returned: *mut u32,
    ms: u32,
    alertable: BOOL,
) -> BOOL {
    let st = STATE.get().unwrap();
    let r = unsafe { (st.real_gorex.unwrap())(dev, ov, returned, ms, alertable) };
    finish_overlapped(ov, r, returned);
    r
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn proc_addrs(name: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    for dll in ["kernel32.dll", "kernelbase.dll"] {
        let h = unsafe { GetModuleHandleW(wide(dll).as_ptr()) };
        if h.is_null() {
            continue;
        }
        if let Some(f) = unsafe { GetProcAddress(h, name.as_ptr()) } {
            out.push(f as usize);
        }
    }
    out
}

/// Replaces every import address table slot holding one of `targets` with `hook`, in `module`.
unsafe fn patch_module(module: HMODULE, targets: &[usize], hook: usize) -> usize {
    let base = module as usize;
    let rd32 = |off: usize| unsafe { (base as *const u8).add(off).cast::<u32>().read_unaligned() };
    let e_lfanew = rd32(0x3C) as usize;
    // IMAGE_NT_HEADERS64: Signature, FileHeader (20 bytes), OptionalHeader; the import
    // directory is data directory 1, at optional header offset 112 + 8.
    if rd32(e_lfanew) != 0x0000_4550 {
        return 0;
    }
    let magic = unsafe {
        (base as *const u8)
            .add(e_lfanew + 24)
            .cast::<u16>()
            .read_unaligned()
    };
    if magic != 0x20B {
        return 0;
    }
    let import_rva = rd32(e_lfanew + 24 + 120) as usize;
    if import_rva == 0 {
        return 0;
    }
    let mut patched = 0;
    let mut desc = base + import_rva;
    loop {
        let first_thunk = unsafe { (desc as *const u32).add(4).read_unaligned() } as usize;
        let name = unsafe { (desc as *const u32).add(3).read_unaligned() };
        if first_thunk == 0 && name == 0 {
            break;
        }
        let mut slot = (base + first_thunk) as *mut usize;
        loop {
            let v = unsafe { slot.read() };
            if v == 0 {
                break;
            }
            if targets.contains(&v) {
                let mut old = 0;
                unsafe {
                    VirtualProtect(slot.cast(), size_of::<usize>(), PAGE_READWRITE, &mut old);
                    slot.write(hook);
                    VirtualProtect(slot.cast(), size_of::<usize>(), old, &mut old);
                }
                patched += 1;
            }
            slot = unsafe { slot.add(1) };
        }
        desc += 20;
    }
    patched
}

unsafe fn install(this: HMODULE) {
    let mut path = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(this, path.as_mut_ptr(), path.len() as u32) } as usize;
    let dll_path = String::from_utf16_lossy(&path[..n]);
    let log_path = std::path::Path::new(&dll_path).with_file_name("scsiscan-trace.log");
    let Ok(file) = OpenOptions::new().create(true).append(true).open(&log_path) else {
        return;
    };

    let ioctl = unsafe { proc_addrs(b"DeviceIoControl\0") };
    let gor = unsafe { proc_addrs(b"GetOverlappedResult\0") };
    let gorex = unsafe { proc_addrs(b"GetOverlappedResultEx\0") };
    let Some(&real_ioctl) = ioctl.last() else {
        return;
    };
    let state = State {
        log: Mutex::new(file),
        start: Instant::now(),
        real_ioctl: unsafe { std::mem::transmute::<usize, DeviceIoControlFn>(real_ioctl) },
        real_gor: gor
            .last()
            .map(|&f| unsafe { std::mem::transmute::<usize, GetOverlappedResultFn>(f) }),
        real_gorex: gorex
            .last()
            .map(|&f| unsafe { std::mem::transmute::<usize, GetOverlappedResultExFn>(f) }),
        pending: Mutex::new(HashMap::new()),
        seq: Mutex::new(0),
    };
    if STATE.set(state).is_err() {
        return;
    }

    let mut mods = [std::ptr::null_mut(); 512];
    let mut needed = 0u32;
    unsafe {
        EnumProcessModules(
            GetCurrentProcess(),
            mods.as_mut_ptr(),
            size_of_val(&mods) as u32,
            &mut needed,
        )
    };
    let count = (needed as usize / size_of::<HMODULE>()).min(mods.len());
    let (mut a, mut b, mut c) = (0, 0, 0);
    for &m in &mods[..count] {
        if m == this {
            continue;
        }
        unsafe {
            a += patch_module(m, &ioctl, hook_ioctl as *const () as usize);
            b += patch_module(m, &gor, hook_gor as *const () as usize);
            c += patch_module(m, &gorex, hook_gorex as *const () as usize);
        }
    }
    log(&format!(
        "attached: pid {} modules {count}; patched DeviceIoControl x{a}, GetOverlappedResult x{b}, GetOverlappedResultEx x{c}",
        std::process::id()
    ));
}

#[unsafe(no_mangle)]
extern "system" fn DllMain(module: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        unsafe { install(module) };
    }
    1
}
