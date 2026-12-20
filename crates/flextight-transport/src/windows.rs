//! Windows backend: the still-image class driver (scsiscan.sys) at `\\.\ScannerN`, driven with
//! `IOCTL_SCSISCAN_CMD`. This is what Windows FlexColor 4.8.9.1 does: `HasDeviceLink64.dll`
//! opens `\\.\Scanner%d` and sends that IOCTL from a 64-bit helper process, because the request
//! carries user-mode pointers that a 32-bit process cannot pass to a 64-bit driver. Flexdrum is
//! a native 64-bit process, so it calls the driver directly.
//!
//! The scanner must be bound to scsiscan: Hasselblad's INF (from the FlexColor installer) does
//! that for FireWire Flextights, which then show up as "Image" class devices.

use crate::{DataPhase, DeviceInfo, Result, ScsiDevice, Sense, TransportError};
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_BUSY, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING,
    ERROR_OPERATION_ABORTED, ERROR_SEM_TIMEOUT, ERROR_SHARING_VIOLATION, GENERIC_READ,
    GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::{
    CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED,
};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};

/// `CTL_CODE(FILE_DEVICE_SCANNER, SCSISCAN_CMD_CODE, METHOD_OUT_DIRECT, FILE_ANY_ACCESS)`.
const IOCTL_SCSISCAN_CMD: u32 = (0x19 << 16) | (0x004 << 2) | 2;

const SRB_FLAGS_DATA_IN: u32 = 0x40;
const SRB_FLAGS_DATA_OUT: u32 = 0x80;

const SRB_STATUS_SUCCESS: u8 = 0x01;
const SRB_STATUS_BUSY: u8 = 0x05;
const SRB_STATUS_TIMEOUT: u8 = 0x09;
const SRB_STATUS_COMMAND_TIMEOUT: u8 = 0x0B;
/// Also reported for underruns: a short read is not an error.
const SRB_STATUS_DATA_OVERRUN: u8 = 0x12;

/// `\\.\Scanner0` up to this number are tried. Windows numbers still-image devices from 0.
const MAX_SCANNERS: u32 = 32;

/// `SCSISCAN_CMD` from scsiscan.h.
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

fn device_path(n: u32) -> String {
    format!(r"\\.\Scanner{n}")
}

fn open_path(path: &str) -> std::result::Result<WindowsDevice, u32> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    // FlexColor opens with FILE_SHARE_READ only; doing the same keeps two programs from
    // driving the scanner at once.
    // Overlapped, so a command the scanner never answers can time out and be canceled: a
    // blocking DeviceIoControl here can hang the process past even Task Manager's kill.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(unsafe { GetLastError() });
    }
    let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if event.is_null() {
        let e = unsafe { GetLastError() };
        unsafe { CloseHandle(handle) };
        return Err(e);
    }
    Ok(WindowsDevice {
        handle,
        event,
        wedged: false,
    })
}

fn os_error(code: u32) -> String {
    std::io::Error::from_raw_os_error(code as i32).to_string()
}

// Win32 error codes for a device that went away.
const ERROR_DEV_NOT_EXIST: u32 = 55;
const ERROR_NO_SUCH_DEVICE: u32 = 433;
const ERROR_DEVICE_NOT_CONNECTED: u32 = 1167;
// scsiscan fails the command in flight with this (SRB status 0x16, flushed) when the FireWire
// cable is pulled; the next command gets ERROR_DEV_NOT_EXIST (848, 2026-12-18). Our own cancel
// after a timeout is ERROR_OPERATION_ABORTED instead, and a timed-out command stays a timeout.
const ERROR_REQUEST_ABORTED: u32 = 1235;

/// An OS error as a transport error, with the device-gone codes told apart.
fn os_transport_error(code: u32, text: String) -> TransportError {
    match code {
        ERROR_DEV_NOT_EXIST
        | ERROR_NO_SUCH_DEVICE
        | ERROR_DEVICE_NOT_CONNECTED
        | ERROR_REQUEST_ABORTED => TransportError::Disconnected(text),
        ERROR_SEM_TIMEOUT => TransportError::Timeout(text),
        _ => TransportError::Io(text),
    }
}

