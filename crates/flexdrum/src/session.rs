//! The scanner lives on its own thread: the driver is blocking and a scan takes minutes. The UI
//! sends `Command`s and receives `Event`s. Nothing here is platform specific; the transport crate
//! picks the OS backend.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use flexdrum_imaging::image::Image;
use flextight::calib_cache::CalPolicy;
use flextight::discovery::{Candidate, ScsiSource, SimSource};
use flextight::frames::Frame;
use flextight::holders::{self, Detection};
use flextight::scanner::{Observer, ScanInfo, ScanRequest, Scanner};
use flextight::sim::{SimConfig, SimFaults, SimImage, SimSpeed};
use flextight::usage::Usage;

#[derive(Clone, Debug)]
pub enum Source {
    Simulator,
    Device(Candidate),
}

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

    /// Lets a held scan continue and holds again at the first band that takes the run to
    /// `fraction`. Without a gap in between, so a fast scan cannot slip past the next hold.
    pub fn release_to(&self, fraction: f32) {
        *self.1.lock().unwrap() = fraction;
        *self.0.0.lock().unwrap() = HoldState::Armed;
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
    /// The scanner's own usage counters and service record, or why they could not be read.
    Usage(Result<Usage, String>),
    Idle,
    Error(String),
}

#[derive(Clone)]
pub struct Session {
    commands: std::sync::mpsc::Sender<Command>,
    cancel: Arc<AtomicBool>,
    /// Queued jobs the user removed before they started.
    skipped: Arc<Mutex<HashSet<u64>>>,
    /// Jobs queued and not yet started, in the order they run (see [`Session::reorder`]).
    pending: Arc<Mutex<VecDeque<ScanJob>>>,
    /// Test hook: jobs that fail when the scanner reaches them (see [`Session::fail_job`]).
    failing: Arc<Mutex<HashSet<u64>>>,
    /// Pace of the simulator when it is the source.
    sim_speed: SimSpeed,
    /// Faults the simulator plays (unplug, stall, busy, sense errors).
    sim_faults: SimFaults,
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
        let failing: Arc<Mutex<HashSet<u64>>> = Default::default();
        let pending: Arc<Mutex<VecDeque<ScanJob>>> = Default::default();
        let worker_pending = pending.clone();
        let (worker_cancel, worker_skipped) = (cancel.clone(), skipped.clone());
        let worker_failing = failing.clone();
        let worker_speed = sim_speed.clone();
        let sim_faults = SimFaults::default();
        let worker_faults = sim_faults.clone();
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
                    worker_failing,
                    worker_pending,
                    worker_speed,
                    worker_faults,
                    worker_hold,
                )
            })
            .expect("spawn scanner thread");
        (
            Session {
                commands: tx,
                cancel,
                skipped,
                pending,
                failing,
                sim_speed,
                sim_faults,
                hold,
            },
            ev_rx,
        )
    }

    pub fn send(&self, c: Command) {
        self.cancel.store(false, Ordering::Relaxed);
        // Scan jobs wait in a shared list from here on, so they can be reordered before they
        // start; the worker is told to run whatever the list holds.
        let c = match c {
            Command::Scan(jobs) => {
                self.pending.lock().unwrap().extend(jobs);
                Command::Scan(Vec::new())
            }
            c => c,
        };
        let _ = self.commands.send(c);
    }

    /// Puts the queued jobs that have not started in the order of `ids` (ids that are not queued
    /// are ignored; queued jobs not named keep their order, after the named ones).
    pub fn reorder(&self, ids: &[u64]) {
        let mut q = self.pending.lock().unwrap();
        let mut rest: Vec<ScanJob> = q.drain(..).collect();
        for id in ids {
            if let Some(i) = rest.iter().position(|j| j.id == *id) {
                q.push_back(rest.remove(i));
            }
        }
        q.extend(rest);
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// The simulator's speed; changes apply mid-scan.
    pub fn sim_speed(&self) -> &SimSpeed {
        &self.sim_speed
    }

    /// Faults for the simulator to play, shared with every connection to it; see [`SimFaults`].
    pub fn sim_faults(&self) -> &SimFaults {
        &self.sim_faults
    }

    /// Test hook to hold a running scan mid-way; see [`ScanHold`].
    pub fn hold(&self) -> &ScanHold {
        &self.hold
    }

    /// Test hook: job `job` fails with a made-up scanner error when it starts.
    pub fn fail_job(&self, job: u64) {
        self.failing.lock().unwrap().insert(job);
    }

    /// Drops a queued job that has not started yet.
    pub fn skip(&self, job: u64) {
        self.skipped.lock().unwrap().insert(job);
    }
}

