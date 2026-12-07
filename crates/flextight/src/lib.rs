//! Flextight scanner driver, reimplemented from FlexColor 4.8.13 (see docs/re/).
//!
//! Status: written against the decompiled original and a simulator. Not yet verified on a
//! real scanner. Nothing here writes to scanner flash.

pub mod bringup;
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
pub mod retry;
pub mod scanner;
pub mod sense;
pub mod sim;
pub mod state;
pub mod trace;
pub mod usage;

pub use discovery::{Candidate, Discovery, ScannerSource, ScsiSource, SimSource, discover};
pub use flextight_transport as transport;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Transport(flextight_transport::TransportError),
    /// The scanner went away mid-command (cable, power). The connection is dead; open a new one.
    #[error("the scanner disconnected ({0}); check its cable and power, then connect again")]
    Disconnected(String),
    /// A command timed out, or the scanner stayed busy past its deadline.
    #[error("the scanner stopped responding ({0}); turn it off and on, then connect again")]
    NotResponding(String),
    #[error("not a supported Flextight: {0}")]
    Unsupported(String),
    /// A sense error (`key << 8 | ASC`); the message is FlexColor's name for it plus what to do.
    #[error("{}", sense::Describe(*code))]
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

impl From<flextight_transport::TransportError> for Error {
    fn from(e: flextight_transport::TransportError) -> Error {
        use flextight_transport::TransportError as T;
        match e {
            T::Disconnected(m) => Error::Disconnected(m),
            T::Timeout(m) => Error::NotResponding(format!("timed out: {m}")),
            e => Error::Transport(e),
        }
    }
}

impl Error {
    /// The connection is gone and the scanner must be opened again.
    pub fn is_disconnect(&self) -> bool {
        matches!(self, Error::Disconnected(_))
    }

    /// The scanner answered with an error that only turning it off and on clears.
    pub fn needs_power_cycle(&self) -> bool {
        matches!(self, Error::Scanner { code } if sense::needs_power_cycle(*code))
    }
}

pub type Result<T> = std::result::Result<T, Error>;
