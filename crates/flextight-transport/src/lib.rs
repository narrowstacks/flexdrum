//! Platform shim for sending SCSI commands to a Flextight scanner.
//!
//! Everything above this crate speaks CDBs. Each OS supplies a backend:
//! - macOS: IOKit SCSITaskDeviceInterface (the API FlexColor itself used). FireWire scanners
//!   need ASFireWire on macOS 26+, older Intel Macs use Apple's own FireWire stack.
//! - Linux: SG_IO on /dev/sg* (firewire-sbp2 or a SCSI HBA).
//! - Windows: the still-image class driver's `\\.\ScannerN` (IOCTL_SCSISCAN_CMD), which is
//!   what Windows FlexColor 4.8.9.1 opens. Needs the scanner bound to scsiscan (Hasselblad's INF).

use std::time::Duration;

pub mod driver;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_rescan;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
mod windows_driver;

/// Data phase of a command.
pub enum DataPhase<'a> {
    None,
    /// Device to host. The buffer receives up to its length in bytes.
    In(&'a mut [u8]),
    /// Host to device.
    Out(&'a [u8]),
}

/// Fixed-format sense data (SPC response code 0x70/0x71).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sense {
    pub raw: Vec<u8>,
}

impl Sense {
    pub fn key(&self) -> u8 {
        self.raw.get(2).map_or(0, |b| b & 0x0F)
    }
    pub fn asc(&self) -> u8 {
        self.raw.get(12).copied().unwrap_or(0)
    }
    pub fn ascq(&self) -> u8 {
        self.raw.get(13).copied().unwrap_or(0)
    }
    /// FlexColor's error code form: `(sense key << 8) | ASC` (CHWInterface::AddSenseError).
    pub fn flexcolor_code(&self) -> u16 {
        (u16::from(self.key()) << 8) | u16::from(self.asc())
    }
}

impl std::fmt::Display for Sense {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "sense key {:X} ASC {:02X} ASCQ {:02X}",
            self.key(),
            self.asc(),
            self.ascq()
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("CHECK CONDITION ({0})")]
    CheckCondition(Sense),
    #[error("device busy")]
    Busy,
    #[error("SCSI status {0:#04x}")]
    Status(u8),
    #[error("transport error: {0}")]
    Io(String),
    /// The command got no answer within its timeout.
    #[error("command timed out: {0}")]
    Timeout(String),
    /// The device is gone (cable pulled, powered off). Each backend maps its own codes here:
    /// IOKit `kIOReturnNoDevice`/`NotAttached`/`Offline`, SG_IO `ENODEV`/`ENXIO` or
    /// `DID_NO_CONNECT`, Windows `ERROR_DEVICE_NOT_CONNECTED`/`ERROR_NO_SUCH_DEVICE`.
    #[error("device not connected: {0}")]
    Disconnected(String),
    #[error("not supported on this platform: {0}")]
    Unsupported(&'static str),
}

pub type Result<T> = std::result::Result<T, TransportError>;

/// A device found during enumeration. `id` is an opaque, platform-specific handle string.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DeviceInfo {
    pub id: String,
    pub peripheral_type: u8,
    pub vendor: String,
    pub product: String,
    pub revision: String,
}

/// An open SCSI target.
pub trait ScsiDevice: Send {
    /// Runs one command. Returns the number of bytes transferred.
    fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, timeout: Duration) -> Result<usize>;
}

/// Lists every SCSI target the OS lets user space talk to.
pub fn enumerate() -> Result<Vec<DeviceInfo>> {
    #[cfg(target_os = "macos")]
    return macos::enumerate();
    #[cfg(target_os = "linux")]
    return linux::enumerate();
    #[cfg(target_os = "windows")]
    return windows::enumerate();
    #[allow(unreachable_code)]
    Err(TransportError::Unsupported("no SCSI backend for this OS"))
}

/// Whether [`rescan`] may ask the person for a password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prompt {
    Never,
    /// In a window of the desktop. Only for a search that the person asked for: the call waits
    /// for the answer.
    Window,
    /// Like `Window`, or in the terminal where there is no desktop.
    Terminal,
}

/// What [`rescan`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rescan {
    /// This computer has no bus that needs it: its devices appear by themselves.
    #[default]
    NoBus,
    /// The OS searched, and [`enumerate`] lists what it found.
    Done,
    /// There is a bus to search, but this user may not ask for it.
    NotAllowed,
    /// The OS knows a Flextight, but this user may not open it, so
    /// [`enumerate`] leaves it out.
    NoAccess,
}

/// Asks the OS to search its SCSI buses for devices that were turned on after the computer. A
/// parallel SCSI bus does not report them, so the OS knows only those that were on when it
/// started. Takes some seconds on such a bus. Linux only: does nothing elsewhere.
pub fn rescan(prompt: Prompt) -> Rescan {
    #[cfg(target_os = "linux")]
    return linux_rescan::rescan(prompt);
    #[allow(unreachable_code)]
    {
        let _ = prompt;
        Rescan::NoBus
    }
}

/// Whether nothing on this computer gives a user the right to open a Flextight: Linux without a
/// udev rule for one. Reads only the rule files, so it needs no scanner. Always false elsewhere.
pub fn access_rule_missing() -> bool {
    #[cfg(target_os = "linux")]
    return linux_rescan::access_rule_missing();
    #[allow(unreachable_code)]
    false
}

/// Opens a device for exclusive use.
pub fn open(info: &DeviceInfo) -> Result<Box<dyn ScsiDevice>> {
    #[cfg(target_os = "macos")]
    return macos::open(info);
    #[cfg(target_os = "linux")]
    return linux::open(info);
    #[cfg(target_os = "windows")]
    return windows::open(info);
    #[allow(unreachable_code)]
    {
        let _ = info;
        Err(TransportError::Unsupported("no SCSI backend for this OS"))
    }
}

/// Maps a completed command's SCSI status byte to a result. Windows' scsiscan reports an SRB
/// status instead, so its backend does its own mapping.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn check_status(status: u8, sense: &[u8]) -> Result<()> {
    match status {
        0x00 => Ok(()),
        0x02 => Err(TransportError::CheckCondition(Sense {
            raw: sense.to_vec(),
        })),
        0x08 => Err(TransportError::Busy),
        s => Err(TransportError::Status(s)),
    }
}
