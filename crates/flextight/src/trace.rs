//! Recording SCSI sessions and replaying them (docs/roadmap/scsi-trace-record-replay.md).
//!
//! [`Recorder`] wraps a device and writes every command to `trace.jsonl` (one JSON object per
//! line, flushed as it goes, so a session that hangs keeps everything before the hang). Replies
//! longer than [`INLINE_MAX`] bytes go to `trace.bin` and the line points at them. [`Replay`]
//! reads both back and answers a driver exactly as the scanner did, failing on the first command
//! that differs from the recording.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use flextight_transport::{DataPhase, ScsiDevice, Sense, TransportError};
use serde::{Deserialize, Serialize};

use crate::calib_cache::Clock;
use crate::scanner::line_not_ready;

pub const TRACE_FILE: &str = "trace.jsonl";
pub const BLOB_FILE: &str = "trace.bin";
/// Longer payloads go to [`BLOB_FILE`].
pub const INLINE_MAX: usize = 512;
/// The message a refused command fails with (see [`changes_scanner_state`]).
pub const REFUSED: &str = "refused: the bring-up kit only sends read-only commands";

/// Lower-case hex without separators.
pub fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for v in b {
        s.push_str(&format!("{v:02x}"));
    }
    s
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Commands that write scanner flash, NVRAM, mode pages or firmware, or reboot it: firmware and
/// fixed-white downloads (WRITE 0x2A, WRITE BUFFER 0x3B), MODE SELECT, the boot command 0xD0,
/// flash commands 0xD8 and NVRAM writes (0xEE with byte 3 set). A read-only [`Recorder`]
/// refuses them.
pub fn changes_scanner_state(cdb: &[u8]) -> bool {
    match cdb.first() {
        Some(0x04 | 0x07 | 0x0A | 0x15 | 0x2A | 0x2E | 0x3B | 0x55 | 0xD0 | 0xD8) => true,
        Some(0xEE) => cdb.get(3) != Some(&0),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    None,
    In,
    Out,
}

/// A reply too long to keep inline, stored in [`BLOB_FILE`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobRef {
    pub offset: u64,
    pub len: usize,
}

/// How a command failed, enough to fail it again the same way in a replay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// check, busy, status, io, timeout, disconnected or unsupported.
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sense: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u8>,
}

impl Failure {
    fn of(e: &TransportError) -> Failure {
        let (kind, sense, status) = match e {
            TransportError::CheckCondition(s) => ("check", Some(hex(&s.raw)), None),
            TransportError::Busy => ("busy", None, None),
            TransportError::Status(s) => ("status", None, Some(*s)),
            TransportError::Io(_) => ("io", None, None),
            TransportError::Timeout(_) => ("timeout", None, None),
            TransportError::Disconnected(_) => ("disconnected", None, None),
            TransportError::Unsupported(_) => ("unsupported", None, None),
        };
        Failure {
            kind: kind.into(),
            message: e.to_string(),
            sense,
            status,
        }
    }

    fn error(&self) -> TransportError {
        match self.kind.as_str() {
            "check" => TransportError::CheckCondition(Sense {
                raw: self.sense.as_deref().and_then(unhex).unwrap_or_default(),
            }),
            "busy" => TransportError::Busy,
            "status" => TransportError::Status(self.status.unwrap_or(0xFF)),
            "timeout" => TransportError::Timeout(self.message.clone()),
            "disconnected" => TransportError::Disconnected(self.message.clone()),
            "unsupported" => TransportError::Unsupported(REFUSED),
            _ => TransportError::Io(self.message.clone()),
        }
    }
}

/// One line of a trace: a command, or a note marking where a step of the session starts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    /// Milliseconds since the recording started, when the command was sent.
    pub t_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cdb: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<Direction>,
    /// Bytes the command asked to move.
    #[serde(default)]
    pub len: usize,
    /// Data sent, hex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<String>,
    /// Data received, hex, when short.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    /// Data received, when long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<BlobRef>,
    /// Bytes the device reported moving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<usize>,
    #[serde(default)]
    pub dur_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
}

