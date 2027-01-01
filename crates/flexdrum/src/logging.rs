//! The app's logger: what `env_logger` printed before (stderr, `RUST_LOG`), plus a log file in
//! the config folder's `Logs` with a level and per-area filters set at runtime from Settings >
//! Developer.
//!
//! The file rotates at [`MAX_BYTES`], keeping [`KEEP`] older files. The last lines written are
//! also kept in memory for "Copy diagnostics". Records from other crates (GPUI and its
//! dependencies) reach the file at warning level at most. Panics always reach it.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, TryLockError};
use std::time::Duration;

use log::{LevelFilter, Log, Metadata, Record};

/// The transport's SCSI command trace (one line per command), logged only while
/// [`LogConfig::scsi_trace`] is on.
pub use flextight::scanner::SCSI_TARGET;

/// Size at which the log file is rotated.
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Rotated files kept (`flexdrum.1.log` newest).
pub const KEEP: usize = 3;
/// Lines kept in memory.
const RECENT: usize = 500;

const FILE: &str = "flexdrum";

/// Detail the log file keeps.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum Level {
    Error,
    #[default]
    Warn,
    Info,
    Debug,
    Trace,
}

impl Level {
    pub const ALL: [Level; 5] = [
        Level::Error,
        Level::Warn,
        Level::Info,
        Level::Debug,
        Level::Trace,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Level::Error => "Error",
            Level::Warn => "Warn",
            Level::Info => "Info",
            Level::Debug => "Debug",
            Level::Trace => "Trace",
        }
    }

    fn filter(self) -> LevelFilter {
        match self {
            Level::Error => LevelFilter::Error,
            Level::Warn => LevelFilter::Warn,
            Level::Info => LevelFilter::Info,
            Level::Debug => LevelFilter::Debug,
            Level::Trace => LevelFilter::Trace,
        }
    }
}

/// A part of the app, by where its log records come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    /// The scanner driver and transport (`flextight*`).
    Transport,
    /// Image processing, files and the library.
    Imaging,
    /// Scanning sessions, the batch queue, job logs and notifications.
    Batch,
    /// The rest of the app.
    Ui,
    /// Other crates.
    Other,
}

impl Area {
    pub fn of(target: &str) -> Area {
        let crate_name = target.split("::").next().unwrap_or(target);
        match crate_name {
            c if c.starts_with("flextight") => Area::Transport,
            "flexdrum_imaging" | "fff_format" | "flexdrum_library" => Area::Imaging,
            "flexdrum_acquisition" | "flexdrum_session" => Area::Batch,
            "flexdrum_app" | "flexdrum" | "flexdrum_uitest" => {
                let module = target.split("::").nth(1).unwrap_or("");
                match module {
                    "batch" | "session" | "joblog" | "notify" => Area::Batch,
                    _ => Area::Ui,
                }
            }
            _ => Area::Other,
        }
    }

    fn bit(self) -> u8 {
        match self {
            Area::Transport => 1,
            Area::Imaging => 2,
            Area::Batch => 4,
            Area::Ui => 8,
            Area::Other => 0,
        }
    }
}

/// What the log file keeps (Settings > Developer > Log).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LogConfig {
    pub level: Level,
    /// Areas logged at `level`; the others keep only warnings and errors.
    pub transport: bool,
    pub imaging: bool,
    pub ui: bool,
    pub batch: bool,
    /// Every SCSI command sent to the scanner, whatever the level.
    pub scsi_trace: bool,
}

impl Default for LogConfig {
    fn default() -> Self {
        LogConfig {
            level: Level::Warn,
            transport: true,
            imaging: true,
            ui: true,
            batch: true,
            scsi_trace: false,
        }
    }
}

impl LogConfig {
    /// The log has what a report about a scanner problem needs: each command to the scanner, and
    /// the details of the transport.
    pub fn records_scanner(&self) -> bool {
        self.level >= Level::Debug && self.transport && self.scsi_trace
    }

    /// Turns that on, and leaves the rest as it is.
    pub fn record_scanner(&mut self) {
        self.level = self.level.max(Level::Debug);
        self.transport = true;
        self.scsi_trace = true;
    }