pub fn enumerate() -> Result<Vec<DeviceInfo>> {
    let mut out = Vec::new();
    let mut in_use = Vec::new();
    // Paths that exist but could not be identified, so "nothing found" can say why.
    let mut problems = Vec::new();
    for n in 0..MAX_SCANNERS {
        let path = device_path(n);
        let mut dev = match open_path(&path) {
            Ok(d) => d,
            Err(ERROR_FILE_NOT_FOUND) => continue,
            Err(ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED) => {
                in_use.push(path);
                continue;
            }
            Err(e) => {
                problems.push(format!("{path}: {}", os_error(e)));
                continue;
            }
        };
        let mut inq = [0u8; 36];
        match dev.execute(
            &[0x12, 0, 0, 0, 36, 0],
            DataPhase::In(&mut inq),
            Duration::from_secs(5),
        ) {
            Ok(_) => {
                let s =
                    |r: std::ops::Range<usize>| String::from_utf8_lossy(&inq[r]).trim().to_string();
                out.push(DeviceInfo {
                    id: path,
                    peripheral_type: inq[0] & 0x1F,
                    vendor: s(8..16),
                    product: s(16..32),
                    revision: s(32..36),
                });
            }
            Err(e) => problems.push(format!("{path}: INQUIRY failed: {e}")),
        }
    }
    if out.is_empty() && !in_use.is_empty() {
        return Err(TransportError::Io(format!(
            "{} is in use by another program (close FlexColor and HasDeviceLinkMFC64.exe)",
            in_use.join(", ")
        )));
    }
    if out.is_empty() && !problems.is_empty() {
        return Err(TransportError::Io(problems.join("; ")));
    }
    Ok(out)
}

pub fn open(info: &DeviceInfo) -> Result<Box<dyn ScsiDevice>> {
    match open_path(&info.id) {
        Ok(d) => Ok(Box::new(d)),
        Err(ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED) => Err(TransportError::Io(format!(
            "{} is in use by another program (close FlexColor and HasDeviceLinkMFC64.exe)",
            info.id
        ))),
        Err(ERROR_FILE_NOT_FOUND) => Err(TransportError::Disconnected(format!(
            "{}: {}",
            info.id,
            os_error(ERROR_FILE_NOT_FOUND)
        ))),
        Err(e) => Err(os_transport_error(
            e,
            format!("{}: {}", info.id, os_error(e)),
        )),
    }
}

struct WindowsDevice {
    handle: HANDLE,
    /// Manual-reset event signalled when a command completes.
    event: HANDLE,
    /// Set when a command timed out and the driver would not give it back. Its buffers were
    /// leaked to the driver; nothing more can be sent until the scanner is reset.
    wedged: bool,
}

// The handles are only used through &mut self, one command at a time.
unsafe impl Send for WindowsDevice {}

impl Drop for WindowsDevice {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle);
            CloseHandle(self.event);
        }
    }
}

/// True when `sense` holds fixed or descriptor format sense data.
fn sense_present(sense: &[u8]) -> bool {
    matches!(sense.first().map(|b| b & 0x7F), Some(0x70..=0x73))
}

/// Everything the driver may write to while a command is outstanding. It lives on the heap so
/// that a command the driver never completes can be leaked rather than freed under it.
struct Request {
    cmd: ScsiScanCmd,
    sense: [u8; 32],
    srb_status: u8,
    /// The data phase, in either direction. METHOD_OUT_DIRECT makes it the IOCTL's output
    /// buffer, which Windows locks for writing even when the driver only reads it, so data-out
    /// is copied here too: a caller's buffer may be a constant in read-only memory, which fails
    /// with ERROR_NOACCESS (998).
    data: Vec<u8>,
    overlapped: OVERLAPPED,
}

/// How long to wait for a canceled command to come back before giving up on it.
const CANCEL_GRACE_MS: u32 = 3000;

const WEDGED: &str = "an earlier command never completed and the Windows scanner driver would not \
     cancel it; turn the scanner off and on";