impl Entry {
    pub fn is_command(&self) -> bool {
        self.note.is_none()
    }

    pub fn opcode(&self) -> Option<u8> {
        unhex(self.cdb.get(..2)?)?.first().copied()
    }
}

struct Rec {
    dev: Box<dyn ScsiDevice>,
    log: BufWriter<File>,
    blob: BufWriter<File>,
    blob_len: u64,
    start: Instant,
    seq: u64,
    read_only: bool,
    /// The first failure to write the trace (the session goes on; the caller reports it).
    write_error: Option<String>,
}

impl Rec {
    fn write(&mut self, mut e: Entry) {
        e.seq = self.seq;
        self.seq += 1;
        let r = serde_json::to_string(&e)
            .map_err(io::Error::other)
            .and_then(|line| writeln!(self.log, "{line}"))
            .and_then(|()| self.log.flush());
        if let Err(err) = r {
            self.failed(&err);
        }
    }

    fn failed(&mut self, err: &io::Error) {
        if self.write_error.is_none() {
            log::warn!("the recording of the scanner's commands is not complete: {err}");
            self.write_error = Some(err.to_string());
        }
    }

    fn store(&mut self, d: &[u8]) -> (Option<String>, Option<BlobRef>) {
        if d.len() <= INLINE_MAX {
            return (Some(hex(d)), None);
        }
        let offset = self.blob_len;
        match self.blob.write_all(d).and_then(|()| self.blob.flush()) {
            Ok(()) => {
                self.blob_len += d.len() as u64;
                (
                    None,
                    Some(BlobRef {
                        offset,
                        len: d.len(),
                    }),
                )
            }
            Err(err) => {
                self.failed(&err);
                (None, None)
            }
        }
    }
}

/// Records every command sent through its [`Recorder::device`] handles into a folder.
#[derive(Clone)]
pub struct Recorder {
    inner: Arc<Mutex<Rec>>,
}