    fn area_bits(&self) -> u8 {
        [
            (self.transport, Area::Transport),
            (self.imaging, Area::Imaging),
            (self.batch, Area::Batch),
            (self.ui, Area::Ui),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .fold(0, |b, (_, a)| b | a.bit())
    }
}

/// The file filter, read on every record.
struct Filter {
    level: AtomicUsize,
    areas: AtomicU8,
    scsi: AtomicBool,
}

impl Filter {
    fn allows(&self, target: &str, level: log::Level) -> bool {
        if target == SCSI_TARGET {
            return self.scsi.load(Ordering::Relaxed);
        }
        let set = level_from(self.level.load(Ordering::Relaxed));
        let area = Area::of(target);
        let limit = if area.bit() & self.areas.load(Ordering::Relaxed) != 0 {
            set
        } else {
            set.min(LevelFilter::Warn)
        };
        level <= limit
    }
}

fn level_from(n: usize) -> LevelFilter {
    [
        LevelFilter::Off,
        LevelFilter::Error,
        LevelFilter::Warn,
        LevelFilter::Info,
        LevelFilter::Debug,
        LevelFilter::Trace,
    ]
    .get(n)
    .copied()
    .unwrap_or(LevelFilter::Trace)
}

/// The open log file.
struct Sink {
    dir: Option<PathBuf>,
    file: Option<File>,
    size: u64,
}

impl Sink {
    fn write(&mut self, line: &str) {
        let Some(dir) = self.dir.clone() else { return };
        if self.file.is_some() && self.size + line.len() as u64 > MAX_BYTES {
            self.file = None;
            rotate(&dir);
        }
        if self.file.is_none() {
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(format!("{FILE}.log"));
            let Ok(f) = OpenOptions::new().create(true).append(true).open(&path) else {
                return;
            };
            self.size = f.metadata().map_or(0, |m| m.len());
            self.file = Some(f);
            if self.size + line.len() as u64 > MAX_BYTES && self.size > 0 {
                self.file = None;
                rotate(&dir);
                return self.write(line);
            }
        }
        if let Some(f) = &mut self.file
            && f.write_all(line.as_bytes()).is_ok()
        {
            self.size += line.len() as u64;
        }
    }
}

/// `flexdrum.log` becomes `flexdrum.1.log`, `.1` becomes `.2`, and so on; the oldest goes.
fn rotate(dir: &Path) {
    let name = |i: usize| {
        dir.join(if i == 0 {
            format!("{FILE}.log")
        } else {
            format!("{FILE}.{i}.log")
        })
    };
    let _ = std::fs::remove_file(name(KEEP));
    for i in (0..KEEP).rev() {
        let _ = std::fs::rename(name(i), name(i + 1));
    }
}

struct Logger {
    stderr: env_logger::Logger,
    filter: Filter,
    sink: Mutex<Sink>,
    recent: Mutex<VecDeque<String>>,
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        self.stderr.enabled(m) || self.filter.allows(m.target(), m.level())
    }

    fn log(&self, record: &Record) {
        if self.stderr.matches(record) {
            self.stderr.log(record);
        }
        if !self.filter.allows(record.target(), record.level()) {
            return;
        }
        let line = line(record.level(), record.target(), record.args());
        self.sink
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write(&line);
        remember(
            &mut self.recent.lock().unwrap_or_else(|e| e.into_inner()),
            &line,
        );
    }

    fn flush(&self) {
        self.stderr.flush();
    }
}

fn line(level: log::Level, target: &str, message: &dyn std::fmt::Display) -> String {
    format!(
        "{} {level:5} {target}: {message}\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
    )
}

fn remember(recent: &mut VecDeque<String>, line: &str) {
    if recent.len() == RECENT {
        recent.pop_front();
    }
    recent.push_back(line.trim_end().to_string());
}

/// Writes each panic, with its file and line, to the log file, besides what the default hook
/// prints: an app started from the Finder or Explorer has no stderr to read.
fn log_panics(logger: &'static Logger) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let thread = std::thread::current();
        let message = format!(
            "thread '{}' panicked at {}: {}",
            thread.name().unwrap_or("<unnamed>"),
            info.location().map_or("?".into(), ToString::to_string),
            info.payload_as_str().unwrap_or("(no message)"),
        );
        let line = line(log::Level::Error, "panic", &message);
        if let Some(mut sink) = lock_in_panic(&logger.sink) {
            sink.write(&line);
        }
        if let Some(mut recent) = lock_in_panic(&logger.recent) {
            remember(&mut recent, &line);
        }
    }));
}

