//! The hardware bring-up kit behind `flexctl bringup` (docs/hardware/bringup-session.md): one
//! guided session that records everything a first connection can tell us into a bundle folder.
//!
//! Every command goes through a read-only [`Recorder`], which refuses flash, NVRAM, mode page and
//! firmware writes outright. Apart from the reads, the session only sends what FlexColor sends
//! when it connects, reads a holder's code strip and previews. Each step's files and the trace
//! are written as the step finishes, so a scanner that stops answering (on Windows scsiscan
//! cannot cancel a command; the scanner then needs a power cycle) leaves everything before it.
//!
//! A bundle replays: [`replay`] runs the same session against the recording ([`Replay`]) with the
//! operator's recorded answers and reports the first command where the driver now differs.
//! [`redact`] replaces the serial number and board ids so a bundle can become a test fixture.
//!
//! Bundle layout:
//! - `manifest.json`: tool, OS, scanner, steps (time, result, files) and the operator's answers.
//! - `trace.jsonl`, `trace.bin`: every command and reply ([`crate::trace`]).
//! - `inquiry.json`, `state.json` (the scanner-state backup, [`crate::state`]).
//! - `usage.jsonl`: LOG SENSE 0x30 and service record samples, with times, appended to by
//!   `flexctl bringup usage` later in the day to work out the unit of the time counters.
//! - `holders/NN-label.json` and `holders/NN-label-readK.csv`: each holder read and its lines.
//! - `previews/`: a preview per holder when asked for.
//! - `extra.json`: the optional probes (other mode pages, INQUIRY VPD, supported log pages).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use flextight_transport::{DataPhase, ScsiDevice, TransportError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::calib_cache::Clock;
use crate::cdb;
use crate::holders::{self, Detection};
use crate::model::Model;
use crate::scanner::{Acquired, ScanRequest, Scanner, TIMEOUT};
use crate::state;
use crate::trace::{Recorder, Replay, hex, unhex};
use crate::usage::{self, ServiceRecord, UsageLog};
use crate::{Error, Result};

pub const MANIFEST: &str = "manifest.json";
pub const USAGE: &str = "usage.jsonl";

/// Names of the usage log counters, in [`UsageLog`]'s field order.
pub const USAGE_COUNTERS: [&str; 12] = [
    "transmission_time",
    "reflective_time",
    "transmission_scans",
    "reflective_scans",
    "power_ups",
    "power_on_time",
    "flatbed_transmission_time",
    "flatbed_reflective_time",
    "flatbed_transmission_scans",
    "flatbed_reflective_scans",
    "frame_feeder_scans",
    "slide_feeder_scans",
];

fn counters(u: &UsageLog) -> Vec<(String, u32)> {
    let v = [
        u.transmission_time,
        u.reflective_time,
        u.transmission_scans,
        u.reflective_scans,
        u.power_ups,
        u.power_on_time,
        u.flatbed_transmission_time,
        u.flatbed_reflective_time,
        u.flatbed_transmission_scans,
        u.flatbed_reflective_scans,
        u.frame_feeder_scans,
        u.slide_feeder_scans,
    ];
    USAGE_COUNTERS
        .iter()
        .zip(v)
        .map(|(n, v)| (n.to_string(), v))
        .collect()
}

/// The optional probes: INQUIRY VPD pages 0x00 and 0x80, and LOG SENSE of the supported log
/// pages. Standard reads, but FlexColor never sends them.
pub const PROBES: [(&str, [u8; 10], usize); 3] = [
    (
        "inquiry vpd 0x00",
        [0x12, 1, 0, 0, 0xFF, 0, 0, 0, 0, 0],
        0xFF,
    ),
    (
        "inquiry vpd 0x80",
        [0x12, 1, 0x80, 0, 0xFF, 0, 0, 0, 0, 0],
        0xFF,
    ),
    (
        "log sense page 0x00",
        [0x4D, 0, 0, 0, 0, 0, 0, 0, 0x40, 0],
        0x40,
    ),
];

/// Asks the person at the scanner. Answers are recorded so a replay can give them again.
pub trait Operator {
    fn say(&mut self, text: &str);
    /// One line of input, trimmed.
    fn ask(&mut self, question: &str) -> String;
}

/// Answers from a list, then empty strings.
pub struct Scripted {
    answers: std::collections::VecDeque<String>,
    pub said: Vec<String>,
}

impl Scripted {
    pub fn new<S: Into<String>>(answers: impl IntoIterator<Item = S>) -> Scripted {
        Scripted {
            answers: answers.into_iter().map(Into::into).collect(),
            said: Vec::new(),
        }
    }
}

impl Operator for Scripted {
    fn say(&mut self, text: &str) {
        self.said.push(text.into());
    }
    fn ask(&mut self, _question: &str) -> String {
        self.answers.pop_front().unwrap_or_default()
    }
}

/// Writes a preview as files (flexctl writes a 3F); returns their names inside `dir`.
pub trait PreviewSink {
    fn save(
        &mut self,
        dir: &Path,
        stem: &str,
        acquired: &Acquired,
    ) -> std::result::Result<Vec<String>, String>;
}

/// Keeps only the preview's JSON description.
pub struct NoPreviewFiles;