impl ScsiDevice for WindowsDevice {
    fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, timeout: Duration) -> Result<usize> {
        // A timeout, so the layers above treat it like the one that wedged the device: the
        // scanner needs a power cycle and must not be probed.
        if self.wedged {
            return Err(TransportError::Timeout(WEDGED.into()));
        }
        if cdb.len() > 16 {
            return Err(TransportError::Io(format!("CDB too long ({})", cdb.len())));
        }
        let (flags, bytes) = match &data {
            DataPhase::None => (0, Vec::new()),
            DataPhase::In(b) => (SRB_FLAGS_DATA_IN, vec![0u8; b.len()]),
            DataPhase::Out(b) => (SRB_FLAGS_DATA_OUT, b.to_vec()),
        };
        let len = bytes.len();
        let len32 = u32::try_from(len)
            .map_err(|_| TransportError::Io(format!("transfer too large ({len} bytes)")))?;
        let mut req = Box::new(Request {
            cmd: ScsiScanCmd {
                reserved1: 0,
                size: size_of::<ScsiScanCmd>() as u32,
                srb_flags: flags,
                cdb_length: cdb.len() as u8,
                sense_length: 32,
                reserved2: 0,
                reserved3: 0,
                transfer_length: len32,
                cdb: [0; 16],
                srb_status: std::ptr::null_mut(),
                sense_buffer: std::ptr::null_mut(),
            },
            sense: [0; 32],
            srb_status: 0,
            data: bytes,
            overlapped: unsafe { std::mem::zeroed() },
        });
        req.cmd.cdb[..cdb.len()].copy_from_slice(cdb);
        req.cmd.srb_status = &raw mut req.srb_status;
        req.cmd.sense_buffer = req.sense.as_mut_ptr();
        req.overlapped.hEvent = self.event;
        unsafe { ResetEvent(self.event) };

        let mut returned = 0u32;
        let started = unsafe {
            DeviceIoControl(
                self.handle,
                IOCTL_SCSISCAN_CMD,
                (&raw mut req.cmd).cast(),
                size_of::<ScsiScanCmd>() as u32,
                req.data.as_mut_ptr().cast(),
                len32,
                std::ptr::null_mut(),
                &raw mut req.overlapped,
            )
        } != 0;
        if !started {
            let e = unsafe { GetLastError() };
            if e != ERROR_IO_PENDING {
                return Err(os_transport_error(e, os_error(e)));
            }
        }
        let ms = u32::try_from(timeout.as_millis())
            .unwrap_or(u32::MAX - 1)
            .max(1);
        let mut timed_out = false;
        if unsafe { WaitForSingleObject(self.event, ms) } == WAIT_TIMEOUT {
            timed_out = true;
            unsafe { CancelIoEx(self.handle, &raw const req.overlapped) };
            if unsafe { WaitForSingleObject(self.event, CANCEL_GRACE_MS) } == WAIT_TIMEOUT {
                // The driver still owns the buffers and may write to them later.
                std::mem::forget(req);
                self.wedged = true;
                return Err(TransportError::Timeout(format!(
                    "command {:02x} timed out after {:.0?}; {WEDGED}",
                    cdb[0], timeout
                )));
            }
        }
        let ok = unsafe {
            GetOverlappedResult(self.handle, &raw const req.overlapped, &mut returned, 0)
        } != 0;
        let err = if ok { 0 } else { unsafe { GetLastError() } };
        if timed_out && (err == ERROR_OPERATION_ABORTED || err == ERROR_REQUEST_ABORTED || ok) {
            return Err(TransportError::Timeout(format!(
                "command {:02x} timed out after {:.0?}",
                cdb[0], timeout
            )));
        }
        if let DataPhase::In(b) = data {
            let n = (returned as usize).min(b.len());
            b[..n].copy_from_slice(&req.data[..n]);
        }
        let (sense, srb_status) = (req.sense, req.srb_status);
        // Bit 7 is SRB_STATUS_AUTOSENSE_VALID, bit 6 SRB_STATUS_QUEUE_FROZEN.
        let status = srb_status & 0x3F;
        if sense_present(&sense) && (!ok || status != SRB_STATUS_SUCCESS) {
            let n = usize::from(sense[7]).saturating_add(8).min(sense.len());
            return Err(TransportError::CheckCondition(Sense {
                raw: sense[..n].to_vec(),
            }));
        }
        match status {
            SRB_STATUS_BUSY => return Err(TransportError::Busy),
            SRB_STATUS_TIMEOUT | SRB_STATUS_COMMAND_TIMEOUT => {
                return Err(TransportError::Timeout(format!(
                    "SRB status {srb_status:#04x}"
                )));
            }
            _ => {}
        }
        if !ok {
            return Err(match err {
                ERROR_BUSY => TransportError::Busy,
                e => {
                    os_transport_error(e, format!("{} (SRB status {srb_status:#04x})", os_error(e)))
                }
            });
        }
        if !matches!(status, 0 | SRB_STATUS_SUCCESS | SRB_STATUS_DATA_OVERRUN) {
            return Err(TransportError::Io(format!("SRB status {srb_status:#04x}")));
        }
        // The driver reports the bytes it moved for reads; a write either completes or fails.
        Ok(if req.cmd.srb_flags == SRB_FLAGS_DATA_OUT {
            len
        } else {
            (returned as usize).min(len)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pulled_cable_is_a_disconnect() {
        for code in [ERROR_DEV_NOT_EXIST, ERROR_REQUEST_ABORTED] {
            let e = os_transport_error(code, String::new());
            assert!(
                matches!(e, TransportError::Disconnected(_)),
                "{code}: {e:?}"
            );
        }
        let e = os_transport_error(ERROR_SEM_TIMEOUT, String::new());
        assert!(matches!(e, TransportError::Timeout(_)), "{e:?}");
    }

    #[test]
    fn ioctl_code_matches_scsiscan_h() {
        assert_eq!(IOCTL_SCSISCAN_CMD, 0x0019_0012);
    }

    #[test]
    fn struct_layout_matches_scsiscan_h_on_64_bit() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(size_of::<ScsiScanCmd>(), 56);
        #[cfg(target_pointer_width = "32")]
        assert_eq!(size_of::<ScsiScanCmd>(), 44);
    }
}
