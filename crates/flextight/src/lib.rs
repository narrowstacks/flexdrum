//! Flextight scanner driver, reimplemented from FlexColor 4.8.13 (see docs/re/).
//!
//! Status: written against the decompiled original and a simulator, and scanning with a real
//! Flextight 848 on Windows, on Linux and on macOS Big Sur (Apple's FireWire stack), and with a
//! real Flextight Photo over SCSI on Linux. The ASFireWire path for macOS 26 and later and the
//! other models, which run against simulators only, are not yet verified on hardware. Nothing here
//! writes to scanner flash.
//!
//! # Stable and internal API
//!
//! Programs outside Flexdrum should use [`api`] only: list scanners, open one into a session,
//! read its capabilities and scan into linear 16-bit RGB (negatives with headroom for a clear
//! film base by default). It and the items it re-exports
//! ([`Error`] and its classification methods, [`Result`], [`scanner::Observer`],
//! [`scanner::ScanInfo`], [`scanner::FirmwareState`], [`holders::Detection`]) follow semver.
//!
//! Every other module is public because Flexdrum's own CLI (`flexctl`) and app use it, but it is
//! internal: the protocol details, planning, calibration, firmware import, simulator and traces
//! may change in any release.
//!
//! # Errors
//!
//! Every fallible call returns [`Error`]. [`Error::kind`] says what to do about one, in one
//! [`ErrorKind`]; the predicates below are shorthand for it:
//!
//! - [`Error::is_canceled`]: the [`scanner::Observer`] asked to stop, or the scan was stopped at
//!   the scanner. Nothing is wrong; the session can scan again.
//! - [`Error::is_retryable`]: a transient failure (the scanner was busy, or a sense error whose
//!   remedy is to try again, such as a calibration that missed its range). Repeat the same call
//!   on the same session.
//! - [`Error::connection_lost`]: the session is unusable. When [`Error::is_disconnect`], the
//!   scanner went away: list devices and open it again once it is back. When
//!   [`Error::needs_power_cycle`] or [`Error::NotResponding`], turn the scanner off and on
//!   first.
//! - Anything else ([`Error::InvalidRequest`], [`Error::Unsupported`], [`Error::Firmware`],
//!   [`Error::Protocol`], [`Error::Io`], other sense errors) fails this call only; retrying the
//!   same call will fail the same way until the request or the scanner's setup changes.

pub mod api;
pub mod bringup;
pub mod calib_cache;
pub mod calibration;
pub mod cdb;
pub mod discovery;
pub mod firmware;
pub mod focus;
pub mod frames;
pub mod holders;
pub mod lines;
pub mod model;
pub mod optics;
pub mod pages;
pub mod profiles;
mod protocol1;
pub mod retry;
pub mod scanner;
pub mod sense;
pub mod sim;
pub mod state;
pub mod trace;
pub mod traits;
pub mod usage;