/// The lock, or nothing after 100 ms: the thread that panicked may hold it itself, and waiting
/// for that would hang the app.
fn lock_in_panic<T>(m: &Mutex<T>) -> Option<std::sync::MutexGuard<'_, T>> {
    for _ in 0..20 {
        match m.try_lock() {
            Ok(g) => return Some(g),
            Err(TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    None
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// Installs the logger, writing to `dir` (normally the config folder's `Logs`). Called again
/// (the UI harness's `restart`), it only moves the file.
pub fn init(dir: Option<PathBuf>) {
    if let Some(l) = LOGGER.get() {
        let mut sink = l.sink.lock().unwrap_or_else(|e| e.into_inner());
        sink.dir = dir;
        sink.file = None;
        return;
    }
    let logger = LOGGER.get_or_init(|| Logger {
        stderr: env_logger::Builder::from_default_env().build(),
        filter: Filter {
            level: AtomicUsize::new(LevelFilter::Warn as usize),
            areas: AtomicU8::new(LogConfig::default().area_bits()),
            scsi: AtomicBool::new(false),
        },
        sink: Mutex::new(Sink {
            dir,
            file: None,
            size: 0,
        }),
        recent: Mutex::new(VecDeque::new()),
    });
    if log::set_logger(logger).is_ok() {
        configure(&LogConfig::default());
    }
    log_panics(logger);
}

/// Applies Settings > Developer > Log; takes effect for the next record.
pub fn configure(c: &LogConfig) {
    let Some(l) = LOGGER.get() else { return };
    l.filter
        .level
        .store(c.level.filter() as usize, Ordering::Relaxed);
    l.filter.areas.store(c.area_bits(), Ordering::Relaxed);
    l.filter.scsi.store(c.scsi_trace, Ordering::Relaxed);
    let file_max = if c.scsi_trace {
        LevelFilter::Trace
    } else {
        c.level.filter()
    };
    log::set_max_level(file_max.max(l.stderr.filter()));
}

/// The folder the log files are in, once [`init`] ran.
pub fn dir() -> Option<PathBuf> {
    LOGGER.get()?.sink.lock().ok()?.dir.clone()
}

/// The log file being written.
pub fn current_file() -> Option<PathBuf> {
    Some(dir()?.join(format!("{FILE}.log")))
}

/// The log files that exist, newest first.
pub fn files() -> Vec<PathBuf> {
    let Some(dir) = dir() else { return Vec::new() };
    std::iter::once(dir.join(format!("{FILE}.log")))
        .chain((1..=KEEP).map(|i| dir.join(format!("{FILE}.{i}.log"))))
        .filter(|p| p.is_file())
        .collect()
}

/// The last `n` lines written to the log file, oldest first.
pub fn recent(n: usize) -> Vec<String> {
    let Some(l) = LOGGER.get() else {
        return Vec::new();
    };
    let r = l.recent.lock().unwrap_or_else(|e| e.into_inner());
    r.iter().skip(r.len().saturating_sub(n)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(c: &LogConfig) -> Filter {
        Filter {
            level: AtomicUsize::new(c.level.filter() as usize),
            areas: AtomicU8::new(c.area_bits()),
            scsi: AtomicBool::new(c.scsi_trace),
        }
    }

    #[test]
    fn targets_fall_into_areas() {
        assert_eq!(Area::of("flextight::scanner"), Area::Transport);
        assert_eq!(Area::of("flextight_transport::macos"), Area::Transport);
        assert_eq!(Area::of("flexdrum_imaging::icc"), Area::Imaging);
        assert_eq!(Area::of("flexdrum_app::batch"), Area::Batch);
        assert_eq!(Area::of("flexdrum_app::session"), Area::Batch);
        assert_eq!(Area::of("flexdrum_session::session"), Area::Batch);
        assert_eq!(Area::of("flexdrum_app::workspace::viewer"), Area::Ui);
        assert_eq!(Area::of("gpui::window"), Area::Other);
    }

    #[test]
    fn the_level_applies_to_areas_switched_on_and_others_keep_warnings() {
        let c = LogConfig {
            level: Level::Debug,
            imaging: false,
            ..Default::default()
        };
        let f = filter(&c);
        assert!(f.allows("flextight::scanner", log::Level::Debug));
        assert!(!f.allows("flextight::scanner", log::Level::Trace));
        assert!(!f.allows("flexdrum_imaging::icc", log::Level::Info));
        assert!(f.allows("flexdrum_imaging::icc", log::Level::Warn));
        assert!(!f.allows("gpui::window", log::Level::Info));
        assert!(f.allows("gpui::window", log::Level::Error));
        let quiet = filter(&LogConfig {
            level: Level::Error,
            ..Default::default()
        });
        assert!(!quiet.allows("flexdrum_app::doc", log::Level::Warn));
    }

    #[test]
    fn the_scsi_trace_follows_its_switch_alone() {
        let mut c = LogConfig {
            level: Level::Trace,
            ..Default::default()
        };
        assert!(!filter(&c).allows(SCSI_TARGET, log::Level::Debug));
        c.level = Level::Error;
        c.scsi_trace = true;
        assert!(filter(&c).allows(SCSI_TARGET, log::Level::Debug));
    }

    #[test]
    fn a_panic_does_not_wait_for_a_lock_its_own_thread_holds() {
        let m = Mutex::new(());
        let held = m.lock().unwrap();
        assert!(lock_in_panic(&m).is_none());
        drop(held);
        assert!(lock_in_panic(&m).is_some());
    }

    #[test]
    fn the_file_rotates_and_keeps_a_few_old_ones() {
        let dir = std::env::temp_dir().join(format!("flexdrum-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Sink {
            dir: Some(dir.clone()),
            file: None,
            size: 0,
        };
        let line = "x".repeat(1024 * 1024 - 1) + "\n";
        for _ in 0..(MAX_BYTES as usize / line.len() + 1) * (KEEP + 2) {
            s.write(&line);
        }
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "flexdrum.1.log",
                "flexdrum.2.log",
                "flexdrum.3.log",
                "flexdrum.log"
            ]
        );
        let len = std::fs::metadata(dir.join("flexdrum.log")).unwrap().len();
        assert!(len <= MAX_BYTES);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
