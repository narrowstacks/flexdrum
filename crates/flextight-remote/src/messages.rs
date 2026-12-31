//! The messages of a scanner session: the [`Command`]s a program sends and the [`Event`]s it
//! gets back, the same for a scanner on this machine and one on a scanner host. Flexdrum's
//! session worker (GPL) runs them against a local scanner; [`crate::client`] carries them over
//! the network.

use fff_format::image::Image;
use flextight::calib_cache::CalPolicy;
use flextight::discovery::Candidate;
use flextight::firmware::Kit;
use flextight::firmware::import::Manifest;
use flextight::focus::Sweep;
use flextight::frames::Frame;
use flextight::holders::Detection;
use flextight::model::Model;
use flextight::scanner::{ScanInfo, ScanRequest};
use flextight::usage::Usage;
use serde::{Deserialize, Serialize};

use crate::RemoteHost;

#[derive(Clone, Debug)]
pub enum Source {
    /// The simulator of a model.
    Simulator(Model),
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
    /// Calibrate and sweep the focus for a scan of `request` without scanning it (the app's
    /// Check focus). Answered by [`Event::FocusChecked`] or a [`Step::CheckFocus`] error, then
    /// [`Event::Idle`].
    CheckFocus(ScanRequest),
    /// Scan a small area for the app's Detail view: an ordinary scan of `request` (its crop the
    /// area, at the final dpi) that goes back to the app instead of into a document. Answered
    /// by [`Event::Detail`] or a [`Step::Detail`] error, then [`Event::Idle`].
    Detail(ScanRequest),
    /// Where to keep a backup of each scanner's state (its mode pages, read-only) on connecting:
    /// the config folder's `Scanners`. None (the default) keeps none. Applies to this
    /// machine's own scanner only: never sent to a scanner host.
    SetStateBackups(Option<std::path::PathBuf>),
    /// The folder with the imported scanner firmware, for the older scanners that take it at each
    /// power-on. None (the default) has none. Applies to this machine's own scanner only: never
    /// sent to a scanner host, which has its own.
    SetFirmwareRoot(Option<std::path::PathBuf>),
    /// Records every command sent to the scanner, from the next connection on: each connection
    /// into its own folder in this one (`trace.jsonl` and `trace.bin`, with the serial number).
    /// None (the default) stops at the next connection. Applies to this machine's own scanner
    /// only: never sent to a scanner host.
    SetRecordings(Option<std::path::PathBuf>),
}

