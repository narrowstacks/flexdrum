//! Flextight scanner driver, reimplemented from FlexColor 4.8.13 (see docs/re/).
//!
//! Status: written against the decompiled original and a simulator. Not yet verified on a
//! real scanner. Nothing here writes to scanner flash.

pub mod calib_cache;
pub mod calibration;
pub mod cdb;
pub mod discovery;
pub mod firmware;
pub mod frames;
pub mod holders;
pub mod lines;
pub mod model;
pub mod optics;
pub mod pages;
pub mod profiles;
pub mod scanner;
pub mod sim;

pub use discovery::{Candidate, Discovery, ScannerSource, ScsiSource, SimSource, discover};
pub use flextight_transport as transport;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Transport(#[from] flextight_transport::TransportError),
    #[error("not a supported Flextight: {0}")]
    Unsupported(String),
    #[error("scanner reported error {code:#06x}")]
    Scanner { code: u16 },
    #[error("firmware: {0}")]
    Firmware(String),
    #[error("bad data from scanner: {0}")]
    Protocol(String),
    #[error("canceled")]
    Canceled,
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
