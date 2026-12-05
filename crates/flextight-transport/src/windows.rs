//! Windows backend placeholder. Windows FlexColor 4.8.9.1 talks to `\\.\ScannerN`
//! (the still-image class driver, scsiscan.sys) with DeviceIoControl; see
//! docs/transport.md. Implementing and testing this needs a Windows machine with a
//! working SBP-2 stack.

use crate::{DeviceInfo, Result, ScsiDevice, TransportError};

pub fn enumerate() -> Result<Vec<DeviceInfo>> {
    Err(TransportError::Unsupported(
        "Windows scsiscan backend not implemented yet",
    ))
}

pub fn open(_info: &DeviceInfo) -> Result<Box<dyn ScsiDevice>> {
    Err(TransportError::Unsupported(
        "Windows scsiscan backend not implemented yet",
    ))
}