/// What a band of live rows belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LiveTarget {
    Preview,
    Job(u64),
    /// The scan of [`Command::Detail`].
    Detail,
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
        /// The model as the driver knows it, from the whole inquiry. The name alone can stand for
        /// another one ([`Model::from_name`]). None from an older host.
        model: Option<Model>,
    },
    Rows(RowBand),
    /// The connection ended: asked for (`reason` None), or lost because the scanner went away
    /// or stopped responding, with what happened. In a batch it comes after the running job's
    /// failure and before the queued jobs fail with [`JobFailure::NotScanned`], so a batch
    /// still counts those as unfinished.
    ///
    /// `watching`: the session waits for the scanner to come back (it went away, or it needs a
    /// power cycle and is still there) and connects again by itself. A scanner that stopped
    /// responding is not probed again until [`Command::Reconnect`]: on Windows a command it
    /// never answers cannot be canceled, so polling it could wedge the driver again.
    Disconnected {
        reason: Option<String>,
        watching: bool,
        /// `reason` as values, for the app to word (None from an older host).
        lost: Option<Lost>,
    },
    Progress {
        fraction: f32,
        message: String,
    },
    /// The holder in the scanner is not the one the next job was queued for, so the batch
    /// stopped before scanning it. `message` says what was expected and found. It comes before
    /// the jobs fail with [`JobFailure::HolderChanged`] (the unscanned jobs are retryable).
    HolderChanged {
        message: String,
        /// Jobs not scanned because of it, the one that was next included.
        left: usize,
        /// What was expected and found, as values (None from an older host).
        mismatch: Option<HolderMismatch>,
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
    /// Batch job `job` starts to read its image: `info` is what its [`Event::Scanned`] will
    /// carry. Over the network the app keeps it, so the rows that arrived can become a partial
    /// scan if the host is gone for good.
    JobScanning {
        job: u64,
        name: String,
        info: ScanInfo,
    },
    Scanned {
        job: u64,
        name: String,
        image: Image,
        info: ScanInfo,
    },
    JobFailed {
        job: u64,
        error: JobFailure,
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
    /// The focus sweep of [`Command::CheckFocus`].
    FocusChecked(Sweep),
    /// The scan of [`Command::Detail`].
    Detail {
        image: Image,
        info: ScanInfo,
    },
    Idle,
    /// What the scanner host says about its scanner firmware: when the connection is made, and
    /// after [`crate::client::Link::send_firmware`]. Only from a host with the
    /// [`crate::compat::FIRMWARE`] feature; never from a scanner on this machine.
    HostFirmware(HostFirmware),
    /// A step that is not a batch job failed: what the session was doing, and why.
    /// [`StepError::describe`] is the text the user reads.
    Error {
        during: Step,
        error: StepError,
    },
}

/// A scanner host's scanner firmware, as it reports it ([`Event::HostFirmware`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HostFirmware {
    /// The 848's set ([`Kit::P3`]); None when the host has none (or it is damaged: see
    /// `error`).
    pub installed: Option<Manifest>,
    /// The sets of the other kits the host keeps ([`crate::compat::FIRMWARE_KITS`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kits: Vec<Manifest>,
    /// Why the stored set cannot be used, or why the firmware sent last was refused.
    pub error: Option<String>,
    /// The host takes firmware from its clients (`flexctl serve` without
    /// `--no-remote-firmware`).
    pub accepts: bool,
    /// The model ([`Model::key`]) of the real scanner the host found when a client last connected.
    /// An older scanner that was just turned on needs its firmware before it can connect, so
    /// this is all a client learns about it. None before that, and from an older host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scanner: Option<String>,
}

impl HostFirmware {
    /// The set of `kit` the host keeps.
    pub fn set(&self, kit: Kit) -> Option<&Manifest> {
        match kit {
            Kit::P3 => self.installed.as_ref(),
            kit => self.kits.iter().find(|m| m.kit() == Some(kit)),
        }
    }

    /// The host has a checked set of `kit`, so a real scanner there that uses it may be used.
    pub fn ready(&self, kit: Kit) -> bool {
        self.set(kit).is_some()
    }
}

/// What [`JobFailure::NotScanned`] says: why queued jobs fail when the connection is lost
/// before they start.
const NOT_SCANNED: &str = "not scanned: the connection to the scanner was lost";

/// What [`JobFailure::HolderChanged`] starts with: why queued jobs fail when the holder was
/// changed before they started.
const HOLDER_CHANGED: &str = "not scanned: the holder changed";

/// What a holder check before a batch job found: the holder the job expects and the one in the
/// scanner, as values the app words itself (#514). `frame` is the frame the job was queued for,
/// when the job named its holder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HolderMismatch {
    pub expected: Detection,
    pub found: Detection,
    #[serde(default)]
    pub frame: Option<String>,
}

impl HolderMismatch {
    /// What it says in English (`flexctl`, the logs, and older apps): "expected the 60x60
    /// holder, found no holder. Put the correct holder back, then retry the failed jobs".
    pub fn english(&self) -> String {
        let want = match &self.frame {
            Some(name) => format!("the {name} holder"),
            None => describe_holder(self.expected),
        };
        format!(
            "expected {want}, found {}. Put the correct holder back, then retry the failed jobs",
            describe_holder(self.found)
        )
    }
}

/// "no holder", "the 60x60 holder" or "an unknown holder (7707)".
pub fn describe_holder(d: Detection) -> String {
    match d {
        Detection::Empty => "no holder".into(),
        Detection::Unreadable => "a holder that could not be read".into(),
        Detection::Code(c) => match holder_frame_name(c) {
            Some(name) => format!("the {name} holder"),
            None => format!("an unknown holder ({c:04X})"),
        },
    }
}

