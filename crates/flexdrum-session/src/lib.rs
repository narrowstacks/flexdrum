//! The scanner session: a worker thread that owns the scanner, driven by [`Command`]s and
//! reporting [`Event`]s, and [`remote`], which runs the same session on another machine. The
//! messages themselves are [`flextight_remote`]'s, re-exported here. [`spill`] holds scans for
//! later, past a memory bound in files, for the host and the app.

mod session;

pub mod remote;
pub mod spill;

pub use flextight_remote::{
    Command, Event, HolderMismatch, HostFirmware, JobFailure, LiveTarget, Lost, RowBand, ScanJob,
    Source, Step, StepError, describe_holder, holder_frame_name,
};
pub use session::*;
