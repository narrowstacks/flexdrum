//! Linux backend: SG_IO on /dev/sg*. FireWire scanners appear here through firewire-sbp2.
//! Compile-checked only; not yet run against hardware.

use crate::{DataPhase, DeviceInfo, Result, ScsiDevice, TransportError, check_status};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::time::Duration;

const SG_IO: libc::c_ulong = 0x2285;
const SG_DXFER_NONE: libc::c_int = -1;
const SG_DXFER_TO_DEV: libc::c_int = -2;
const SG_DXFER_FROM_DEV: libc::c_int = -3;

// Linux SCSI host byte codes (scsi.h).
const DID_NO_CONNECT: libc::c_ushort = 0x01;
const DID_TIME_OUT: libc::c_ushort = 0x03;
const DID_BAD_TARGET: libc::c_ushort = 0x04;

fn os_error(e: &std::io::Error, what: &str) -> TransportError {
    let text = format!("{what}: {e}");
    match e.raw_os_error() {
        Some(libc::ENODEV | libc::ENXIO | libc::ENOENT) => TransportError::Disconnected(text),
        Some(libc::ETIMEDOUT) => TransportError::Timeout(text),
        _ => TransportError::Io(text),
    }
}

#[repr(C)]
struct SgIoHdr {
    interface_id: libc::c_int,
    dxfer_direction: libc::c_int,
    cmd_len: libc::c_uchar,
    mx_sb_len: libc::c_uchar,
    iovec_count: libc::c_ushort,
    dxfer_len: libc::c_uint,
    dxferp: *mut libc::c_void,
    cmdp: *const libc::c_uchar,
    sbp: *mut libc::c_uchar,
    timeout: libc::c_uint,
    flags: libc::c_uint,
    pack_id: libc::c_int,
    usr_ptr: *mut libc::c_void,
    status: libc::c_uchar,
    masked_status: libc::c_uchar,
    msg_status: libc::c_uchar,
    sb_len_wr: libc::c_uchar,
    host_status: libc::c_ushort,
    driver_status: libc::c_ushort,
    resid: libc::c_int,
    duration: libc::c_uint,
    info: libc::c_uint,
}

pub fn enumerate() -> Result<Vec<DeviceInfo>> {
    let mut out = Vec::new();
    let entries = std::fs::read_dir("/dev").map_err(|e| TransportError::Io(e.to_string()))?;
    let mut paths: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("sg"))
        })
        .collect();
    paths.sort();
    for path in paths {
        let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else {
            continue;
        };
        let mut dev = LinuxDevice { file };
        let mut inq = [0u8; 36];
        if dev
            .execute(
                &[0x12, 0, 0, 0, 36, 0],
                DataPhase::In(&mut inq),
                Duration::from_secs(5),
            )
            .is_ok()
        {
            let s = |r: std::ops::Range<usize>| String::from_utf8_lossy(&inq[r]).trim().to_string();
            out.push(DeviceInfo {
                id: path.display().to_string(),
                peripheral_type: inq[0] & 0x1F,
                vendor: s(8..16),
                product: s(16..32),
                revision: s(32..36),
            });
        }
    }
    Ok(out)
}

pub fn open(info: &DeviceInfo) -> Result<Box<dyn ScsiDevice>> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&info.id)
        .map_err(|e| os_error(&e, &info.id))?;
    Ok(Box::new(LinuxDevice { file }))
}

struct LinuxDevice {
    file: File,
}

impl ScsiDevice for LinuxDevice {
    fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, timeout: Duration) -> Result<usize> {
        let mut sense = [0u8; 32];
        let (dir, ptr, len) = match data {
            DataPhase::None => (SG_DXFER_NONE, std::ptr::null_mut(), 0),
            DataPhase::In(b) => (
                SG_DXFER_FROM_DEV,
                b.as_mut_ptr() as *mut libc::c_void,
                b.len(),
            ),
            DataPhase::Out(b) => (SG_DXFER_TO_DEV, b.as_ptr() as *mut libc::c_void, b.len()),
        };
        let mut hdr = SgIoHdr {
            interface_id: b'S' as libc::c_int,
            dxfer_direction: dir,
            cmd_len: cdb.len() as u8,
            mx_sb_len: sense.len() as u8,
            iovec_count: 0,
            dxfer_len: len as u32,
            dxferp: ptr,
            cmdp: cdb.as_ptr(),
            sbp: sense.as_mut_ptr(),
            timeout: u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX),
            flags: 0,
            pack_id: 0,
            usr_ptr: std::ptr::null_mut(),
            status: 0,
            masked_status: 0,
            msg_status: 0,
            sb_len_wr: 0,
            host_status: 0,
            driver_status: 0,
            resid: 0,
            duration: 0,
            info: 0,
        };
        let rc = unsafe { libc::ioctl(self.file.as_raw_fd(), SG_IO as _, &mut hdr) };
        if rc < 0 {
            return Err(os_error(&std::io::Error::last_os_error(), "SG_IO"));
        }
        if hdr.host_status != 0 {
            let text = format!("host status {}", hdr.host_status);
            return Err(match hdr.host_status {
                DID_NO_CONNECT | DID_BAD_TARGET => TransportError::Disconnected(text),
                DID_TIME_OUT => TransportError::Timeout(text),
                _ => TransportError::Io(text),
            });
        }
        check_status(hdr.status, &sense[..hdr.sb_len_wr as usize])?;
        Ok(len.saturating_sub(hdr.resid.max(0) as usize))
    }
}