/// The image `FLEXDRUM_SIM_IMAGE` names (a 3F or TIFF), loaded once per process; None when unset
/// or unreadable (a warning is logged and the simulator keeps its test chart).
fn sim_image() -> Option<SimImage> {
    static IMAGE: std::sync::OnceLock<Option<SimImage>> = std::sync::OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let path = SimConfig::image_path_from_env()?;
            let (image, positive) = match flexdrum_imaging::workflow::open_film_pixels(&path) {
                Ok(p) => p,
                Err(e) => {
                    log::warn!(
                        "FLEXDRUM_SIM_IMAGE {}: {e}; using the test chart",
                        path.display()
                    );
                    return None;
                }
            };
            SimImage::new(image.width, image.height, Arc::new(image.data))
                .map(|i| i.with_positive(positive))
        })
        .clone()
}

fn open(source: &Source, speed: &SimSpeed, faults: &SimFaults) -> flextight::Result<Scanner> {
    match source {
        Source::Simulator => SimSource::new(SimConfig {
            image: sim_image(),
            speed: speed.clone(),
            faults: faults.clone(),
            ..SimConfig::from_env()
        })
        .candidate()
        .open(),
        Source::Device(candidate) => candidate.open(),
    }
}

// The shared handles come from `Session::start_with`; a struct for them would only rename them.
#[allow(clippy::too_many_arguments)]
fn worker(
    rx: std::sync::mpsc::Receiver<Command>,
    events: async_channel::Sender<Event>,
    cancel: Arc<AtomicBool>,
    skipped: Arc<Mutex<HashSet<u64>>>,
    failing: Arc<Mutex<HashSet<u64>>>,
    pending: Arc<Mutex<VecDeque<ScanJob>>>,
    sim_speed: SimSpeed,
    sim_faults: SimFaults,
    hold: ScanHold,
) {
    let send = |e: Event| {
        let _ = events.send_blocking(e);
    };
    // The scanner went away or stopped answering: the connection is closed (a reconnect opens
    // a fresh one, which reads the scanner's state and calibrates again) and the jobs still
    // queued fail without being tried, so they can be retried once it is back.
    let lose = |scanner: &mut Option<Scanner>,
                why: &mut Option<String>,
                watch: &mut Option<Watch>,
                last: &Option<Source>,
                e: &flextight::Error,
                what: String| {
        *scanner = None;
        log::warn!("{what}");
        *why = Some(what.clone());
        *watch = last.clone().and_then(|source| Watch::after(source, e));
        send(Event::Disconnected {
            reason: Some(what),
            watching: watch.is_some(),
        });
    };
    let connected = |s: &Scanner, source: &Source, reconnected: bool| {
        let (name, serial) = s.identity();
        if reconnected {
            log::info!("reconnected to {name} {serial}");
        }
        send(Event::Connected {
            name: name.to_owned(),
            serial: serial.to_owned(),
            firmware: s.inquiry.revision(),
            simulated: matches!(source, Source::Simulator),
            reconnected,
        });
    };
    let report_usage = |usage: flextight::Result<Usage>,
                        scanner: &mut Option<Scanner>,
                        why: &mut Option<String>,
                        watch: &mut Option<Watch>,
                        last: &Option<Source>| {
        match usage {
            Ok(u) => send(Event::Usage(Ok(u))),
            Err(e) if connection_lost(&e) => lose(
                scanner,
                why,
                watch,
                last,
                &e,
                format!("Reading the usage log failed: {e}"),
            ),
            Err(e) => {
                log::warn!("usage log: {e}");
                send(Event::Usage(Err(e.to_string())));
            }
        }
    };
    let mut scanner: Option<Scanner> = None;
    // The source last connected, and the lost one being waited for.
    let mut last: Option<Source> = None;
    let mut watch: Option<Watch> = None;
    // Why there is no connection, when it was not the user's choice: repeated when asked to
    // scan without one, so the cause stays in view.
    let mut why: Option<String> = None;
    let no_scanner = |why: &Option<String>| {
        send(Event::Error(match why {
            Some(w) => format!("No scanner connected. {w}"),
            None => "No scanner connected".into(),
        }))
    };
    let mut policy = CalPolicy::default();
    loop {
        let cmd = match &mut watch {
            None => match rx.recv() {
                Ok(c) => c,
                Err(_) => break,
            },
            Some(w) => match rx.recv_timeout(w.poll()) {
                Ok(c) => c,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let Some(found) = w.poll_once(&sim_faults) else {
                        continue;
                    };
                    match open(&found, &sim_speed, &sim_faults) {
                        Ok(mut s) => {
                            s.cal_policy = policy;
                            connected(&s, &found, true);
                            scanner = Some(s);
                            why = None;
                            last = Some(found);
                            watch = None;
                        }
                        // Still starting up (a scanner can drop off the bus once after power
                        // on); the next polls try again.
                        Err(e) => {
                            log::debug!("reconnect attempt failed: {e}");
                            w.back = 0;
                        }
                    }
                    continue;
                }
                Err(_) => break,
            },
        };
        match cmd {
            Command::Connect(source) => match open(&source, &sim_speed, &sim_faults) {
                Ok(mut s) => {
                    s.cal_policy = policy;
                    connected(&s, &source, false);
                    let usage = s.usage();
                    scanner = Some(s);
                    why = None;
                    last = Some(source);
                    watch = None;
                    report_usage(usage, &mut scanner, &mut why, &mut watch, &last);
                }
                Err(e) => {
                    let what = format!("Could not connect: {e}");
                    why = Some(what.clone());
                    send(Event::Error(what));
                }
            },
            Command::Reconnect => {
                if scanner.is_some() {
                    continue;
                }
                let Some(lost) = watch.as_ref().map(|w| w.source.clone()).or(last.clone()) else {
                    send(Event::Error("No scanner to reconnect to".into()));
                    continue;
                };
                let target = find_again(&lost, &sim_faults).unwrap_or(lost);
                match open(&target, &sim_speed, &sim_faults) {
                    Ok(mut s) => {
                        s.cal_policy = policy;
                        connected(&s, &target, true);
                        scanner = Some(s);
                        why = None;
                        last = Some(target);
                        watch = None;
                    }
                    Err(e) => {
                        let what = format!("Could not reconnect: {e}");
                        why = Some(what.clone());
                        send(Event::Error(what));
                    }
                }
            }
            Command::SetCalPolicy(p) => {
                policy = p;
                if let Some(s) = scanner.as_mut() {
                    s.cal_policy = p;
                }
            }
            Command::ReadUsage => {
                if let Some(s) = scanner.as_mut() {
                    let usage = s.usage();
                    report_usage(usage, &mut scanner, &mut why, &mut watch, &last);
                }
            }
            Command::Disconnect => {
                scanner = None;
                why = None;
                watch = None;
                send(Event::Disconnected {
                    reason: None,
                    watching: false,
                });
            }
            Command::Preview { frame, detect } => {
                let Some(s) = scanner.as_mut() else {
                    no_scanner(&why);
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
                        Err(e) if connection_lost(&e) => {
                            lose(
                                &mut scanner,
                                &mut why,
                                &mut watch,
                                &last,
                                &e,
                                format!("Reading the holder failed: {e}"),
                            );
                            send(Event::Idle);
                            continue;
                        }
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
                    Err(e) if connection_lost(&e) => lose(
                        &mut scanner,
                        &mut why,
                        &mut watch,
                        &last,
                        &e,
                        format!("Preview failed: {e}"),
                    ),
                    Err(e) => send(Event::Error(format!("Preview failed: {e}"))),
                }
                send(Event::Idle);
            }
            Command::Scan(_) => {
                let Some(s) = scanner.as_mut() else {
                    no_scanner(&why);
                    continue;
                };
                let n = pending.lock().unwrap().len().max(1) as f32;
                let mut i = 0;
                // What the drum held when the batch began, for jobs that name no holder.
                let mut baseline: Option<Detection> = None;
                loop {
                    let Some(job) = pending.lock().unwrap().pop_front() else {
                        break;
                    };
                    i += 1;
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
                    let holder_obs = Progress {
                        events: events.clone(),
                        cancel: cancel.clone(),
                        base: (i - 1) as f32 / n,
                        span: 0.0,
                    };
                    match if job.check_holder {
                        check_holder(s, &job, &mut baseline, &holder_obs)
                    } else {
                        Ok(None)
                    } {
                        Ok(None) => {}
                        Ok(Some(message)) => {
                            send(Event::HolderChanged {
                                message: message.clone(),
                                left: 1 + pending.lock().unwrap().len(),
                            });
                            let error = format!("{HOLDER_CHANGED}: {message}");
                            send(Event::JobFailed {
                                job: job.id,
                                error: error.clone(),
                            });
                            let rest: Vec<ScanJob> = pending.lock().unwrap().drain(..).collect();
                            for j in rest {
                                skipped.lock().unwrap().remove(&j.id);
                                send(Event::JobFailed {
                                    job: j.id,
                                    error: error.clone(),
                                });
                            }
                            break;
                        }
                        Err(e) if connection_lost(&e) => {
                            send(Event::JobFailed {
                                job: job.id,
                                error: e.to_string(),
                            });
                            lose(
                                &mut scanner,
                                &mut why,
                                &mut watch,
                                &last,
                                &e,
                                format!("Reading the holder failed: {e}"),
                            );
                            let rest: Vec<ScanJob> = pending.lock().unwrap().drain(..).collect();
                            for j in rest {
                                skipped.lock().unwrap().remove(&j.id);
                                send(Event::JobFailed {
                                    job: j.id,
                                    error: NOT_SCANNED.into(),
                                });
                            }
                            break;
                        }
                        // A failed read proves nothing about the holder; the scan reports a
                        // scanner that really is in trouble.
                        Err(e) => log::warn!("holder check before job {} failed: {e}", job.id),
                    }
                    send(Event::JobStarted { job: job.id });
                    if failing.lock().unwrap().remove(&job.id) {
                        send(Event::JobFailed {
                            job: job.id,
                            error: "the scanner did not respond (simulated failure)".into(),
                        });
                        continue;
                    }
                    let mut obs = Progress {
                        events: events.clone(),
                        cancel: cancel.clone(),
                        base: (i - 1) as f32 / n,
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
                        Err(e) if connection_lost(&e) => {
                            send(Event::JobFailed {
                                job: job.id,
                                error: e.to_string(),
                            });
                            lose(
                                &mut scanner,
                                &mut why,
                                &mut watch,
                                &last,
                                &e,
                                format!("Scan {} failed: {e}", job.id),
                            );
                            let rest: Vec<ScanJob> = pending.lock().unwrap().drain(..).collect();
                            for j in rest {
                                skipped.lock().unwrap().remove(&j.id);
                                send(Event::JobFailed {
                                    job: j.id,
                                    error: NOT_SCANNED.into(),
                                });
                            }
                            break;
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

/// Why queued jobs fail when the connection is lost before they start.
pub const NOT_SCANNED: &str = "not scanned: the connection to the scanner was lost";

/// Why queued jobs fail when the holder was changed before they started.
pub const HOLDER_CHANGED: &str = "not scanned: the holder changed";

/// Reads the holder before `job` and says what is wrong when it is not the one the job was
/// queued for (`None` when all is well). This is the one place a batch looks at the holder:
/// between jobs, never during a scan. A read that finds no code (a holder the strip does not
/// name) proves nothing and lets the job go on; only an empty drum or a different code stops it.
fn check_holder(
    s: &mut Scanner,
    job: &ScanJob,
    baseline: &mut Option<Detection>,
    obs: &Progress,
) -> flextight::Result<Option<String>> {
    let found = s.detect_holder(obs)?;
    if found == Detection::Unreadable {
        return Ok(None);
    }
    let expected = match job.holder {
        Some(c) => Detection::Code(c),
        None => *baseline.get_or_insert(found),
    };
    if expected == found {
        return Ok(None);
    }
    let want = match (job.holder, expected) {
        (Some(_), _) => format!("the {} holder", job.request.frame.name),
        (None, d) => describe_holder(d),
    };
    Ok(Some(format!(
        "expected {want}, found {}. Put the right holder back, then retry the failed jobs",
        describe_holder(found)
    )))
}

/// "no holder", "the 60x60 holder" or "an unknown holder (7707)".
fn describe_holder(d: Detection) -> String {
    match d {
        Detection::Empty => "no holder".into(),
        Detection::Unreadable => "a holder that could not be read".into(),
        Detection::Code(c) => match holders::holder_frame(c)
            .and_then(|id| flextight::frames::FRAMES_848.iter().find(|f| f.id == id))
        {
            Some(f) => format!("the {} holder", f.name),
            None => format!("an unknown holder ({c:04X})"),
        },
    }
}

/// The scanner is gone or wedged, or needs a power cycle: talking to it again needs a new
/// connection.
fn connection_lost(e: &flextight::Error) -> bool {
    matches!(
        e,
        flextight::Error::Disconnected(_) | flextight::Error::NotResponding(_)
    ) || e.needs_power_cycle()
}

/// How often a lost real scanner is looked for, and how many polls in a row must find it before
/// connecting: after power on a scanner can drop off the bus once more before it is usable.
const DEVICE_POLL: Duration = Duration::from_secs(2);
const DEVICE_POLLS: u32 = 2;
/// The simulator comes back at once.
const SIM_POLL: Duration = Duration::from_millis(200);

/// Waiting for a lost scanner to come back.
struct Watch {
    source: Source,
    /// It has been seen gone since the loss. A power cycle takes it off the bus, so only a
    /// scanner seen gone and then back is connected again.
    gone: bool,
    /// Polls in a row that found it back.
    back: u32,
}

impl Watch {
    /// What to wait for after losing `source` to `e`; None when the scanner must not be probed
    /// (it stopped responding) or the error is not a loss.
    fn after(source: Source, e: &flextight::Error) -> Option<Watch> {
        let gone = match e {
            flextight::Error::Disconnected(_) => true,
            e if e.needs_power_cycle() => false,
            _ => return None,
        };
        Some(Watch {
            source,
            gone,
            back: 0,
        })
    }

    fn poll(&self) -> Duration {
        match self.source {
            Source::Simulator => SIM_POLL,
            Source::Device(_) => DEVICE_POLL,
        }
    }

    /// Looks once; the scanner to connect to when it has been back long enough.
    fn poll_once(&mut self, faults: &SimFaults) -> Option<Source> {
        let Some(found) = find_again(&self.source, faults) else {
            self.gone = true;
            self.back = 0;
            return None;
        };
        if !self.gone {
            return None;
        }
        self.back += 1;
        let needed = match self.source {
            Source::Simulator => 1,
            Source::Device(_) => DEVICE_POLLS,
        };
        (self.back >= needed).then_some(found)
    }
}

/// The lost scanner, if it is there now. Probing a real scanner sends only INQUIRY.
fn find_again(lost: &Source, faults: &SimFaults) -> Option<Source> {
    match lost {
        Source::Simulator => (!faults.unplugged()).then_some(Source::Simulator),
        Source::Device(c) => {
            let found = flextight::discover(&[&ScsiSource]);
            same_scanner(c, &found.candidates).map(Source::Device)
        }
    }
}

/// The candidate that is `lost` again: the same device id, else the only one with its name (a
/// power cycle can give the device a new id).
fn same_scanner(lost: &Candidate, found: &[Candidate]) -> Option<Candidate> {
    if let Some(c) = found.iter().find(|c| c.id == lost.id) {
        return Some(c.clone());
    }
    let mut named = found.iter().filter(|c| c.name == lost.name);
    match (named.next(), named.next()) {
        (Some(c), None) => Some(c.clone()),
        _ => None,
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

    thread_local! {
        /// Events this test has received, for the failure message when one never arrives.
        static SEEN: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn kind(e: &Event) -> &'static str {
        match e {
            Event::Connected { .. } => "Connected",
            Event::Disconnected { .. } => "Disconnected",
            Event::JobStarted { .. } => "JobStarted",
            Event::JobFailed { .. } => "JobFailed",
            Event::Scanned { .. } => "Scanned",
            Event::Preview { .. } => "Preview",
            Event::Error(_) => "Error",
            Event::HolderChanged { .. } => "HolderChanged",
            Event::Idle => "Idle",
            Event::Rows(_) => "Rows",
            Event::Progress { .. } => "Progress",
            Event::HolderDetected { .. } => "HolderDetected",
            Event::Usage(_) => "Usage",
        }
    }

    /// The next event, failing the test (with the kinds seen so far) if none comes in 10 s, so a
    /// missing event cannot hang the suite.
    fn recv(events: &async_channel::Receiver<Event>) -> Event {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match events.try_recv() {
                Ok(e) => {
                    SEEN.with(|s| s.borrow_mut().push(kind(&e)));
                    return e;
                }
                Err(async_channel::TryRecvError::Closed) => panic!("the scanner thread is gone"),
                Err(async_channel::TryRecvError::Empty) if Instant::now() >= deadline => {
                    let seen = SEEN.with(|s| s.borrow().clone());
                    panic!("no event within 10 s; events so far: {seen:?}");
                }
                Err(async_channel::TryRecvError::Empty) => thread::sleep(Duration::from_millis(2)),
            }
        }
    }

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
            holder: None,
            check_holder: false,
        }
    }

    #[test]
    fn reorder_puts_named_jobs_first_in_order_and_keeps_the_rest() {
        let (session, _events) = Session::start_with(SimSpeed::new(0.0));
        session.pending.lock().unwrap().extend((1..=5).map(job));
        session.reorder(&[4, 2, 99, 1]);
        let ids: Vec<u64> = session
            .pending
            .lock()
            .unwrap()
            .iter()
            .map(|j| j.id)
            .collect();
        assert_eq!(ids, [4, 2, 1, 3, 5]);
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
            match recv(&events) {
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
            match recv(&events) {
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
            match recv(&events) {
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
            match recv(&events) {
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
            match recv(&events) {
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
            match recv(&events) {
                Event::Scanned { info, .. } => reused.push(info.calibration.reused),
                Event::Idle => break,
                _ => {}
            }
        }
        assert_eq!(reused, [false, true]);
    }

    /// Every event up to and including the next `Idle`, as short strings.
    fn until_idle(events: &async_channel::Receiver<Event>) -> Vec<String> {
        let mut out = Vec::new();
        loop {
            let e = recv(events);
            out.push(match e {
                Event::Connected {
                    reconnected: false, ..
                } => "connected".into(),
                Event::Connected { .. } => "reconnected".into(),
                Event::Disconnected { reason, watching } => format!(
                    "disconnected {reason:?}{}",
                    if watching { " watching" } else { "" }
                ),
                Event::JobStarted { job } => format!("started {job}"),
                Event::JobFailed { job, error } => format!("failed {job}: {error}"),
                Event::Scanned { job, .. } => format!("scanned {job}"),
                Event::Preview { .. } => "preview".into(),
                Event::Error(e) => format!("error {e}"),
                Event::HolderChanged { message, .. } => format!("holder {message}"),
                Event::Idle => "idle".into(),
                Event::Rows(_)
                | Event::Progress { .. }
                | Event::HolderDetected { .. }
                | Event::Usage(_) => {
                    continue;
                }
            });
            if out.last().is_some_and(|l| l == "idle") {
                return out;
            }
        }
    }

    fn job_for(id: u64, holder: Option<u16>) -> ScanJob {
        ScanJob {
            holder,
            check_holder: true,
            ..job(id)
        }
    }

    #[test]
    fn swapped_holder_stops_the_batch_before_the_next_job_and_retry_works_with_the_right_one() {
        let (session, events) = Session::start_with(SimSpeed::new(0.0));
        session.send(Command::Connect(Source::Simulator));
        // The holder comes out during job 1 and a different one goes in.
        session.sim_faults().swap_holder_after(2, Some(0x7707));
        session.send(Command::Scan(vec![
            job_for(1, Some(0x760a)),
            job_for(2, Some(0x760a)),
            job_for(3, Some(0x760a)),
        ]));
        let got = until_idle(&events);
        assert_eq!(got[..3], ["connected", "started 1", "scanned 1"], "{got:?}");
        assert!(
            got[3].starts_with("holder expected the 60x60 holder, found "),
            "{got:?}"
        );
        for id in [2, 3] {
            assert!(
                got.iter()
                    .any(|l| l.starts_with(&format!("failed {id}: {HOLDER_CHANGED}"))),
                "{got:?}"
            );
        }
        assert!(!got.iter().any(|l| l.starts_with("started 2")), "{got:?}");
        assert_eq!(got.last().unwrap(), "idle");
        // The connection stays: the right holder back and the failed jobs scan.
        session.sim_faults().swap_holder(Some(0x760a));
        session.send(Command::Scan(vec![
            job_for(4, Some(0x760a)),
            job_for(5, Some(0x760a)),
        ]));
        assert_eq!(
            until_idle(&events),
            ["started 4", "scanned 4", "started 5", "scanned 5", "idle"]
        );
    }

    #[test]
    fn a_swap_does_not_stop_a_batch_that_does_not_check() {
        let (session, events) = Session::start_with(SimSpeed::new(0.0));
        session.send(Command::Connect(Source::Simulator));
        session.sim_faults().swap_holder_after(2, None);
        session.send(Command::Scan(vec![
            ScanJob {
                holder: Some(0x760a),
                ..job(1)
            },
            ScanJob {
                holder: Some(0x760a),
                ..job(2)
            },
        ]));
        assert_eq!(
            until_idle(&events),
            [
                "connected",
                "started 1",
                "scanned 1",
                "started 2",
                "scanned 2",
                "idle"
            ]
        );
    }

    #[test]
    fn removed_holder_stops_a_batch_that_named_no_holder() {
        let (session, events) = Session::start_with(SimSpeed::new(0.0));
        session.send(Command::Connect(Source::Simulator));
        session.sim_faults().swap_holder_after(2, None);
        session.send(Command::Scan(vec![job_for(1, None), job_for(2, None)]));
        let got = until_idle(&events);
        assert_eq!(got[..3], ["connected", "started 1", "scanned 1"], "{got:?}");
        assert!(
            got[3].starts_with("holder expected the 60x60 / 60x45 holder, found no holder."),
            "{got:?}"
        );
        assert!(got[4].starts_with(&format!("failed 2: {HOLDER_CHANGED}")));
    }

    #[test]
    fn unplug_mid_batch_fails_the_job_reports_the_loss_and_recovers_after_replug() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::Connect(Source::Simulator));
        session.sim_faults().unplug_after(2);
        session.send(Command::Scan(vec![job(1), job(2), job(3)]));
        let got = until_idle(&events);
        assert_eq!(got[0], "connected");
        assert_eq!(got[1], "started 1");
        assert!(
            got[2].starts_with("failed 1: the scanner disconnected"),
            "{got:?}"
        );
        assert!(
            got[3].starts_with("disconnected Some(\"Scan 1 failed: the scanner disconnected"),
            "{got:?}"
        );
        assert_eq!(
            got[4..],
            [
                format!("failed 2: {NOT_SCANNED}"),
                format!("failed 3: {NOT_SCANNED}"),
                "idle".into()
            ]
        );
        // The thread still answers: no scanner, and connecting fails while unplugged.
        session.send(Command::Scan(vec![job(4)]));
        session.send(Command::Connect(Source::Simulator));
        session.send(Command::Disconnect);
        let next = || match recv(&events) {
            Event::Error(e) => e,
            Event::Disconnected { reason: None, .. } => "disconnected".into(),
            _ => "other".into(),
        };
        assert!(next().starts_with("No scanner connected. Scan 1 failed: the scanner"));
        let e = next();
        assert!(
            e.starts_with("Could not connect: the scanner disconnected"),
            "{e}"
        );
        assert_eq!(next(), "disconnected");
        // Plugged back in: a fresh connection scans the queued job.
        session.sim_faults().replug();
        session.send(Command::Connect(Source::Simulator));
        session.send(Command::Scan(Vec::new()));
        assert_eq!(
            until_idle(&events),
            ["connected", "started 4", "scanned 4", "idle"]
        );
    }

    #[test]
    fn unplug_at_realistic_speed_is_reported_well_within_15_s() {
        let (session, events) = Session::start_with(SimSpeed::new(SimSpeed::REALISTIC));
        session.send(Command::Connect(Source::Simulator));
        session.send(Command::Scan(vec![job(1)]));
        loop {
            match recv(&events) {
                Event::Rows(_) => break,
                Event::Idle => panic!("finished before the unplug"),
                _ => {}
            }
        }
        let pulled = Instant::now();
        session.sim_faults().unplug();
        loop {
            if let Event::Disconnected { reason, .. } = recv(&events) {
                assert!(reason.unwrap().contains("check its cable and power"));
                break;
            }
        }
        let took = pulled.elapsed();
        assert!(took < Duration::from_secs(15), "{took:?}");
        // One READ at most was in flight.
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

    #[test]
    fn a_stall_mid_scan_fails_the_job_and_drops_the_connection() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::Connect(Source::Simulator));
        session.sim_faults().stall_after(1);
        session.send(Command::Scan(vec![job(1), job(2)]));
        let got = until_idle(&events);
        assert!(
            got[2].starts_with("failed 1: the scanner stopped responding"),
            "{got:?}"
        );
        assert!(got[3].starts_with("disconnected Some("), "{got:?}");
        assert_eq!(got[4], format!("failed 2: {NOT_SCANNED}"));
    }

    #[test]
    fn a_canceled_preview_ends_idle_and_the_next_one_works() {
        let (session, events) = Session::start_with(SimSpeed::default());
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        session.send(Command::Connect(Source::Simulator));
        session.hold().arm();
        session.send(Command::Preview {
            frame,
            detect: None,
        });
        let start = Instant::now();
        while session.hold().state() != HoldState::Holding {
            assert!(start.elapsed() < Duration::from_secs(10), "never held");
            thread::sleep(Duration::from_millis(5));
        }
        session.cancel();
        assert_eq!(
            until_idle(&events),
            ["connected", "error Preview failed: canceled", "idle"]
        );
        session.send(Command::Preview {
            frame,
            detect: None,
        });
        assert_eq!(until_idle(&events), ["preview", "idle"]);
    }

    /// The next event that is not progress or rows, as `until_idle` names it.
    fn next_named(events: &async_channel::Receiver<Event>) -> String {
        loop {
            let ev = recv(events);
            if matches!(ev, Event::Rows(_) | Event::Progress { .. }) {
                continue;
            }
            let (tx, rx) = async_channel::unbounded();
            tx.send_blocking(ev).unwrap();
            tx.send_blocking(Event::Idle).unwrap();
            return until_idle(&rx).remove(0);
        }
    }

    #[test]
    fn an_unplugged_scanner_is_connected_again_when_it_comes_back() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::Connect(Source::Simulator));
        session.sim_faults().unplug_after(2);
        session.send(Command::Scan(vec![job(1)]));
        let got = until_idle(&events);
        assert!(got[3].ends_with(" watching"), "{got:?}");
        // Still out: nothing happens.
        thread::sleep(SIM_POLL * 3);
        assert!(events.is_empty());
        session.sim_faults().replug();
        assert_eq!(next_named(&events), "reconnected");
        session.send(Command::Scan(vec![job(2)]));
        assert_eq!(until_idle(&events), ["started 2", "scanned 2", "idle"]);
    }

    #[test]
    fn a_hardware_sense_error_fails_the_job_and_reconnects_after_a_power_cycle() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::Connect(Source::Simulator));
        session.sim_faults().sense(Some(0x28), &[0x0400]);
        session.send(Command::Scan(vec![job(1), job(2)]));
        let got = until_idle(&events);
        assert!(
            got[2].starts_with("failed 1: FPGA - hardware error (scanner error 0400). Turn the"),
            "{got:?}"
        );
        assert!(got[3].ends_with(" watching"), "{got:?}");
        assert_eq!(got[4], format!("failed 2: {NOT_SCANNED}"));
        // The scanner is still on: it is not taken back until it has been off.
        thread::sleep(SIM_POLL * 3);
        assert!(events.is_empty());
        session.sim_faults().unplug();
        thread::sleep(SIM_POLL * 2);
        session.sim_faults().replug();
        assert_eq!(next_named(&events), "reconnected");
    }

    #[test]
    fn other_sense_errors_fail_only_their_job_with_what_to_do() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::Connect(Source::Simulator));
        session.sim_faults().sense(Some(0xF0), &[0x0931]);
        session.send(Command::Scan(vec![job(1), job(2)]));
        let got = until_idle(&events);
        assert!(
            got[2].starts_with("failed 1: Switch error (scanner error 0931). Carefully remove"),
            "{got:?}"
        );
        assert_eq!(got[3..], ["started 2", "scanned 2", "idle"]);
    }

    #[test]
    fn a_stalled_scanner_waits_for_reconnect_after_its_power_cycle() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::Connect(Source::Simulator));
        session.sim_faults().stall_after(1);
        session.send(Command::Scan(vec![job(1)]));
        let got = until_idle(&events);
        assert!(
            got[3].starts_with("disconnected Some(") && !got[3].ends_with(" watching"),
            "{got:?}"
        );
        // Turned off and on: nothing probes it until asked.
        session.sim_faults().replug();
        thread::sleep(SIM_POLL * 3);
        assert!(events.is_empty());
        session.send(Command::Reconnect);
        assert_eq!(next_named(&events), "reconnected");
    }

    #[test]
    fn reconnect_while_still_unplugged_says_so_and_keeps_waiting() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::Reconnect);
        assert_eq!(next_named(&events), "error No scanner to reconnect to");
        session.send(Command::Connect(Source::Simulator));
        assert_eq!(next_named(&events), "connected");
        // Connecting reads the usage log next; unplugging before that read finishes would lose
        // the connection there, and the Preview would find no scanner and never send Idle.
        while !matches!(recv(&events), Event::Usage(_)) {}
        session.sim_faults().unplug();
        session.send(Command::Preview {
            frame: FRAMES_848[0],
            detect: None,
        });
        let got = until_idle(&events);
        assert!(got[0].ends_with(" watching"), "{got:?}");
        session.send(Command::Reconnect);
        assert!(next_named(&events).starts_with("error Could not reconnect: the scanner"));
        session.sim_faults().replug();
        assert_eq!(next_named(&events), "reconnected");
    }

    #[test]
    fn the_same_scanner_is_found_by_id_or_by_its_unique_name() {
        let cand = |name: &str, id: &str| {
            Candidate::new(flextight::model::Model::F848, name, id, false, || {
                Err(flextight::Error::Canceled)
            })
        };
        let lost = cand("Imacon Flextight 848", "0x10");
        let pick = |found: &[Candidate]| same_scanner(&lost, found).map(|c| c.id);
        assert_eq!(pick(&[]), None);
        assert_eq!(
            pick(&[cand("Imacon Flextight 848", "0x22")]),
            Some("0x22".into())
        );
        assert_eq!(
            pick(&[
                cand("Imacon Flextight 848", "0x22"),
                cand("Imacon Flextight 848", "0x10")
            ]),
            Some("0x10".into())
        );
        // Two others with its name: not guessed.
        assert_eq!(
            pick(&[
                cand("Imacon Flextight 848", "0x22"),
                cand("Imacon Flextight 848", "0x23")
            ]),
            None
        );
        assert_eq!(pick(&[cand("Imacon Flextight X5", "0x24")]), None);
    }
}