/// The name of the 848 frame a holder code means, if it is a known holder.
pub fn holder_frame_name(code: u16) -> Option<&'static str> {
    flextight::holders::holder_frame(code)
        .and_then(flextight::frames::by_id)
        .map(|f| f.name)
}

/// Why the connection to the scanner was lost, as values the app words itself (#514). The
/// driver's and the network's own error text stays English: it is a technical detail. Its
/// `Display` is the English that `flexctl` and the logs print.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Lost {
    /// Step `during` lost the scanner (reading the holder, the usage log, connecting).
    Step { during: Step, error: String },
    /// Batch job `job`'s scan lost the scanner.
    Scan { job: u64, error: String },
    /// The connection to the scanner host at `address` broke.
    HostLink { address: String, error: String },
}

impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Lost::Step { during, error } => write!(f, "{}: {error}", during.failed()),
            Lost::Scan { job, error } => write!(f, "Scan {job} failed: {error}"),
            Lost::HostLink { address, error } => {
                write!(
                    f,
                    "Lost the connection to the scanner host {address}: {error}"
                )
            }
        }
    }
}

/// What [`JobFailure::HostLost`] starts with.
const HOST_LOST: &str = "the connection to the scanner host was lost";

/// Why a scan or preview fails on the client when its rows did not all arrive.
const INCOMPLETE: &str = "the image from the scanner host is not complete";

/// Why a batch job was not scanned, as [`Event::JobFailed`] carries it. Code matches the
/// variant; `Display` is the text the user reads (the status line, the batch log). `E` is the
/// scanner's error: [`flextight::Error`], or its wire copy on the network.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum JobFailure<E = flextight::Error> {
    /// Stopped by a cancel before or during its scan.
    Canceled,
    /// The user removed it from the queue before it started.
    Removed,
    /// The holder in the scanner is not the one the job was queued for; `message` says what
    /// was expected and found, and `mismatch` the same as values (None from an older host).
    /// The batch stops; the job can be retried.
    HolderChanged {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mismatch: Option<HolderMismatch>,
    },
    /// Still queued when the connection to the scanner was lost: never tried, retryable.
    NotScanned,
    /// The network to the scanner host dropped while the job ran (`why`). The host finishes
    /// it and hands it over when the client connects again.
    HostLost { why: String },
    /// The scanner host's image did not arrive whole.
    Incomplete,
    /// What the scanner (or the driver next to it) reported.
    Scanner(E),
}

impl<E> JobFailure<E> {
    /// The same failure with its scanner error converted by `f`.
    pub fn map<F>(self, f: impl FnOnce(E) -> F) -> JobFailure<F> {
        match self {
            JobFailure::Canceled => JobFailure::Canceled,
            JobFailure::Removed => JobFailure::Removed,
            JobFailure::HolderChanged { message, mismatch } => {
                JobFailure::HolderChanged { message, mismatch }
            }
            JobFailure::NotScanned => JobFailure::NotScanned,
            JobFailure::HostLost { why } => JobFailure::HostLost { why },
            JobFailure::Incomplete => JobFailure::Incomplete,
            JobFailure::Scanner(e) => JobFailure::Scanner(f(e)),
        }
    }
}

impl From<flextight::Error> for JobFailure {
    /// A driver error as the job's failure; a cancel is [`JobFailure::Canceled`].
    fn from(e: flextight::Error) -> JobFailure {
        match e {
            flextight::Error::Canceled => JobFailure::Canceled,
            e => JobFailure::Scanner(e),
        }
    }
}

impl<E: std::fmt::Display> std::fmt::Display for JobFailure<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JobFailure::Canceled => f.write_str("canceled"),
            JobFailure::Removed => f.write_str("removed"),
            JobFailure::HolderChanged { message, .. } => write!(f, "{HOLDER_CHANGED}: {message}"),
            JobFailure::NotScanned => f.write_str(NOT_SCANNED),
            JobFailure::HostLost { why } => write!(f, "{HOST_LOST}: {why}"),
            JobFailure::Incomplete => f.write_str(INCOMPLETE),
            JobFailure::Scanner(e) => e.fmt(f),
        }
    }
}

