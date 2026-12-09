//! The scanner session: a worker thread that owns the scanner, driven by [`Command`]s and
//! reporting [`Event`]s, and [`remote`], which runs the same session on another machine. The
//! messages themselves are [`flextight_remote`]'s, re-exported here.

mod session;

pub mod remote;

pub use flextight_remote::{
    Command, Event, JobFailure, LiveTarget, RowBand, ScanJob, Source, Step, StepError,
};
pub use session::*;