impl PreviewSink for NoPreviewFiles {
    fn save(
        &mut self,
        _: &Path,
        _: &str,
        _: &Acquired,
    ) -> std::result::Result<Vec<String>, String> {
        Ok(Vec::new())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Options {
    /// Offer a preview after each holder read.
    pub previews: bool,
    /// Also read the mode pages FlexColor does not, INQUIRY VPD and the supported log pages.
    pub extra_probes: bool,
    /// Versions of the firmware files FlexColor would load, to compare with the scanner's.
    #[serde(default)]
    pub firmware_files: Option<FirmwareFiles>,
    /// Read holders and preview even when the scanner runs older firmware than the files.
    #[serde(default)]
    pub ignore_firmware: bool,
}

/// The versions in a firmware set (`OSCode.BIN`, `P3Main.bit`, `P3CCD.bit`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FirmwareFiles {
    pub os: Option<u16>,
    pub main_fpga: u8,
    pub ccd_fpga: u8,
}

impl FirmwareFiles {
    pub fn of(set: &crate::firmware::FirmwareSet) -> FirmwareFiles {
        FirmwareFiles {
            os: set.os_version(),
            main_fpga: set.main_fpga_version(),
            ccd_fpga: set.ccd_fpga_version(),
        }
    }

    /// What FlexColor would load (`CheckFPGA`, `CheckFirmware`), judged from the ExtConf page
    /// of a snapshot and the INQUIRY version, without sending anything. None when up to date or
    /// unknown.
    pub fn behind(&self, snap: &state::Snapshot, scanner_os: Option<u16>) -> Option<String> {
        let ext = snap
            .pages
            .iter()
            .find(|p| p.page == crate::pages::EXT_CONF)?
            .parsed
            .as_ref()?;
        let (main, ccd) = (ext["main_fpga_id"].as_u64()?, ext["ccd_fpga_id"].as_u64()?);
        let mut out = Vec::new();
        if main < u64::from(self.main_fpga) {
            out.push(format!("main FPGA {main} < {}", self.main_fpga));
        }
        if ccd < u64::from(self.ccd_fpga) {
            out.push(format!("CCD FPGA {ccd} < {}", self.ccd_fpga));
        }
        if let (Some(s), Some(f)) = (scanner_os, self.os)
            && f > 129
            && s != f
        {
            out.push(format!("OS R{s} != R{f}"));
        }
        (!out.is_empty()).then(|| out.join(", "))
    }
}

/// One step of the session.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Step {
    pub name: String,
    /// Seconds since the session started.
    pub at: f64,
    pub seconds: f64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What the step found, in one line (compared by [`replay`]).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Answer {
    pub question: String,
    pub answer: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    pub format: u32,
    pub tool: String,
    pub os: String,
    pub arch: String,
    /// Seconds since the Unix epoch.
    pub started: f64,
    #[serde(default)]
    pub finished: Option<f64>,
    pub device: String,
    pub simulated: bool,
    #[serde(default)]
    pub scanner: Option<String>,
    #[serde(default)]
    pub firmware: Option<String>,
    #[serde(default)]
    pub serial: Option<String>,
    pub options: Options,
    pub steps: Vec<Step>,
    pub answers: Vec<Answer>,
    /// Trace lines written (commands and step notes).
    #[serde(default)]
    pub trace_lines: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_error: Option<String>,
}

impl Manifest {
    pub fn load(bundle: &Path) -> Result<Manifest> {
        let b = std::fs::read(bundle.join(MANIFEST))?;
        serde_json::from_slice(&b).map_err(|e| Error::Protocol(format!("{MANIFEST}: {e}")))
    }
}

/// Where and how to run a session.
pub struct Setup {
    /// The bundle folder; created if missing.
    pub dir: PathBuf,
    /// The transport's device id, or "sim".
    pub device: String,
    pub simulated: bool,
    /// e.g. "flexctl 0.1.0".
    pub tool: String,
    pub options: Options,
    /// The scanner's clock (a replay passes the recording's).
    pub clock: Option<Box<dyn Clock>>,
}

pub fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn io(e: impl std::fmt::Display) -> Error {
    Error::Protocol(e.to_string())
}

fn write_json(path: &Path, v: &impl Serialize) -> Result<()> {
    let b = serde_json::to_vec_pretty(v).map_err(io)?;
    std::fs::write(path, b)?;
    Ok(())
}

/// A label as a file name part: letters, digits, `-` and `_`.
pub fn file_label(label: &str) -> String {
    let s: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "holder".into() } else { s }
}

/// Whether the connection is gone or wedged: the session cannot go on.
fn fatal(e: &Error) -> bool {
    matches!(e, Error::Disconnected(_) | Error::NotResponding(_))
}

struct Session<'a> {
    dir: PathBuf,
    rec: Recorder,
    raw: Box<dyn ScsiDevice>,
    manifest: Manifest,
    op: &'a mut dyn Operator,
    sink: &'a mut dyn PreviewSink,
    start: Instant,
}

