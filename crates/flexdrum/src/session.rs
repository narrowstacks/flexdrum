//! The scanner lives on its own thread: the driver is blocking and a scan takes minutes. The UI
//! sends `Command`s and receives `Event`s. Nothing here is platform specific; the transport crate
//! picks the OS backend.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use flexdrum_imaging::image::Image;
use flextight::calib_cache::CalPolicy;
use flextight::frames::Frame;
use flextight::holders::{self, Detection};
use flextight::scanner::{Observer, ScanInfo, ScanRequest, Scanner};
use flextight::sim::SimSpeed;
use flextight_transport::DeviceInfo;

#[derive(Clone, Debug)]
pub enum Source {
    Simulator,
    Device(DeviceInfo),
}

pub struct ScanJob {
    pub id: u64,
    pub name: String,
    pub request: ScanRequest,
}

pub enum Command {
    Connect(Source),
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
}

/// What a band of live rows belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// Live rows go out at most every [`LIVE_INTERVAL`] and at least [`LIVE_MIN_ROWS`] at a time
/// (whichever is coarser), plus whatever is left when the scan ends.
pub const LIVE_INTERVAL: Duration = Duration::from_millis(100);
pub const LIVE_MIN_ROWS: u32 = 16;

/// Collects rows into throttled bands.
pub struct RowBatcher {
    target: LiveTarget,
    width: u32,
    total: u32,
    first: u32,
    data: Vec<u16>,
    last: Option<Instant>,
}

impl RowBatcher {
    pub fn new(target: LiveTarget, width: u32, total: u32) -> RowBatcher {
        RowBatcher {
            target,
            width,
            total,
            first: 0,
            data: Vec::new(),
            last: None,
        }
    }

    /// Adds row `index` (rows arrive in order); returns a band when one is due at `now`.
    pub fn push(&mut self, index: u32, row: &[u16], now: Instant) -> Option<RowBand> {
        if self.data.is_empty() {
            self.first = index;
        }
        self.data.extend_from_slice(row);
        let rows = index + 1 - self.first;
        let due = self
            .last
            .is_none_or(|t| now.duration_since(t) >= LIVE_INTERVAL);
        if index + 1 == self.total || (rows >= LIVE_MIN_ROWS && due) {
            self.last = Some(now);
            return self.take();
        }
        None
    }

    /// Whatever has not been sent yet.
    pub fn take(&mut self) -> Option<RowBand> {
        if self.data.is_empty() {
            return None;
        }
        Some(RowBand {
            target: self.target,
            width: self.width,
            total: self.total,
            first: self.first,
            data: std::mem::take(&mut self.data),
        })
    }
}