impl Recorder {
    /// Starts `trace.jsonl` and `trace.bin` in `dir` (which must exist). With `read_only`, commands
    /// that change scanner state ([`changes_scanner_state`]) are refused without being sent.
    pub fn create(dev: Box<dyn ScsiDevice>, dir: &Path, read_only: bool) -> io::Result<Recorder> {
        let log = BufWriter::new(File::create(dir.join(TRACE_FILE))?);
        let blob = BufWriter::new(File::create(dir.join(BLOB_FILE))?);
        Ok(Recorder {
            inner: Arc::new(Mutex::new(Rec {
                dev,
                log,
                blob,
                blob_len: 0,
                start: Instant::now(),
                seq: 0,
                read_only,
                write_error: None,
            })),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Rec> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A device that sends through the recorder. Every handle shares one trace.
    pub fn device(&self) -> Box<dyn ScsiDevice> {
        Box::new(self.clone())
    }

    /// Marks a point in the trace (the start of a session step).
    pub fn note(&self, text: &str) {
        let mut r = self.lock();
        let t_ms = r.start.elapsed().as_secs_f64() * 1000.0;
        r.write(Entry {
            t_ms,
            note: Some(text.into()),
            ..Entry::default()
        });
    }

    /// Commands and notes written so far.
    pub fn len(&self) -> u64 {
        self.lock().seq
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Why the trace could not be written, if it could not.
    pub fn write_error(&self) -> Option<String> {
        self.lock().write_error.clone()
    }
}

impl ScsiDevice for Recorder {
    fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, timeout: Duration) -> Result<usize> {
        let mut r = self.lock();
        let sent = Instant::now();
        let t_ms = sent.duration_since(r.start).as_secs_f64() * 1000.0;
        let mut e = Entry {
            t_ms,
            cdb: hex(cdb),
            ..Entry::default()
        };
        let refused = r.read_only && changes_scanner_state(cdb);
        let result = match data {
            DataPhase::None => {
                e.dir = Some(Direction::None);
                if refused {
                    Err(TransportError::Unsupported(REFUSED))
                } else {
                    r.dev.execute(cdb, DataPhase::None, timeout)
                }
            }
            DataPhase::Out(d) => {
                e.dir = Some(Direction::Out);
                e.len = d.len();
                e.out = Some(hex(d));
                if refused {
                    Err(TransportError::Unsupported(REFUSED))
                } else {
                    r.dev.execute(cdb, DataPhase::Out(d), timeout)
                }
            }
            DataPhase::In(buf) => {
                e.dir = Some(Direction::In);
                e.len = buf.len();
                let res = if refused {
                    Err(TransportError::Unsupported(REFUSED))
                } else {
                    r.dev.execute(cdb, DataPhase::In(buf), timeout)
                };
                if let Ok(n) = res {
                    (e.data, e.blob) = r.store(&buf[..n.min(buf.len())]);
                }
                res
            }
        };
        e.dur_ms = sent.elapsed().as_secs_f64() * 1000.0;
        match &result {
            Ok(n) => e.n = Some(*n),
            Err(err) => e.error = Some(Failure::of(err)),
        }
        r.write(e);
        result
    }
}

type Result<T> = std::result::Result<T, TransportError>;

/// Reads a trace back (`trace.jsonl` and, for long replies, `trace.bin`).
pub fn load(dir: &Path) -> io::Result<Vec<Entry>> {
    let f = BufReader::new(File::open(dir.join(TRACE_FILE))?);
    let mut out = Vec::new();
    for (i, line) in f.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        // A session cut off mid-write can leave half a last line; keep what is whole.
        match serde_json::from_str::<Entry>(&line) {
            Ok(e) => out.push(e),
            Err(e) => {
                log::warn!("{}: line {}: {e}", TRACE_FILE, i + 1);
                break;
            }
        }
    }
    Ok(out)
}

/// The reply bytes of an entry.
pub fn payload(e: &Entry, blob: &mut Option<File>) -> io::Result<Vec<u8>> {
    if let Some(d) = &e.data {
        return unhex(d).ok_or_else(|| io::Error::other(format!("entry {}: bad hex", e.seq)));
    }
    if let Some(b) = &e.blob {
        let f = blob
            .as_mut()
            .ok_or_else(|| io::Error::other(format!("entry {}: {BLOB_FILE} missing", e.seq)))?;
        f.seek(SeekFrom::Start(b.offset))?;
        let mut v = vec![0u8; b.len];
        f.read_exact(&mut v)?;
        return Ok(v);
    }
    Ok(Vec::new())
}

/// Image reads [`thin`] keeps at the start and at the end of each scan.
const THIN_KEEP: (usize, usize) = (3, 1);

/// What [`thin`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thinned {
    /// Image reads that now answer with the lines of a kept read, and all of them.
    pub repeated: usize,
    pub reads: usize,
    /// Size of [`BLOB_FILE`] before and after.
    pub before: u64,
    pub after: u64,
}

/// Makes the trace in `dir` small enough for a test fixture, in place. Every command stays, so a
/// replay is as strict as before; but in the middle of each preview and scan an image read
/// answers with the lines of a kept read near the start. Calibration, focus and holder reads
/// keep their own data, because the driver decides the next commands from them.
pub fn thin(dir: &Path) -> io::Result<Thinned> {
    let mut entries = load(dir)?;
    let before = std::fs::metadata(dir.join(BLOB_FILE)).map_or(0, |m| m.len());
    let mut done = Thinned {
        repeated: 0,
        reads: 0,
        before,
        after: 0,
    };
    let mut source = File::open(dir.join(BLOB_FILE)).ok();
    let mut in_scan = false;
    // The image reads of the scan at hand.
    let mut reads: Vec<usize> = Vec::new();
    for i in 0..entries.len() {
        let cdb = unhex(&entries[i].cdb).unwrap_or_default();
        match cdb[..] {
            // SCAN: option 0 of command 1 reads the image, anything else is a focus sweep.
            [0x1B, _, opt, cmd, ..] => {
                thin_reads(&mut entries, &mut reads, &mut done);
                in_scan = (cmd, opt) == (1, 0);
            }
            [0xDB, ..] => in_scan = false,
            // READ with flag 0: image lines, not a calibration or holder read.
            // A "line not ready" answer stays as it is: the driver sends the READ again.
            [0x28, _, _, _, _, 0, ..]
                if in_scan
                    && entries[i].blob.is_some()
                    && !line_not_ready(&payload(&entries[i], &mut source)?) =>
            {
                reads.push(i)
            }
            _ => {}
        }
    }
    thin_reads(&mut entries, &mut reads, &mut done);

    // Write the kept blobs one after the other, each once, then the lines that point at them.
    let (new_log, new_blob) = (dir.join("trace.jsonl.new"), dir.join("trace.bin.new"));
    let mut moved: HashMap<u64, u64> = HashMap::new();
    let mut blob = BufWriter::new(File::create(&new_blob)?);
    let mut log = BufWriter::new(File::create(&new_log)?);
    for e in &mut entries {
        if let Some(b) = &e.blob {
            let offset = match moved.get(&b.offset) {
                Some(o) => *o,
                None => {
                    let d = payload(e, &mut source)?;
                    blob.write_all(&d)?;
                    moved.insert(b.offset, done.after);
                    done.after += d.len() as u64;
                    done.after - d.len() as u64
                }
            };
            e.blob = Some(BlobRef { offset, len: b.len });
        }
        writeln!(log, "{}", serde_json::to_string(e)?)?;
    }
    blob.flush()?;
    log.flush()?;
    drop((blob, log, source));
    std::fs::rename(new_blob, dir.join(BLOB_FILE))?;
    std::fs::rename(new_log, dir.join(TRACE_FILE))?;
    Ok(done)
}

/// Points the middle of one scan's `reads` at the data of its first reads, in turn. A read of
/// another length keeps its own.
fn thin_reads(entries: &mut [Entry], reads: &mut Vec<usize>, done: &mut Thinned) {
    let reads = std::mem::take(reads);
    done.reads += reads.len();
    let (first, last) = THIN_KEEP;
    if reads.len() <= first + last {
        return;
    }
    let kept: Vec<Option<BlobRef>> = reads[..first]
        .iter()
        .map(|&i| entries[i].blob.clone())
        .collect();
    for (n, &i) in reads[first..reads.len() - last].iter().enumerate() {
        let from = &kept[n % first];
        let len = |b: &Option<BlobRef>| b.as_ref().map(|b| b.len);
        if len(from) == len(&entries[i].blob) {
            entries[i].blob = from.clone();
            done.repeated += 1;
        }
    }
}

struct Cursor {
    entries: Vec<Entry>,
    next: usize,
    blob: Option<File>,
    mismatch: Option<String>,
}

impl Cursor {
    /// Skips notes and refused commands (they never reached the scanner); the next command to
    /// serve.
    fn peek(&mut self) -> Option<&Entry> {
        while self.entries.get(self.next).is_some_and(|e| {
            !e.is_command() || e.error.as_ref().is_some_and(|f| f.kind == "unsupported")
        }) {
            self.next += 1;
        }
        self.entries.get(self.next)
    }
}

/// A recorded session played back as a device ([`Replay::device`]) and a clock
/// ([`Replay::clock`]) that reads the recorded time of the next command, so time-based driver
/// logic (calibration reuse, the black-offset timer) decides as it did in the session.
#[derive(Clone)]
pub struct Replay {
    inner: Arc<Mutex<Cursor>>,
}

impl Replay {
    pub fn open(dir: &Path) -> io::Result<Replay> {
        let entries = load(dir)?;
        let blob = File::open(dir.join(BLOB_FILE)).ok();
        Ok(Replay {
            inner: Arc::new(Mutex::new(Cursor {
                entries,
                next: 0,
                blob,
                mismatch: None,
            })),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Cursor> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn device(&self) -> Box<dyn ScsiDevice> {
        Box::new(self.clone())
    }

    pub fn clock(&self) -> Box<dyn Clock> {
        Box::new(self.clone())
    }

    /// Commands served so far, and how many the recording has.
    pub fn progress(&self) -> (usize, usize) {
        let c = self.lock();
        let total = c.entries.iter().filter(|e| e.is_command()).count();
        let served = c.entries[..c.next.min(c.entries.len())]
            .iter()
            .filter(|e| e.is_command())
            .count();
        (served, total)
    }

    /// The first command the driver sent that the recording does not have.
    pub fn mismatch(&self) -> Option<String> {
        self.lock().mismatch.clone()
    }
}

impl ScsiDevice for Replay {
    fn execute(&mut self, cdb: &[u8], data: DataPhase<'_>, _timeout: Duration) -> Result<usize> {
        let mut c = self.lock();
        if let Some(m) = &c.mismatch {
            return Err(TransportError::Io(m.clone()));
        }
        let want = hex(cdb);
        let Some(e) = c.peek().cloned() else {
            let m = format!("replay: command {want} after the end of the recording");
            c.mismatch = Some(m.clone());
            return Err(TransportError::Io(m));
        };
        let out = match &data {
            DataPhase::Out(d) => Some(hex(d)),
            _ => None,
        };
        if e.cdb != want || (out.is_some() && e.out != out) {
            let m = format!(
                "replay: command #{} differs: recorded {} (out {}), sent {want} (out {})",
                e.seq,
                e.cdb,
                e.out.as_deref().unwrap_or("-"),
                out.as_deref().unwrap_or("-")
            );
            c.mismatch = Some(m.clone());
            return Err(TransportError::Io(m));
        }
        c.next += 1;
        if let Some(f) = &e.error {
            return Err(f.error());
        }
        match data {
            DataPhase::In(buf) => {
                let d =
                    payload(&e, &mut c.blob).map_err(|err| TransportError::Io(err.to_string()))?;
                let n = d.len().min(buf.len());
                buf[..n].copy_from_slice(&d[..n]);
                Ok(e.n.unwrap_or(n))
            }
            _ => Ok(e.n.unwrap_or(0)),
        }
    }
}

impl Clock for Replay {
    fn now(&self) -> Duration {
        let mut c = self.lock();
        let t = match c.peek() {
            Some(e) => e.t_ms,
            None => c.entries.last().map_or(0.0, |e| e.t_ms),
        };
        Duration::from_secs_f64(t.max(0.0) / 1000.0)
    }

    /// Replays run as fast as they can: the clock follows the recording instead.
    fn sleep(&self, _d: Duration) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{Sim848, test_chart};

    fn temp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("flextight-trace-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn inquiry_cdb() -> Vec<u8> {
        crate::cdb::inquiry().bytes
    }

    fn page_cdb() -> Vec<u8> {
        crate::cdb::mode_sense(0x26, 0, 0x37).bytes
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(hex(&[0x12, 0, 0xff]), "1200ff");
        assert_eq!(unhex("1200ff"), Some(vec![0x12, 0, 0xff]));
        assert_eq!(unhex("123"), None);
        assert_eq!(unhex("zz"), None);
    }

    #[test]
    fn write_commands_are_recognized() {
        assert!(changes_scanner_state(&[0x55, 1, 0, 1, 0, 0, 0, 0, 0x1f, 0]));
        assert!(changes_scanner_state(&[0x2A, 0, 5, 0, 0, 1, 0, 0, 8, 0]));
        assert!(changes_scanner_state(&[0xD8, 0, 1, 2, 0, 0]));
        assert!(changes_scanner_state(&[0xD0, 0, 0, 6, 0, 0]));
        assert!(changes_scanner_state(&[0xEE, 0, 0, 1, 1, 4, 0, 0, 1, 0]));
        assert!(!changes_scanner_state(&[0xEE, 0, 0, 0, 1, 4, 0, 0, 1, 0]));
        for read in [
            0x12, 0x28, 0x4D, 0x5A, 0xDF, 0x24, 0xF0, 0xE0, 0xE4, 0x1B, 0xDB,
        ] {
            assert!(!changes_scanner_state(&[read, 0, 0, 0, 0, 0]), "{read:#x}");
        }
    }

    #[test]
    fn read_only_recorder_refuses_writes_without_sending_them() {
        let dir = temp("refuse");
        let rec = Recorder::create(Box::new(Sim848::new(test_chart)), &dir, true).unwrap();
        let mut dev = rec.device();
        let r = dev.execute(
            &[0x55, 1, 0, 1, 0, 0, 0, 0, 2, 0],
            DataPhase::Out(&[0, 0]),
            Duration::from_secs(1),
        );
        assert!(matches!(r, Err(TransportError::Unsupported(REFUSED))));
        let e = load(&dir).unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].error.as_ref().unwrap().kind, "unsupported");
    }

    /// A preview, thinned, still replays command for command from a much smaller file, and its
    /// first lines are the recorded ones.
    #[test]
    fn a_thinned_preview_still_replays() {
        use crate::discovery::{ReplaySource, SimSource};
        use crate::frames::FRAMES_848;
        use crate::scanner::{Observer, ScanRequest};
        use crate::sim::{SimConfig, SimFaults};

        /// Answers one READ in the middle of the scan with "line not ready".
        struct NotReadyOnce(Option<SimFaults>);
        impl Observer for NotReadyOnce {
            fn progress(&mut self, fraction: f32, _: &str) {
                if fraction > 0.4
                    && let Some(f) = self.0.take()
                {
                    f.apply("busy-reads=1").unwrap();
                }
            }
        }

        let dir = temp("thin");
        let _ = std::fs::remove_dir_all(&dir);
        let mut req = ScanRequest::whole_frame(FRAMES_848[0]);
        req.preview = true;
        req.autofocus = true;
        let config = SimConfig::default();
        let faults = config.faults.clone();
        let mut s = SimSource::new(config)
            .candidate()
            .open_recorded(&dir, "a preview")
            .unwrap();
        s.detect_holder(&()).unwrap();
        let whole = s.acquire(&req, &mut NotReadyOnce(Some(faults))).unwrap();
        // A second scan on the same connection is thinned by itself.
        s.acquire(&req, &mut ()).unwrap();
        drop(s);

        let t = thin(&dir).unwrap();
        assert!(t.repeated > 0 && t.repeated < t.reads, "{t:?}");
        assert!(t.after * 4 < t.before, "{t:?}");
        assert_eq!(
            std::fs::metadata(dir.join(BLOB_FILE)).unwrap().len(),
            t.after
        );

        let source = ReplaySource::new(&dir);
        let mut s = source.candidate().unwrap().open().unwrap();
        s.detect_holder(&()).unwrap();
        let again = s.acquire(&req, &mut ()).unwrap();
        s.acquire(&req, &mut ()).unwrap();
        let rp = source.replay().unwrap();
        assert_eq!(rp.mismatch(), None);
        let (served, total) = rp.progress();
        assert_eq!(served, total);
        assert_eq!(again.data.len(), whole.data.len());
        let row = whole.width as usize * 3;
        assert_eq!(again.data[..row], whole.data[..row]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn records_and_replays_short_long_and_failed_commands() {
        let dir = temp("roundtrip");
        let rec = Recorder::create(Box::new(Sim848::new(test_chart)), &dir, true).unwrap();
        let mut dev = rec.device();
        rec.note("start");
        let mut inq = [0u8; 0x60];
        dev.execute(
            &inquiry_cdb(),
            DataPhase::In(&mut inq),
            Duration::from_secs(1),
        )
        .unwrap();
        let mut page = [0u8; 0x37];
        dev.execute(
            &page_cdb(),
            DataPhase::In(&mut page),
            Duration::from_secs(1),
        )
        .unwrap();
        // An unknown opcode fails with sense in the simulator.
        let bad = [0x5E, 0, 0, 0, 0, 0, 0, 0, 0x34, 0];
        let mut log = [0u8; 0x34];
        let err = dev
            .execute(&bad, DataPhase::In(&mut log), Duration::from_secs(1))
            .unwrap_err();
        // A long reply (one line, over INLINE_MAX) goes to the blob file.
        let win = crate::cdb::Window {
            resolution: 8_000_000,
            width: 1000,
            lines: 1,
            transmissive: true,
            take: 4,
            ..Default::default()
        }
        .encode();
        dev.execute(
            &crate::cdb::set_window().bytes,
            DataPhase::Out(&win),
            Duration::from_secs(1),
        )
        .unwrap();
        let read = crate::cdb::read_lines(1, 1, 1, 20_000).bytes;
        let mut big = vec![0u8; 20_000];
        let n_big = dev
            .execute(&read, DataPhase::In(&mut big), Duration::from_secs(1))
            .unwrap();
        assert!(n_big > INLINE_MAX);
        drop(dev);
        drop(rec);

        let entries = load(&dir).unwrap();
        assert_eq!(entries.len(), 6);
        assert_eq!(entries[0].note.as_deref(), Some("start"));
        assert!(entries[5].blob.is_some() && entries[5].data.is_none());
        let replay = Replay::open(&dir).unwrap();
        let mut dev = replay.device();
        let mut inq2 = [0u8; 0x60];
        dev.execute(&inquiry_cdb(), DataPhase::In(&mut inq2), Duration::ZERO)
            .unwrap();
        assert_eq!(inq, inq2);
        let mut page2 = [0u8; 0x37];
        dev.execute(&page_cdb(), DataPhase::In(&mut page2), Duration::ZERO)
            .unwrap();
        assert_eq!(page, page2);
        let err2 = dev
            .execute(&bad, DataPhase::In(&mut log), Duration::ZERO)
            .unwrap_err();
        assert_eq!(err.to_string(), err2.to_string());
        // Different data out is a different command.
        let mut other = win;
        other[0x31] = 2;
        let second = Replay::open(&dir).unwrap();
        let mut dev2 = second.device();
        dev2.execute(
            &inquiry_cdb(),
            DataPhase::In(&mut [0; 0x60]),
            Duration::ZERO,
        )
        .unwrap();
        dev2.execute(&page_cdb(), DataPhase::In(&mut [0; 0x37]), Duration::ZERO)
            .unwrap();
        dev2.execute(&bad, DataPhase::In(&mut [0; 0x34]), Duration::ZERO)
            .unwrap_err();
        let e = dev2
            .execute(
                &crate::cdb::set_window().bytes,
                DataPhase::Out(&other),
                Duration::ZERO,
            )
            .unwrap_err();
        assert!(e.to_string().contains("differs"), "{e}");
        dev.execute(
            &crate::cdb::set_window().bytes,
            DataPhase::Out(&win),
            Duration::ZERO,
        )
        .unwrap();
        let mut big2 = vec![0u8; 20_000];
        let n = dev
            .execute(&read, DataPhase::In(&mut big2), Duration::ZERO)
            .unwrap();
        assert_eq!(n, n_big);
        assert_eq!(big[..n], big2[..n]);
        assert_eq!(replay.progress(), (5, 5));

        // Anything else is a mismatch, reported and sticky.
        let e = dev
            .execute(
                &crate::cdb::status().bytes,
                DataPhase::In(&mut [0; 2]),
                Duration::ZERO,
            )
            .unwrap_err();
        assert!(e.to_string().contains("after the end"), "{e}");
        assert!(replay.mismatch().is_some());
    }
}