impl Session<'_> {
    fn ask(&mut self, question: &str) -> String {
        let answer = self.op.ask(question).trim().to_string();
        self.manifest.answers.push(Answer {
            question: question.into(),
            answer: answer.clone(),
        });
        answer
    }

    fn save(&mut self) {
        self.manifest.trace_lines = self.rec.len();
        self.manifest.trace_error = self.rec.write_error();
        if let Err(e) = write_json(&self.dir.join(MANIFEST), &self.manifest) {
            self.op
                .say(&format!("warning: could not write {MANIFEST}: {e}"));
        }
    }

    /// Runs one step: a trace note, the timing, the result in the manifest (saved at once).
    fn step<T>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut Self) -> Result<(T, String, Vec<String>)>,
    ) -> Result<T> {
        self.rec.note(&format!("step {name}"));
        let at = self.start.elapsed().as_secs_f64();
        let r = f(self);
        let seconds = self.start.elapsed().as_secs_f64() - at;
        let (out, step) = match r {
            Ok((v, summary, files)) => (
                Ok(v),
                Step {
                    name: name.into(),
                    at,
                    seconds,
                    ok: true,
                    error: None,
                    summary,
                    files,
                },
            ),
            Err(e) => {
                let step = Step {
                    name: name.into(),
                    at,
                    seconds,
                    ok: false,
                    error: Some(e.to_string()),
                    summary: String::new(),
                    files: Vec::new(),
                };
                (Err(e), step)
            }
        };
        self.op.say(&match &step.error {
            None => format!("[ok] {name}: {}", step.summary),
            Some(e) => format!("[failed] {name}: {e}"),
        });
        self.manifest.steps.push(step);
        self.save();
        out
    }

    /// Sends a raw read-only command and returns the reply.
    fn send(&mut self, cdb: &[u8], len: usize) -> std::result::Result<Vec<u8>, TransportError> {
        let mut buf = vec![0u8; len];
        let n = self.raw.execute(cdb, DataPhase::In(&mut buf), TIMEOUT)?;
        buf.truncate(n.min(len));
        Ok(buf)
    }
}

/// One reading of the usage log and the service record.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UsageSample {
    /// What the sample is for, e.g. "session start".
    pub label: String,
    /// Seconds since the Unix epoch.
    pub taken: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_error: Option<String>,
    /// The counters by name, when the log was read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub counters: Vec<(String, u32)>,
    /// Three reads of the 22-byte service record (FlexColor trusts it when all three agree).
    pub service: Vec<ServiceRead>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ServiceRead {
    /// Bytes read, hex, up to the first failure.
    pub raw: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The record as Flexdrum parses it, when all 22 bytes were read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<String>,
}

impl UsageSample {
    pub fn counter(&self, name: &str) -> Option<u32> {
        self.counters.iter().find(|(n, _)| n == name).map(|c| c.1)
    }

    fn summary(&self) -> String {
        match (&self.log_error, self.counter("power_on_time")) {
            (Some(e), _) => format!("usage log unreadable ({e})"),
            (None, Some(t)) => format!(
                "power-on time {t}, power-ups {}, film scans {}",
                self.counter("power_ups").unwrap_or(0),
                self.counter("transmission_scans").unwrap_or(0)
            ),
            _ => "usage log short".into(),
        }
    }
}

/// Reads the usage log and the service record through `dev` (read-only commands only).
pub fn usage_sample(dev: &mut dyn ScsiDevice, label: &str) -> UsageSample {
    let mut send = |cdb: &[u8], len: usize| {
        let mut buf = vec![0u8; len];
        dev.execute(cdb, DataPhase::In(&mut buf), TIMEOUT).map(|n| {
            buf.truncate(n.min(len));
            buf
        })
    };
    let taken = unix_now();
    let log_cdb = cdb::log_sense(usage::LOG_PAGE, usage::LOG_LEN);
    let (log, log_error) = match send(&log_cdb.bytes, usize::from(usage::LOG_LEN)) {
        Ok(b) => (Some(b), None),
        Err(e) => (None, Some(e.to_string())),
    };
    let counters = log
        .as_deref()
        .and_then(|b| UsageLog::parse(b).ok())
        .map(|u| counters(&u))
        .unwrap_or_default();
    let service = (0..3)
        .map(|_| {
            let mut raw = Vec::new();
            let mut error = None;
            for i in 0..usage::SERVICE_LEN as u8 {
                let addr = usage::SERVICE_ADDR + i;
                match send(&cdb::nvram_read(addr).bytes, 1) {
                    Ok(b) => raw.push(b.first().copied().unwrap_or(0)),
                    Err(e) => {
                        error = Some(format!("address {addr}: {e}"));
                        break;
                    }
                }
            }
            let record = ServiceRecord::parse(&raw).ok().map(|r| format!("{r:?}"));
            ServiceRead {
                raw: hex(&raw),
                error,
                record,
            }
        })
        .collect();
    UsageSample {
        label: label.into(),
        taken,
        log: log.as_deref().map(hex),
        log_error,
        counters,
        service,
    }
}

/// Appends a sample to `usage.jsonl`.
pub fn append_usage(bundle: &Path, s: &UsageSample) -> Result<()> {
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(bundle.join(USAGE))?;
    writeln!(f, "{}", serde_json::to_string(s).map_err(io)?)?;
    Ok(())
}