pub use discovery::{
    Candidate, Discovery, ReplaySource, ScannerSource, ScsiSource, SimSource, discover,
    discover_rescanning,
};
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
    /// A scanner the driver cannot use, or something this scanner cannot do.
    #[error("not supported: {0}")]
    Unsupported(String),
    /// A sense error (`key << 8 | ASC`); the message is FlexColor's name for it plus what to do.
    #[error("{}", sense::Describe(*code))]
    Scanner { code: u16 },
    #[error("firmware: {0}")]
    Firmware(String),
    #[error("bad data from scanner: {0}")]
    Protocol(String),
    /// The request cannot be scanned as given (a window outside the frame, an unknown frame, no
    /// holder to scan, an image too large to hold in memory); the message says what to change.
    #[error("invalid scan request: {0}")]
    InvalidRequest(String),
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

    /// The observer canceled, or the scan was stopped with the scanner's own button (sense
    /// 0x09F0). Not a failure.
    pub fn is_canceled(&self) -> bool {
        matches!(
            self,
            Error::Canceled
                | Error::Scanner {
                    code: CANCELED_AT_SCANNER
                }
        )
    }

    /// A transient failure: the same call on the same connection may well succeed. True for a
    /// BUSY answer that outlasted the driver's own retries (`retry.rs` resends only those) and
    /// for sense errors whose remedy is to try again ([`sense::Remedy::TryAgain`], unknown codes
    /// included, as their message says to scan again). Never true for a timeout: the scanner
    /// stopped answering, and a command that timed out may have been carried out.
    pub fn is_retryable(&self) -> bool {
        match self {
            Error::Transport(flextight_transport::TransportError::Busy) => true,
            Error::Scanner { code } if *code != CANCELED_AT_SCANNER => {
                sense::lookup(*code).is_none_or(|e| e.remedy == sense::Remedy::TryAgain)
            }
            _ => false,
        }
    }

    /// The connection cannot be used again: the scanner went away ([`Error::is_disconnect`]),
    /// stopped answering ([`Error::NotResponding`]) or needs a power cycle
    /// ([`Error::needs_power_cycle`]). Open a new connection once it is back.
    pub fn connection_lost(&self) -> bool {
        matches!(self, Error::Disconnected(_) | Error::NotResponding(_)) || self.needs_power_cycle()
    }

    /// What to do about it, decided once: the first of [`Error::is_canceled`],
    /// [`Error::is_retryable`] and [`Error::connection_lost`] that holds, else whether the
    /// request or the firmware is at fault. Programs that pick a reaction (an exception class,
    /// a status) look it up here instead of asking the predicates in their own order.
    pub fn kind(&self) -> ErrorKind {
        if self.is_canceled() {
            ErrorKind::Canceled
        } else if self.is_retryable() {
            ErrorKind::Transient
        } else if self.connection_lost() {
            ErrorKind::ConnectionLost
        } else {
            match self {
                Error::InvalidRequest(_) => ErrorKind::InvalidRequest,
                Error::Firmware(_) => ErrorKind::Firmware,
                _ => ErrorKind::Other,
            }
        }
    }
}

/// An [`Error`]'s class ([`Error::kind`]): what to do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// Asked to stop, or stopped at the scanner. Not a failure; the session can scan again.
    Canceled,
    /// Repeat the same call on the same session.
    Transient,
    /// The session is unusable; open the scanner again once it is back.
    ConnectionLost,
    /// The request cannot be scanned as given; change it.
    InvalidRequest,
    /// The firmware files could not be read or loaded.
    Firmware,
    /// This call failed; the same call fails again until the setup changes.
    Other,
}

/// Sense code of a scan stopped with the scanner's button.
const CANCELED_AT_SCANNER: u16 = 0x09F0;

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;
    use flextight_transport::TransportError;

    #[test]
    fn each_error_has_one_kind_canceled_first() {
        // FPGA hardware error: turn the scanner off and on.
        let power_cycle = 0x0400;
        let cases = [
            (Error::Canceled, ErrorKind::Canceled),
            (
                Error::Scanner {
                    code: CANCELED_AT_SCANNER,
                },
                ErrorKind::Canceled,
            ),
            (Error::Transport(TransportError::Busy), ErrorKind::Transient),
            // Unknown sense codes say to scan again.
            (Error::Scanner { code: 0x0999 }, ErrorKind::Transient),
            (
                Error::Scanner { code: power_cycle },
                ErrorKind::ConnectionLost,
            ),
            (Error::Disconnected("x".into()), ErrorKind::ConnectionLost),
            (Error::NotResponding("x".into()), ErrorKind::ConnectionLost),
            (Error::InvalidRequest("x".into()), ErrorKind::InvalidRequest),
            (Error::Firmware("x".into()), ErrorKind::Firmware),
            (Error::Protocol("x".into()), ErrorKind::Other),
            (Error::Unsupported("x".into()), ErrorKind::Other),
            (
                Error::Transport(TransportError::Status(2)),
                ErrorKind::Other,
            ),
            (Error::Io(std::io::Error::other("x")), ErrorKind::Other),
        ];
        for (e, kind) in cases {
            assert_eq!(e.kind(), kind, "{e:?}");
            assert_eq!(e.is_canceled(), kind == ErrorKind::Canceled, "{e:?}");
            assert_eq!(e.is_retryable(), kind == ErrorKind::Transient, "{e:?}");
            assert_eq!(
                e.connection_lost(),
                kind == ErrorKind::ConnectionLost,
                "{e:?}"
            );
        }
    }
}
