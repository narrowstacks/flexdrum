//! macOS backend: IOKit SCSITaskDeviceInterface via a small C shim (csrc/fc_scsitask.c).

use crate::{DataPhase, DeviceInfo, Result, ScsiDevice, TransportError, check_status};
use std::ffi::{c_char, c_int, c_void};
use std::time::Duration;

#[repr(C)]
struct FcDeviceInfo {
    registry_id: u64,
    peripheral_type: u8,
    vendor: [c_char; 9],
    product: [c_char; 17],
    revision: [c_char; 5],
}

#[repr(C)]
struct FcResult {
    io_return: i32,
    task_status: u8,
    service_response: u8,
    transferred: u64,
    sense: [u8; 32],
}

const DIR_NONE: c_int = 0;
const DIR_IN: c_int = 1;
const DIR_OUT: c_int = 2;

unsafe extern "C" {
    fn fc_scsi_enumerate(out: *mut FcDeviceInfo, max: c_int) -> c_int;
    fn fc_scsi_open(registry_id: u64, err: *mut i32) -> *mut c_void;
    fn fc_scsi_close(dev: *mut c_void);
    fn fc_scsi_execute(
        dev: *mut c_void,
        cdb: *const u8,
        cdb_len: u8,
        buffer: *mut c_void,
        length: u64,
        dir: c_int,
        timeout_ms: u32,
        result: *mut FcResult,
    ) -> i32;
}

fn cstr(b: &[c_char]) -> String {
    let bytes: Vec<u8> = b
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

pub fn enumerate() -> Result<Vec<DeviceInfo>> {
    let mut buf: Vec<FcDeviceInfo> = (0..32)
        .map(|_| FcDeviceInfo {
            registry_id: 0,
            peripheral_type: 0,
            vendor: [0; 9],
            product: [0; 17],
            revision: [0; 5],
        })
        .collect();
    let n = unsafe { fc_scsi_enumerate(buf.as_mut_ptr(), buf.len() as c_int) }.max(0) as usize;
    Ok(buf[..n]
        .iter()
        .map(|d| DeviceInfo {
            id: format!("{:#x}", d.registry_id),
            peripheral_type: d.peripheral_type,
            vendor: cstr(&d.vendor),
            product: cstr(&d.product),
            revision: cstr(&d.revision),
        })
        .collect())
}

pub fn open(info: &DeviceInfo) -> Result<Box<dyn ScsiDevice>> {
    let id = u64::from_str_radix(info.id.trim_start_matches("0x"), 16)
        .map_err(|_| TransportError::Io(format!("bad registry id {}", info.id)))?;
    let mut err = 0i32;
    let h = unsafe { fc_scsi_open(id, &mut err) };
    if h.is_null() {
        return Err(match io_error(err as u32) {
            TransportError::Io(m) => TransportError::Io(format!("SCSITask open failed: {m}")),
            e => e,
        });
    }
    Ok(Box::new(MacDevice { handle: h }))
}

const IO_RETURN_NOT_FOUND: u32 = 0xE000_02F0;
const IO_RETURN_NO_DEVICE: u32 = 0xE000_02C0;
const IO_RETURN_TIMEOUT: u32 = 0xE000_02D6;
const IO_RETURN_OFFLINE: u32 = 0xE000_02D7;
const IO_RETURN_NOT_ATTACHED: u32 = 0xE000_02D9;
const IO_RETURN_NOT_RESPONDING: u32 = 0xE000_02ED;

fn io_error(code: u32) -> TransportError {
    let text = format!("IOReturn {code:#010x}");
    match code {
        IO_RETURN_NO_DEVICE | IO_RETURN_NOT_ATTACHED | IO_RETURN_OFFLINE | IO_RETURN_NOT_FOUND => {
            TransportError::Disconnected(text)
        }
        IO_RETURN_TIMEOUT | IO_RETURN_NOT_RESPONDING => TransportError::Timeout(text),
        _ => TransportError::Io(text),
    }
}

struct MacDevice {
    handle: *mut c_void,
}

// The SCSITask interface is used from one thread at a time (the owner holds &mut).
unsafe impl Send for MacDevice {}

impl Drop for MacDevice {
    fn drop(&mut self) {
        unsafe { fc_scsi_close(self.handle) }
    }
}

impl ScsiDevice for MacDevice {
    fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, timeout: Duration) -> Result<usize> {
        let (ptr, len, dir) = match data {
            DataPhase::None => (std::ptr::null_mut(), 0, DIR_NONE),
            DataPhase::In(b) => (b.as_mut_ptr() as *mut c_void, b.len(), DIR_IN),
            DataPhase::Out(b) => (b.as_ptr() as *mut c_void, b.len(), DIR_OUT),
        };
        let mut r = FcResult {
            io_return: 0,
            task_status: 0,
            service_response: 0,
            transferred: 0,
            sense: [0; 32],
        };
        let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        unsafe {
            fc_scsi_execute(
                self.handle,
                cdb.as_ptr(),
                cdb.len() as u8,
                ptr,
                len as u64,
                dir,
                ms,
                &mut r,
            )
        };
        if r.io_return != 0 {
            return Err(io_error(r.io_return as u32));
        }
        check_status(r.task_status, &r.sense)?;
        Ok(r.transferred as usize)
    }
}