pub fn load_usage(bundle: &Path) -> Result<Vec<UsageSample>> {
    let text = match std::fs::read_to_string(bundle.join(USAGE)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    Ok(text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect())
}

/// How each time counter moved between the first and last readable samples, per hour of wall
/// time. With the scanner left on, a counter in seconds grows by about 3600 an hour, in minutes
/// by 60.
pub fn usage_rates(samples: &[UsageSample]) -> Vec<String> {
    let readable: Vec<_> = samples.iter().filter(|s| !s.counters.is_empty()).collect();
    let (Some(a), Some(b)) = (readable.first(), readable.last()) else {
        return Vec::new();
    };
    let hours = (b.taken - a.taken) / 3600.0;
    if hours <= 0.0 {
        return Vec::new();
    }
    let mut out = vec![format!(
        "{:.2} h between \"{}\" and \"{}\"",
        hours, a.label, b.label
    )];
    for (name, v) in &b.counters {
        let Some(old) = a.counter(name) else { continue };
        let d = i64::from(*v) - i64::from(old);
        if d != 0 || name.ends_with("_time") {
            out.push(format!(
                "{name}: {old} -> {v} ({d:+}, {:.1} per hour)",
                d as f64 / hours
            ));
        }
    }
    out
}

fn detection_json(model: Model, d: &Detection) -> Value {
    match d {
        Detection::Empty => json!({ "result": "empty" }),
        Detection::Unreadable => json!({ "result": "unreadable" }),
        Detection::Code(c) => {
            let frame = holders::resolve_for(model, d, &[]);
            json!({
                "result": "code",
                "code": format!("{c:04x}"),
                "frame": frame.map(|f| f.name),
                "frame_id": frame.map(|f| f.id),
            })
        }
    }
}

fn detection_text(model: Model, d: &Detection) -> String {
    match d {
        Detection::Empty => "no holder (empty drum)".into(),
        Detection::Unreadable => "holder not recognized (strip unreadable)".into(),
        Detection::Code(c) => match holders::resolve_for(model, d, &[]) {
            Some(f) => format!("code {c:04x}: {}", f.name),
            None => format!("code {c:04x}: not a standard {} holder", model.name()),
        },
    }
}

/// Runs a bring-up session on `dev`, writing the bundle into `setup.dir`.
pub fn run(
    dev: Box<dyn ScsiDevice>,
    setup: Setup,
    op: &mut dyn Operator,
    sink: &mut dyn PreviewSink,
) -> Result<Manifest> {
    let dir = setup.dir.clone();
    std::fs::create_dir_all(dir.join("holders"))?;
    let rec = Recorder::create(dev, &dir, true)?;
    let raw = rec.device();
    let manifest = Manifest {
        format: 1,
        tool: setup.tool.clone(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        started: unix_now(),
        finished: None,
        device: setup.device.clone(),
        simulated: setup.simulated,
        scanner: None,
        firmware: None,
        serial: None,
        options: setup.options.clone(),
        steps: Vec::new(),
        answers: Vec::new(),
        trace_lines: 0,
        trace_error: None,
    };
    let mut s = Session {
        dir: dir.clone(),
        rec: rec.clone(),
        raw,
        manifest,
        op,
        sink,
        start: Instant::now(),
    };
    s.save();
    let r = session(&mut s, setup);
    if let Err(e) = &r
        && fatal(e)
    {
        s.op.say(&format!(
            "The scanner stopped answering ({e}). Everything up to here is saved. Switch the \
             scanner off and on before the next run; on Windows the stuck command is only \
             released by the power cycle."
        ));
    }
    s.manifest.finished = Some(unix_now());
    s.save();
    let m = s.manifest.clone();
    r.map(|()| m)
}

fn session(s: &mut Session<'_>, setup: Setup) -> Result<()> {
    let mut scanner = s.step("connect", |s| {
        let mut sc = Scanner::open(s.rec.device())?;
        if sc.model.protocol() == crate::model::Protocol::One {
            return Err(Error::Unsupported(format!(
                "the bring-up kit does not know the {} yet; scan with --record instead",
                sc.model.name()
            )));
        }
        if let Some(c) = setup.clock {
            sc.set_clock(c);
        }
        let inq = sc.inquiry.clone();
        let (name, serial) = sc.identity();
        let (name, serial) = (name.to_string(), serial.to_string());
        let info = json!({
            "raw": hex(&inq.raw),
            "vendor": inq.vendor(),
            "product": inq.product(),
            "revision": inq.revision(),
            "firmware_version": inq.firmware_version(),
            "model": format!("{:?}", sc.model),
            "serial": serial,
        });
        write_json(&s.dir.join("inquiry.json"), &info)?;
        s.manifest.scanner = Some(name.clone());
        s.manifest.firmware = Some(inq.revision());
        s.manifest.serial = Some(serial);
        let status = sc
            .status()
            .map(|b| hex(&b))
            .unwrap_or_else(|e| e.to_string());
        let summary = format!("{name} firmware {} status {status}", inq.revision());
        Ok((sc, summary, vec!["inquiry.json".into()]))
    })?;

    s.step("usage-start", |s| {
        let u = usage_sample(s.raw.as_mut(), "session start");
        append_usage(&s.dir, &u)?;
        Ok(((), u.summary(), vec![USAGE.into()]))
    })?;

    let firmware_behind = s.step("state", |s| {
        let snap = state::capture(&mut scanner, state::CONNECT_READS, unix_now() as i64);
        write_json(&s.dir.join("state.json"), &snap)?;
        let behind = s
            .manifest
            .options
            .firmware_files
            .as_ref()
            .and_then(|f| f.behind(&snap, scanner.inquiry.firmware_version()));
        let failed = snap.pages.iter().filter(|p| p.error.is_some()).count();
        let factory = snap
            .calibration
            .as_ref()
            .and_then(|c| c["factory"].as_bool())
            .unwrap_or(false);
        let mut summary = format!(
            "{} pages read, {failed} failed, optics: {}",
            snap.pages.len(),
            if factory {
                "factory calibration"
            } else {
                "defaults"
            }
        );
        if let Some(b) = &behind {
            summary.push_str(&format!("; firmware files are newer: {b}"));
        }
        Ok((behind, summary, vec!["state.json".into()]))
    })?;

    match firmware_behind {
        Some(b) if !s.manifest.options.ignore_firmware => s.op.say(&format!(
            "Skipping holder reads and previews: the scanner runs older firmware than the \
             files ({b}), and FlexColor would load the files before scanning. Connect with \
             FlexColor once (it loads them; they are lost at power-off), quit it, and run the \
             kit again, or pass --ignore-firmware."
        )),
        _ => holder_loop(s, &mut scanner)?,
    }

    s.step("usage-end", |s| {
        let u = usage_sample(s.raw.as_mut(), "session end");
        append_usage(&s.dir, &u)?;
        Ok(((), u.summary(), vec![USAGE.into()]))
    })?;

    if s.manifest.options.extra_probes {
        s.step("extra-probes", |s| {
            let pages: Vec<_> = state::extra_reads()
                .into_iter()
                .map(|(p, sel)| state::read(&mut scanner, p, sel))
                .collect();
            let probes: Vec<Value> = PROBES
                .iter()
                .map(|(name, cdb, len)| {
                    let cdb = &cdb[..if cdb[0] == 0x12 { 6 } else { 10 }];
                    match s.send(cdb, *len) {
                        Ok(b) => json!({ "probe": name, "cdb": hex(cdb), "reply": hex(&b) }),
                        Err(e) => json!({ "probe": name, "cdb": hex(cdb), "error": e.to_string() }),
                    }
                })
                .collect();
            let ok = pages.iter().filter(|p| p.raw.is_some()).count();
            let answered = probes.iter().filter(|p| p.get("reply").is_some()).count();
            write_json(
                &s.dir.join("extra.json"),
                &json!({ "pages": pages, "probes": probes }),
            )?;
            let summary = format!(
                "{ok} of {} other pages read, {answered} of {} probes answered",
                pages.len(),
                probes.len()
            );
            Ok(((), summary, vec!["extra.json".into()]))
        })?;
    }
    s.op.say(&format!(
        "Done. Send the whole folder {} (zip it).",
        s.dir.display()
    ));
    Ok(())
}

fn holder_loop(s: &mut Session<'_>, scanner: &mut Scanner) -> Result<()> {
    s.op.say(
        "Holder checks: insert each holder you have, one at a time. To check how reliably a \
         holder reads, take it out and put it back several times under the same label. An empty \
         drum is a useful check too (label it \"empty\").",
    );
    let mut n = 0u32;
    loop {
        let label = s.ask("Insert a holder and type a label for it (Enter alone when done)");
        if label.is_empty() {
            return Ok(());
        }
        n += 1;
        let stem = format!("{n:02}-{}", file_label(&label));
        let detection = s.step(&format!("holder {stem}"), |s| {
            let (d, reads) = scanner.detect_holder_reads(&())?;
            let mut files = vec![format!("holders/{stem}.json")];
            let mut read_json = Vec::new();
            for (k, r) in reads.iter().enumerate() {
                let name = format!("holders/{stem}-read{}.csv", k + 1);
                let mut f = File::create(s.dir.join(&name))?;
                writeln!(f, "green")?;
                for v in &r.green {
                    writeln!(f, "{v}")?;
                }
                read_json.push(json!({
                    "file": name,
                    "white": r.white,
                    "detection": detection_json(scanner.model, &r.detection),
                }));
                files.push(name);
            }
            write_json(
                &s.dir.join(&files[0]),
                &json!({
                    "label": label,
                    "detection": detection_json(scanner.model, &d),
                    "attempts": reads.len(),
                    "reads": read_json,
                }),
            )?;
            let summary = format!(
                "{} after {} read(s)",
                detection_text(scanner.model, &d),
                reads.len()
            );
            Ok((d, summary, files))
        });
        let detection = match detection {
            Ok(d) => Some(d),
            Err(e) if fatal(&e) => return Err(e),
            Err(_) => None,
        };
        // Asked after every read, even a failed one, so scripted answers stay in step.
        if s.manifest.options.previews
            && s.ask("Preview this holder? [y/N]")
                .eq_ignore_ascii_case("y")
        {
            preview(s, scanner, detection.as_ref(), &stem)?;
        }
    }
}

fn preview(
    s: &mut Session<'_>,
    scanner: &mut Scanner,
    detection: Option<&Detection>,
    stem: &str,
) -> Result<()> {
    let frame = detection
        .and_then(|d| holders::resolve_for(scanner.model, d, &[]))
        .or_else(|| {
            crate::frames::FRAMES_848
                .iter()
                .find(|f| f.name == "60x60")
                .copied()
        })
        .expect("60x60 frame");
    let r = s.step(&format!("preview {stem}"), |s| {
        std::fs::create_dir_all(s.dir.join("previews"))?;
        let mut req = ScanRequest::whole_frame(frame);
        req.preview = true;
        let before = scanner.mainboard().ok();
        let started = Instant::now();
        let acq = scanner.acquire(&req, &mut ())?;
        let took = started.elapsed();
        let after = scanner.mainboard().ok();
        let info = &acq.info;
        let mut files = vec![format!("previews/{stem}.json")];
        let desc = json!({
            "frame": frame.name,
            "width": acq.width,
            "height": acq.height(),
            "seconds": took.as_secs_f64(),
            "dpi": info.plan.dpi,
            "take": info.plan.take,
            "integration_time": info.integration_time,
            "shutter": info.shutter,
            "calibration_reused": info.calibration.reused,
            "plan": format!("{:?}", info.plan),
            "mainboard_before": before.map(|m| format!("{m:?}")),
            "mainboard_after": after.map(|m| format!("{m:?}")),
        });
        write_json(&s.dir.join(&files[0]), &desc)?;
        match s.sink.save(&s.dir.join("previews"), stem, &acq) {
            Ok(names) => files.extend(names.into_iter().map(|n| format!("previews/{n}"))),
            Err(e) => {
                s.op.say(&format!("warning: could not save the preview: {e}"))
            }
        }
        let summary = format!(
            "{} x {} px at {:.0} dpi, integration {}",
            acq.width,
            acq.height(),
            info.plan.dpi,
            info.integration_time,
        );
        Ok(((), summary, files))
    });
    match r {
        Ok(_) => Ok(()),
        Err(e) if fatal(&e) => Err(e),
        Err(_) => Ok(()),
    }
}

/// What [`replay`] found.
#[derive(Debug)]
pub struct ReplayReport {
    /// Commands the replay served, and how many the recording has.
    pub served: usize,
    pub total: usize,
    /// The first command the driver sent that the recording does not have.
    pub mismatch: Option<String>,
    /// Steps whose outcome differs from the recording.
    pub differences: Vec<String>,
}

impl ReplayReport {
    pub fn ok(&self) -> bool {
        self.mismatch.is_none() && self.served == self.total && self.differences.is_empty()
    }
}

/// Runs the session again against the bundle's recording, with the recorded answers, writing
/// the new bundle to `out` (previews through `sink`, so a replay can rebuild them from the
/// recorded lines). The driver must send exactly the recorded commands.
pub fn replay(bundle: &Path, out: &Path, sink: &mut dyn PreviewSink) -> Result<ReplayReport> {
    let original = Manifest::load(bundle)?;
    let rp = Replay::open(bundle)?;
    let mut op = Scripted::new(original.answers.iter().map(|a| a.answer.clone()));
    let setup = Setup {
        dir: out.to_path_buf(),
        device: original.device.clone(),
        simulated: original.simulated,
        tool: original.tool.clone(),
        options: original.options.clone(),
        clock: Some(rp.clock()),
    };
    let r = run(rp.device(), setup, &mut op, sink);
    let again = match r {
        Ok(m) => m,
        Err(_) => Manifest::load(out)?,
    };
    let mut differences = Vec::new();
    for i in 0..original.steps.len().max(again.steps.len()) {
        match (original.steps.get(i), again.steps.get(i)) {
            (Some(a), Some(b)) if a.name == b.name && a.ok == b.ok && a.summary == b.summary => {}
            (Some(a), Some(b)) => differences.push(format!(
                "step {} \"{}\": recorded {} ({}), replayed {} ({})",
                i + 1,
                a.name,
                if a.ok { "ok" } else { "failed" },
                a.error.as_deref().unwrap_or(&a.summary),
                if b.ok { "ok" } else { "failed" },
                b.error.as_deref().unwrap_or(&b.summary),
            )),
            (Some(a), None) => differences.push(format!("step \"{}\" did not run", a.name)),
            (None, Some(b)) => differences.push(format!("extra step \"{}\"", b.name)),
            (None, None) => {}
        }
    }
    let (served, total) = rp.progress();
    Ok(ReplayReport {
        served,
        total,
        mismatch: rp.mismatch(),
        differences,
    })
}

/// The serial number and board ids a bundle holds, from its state backup.
fn secrets(bundle: &Path) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Ok(m) = Manifest::load(bundle)
        && let Some(s) = m.serial
    {
        out.push(("serial", s));
    }
    if let Ok(b) = std::fs::read(bundle.join("state.json"))
        && let Ok(snap) = serde_json::from_slice::<state::Snapshot>(&b)
    {
        out.push(("serial", snap.serial.clone()));
        for p in snap.pages.iter().filter(|p| p.page == crate::pages::CONF) {
            if let Some(c) = &p.parsed {
                for (kind, key) in [
                    ("serial", "scanner_id"),
                    ("board id", "mainboard_id"),
                    ("board id", "ccd_board_id"),
                ] {
                    if let Some(v) = c[key].as_str() {
                        out.push((kind, v.to_string()));
                    }
                }
            }
        }
    }
    out.extend(trace_secrets(bundle));
    out.retain(|(_, v)| v.trim().len() >= 3);
    out.sort();
    out.dedup();
    out
}

/// The serial number and board ids in the Conf page replies of a bundle's trace, so a trace
/// recorded without a state backup (`flexctl --record`) is redacted too.
fn trace_secrets(bundle: &Path) -> Vec<(&'static str, String)> {
    let Ok(entries) = crate::trace::load(bundle) else {
        return Vec::new();
    };
    let mut blob = std::fs::File::open(bundle.join(crate::trace::BLOB_FILE)).ok();
    let mut out = Vec::new();
    for e in entries.iter().filter(|e| {
        e.opcode() == Some(0x5A)
            && unhex(&e.cdb)
                .and_then(|c| c.get(2).copied())
                .map(|p| p & 0x3F)
                == Some(crate::pages::CONF)
    }) {
        let Ok(reply) = crate::trace::payload(e, &mut blob) else {
            continue;
        };
        if let Ok(c) = crate::pages::Conf::parse(&reply) {
            out.push(("serial", c.scanner_id));
            out.push(("board id", c.mainboard_id));
            out.push(("board id", c.ccd_board_id));
        }
    }
    out
}

fn replace_bytes(data: &mut [u8], from: &[u8], to: &[u8]) -> usize {
    debug_assert_eq!(from.len(), to.len());
    let mut n = 0;
    let mut i = 0;
    while i + from.len() <= data.len() {
        if &data[i..i + from.len()] == from {
            data[i..i + from.len()].copy_from_slice(to);
            n += 1;
            i += from.len();
        } else {
            i += 1;
        }
    }
    n
}

fn redact_value(v: &mut Value, pairs: &[(Vec<u8>, Vec<u8>)]) {
    match v {
        Value::String(s) => {
            for (from, to) in pairs {
                let (f, t) = (
                    String::from_utf8_lossy(from).into_owned(),
                    String::from_utf8_lossy(to).into_owned(),
                );
                if s.contains(&f) {
                    *s = s.replace(&f, &t);
                }
            }
            if s.len() >= 6
                && let Some(mut b) = unhex(s)
            {
                let n: usize = pairs.iter().map(|(f, t)| replace_bytes(&mut b, f, t)).sum();
                if n > 0 {
                    *s = hex(&b);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| redact_value(v, pairs)),
        Value::Object(o) => o.values_mut().for_each(|v| redact_value(v, pairs)),
        _ => {}
    }
}

/// Copies a bundle with the serial number and board ids replaced by same-length placeholders
/// everywhere (text, hex replies, the binary trace, previews), so it can be shared or committed
/// as a test fixture. Returns what was replaced, without the values.
pub fn redact(bundle: &Path, out: &Path) -> Result<Vec<String>> {
    let found = secrets(bundle);
    let pairs: Vec<(Vec<u8>, Vec<u8>)> = found
        .iter()
        .enumerate()
        .map(|(i, (kind, v))| {
            let tag = if *kind == "serial" {
                "FAKESN"
            } else {
                "FAKEBD"
            };
            let mut fake = format!("{tag}{i}");
            while fake.len() < v.len() {
                fake.push('0');
            }
            fake.truncate(v.len());
            (v.as_bytes().to_vec(), fake.into_bytes())
        })
        .collect();
    copy_redacted(bundle, out, &pairs)?;
    Ok(found
        .iter()
        .map(|(kind, v)| format!("{kind} ({} characters)", v.len()))
        .collect())
}

fn copy_redacted(from: &Path, to: &Path, pairs: &[(Vec<u8>, Vec<u8>)]) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() {
            copy_redacted(&src, &dst, pairs)?;
            continue;
        }
        let ext = src.extension().and_then(|x| x.to_str()).unwrap_or("");
        let mut bytes = std::fs::read(&src)?;
        match ext {
            "json" => {
                let mut v: Value = serde_json::from_slice(&bytes).map_err(io)?;
                redact_value(&mut v, pairs);
                bytes = serde_json::to_vec_pretty(&v).map_err(io)?;
            }
            "jsonl" => {
                let mut outb = Vec::new();
                for line in String::from_utf8_lossy(&bytes).lines() {
                    match serde_json::from_str::<Value>(line) {
                        Ok(mut v) => {
                            redact_value(&mut v, pairs);
                            outb.extend(serde_json::to_string(&v).map_err(io)?.into_bytes());
                        }
                        Err(_) => outb.extend(line.as_bytes()),
                    }
                    outb.push(b'\n');
                }
                bytes = outb;
            }
            _ => {
                for (f, t) in pairs {
                    replace_bytes(&mut bytes, f, t);
                }
            }
        }
        std::fs::write(&dst, bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{SimConfig, SimFaults};
    use crate::trace::{self, changes_scanner_state};

    fn temp(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("flextight-bringup-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// Answers like a person at the scanner, swapping the simulator's holder when asked for the
    /// next one.
    struct AtTheScanner {
        faults: SimFaults,
        answers: std::collections::VecDeque<(&'static str, Option<Option<u16>>)>,
    }

    impl Operator for AtTheScanner {
        fn say(&mut self, _: &str) {}
        fn ask(&mut self, _: &str) -> String {
            let Some((answer, holder)) = self.answers.pop_front() else {
                return String::new();
            };
            if let Some(h) = holder {
                self.faults.swap_holder(h);
            }
            answer.into()
        }
    }

    /// A session on the simulator: two holders (one previewed), an empty drum, extra probes.
    fn synthetic_bundle(dir: &Path) -> Manifest {
        let config = SimConfig::default();
        let mut op = AtTheScanner {
            faults: config.faults.clone(),
            answers: [
                ("6x6", Some(Some(0x760a))),
                ("y", None),
                ("35mm", Some(Some(0x7601))),
                ("n", None),
                ("empty", Some(None)),
                ("n", None),
                ("", None),
            ]
            .into(),
        };
        let setup = Setup {
            dir: dir.to_path_buf(),
            device: "sim".into(),
            simulated: true,
            tool: "test".into(),
            options: Options {
                previews: true,
                extra_probes: true,
                // The simulator's FPGAs (10, 3) match these.
                firmware_files: Some(FirmwareFiles {
                    os: Some(185),
                    main_fpga: 10,
                    ccd_fpga: 3,
                }),
                ignore_firmware: false,
            },
            clock: None,
        };
        run(
            Box::new(config.build()),
            setup,
            &mut op,
            &mut NoPreviewFiles,
        )
        .unwrap()
    }

    #[test]
    fn a_synthetic_bundle_records_everything_and_replays() {
        let dir = temp("bundle");
        let m = synthetic_bundle(&dir);
        let names: Vec<_> = m.steps.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "connect",
                "usage-start",
                "state",
                "holder 01-6x6",
                "preview 01-6x6",
                "holder 02-35mm",
                "holder 03-empty",
                "usage-end",
                "extra-probes"
            ]
        );
        assert!(m.steps.iter().all(|s| s.ok), "{:#?}", m.steps);
        assert!(
            m.steps[3].summary.contains("760a"),
            "{}",
            m.steps[3].summary
        );
        assert!(
            m.steps[5].summary.contains("7601"),
            "{}",
            m.steps[5].summary
        );
        assert!(
            m.steps[6].summary.contains("empty drum"),
            "{}",
            m.steps[6].summary
        );
        assert_eq!(m.serial.as_deref(), Some("SIM0000848"));
        for f in [
            "manifest.json",
            "inquiry.json",
            "state.json",
            "usage.jsonl",
            "extra.json",
            "previews/01-6x6.json",
            "holders/01-6x6.json",
            "holders/01-6x6-read1.csv",
        ] {
            assert!(dir.join(f).is_file(), "{f}");
        }
        assert_eq!(load_usage(&dir).unwrap().len(), 2);

        // Nothing that writes scanner state was even attempted.
        let entries = trace::load(&dir).unwrap();
        let commands: Vec<_> = entries.iter().filter(|e| e.is_command()).collect();
        assert!(commands.len() > 50);
        for e in &commands {
            let cdb = unhex(&e.cdb).unwrap();
            assert!(!changes_scanner_state(&cdb), "{}", e.cdb);
        }

        // The recording replays command for command, with the same results.
        let report = replay(&dir, &temp("replayed"), &mut NoPreviewFiles).unwrap();
        assert!(report.ok(), "{report:#?}");
        assert_eq!(report.served, commands.len());

        // A different answer makes the driver leave the recording, and the replay says where.
        let changed = temp("changed");
        copy_redacted(&dir, &changed, &[]).unwrap();
        let mut m2 = Manifest::load(&changed).unwrap();
        m2.answers[1].answer = "n".into();
        write_json(&changed.join(MANIFEST), &m2).unwrap();
        let report = replay(&changed, &temp("changed-out"), &mut NoPreviewFiles).unwrap();
        assert!(!report.ok());
        assert!(report.mismatch.is_some(), "{report:#?}");

        // Redacted, the serial is gone everywhere and the bundle still replays.
        let red = temp("redacted");
        let what = redact(&dir, &red).unwrap();
        assert!(what.iter().any(|w| w.starts_with("serial")), "{what:?}");
        let serial_hex = hex(b"SIM0000848");
        for f in ["state.json", "inquiry.json", "manifest.json", "trace.jsonl"] {
            let text = std::fs::read_to_string(red.join(f)).unwrap();
            assert!(!text.contains("SIM0000848"), "{f}");
            assert!(!text.contains(&serial_hex), "{f}");
        }
        let report = replay(&red, &temp("redacted-out"), &mut NoPreviewFiles).unwrap();
        assert!(report.ok(), "{report:#?}");

        for d in [
            "bundle",
            "replayed",
            "changed",
            "changed-out",
            "redacted",
            "redacted-out",
        ] {
            let _ = std::fs::remove_dir_all(temp(d));
        }
    }

    #[test]
    fn holders_are_skipped_when_the_scanner_runs_older_firmware() {
        let dir = temp("behind");
        let config = SimConfig::default();
        let setup = Setup {
            dir: dir.clone(),
            device: "sim".into(),
            simulated: true,
            tool: "test".into(),
            options: Options {
                firmware_files: Some(FirmwareFiles {
                    os: Some(185),
                    main_fpga: 11,
                    ccd_fpga: 3,
                }),
                ..Options::default()
            },
            clock: None,
        };
        let mut op = Scripted::new(["6x6"]);
        let m = run(
            Box::new(config.build()),
            setup,
            &mut op,
            &mut NoPreviewFiles,
        )
        .unwrap();
        assert!(
            m.steps[2].summary.contains("main FPGA 10 < 11"),
            "{:?}",
            m.steps[2]
        );
        assert!(m.steps.iter().all(|s| !s.name.starts_with("holder")));
        assert!(m.answers.is_empty());
        assert!(
            op.said
                .iter()
                .any(|l| l.starts_with("Skipping holder reads"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn usage_rates_per_hour() {
        let sample = |taken: f64, on: u32| UsageSample {
            label: format!("t{taken}"),
            taken,
            log: None,
            log_error: None,
            counters: USAGE_COUNTERS
                .iter()
                .map(|n| (n.to_string(), if *n == "power_on_time" { on } else { 5 }))
                .collect(),
            service: Vec::new(),
        };
        let r = usage_rates(&[sample(0.0, 1000), sample(7200.0, 1120)]);
        assert!(r[0].starts_with("2.00 h"), "{r:?}");
        assert!(
            r.iter()
                .any(|l| l.starts_with("power_on_time: 1000 -> 1120 (+120, 60.0 per hour)")),
            "{r:?}"
        );
    }

    #[test]
    fn labels_become_file_names() {
        assert_eq!(file_label("6x6 #2"), "6x6--2");
        assert_eq!(file_label("../x"), "x");
        assert_eq!(file_label("  "), "holder");
    }
}