/// What the session was doing when it sent an [`Event::Error`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    Connect,
    Reconnect,
    /// Reading the holder's code strip before a preview.
    HolderRead,
    Preview,
    /// A batch asked for without a scanner.
    Scan,
    /// The usage log asked for without a scanner.
    ReadUsage,
    /// Checking the focus.
    CheckFocus,
    /// Scanning a detail.
    Detail,
    /// Sending the scanner firmware to the scanner host.
    SendFirmware,
}

impl Step {
    /// "Cannot connect", "Preview failed": what the text of a failure in this step starts with.
    fn failed(self) -> &'static str {
        match self {
            Step::Connect => "Cannot connect",
            Step::Reconnect => "Cannot reconnect",
            Step::HolderRead => "Cannot read the holder",
            Step::Preview => "Preview failed",
            Step::Scan => "Scan failed",
            Step::ReadUsage => "Cannot read the usage log",
            Step::CheckFocus => "Cannot check the focus",
            Step::Detail => "Cannot scan the detail",
            Step::SendFirmware => "Cannot send the firmware",
        }
    }
}

/// Why a step of [`Event::Error`] failed. `E` is the scanner's error, as for [`JobFailure`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StepError<E = flextight::Error> {
    /// What the scanner (or the driver next to it) reported.
    Scanner(E),
    /// No scanner is connected; `why` says why the last one went when that was not asked for,
    /// and `lost` the same as values (None from an older host).
    NoScanner {
        why: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lost: Option<Lost>,
    },
    /// Asked to reconnect before any scanner was connected.
    NothingToReconnect,
    /// The scanner host has no scanner to connect.
    NoScannerOnHost,
    /// The scanner host found no scanner, and its user may not search the SCSI bus for one that
    /// was turned on after the computer (Linux). Only to a client with
    /// [`crate::compat::HOST_ACCESS`], as the next one.
    HostMayNotSearch,
    /// The scanner host has a scanner that its user may not use (Linux).
    HostMayNotUse,
    /// The scanner host at `address` could not be reached: `why`.
    Unreachable { address: String, why: String },
    /// The scanner host's image did not arrive whole.
    Incomplete,
    /// The scanner host and this app cannot work together: one must be updated.
    Incompatible(crate::compat::Mismatch),
}

impl<E> StepError<E> {
    /// The same failure with its scanner error converted by `f`.
    pub fn map<F>(self, f: impl FnOnce(E) -> F) -> StepError<F> {
        match self {
            StepError::Scanner(e) => StepError::Scanner(f(e)),
            StepError::NoScanner { why, lost } => StepError::NoScanner { why, lost },
            StepError::NothingToReconnect => StepError::NothingToReconnect,
            StepError::NoScannerOnHost => StepError::NoScannerOnHost,
            StepError::HostMayNotSearch => StepError::HostMayNotSearch,
            StepError::HostMayNotUse => StepError::HostMayNotUse,
            StepError::Unreachable { address, why } => StepError::Unreachable { address, why },
            StepError::Incomplete => StepError::Incomplete,
            StepError::Incompatible(m) => StepError::Incompatible(m),
        }
    }
}

impl<E: std::fmt::Display> StepError<E> {
    /// The text the user reads for this failure during `step`.
    pub fn describe(&self, step: Step) -> String {
        let failed = step.failed();
        match self {
            StepError::Scanner(e) => format!("{failed}: {e}"),
            StepError::NoScanner { why: None, .. } => "No scanner connected".into(),
            StepError::NoScanner { why: Some(w), .. } => format!("No scanner connected. {w}"),
            StepError::NothingToReconnect => "No scanner to reconnect to".into(),
            StepError::NoScannerOnHost => format!("{failed}: the host has no scanner"),
            StepError::HostMayNotSearch => format!(
                "{failed}: the host found no scanner, and Linux does not let it search for one that \
                 was turned on after the computer"
            ),
            StepError::HostMayNotUse => {
                format!("{failed}: Linux does not let the host use its scanner")
            }
            StepError::Unreachable { address, why } => format!("{failed} to {address}: {why}"),
            StepError::Incomplete => format!("{failed}: {INCOMPLETE}"),
            StepError::Incompatible(m) => format!("{failed}: {m}"),
        }
    }
}
