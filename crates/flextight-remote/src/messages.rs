//! The messages of a scanner session: the [`Command`]s a program sends and the [`Event`]s it
//! gets back, the same for a scanner on this machine and one on a scanner host. Flexdrum's
//! session worker (GPL) runs them against a local scanner; [`crate::client`] carries them over
//! the network.

use fff_format::image::Image;
use flextight::calib_cache::CalPolicy;
use flextight::discovery::Candidate;
use flextight::frames::Frame;
use flextight::holders::Detection;
use flextight::scanner::{ScanInfo, ScanRequest};
use flextight::usage::Usage;
use serde::{Deserialize, Serialize};

use crate::RemoteHost;

#[derive(Clone, Debug)]
pub enum Source {
    Simulator,
    Device(Candidate),
    /// A scanner on another machine, served by a scanner host (see [`crate::client`]).
    Remote(RemoteHost),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ScanJob {
    pub id: u64,
    pub name: String,
    pub request: ScanRequest,
    /// Code of the holder the job's frame was queued for. Checked before the job starts; `None`
    /// (holder detection was not used) expects the holder that was in when the batch began.
    pub holder: Option<u16>,
    /// Read the holder before this job (a Settings choice; off by default, as FlexColor does
    /// not re-identify the holder between batch items).
    pub check_holder: bool,
}

pub enum Command {
    Connect(Source),
    /// Connects again to the scanner whose connection was lost (found again by its device id,
    /// or by name when it is the only one), now, instead of waiting for it to come back.
    Reconnect,
    Disconnect,
    /// Preview a frame. With `detect`, read the holder code first and preview the holder it
    /// names instead; `detect` lists the custom holders' codes and frames.
    Preview {
        frame: Frame,
        detect: Option<Vec<(u16, Frame)>>,
    },
    Scan(Vec<ScanJob>),
    /// How the scanner reuses its dark and white calibration; kept across connections.
    SetCalPolicy(CalPolicy),
    /// Read the scanner's usage log and service record (read-only). Also done on connecting.
    ReadUsage,
}

/// What a band of live rows belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LiveTarget {
    Preview,
    Job(u64),
}

/// Rows of a running scan, sent while it runs so the window can show it filling in.
#[derive(Clone, Debug)]
pub struct RowBand {
    pub target: LiveTarget,
    /// Pixels per row and rows in the whole scan.
    pub width: u32,
    pub total: u32,
    /// Index of the first row in `data`.
    pub first: u32,
    /// Interleaved 14-bit linear RGB, whole rows.
    pub data: Vec<u16>,
}

impl RowBand {
    pub fn rows(&self) -> u32 {
        (self.data.len() / (self.width as usize * 3).max(1)) as u32
    }
}

pub enum Event {
    Connected {
        name: String,
        serial: String,
        /// Firmware revision from the inquiry, e.g. "R185".
        firmware: String,
        /// The simulator, not a real scanner.
        simulated: bool,
        /// A connection lost earlier came back (by itself or with [`Command::Reconnect`]).
        reconnected: bool,
    },
    Rows(RowBand),
    /// The connection ended: asked for (`reason` None), or lost because the scanner went away
    /// or stopped responding, with what happened. In a batch it comes after the running job's
    /// failure and before the queued jobs fail with [`NOT_SCANNED`], so a batch still counts
    /// those as unfinished.
    ///
    /// `watching`: the session waits for the scanner to come back (it went away, or it needs a
    /// power cycle and is still there) and connects again by itself. A scanner that stopped
    /// responding is not probed again until [`Command::Reconnect`]: on Windows a command it
    /// never answers cannot be canceled, so polling it could wedge the driver again.
    Disconnected {
        reason: Option<String>,
        watching: bool,
    },
    Progress {
        fraction: f32,
        message: String,
    },
    /// The holder in the scanner is not the one the next job was queued for, so the batch
    /// stopped before scanning it. `message` says what was expected and found. It comes before
    /// the jobs fail with [`HOLDER_CHANGED`] (the unscanned jobs are retryable).
    HolderChanged {
        message: String,
        /// Jobs not scanned because of it, the one that was next included.
        left: usize,
    },
    /// Result of reading the holder code; `frame` is the holder that will be previewed.
    HolderDetected {
        detection: Detection,
        frame: Option<Frame>,
    },
    Preview {
        image: Image,
        info: ScanInfo,
    },
    /// A batch job is starting on the scanner.
    JobStarted {
        job: u64,
    },
    Scanned {
        job: u64,
        name: String,
        image: Image,
        info: ScanInfo,
    },
    JobFailed {
        job: u64,
        error: String,
    },
    /// The rows job `job` read before the connection was lost (`rows` of `info.plan.lines`),
    /// for the user to save or not. It comes just before the job's [`Event::JobFailed`].
    Partial {
        job: u64,
        name: String,
        image: Image,
        info: ScanInfo,
        rows: u32,
    },
    /// The scanner's own usage counters and service record, or why they could not be read.
    Usage(Result<Usage, String>),
    Idle,
    Error(String),
}

/// Why queued jobs fail when the connection is lost before they start.
pub const NOT_SCANNED: &str = "not scanned: the connection to the scanner was lost";

/// Why queued jobs fail when the holder was changed before they started.
pub const HOLDER_CHANGED: &str = "not scanned: the holder changed";