/// Test hook: holds the scanner thread right after it sends a live band, so a test can look at
/// the window mid-scan for as long as it needs and then let the scan finish. Does nothing until
/// armed; canceling the scan also lets it go.
#[derive(Clone, Default)]
pub struct ScanHold(Arc<(Mutex<HoldState>, Condvar)>, Arc<Mutex<f32>>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HoldState {
    #[default]
    Off,
    /// Holds after the next band.
    Armed,
    /// The scanner thread is waiting for [`ScanHold::release`].
    Holding,
}

impl ScanHold {
    /// Holds the scan after its next live band (the first band of a scan started later).
    pub fn arm(&self) {
        self.arm_at(0.0);
    }

    /// Holds after the first band that takes the run's progress (0..1, a batch counted as a
    /// whole) to `fraction` or past it.
    pub fn arm_at(&self, fraction: f32) {
        let mut s = self.0.0.lock().unwrap();
        if *s == HoldState::Off {
            *s = HoldState::Armed;
            *self.1.lock().unwrap() = fraction;
        }
    }

    /// Lets a held scan continue and disarms the hold.
    pub fn release(&self) {
        *self.0.0.lock().unwrap() = HoldState::Off;
        self.0.1.notify_all();
    }

    pub fn state(&self) -> HoldState {
        *self.0.0.lock().unwrap()
    }

    /// Called by the scanner thread after it sends a band that took the run to `done` (0..1):
    /// waits while armed, until released or canceled.
    fn after_band(&self, cancel: &AtomicBool, done: f32) {
        let (lock, wake) = &*self.0;
        let mut s = lock.lock().unwrap();
        if *s != HoldState::Armed || done < *self.1.lock().unwrap() {
            return;
        }
        *s = HoldState::Holding;
        while *s == HoldState::Holding {
            if cancel.load(Ordering::Relaxed) {
                *s = HoldState::Off;
                break;
            }
            s = wake.wait_timeout(s, Duration::from_millis(50)).unwrap().0;
        }
    }
}

pub enum Event {
    Connected {
        name: String,
        serial: String,
        /// The simulator, not a real scanner.
        simulated: bool,
    },
    Rows(RowBand),
    Disconnected,
    Progress {
        fraction: f32,
        message: String,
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
    Idle,
    Error(String),
}

#[derive(Clone)]
pub struct Session {
    commands: std::sync::mpsc::Sender<Command>,
    cancel: Arc<AtomicBool>,
    /// Queued jobs the user removed before they started.
    skipped: Arc<Mutex<HashSet<u64>>>,
    /// Pace of the simulator when it is the source.
    sim_speed: SimSpeed,
    hold: ScanHold,
}

struct Progress {
    events: async_channel::Sender<Event>,
    cancel: Arc<AtomicBool>,
    /// Maps one job's 0..1 into its share of a batch.
    base: f32,
    span: f32,
}

impl Observer for Progress {
    fn progress(&mut self, fraction: f32, message: &str) {
        let _ = self.events.send_blocking(Event::Progress {
            fraction: self.base + self.span * fraction.clamp(0.0, 1.0),
            message: message.to_owned(),
        });
    }

    fn canceled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

impl Session {
    /// Starts with the simulator at realistic speed, or `FLEXDRUM_SIM_SPEED`.
    pub fn start() -> (Session, async_channel::Receiver<Event>) {
        Session::start_with(SimSpeed::from_env(SimSpeed::REALISTIC))
    }

    pub fn start_with(sim_speed: SimSpeed) -> (Session, async_channel::Receiver<Event>) {
        let (tx, rx) = std::sync::mpsc::channel::<Command>();
        let (ev_tx, ev_rx) = async_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let skipped: Arc<Mutex<HashSet<u64>>> = Default::default();
        let (worker_cancel, worker_skipped) = (cancel.clone(), skipped.clone());
        let worker_speed = sim_speed.clone();
        let hold = ScanHold::default();
        let worker_hold = hold.clone();
        thread::Builder::new()
            .name("scanner".into())
            .spawn(move || {
                worker(
                    rx,
                    ev_tx,
                    worker_cancel,
                    worker_skipped,
                    worker_speed,
                    worker_hold,
                )
            })
            .expect("spawn scanner thread");
        (
            Session {
                commands: tx,
                cancel,
                skipped,
                sim_speed,
                hold,
            },
            ev_rx,
        )
    }

    pub fn send(&self, c: Command) {
        self.cancel.store(false, Ordering::Relaxed);
        let _ = self.commands.send(c);
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// The simulator's speed; changes apply mid-scan.
    pub fn sim_speed(&self) -> &SimSpeed {
        &self.sim_speed
    }

    /// Test hook to hold a running scan mid-way; see [`ScanHold`].
    pub fn hold(&self) -> &ScanHold {
        &self.hold
    }

    /// Drops a queued job that has not started yet.
    pub fn skip(&self, job: u64) {
        self.skipped.lock().unwrap().insert(job);
    }
}

/// The image `FLEXDRUM_SIM_IMAGE` names (a 3F or TIFF), loaded once per process; None when unset
/// or unreadable (a warning is logged and the simulator keeps its test chart).
fn sim_image() -> Option<flextight::sim::SimImage> {
    static IMAGE: std::sync::OnceLock<Option<flextight::sim::SimImage>> =
        std::sync::OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let path = std::path::PathBuf::from(std::env::var_os("FLEXDRUM_SIM_IMAGE")?);
            let doc = match flexdrum_imaging::workflow::open_scan_file(&path) {
                Ok(d) => d,
                Err(e) => {
                    log::warn!(
                        "FLEXDRUM_SIM_IMAGE {}: {e}; using the test chart",
                        path.display()
                    );
                    return None;
                }
            };
            let positive = flexdrum_imaging::develop::film(&doc.current()).is_positive();
            let image = Arc::try_unwrap(doc.image).unwrap_or_else(|a| (*a).clone());
            flextight::sim::SimImage::new(image.width, image.height, Arc::new(image.data))
                .map(|i| i.with_positive(positive))
        })
        .clone()
}

fn open(source: &Source, speed: &SimSpeed) -> flextight::Result<Scanner> {
    match source {
        Source::Simulator => {
            let mut sim = flextight::sim::Sim848::new(flextight::sim::test_chart);
            if let Some(image) = sim_image() {
                sim = sim.with_image(image);
            }
            // FLEXDRUM_SIM_STRIP=35mm,skew=1.5 scans a synthetic strip in its own holder.
            if let Some((strip, holder)) = std::env::var("FLEXDRUM_SIM_STRIP")
                .ok()
                .and_then(|v| flextight::sim::SimStrip::parse(&v))
            {
                sim = sim.with_strip(strip);
                sim.holder = Some(holder);
            }
            sim.speed = speed.clone();
            // FLEXDRUM_SIM_HOLDER=7707 (hex code) or "none" picks the simulated holder.
            if let Ok(v) = std::env::var("FLEXDRUM_SIM_HOLDER") {
                sim.holder = if v == "none" {
                    None
                } else {
                    u16::from_str_radix(v.trim_start_matches("0x"), 16).ok()
                };
            }
            Scanner::open(Box::new(sim))
        }
        Source::Device(info) => Scanner::open(flextight_transport::open(info)?),
    }
}

fn worker(
    rx: std::sync::mpsc::Receiver<Command>,
    events: async_channel::Sender<Event>,
    cancel: Arc<AtomicBool>,
    skipped: Arc<Mutex<HashSet<u64>>>,
    sim_speed: SimSpeed,
    hold: ScanHold,
) {
    let send = |e: Event| {
        let _ = events.send_blocking(e);
    };
    let mut scanner: Option<Scanner> = None;
    let mut policy = CalPolicy::default();
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Command::Connect(source) => match open(&source, &sim_speed) {
                Ok(mut s) => {
                    s.cal_policy = policy;
                    let (name, serial) = s.identity();
                    send(Event::Connected {
                        name: name.to_owned(),
                        serial: serial.to_owned(),
                        simulated: matches!(source, Source::Simulator),
                    });
                    scanner = Some(s);
                }
                Err(e) => send(Event::Error(format!("Could not connect: {e}"))),
            },
            Command::SetCalPolicy(p) => {
                policy = p;
                if let Some(s) = scanner.as_mut() {
                    s.cal_policy = p;
                }
            }
            Command::Disconnect => {
                scanner = None;
                send(Event::Disconnected);
            }
            Command::Preview { frame, detect } => {
                let Some(s) = scanner.as_mut() else {
                    send(Event::Error("No scanner connected".into()));
                    continue;
                };
                let mut frame = frame;
                if let Some(custom) = detect {
                    send(Event::Progress {
                        fraction: 0.0,
                        message: "Reading holder".into(),
                    });
                    let detection = match s.detect_holder(&Progress {
                        events: events.clone(),
                        cancel: cancel.clone(),
                        base: 0.0,
                        span: 0.0,
                    }) {
                        Ok(d) => d,
                        Err(e) => {
                            send(Event::Error(format!("Reading the holder failed: {e}")));
                            send(Event::Idle);
                            continue;
                        }
                    };
                    let found = holders::resolve(&detection, &custom);
                    send(Event::HolderDetected {
                        detection,
                        frame: found,
                    });
                    match found {
                        Some(f) => frame = f,
                        None => {
                            send(Event::Idle);
                            continue;
                        }
                    }
                }
                let mut req = ScanRequest::whole_frame(frame);
                req.preview = true;
                let mut obs = Progress {
                    events: events.clone(),
                    cancel: cancel.clone(),
                    base: 0.0,
                    span: 1.0,
                };
                match acquire_live(s, &req, &mut obs, LiveTarget::Preview, &events, &hold) {
                    Ok(a) => {
                        let image = Image::from_interleaved(a.width as usize, a.data);
                        send(Event::Preview {
                            image,
                            info: a.info,
                        });
                    }
                    Err(e) => send(Event::Error(format!("Preview failed: {e}"))),
                }
                send(Event::Idle);
            }
            Command::Scan(jobs) => {
                let Some(s) = scanner.as_mut() else {
                    send(Event::Error("No scanner connected".into()));
                    continue;
                };
                let n = jobs.len().max(1) as f32;
                for (i, job) in jobs.into_iter().enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        send(Event::JobFailed {
                            job: job.id,
                            error: "canceled".into(),
                        });
                        continue;
                    }
                    if skipped.lock().unwrap().remove(&job.id) {
                        send(Event::JobFailed {
                            job: job.id,
                            error: "removed".into(),
                        });
                        continue;
                    }
                    send(Event::JobStarted { job: job.id });
                    let mut obs = Progress {
                        events: events.clone(),
                        cancel: cancel.clone(),
                        base: i as f32 / n,
                        span: 1.0 / n,
                    };
                    match acquire_live(
                        s,
                        &job.request,
                        &mut obs,
                        LiveTarget::Job(job.id),
                        &events,
                        &hold,
                    ) {
                        Ok(a) => {
                            let image = Image::from_interleaved(a.width as usize, a.data);
                            send(Event::Scanned {
                                job: job.id,
                                name: job.name,
                                image,
                                info: a.info,
                            });
                        }
                        Err(e) => send(Event::JobFailed {
                            job: job.id,
                            error: e.to_string(),
                        }),
                    }
                }
                send(Event::Idle);
            }
        }
    }
}

/// Acquires while sending the rows as throttled [`Event::Rows`] bands.
fn acquire_live(
    s: &mut Scanner,
    req: &ScanRequest,
    obs: &mut Progress,
    target: LiveTarget,
    events: &async_channel::Sender<Event>,
    hold: &ScanHold,
) -> flextight::Result<flextight::scanner::Acquired> {
    let mut batch: Option<RowBatcher> = None;
    let (base, span) = (obs.base, obs.span);
    let cancel = obs.cancel.clone();
    s.acquire_streaming(req, obs, |i, total, row| {
        let b = batch.get_or_insert_with(|| RowBatcher::new(target, (row.len() / 3) as u32, total));
        if let Some(band) = b.push(i, row, Instant::now()) {
            let done = (band.first + band.rows()) as f32 / total.max(1) as f32;
            let _ = events.send_blocking(Event::Progress {
                fraction: base + span * done,
                message: "Scanning".into(),
            });
            let _ = events.send_blocking(Event::Rows(band));
            hold.after_band(&cancel, base + span * done);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flextight::frames::FRAMES_848;

    fn job(id: u64) -> ScanJob {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut request = ScanRequest::whole_frame(frame);
        request.dpi = Some(800.0);
        request.crop_height = 1.0;
        request.white_target = 16000.0;
        ScanJob {
            id,
            name: format!("job {id}"),
            request,
        }
    }

    #[test]
    fn batcher_waits_for_both_rows_and_time() {
        let t0 = Instant::now();
        let row = [0u16; 6];
        let mut b = RowBatcher::new(LiveTarget::Preview, 2, 40);
        // The first band goes out as soon as it has enough rows.
        let mut bands = Vec::new();
        for i in 0..40u32 {
            // 10 ms per row: 16 rows are ready before 100 ms have passed.
            let now = t0 + Duration::from_millis(10 * u64::from(i));
            bands.extend(b.push(i, &row, now));
        }
        let firsts: Vec<(u32, u32)> = bands.iter().map(|b| (b.first, b.rows())).collect();
        // 16 rows at once, 16 more once 100 ms have passed too, then the rest at the end.
        assert_eq!(firsts, [(0, 16), (16, 16), (32, 8)]);
        let mut slow = RowBatcher::new(LiveTarget::Preview, 2, 100);
        let mut sent = Vec::new();
        for i in 0..100u32 {
            // 1 ms per row: time, not rows, holds the bands back after the first.
            let now = t0 + Duration::from_millis(u64::from(i));
            sent.extend(slow.push(i, &row, now).map(|b| (b.first, b.rows())));
        }
        assert_eq!(sent, [(0, 16), (16, 100 - 16)]);
        assert!(b.take().is_none());
    }

    #[test]
    fn live_rows_arrive_in_order_once_and_throttled() {
        let (session, events) = Session::start_with(SimSpeed::new(20.0));
        session.send(Command::Connect(Source::Simulator));
        session.send(Command::Scan(vec![job(1)]));
        let mut next = 0u32;
        let mut total = 0;
        let mut bands = Vec::new();
        let start = Instant::now();
        loop {
            match events.recv_blocking().expect("worker alive") {
                Event::Rows(b) => {
                    assert_eq!(b.target, LiveTarget::Job(1));
                    assert_eq!(b.first, next, "bands in order, no gaps or repeats");
                    assert_eq!(b.data.len(), b.width as usize * 3 * b.rows() as usize);
                    next += b.rows();
                    total = b.total;
                    bands.push(b.rows());
                }
                Event::Scanned { image, .. } => assert_eq!(image.height as u32, next),
                Event::Error(e) => panic!("{e}"),
                Event::Idle => break,
                _ => {}
            }
        }
        assert_eq!(next, total, "every row exactly once");
        let (last, rest) = bands.split_last().unwrap();
        assert!(
            *last >= 1 && rest.iter().all(|&n| n >= LIVE_MIN_ROWS),
            "{bands:?}"
        );
        let ticks = (start.elapsed().as_millis() / LIVE_INTERVAL.as_millis()) as usize;
        assert!(
            bands.len() <= ticks + 2,
            "{} bands in {ticks} ticks",
            bands.len()
        );
        assert!(bands.len() >= 2, "a paced scan streams more than one band");
    }

    #[test]
    fn hold_stops_the_scan_after_a_band_until_released() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.hold().arm();
        session.send(Command::Connect(Source::Simulator));
        session.send(Command::Scan(vec![job(1)]));
        let (mut rows, total) = loop {
            match events.recv_blocking().expect("worker alive") {
                Event::Rows(b) => break (b.rows(), b.total),
                Event::Error(e) => panic!("{e}"),
                _ => {}
            }
        };
        assert!(rows < total, "the first band is not the whole scan");
        let start = Instant::now();
        while session.hold().state() != HoldState::Holding {
            assert!(start.elapsed() < Duration::from_secs(10), "never held");
            thread::sleep(Duration::from_millis(5));
        }
        // An instant sim would finish within this time if it were not held.
        thread::sleep(Duration::from_millis(300));
        assert!(events.is_empty(), "nothing arrives while held");
        session.hold().release();
        loop {
            match events.recv_blocking().expect("worker alive") {
                Event::Rows(b) => rows += b.rows(),
                Event::Error(e) => panic!("{e}"),
                Event::Idle => break,
                _ => {}
            }
        }
        assert_eq!(rows, total, "the scan finishes once released");
        assert_eq!(session.hold().state(), HoldState::Off);
    }

    #[test]
    fn skipped_job_reports_removed_and_progress_never_decreases() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::Connect(Source::Simulator));
        session.skip(2);
        session.send(Command::Scan(vec![job(1), job(2), job(3)]));
        let mut last = 0.0f32;
        let mut scanned = Vec::new();
        let mut removed = Vec::new();
        loop {
            match events.recv_blocking().expect("worker alive") {
                Event::Progress { fraction, .. } => {
                    assert!(fraction >= last, "progress went {last} -> {fraction}");
                    last = fraction;
                }
                Event::Scanned { job, info, .. } => {
                    assert_eq!(info.white_target, 16000.0);
                    assert_eq!(info.serial, "SIM0000848");
                    scanned.push(job);
                }
                Event::JobFailed { job, error } => {
                    assert_eq!(error, "removed");
                    removed.push(job);
                }
                Event::Error(e) => panic!("{e}"),
                Event::Idle => break,
                _ => {}
            }
        }
        assert_eq!(scanned, [1, 3]);
        assert_eq!(removed, [2]);
    }

    #[test]
    fn cal_policy_set_before_connecting_applies_to_scans() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::SetCalPolicy(CalPolicy {
            calibrate_every_scan: true,
            ..CalPolicy::default()
        }));
        session.send(Command::Connect(Source::Simulator));
        session.send(Command::Scan(vec![job(1), job(2)]));
        let mut reused = Vec::new();
        loop {
            match events.recv_blocking().expect("worker alive") {
                Event::Scanned { info, .. } => reused.push(info.calibration.reused),
                Event::Error(e) => panic!("{e}"),
                Event::Idle => break,
                _ => {}
            }
        }
        assert_eq!(reused, [false, false]);
    }

    #[test]
    fn default_policy_reuses_calibration_on_the_second_scan() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::Connect(Source::Simulator));
        session.send(Command::Scan(vec![job(1), job(2)]));
        let mut reused = Vec::new();
        loop {
            match events.recv_blocking().expect("worker alive") {
                Event::Scanned { info, .. } => reused.push(info.calibration.reused),
                Event::Idle => break,
                _ => {}
            }
        }
        assert_eq!(reused, [false, true]);
    }
}
