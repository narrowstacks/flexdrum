//! The scanner lives on its own thread: the driver is blocking and a scan takes minutes. The UI
//! sends `Command`s and receives `Event`s. Nothing here is platform specific; the transport crate
//! picks the OS backend.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use flexdrum_imaging::image::Image;
use flextight::calib_cache::CalPolicy;
use flextight::discovery::{Candidate, ScsiSource, SimSource};
use flextight::firmware::{Kit, import};
use flextight::frames::Frame;
use flextight::holders::{self, Detection};
use flextight::model::{Model, Protocol};
use flextight::scanner::{Acquired, Observer, ScanFailure, ScanInfo, ScanRequest, Scanner};
use flextight::sim::{SimConfig, SimFaults, SimImage, SimSpeed};

use crate::remote::ClientId;
use crate::remote::client::Link;
use crate::remote::wire::ToHost;
use crate::{
    Command, Event, HolderMismatch, JobFailure, LiveTarget, Lost, RowBand, ScanJob, Source, Step,
    StepError,
};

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

    /// Whether a band that takes the run to `done` (0..1) would be held.
    fn due(&self, done: f32) -> bool {
        let s = self.0.0.lock().unwrap();
        *s == HoldState::Armed && done >= *self.1.lock().unwrap()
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
    /// The session's own event queue, which a scanner host's events join.
    events: async_channel::Sender<Event>,
    /// The connection to a scanner host while one is the scanner.
    remote: Arc<Mutex<Option<Link>>>,
    /// Who this session is to scanner hosts, across its connections.
    client: ClientId,
    /// A local scanner is connected or waited for.
    local: Arc<AtomicBool>,
}

struct Progress {
    events: async_channel::Sender<Event>,
    cancel: Arc<AtomicBool>,
    /// The batch job scanning, and its name, for [`Event::JobScanning`].
    job: Option<(u64, String)>,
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

    fn started(&mut self, info: &ScanInfo) {
        if let Some((job, name)) = &self.job {
            let _ = self.events.send_blocking(Event::JobScanning {
                job: *job,
                name: name.clone(),
                info: info.clone(),
            });
        }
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
        let links = Links {
            events: ev_tx.clone(),
            cancel: Arc::default(),
            skipped: Arc::default(),
            failing: Arc::default(),
            pending: Arc::default(),
            hold: ScanHold::default(),
            active: Arc::default(),
        };
        let session = Session {
            commands: tx,
            cancel: links.cancel.clone(),
            skipped: links.skipped.clone(),
            pending: links.pending.clone(),
            failing: links.failing.clone(),
            sim_speed: sim_speed.clone(),
            sim_faults: SimFaults::default(),
            hold: links.hold.clone(),
            events: ev_tx,
            remote: Arc::default(),
            client: ClientId::generate(),
            local: links.active.clone(),
        };
        let worker = Worker::new(links, sim_speed, session.sim_faults.clone());
        thread::Builder::new()
            .name("scanner".into())
            .spawn(move || worker.run(rx))
            .expect("spawn scanner thread");
        (session, ev_rx)
    }

    pub fn send(&self, c: Command) {
        self.cancel.store(false, Ordering::Relaxed);
        if let Some(c) = self.send_remote(c) {
            self.queue(c);
        }
    }

    /// Hands `c` to the scanner host when one is the scanner (or is being connected); gives it
    /// back for the local scanner otherwise.
    fn send_remote(&self, c: Command) -> Option<Command> {
        let mut remote = self.remote.lock().unwrap();
        if remote.as_ref().is_some_and(Link::closed) {
            *remote = None;
        }
        match c {
            Command::Connect(Source::Remote(host)) => {
                if let Some(old) = remote.take() {
                    old.close();
                }
                // A local scanner lets go first, so only one is connected.
                if self.local.load(Ordering::Relaxed) {
                    let _ = self.commands.send(Command::Disconnect);
                }
                let link = Link::open(host, self.client, self.events.clone(), false);
                link.call(ToHost::Connect);
                *remote = Some(link);
                None
            }
            Command::Connect(source) => {
                if let Some(old) = remote.take() {
                    old.close();
                }
                Some(Command::Connect(source))
            }
            c @ (Command::SetStateBackups(_)
            | Command::SetFirmwareRoot(_)
            | Command::SetRecordings(_)) => Some(c),
            c => {
                let Some(link) = remote.as_ref() else {
                    return Some(c);
                };
                if matches!(c, Command::Reconnect) && link.lost() {
                    let link =
                        Link::open(link.host().clone(), self.client, self.events.clone(), true);
                    link.call(ToHost::Connect);
                    *remote = Some(link);
                } else {
                    link.command(c);
                }
                None
            }
        }
    }

    /// Sends a call to the scanner host when one is the scanner; false otherwise.
    fn call_remote(&self, r: ToHost) -> bool {
        match self.remote.lock().unwrap().as_ref() {
            Some(link) if !link.closed() => {
                link.call(r);
                true
            }
            _ => false,
        }
    }

    /// Sends a firmware set (`files`, imported from `source`) to the scanner host; false when
    /// no host is the scanner. The answer is an [`Event::HostFirmware`] or an [`Event::Error`]
    /// of [`Step::SendFirmware`].
    pub fn send_firmware(
        &self,
        source: &str,
        files: &[(flextight::firmware::import::Role, Vec<u8>)],
    ) -> bool {
        match self.remote.lock().unwrap().as_ref() {
            Some(link) if !link.closed() => {
                link.send_firmware(source, files);
                true
            }
            _ => false,
        }
    }

    /// Whether a scanner host is the scanner (connected, connecting or lost).
    pub fn is_remote(&self) -> bool {
        self.remote
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|l| !l.closed())
    }

    /// The hardware address of the scanner host in use, when it said one: to wake it with later.
    pub fn host_mac(&self) -> Option<crate::remote::wake::Mac> {
        self.remote.lock().unwrap().as_ref()?.host_mac()
    }

    /// Test hook: cuts the connection to the scanner host as a network failure would.
    pub fn sever_remote(&self) {
        if let Some(link) = self.remote.lock().unwrap().as_ref() {
            link.sever();
        }
    }

    /// Sends `c` to the local scanner thread, leaving a cancel in force (the host cancels a
    /// client's run and then disconnects).
    pub(crate) fn queue(&self, c: Command) {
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

    /// Drops the queued jobs that have not started, without failing them (the scanner host,
    /// whose client failed them already when its connection dropped).
    pub(crate) fn drop_queued(&self) {
        self.pending.lock().unwrap().clear();
    }

    /// Puts the queued jobs that have not started in the order of `ids` (ids that are not queued
    /// are ignored; queued jobs not named keep their order, after the named ones).
    pub fn reorder(&self, ids: &[u64]) {
        if self.call_remote(ToHost::Reorder(ids.to_vec())) {
            return;
        }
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
        self.call_remote(ToHost::Cancel);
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
        if self.call_remote(ToHost::Skip(job)) {
            return;
        }
        self.skipped.lock().unwrap().insert(job);
    }
}

/// Decodes a 3F or TIFF for the simulator to scan: the [`flextight::sim::ImageLoader`] the app
/// and `flexctl` pass to [`SimConfig::from_env`].
pub fn load_sim_image(path: &std::path::Path) -> Result<SimImage, String> {
    let (image, positive) =
        flexdrum_imaging::workflow::open_film_pixels(path).map_err(|e| e.to_string())?;
    SimImage::new(image.width, image.height, Arc::new(image.data))
        .map(|i| i.with_positive(positive))
        .ok_or_else(|| "empty image".into())
}

/// The simulator as the environment sets it up, read (and its image decoded) once per process.
fn sim_env() -> &'static SimConfig {
    static CONFIG: std::sync::OnceLock<SimConfig> = std::sync::OnceLock::new();
    CONFIG.get_or_init(|| SimConfig::from_env(SimSpeed::REALISTIC, Some(load_sim_image)))
}

/// The model `FLEXDRUM_SIM_MODEL` names, else the 848: the simulator of a scanner host, and of an
/// app started for a test.
pub fn sim_model() -> Model {
    sim_env().model
}

/// Opens `source`. A scanner that takes its firmware at power-on gets the one stored in
/// `firmware` first; `obs` hears how far that is. With `recordings`, every command goes into a new
/// folder there ([`Command::SetRecordings`]).
fn open(
    source: &Source,
    speed: &SimSpeed,
    faults: &SimFaults,
    firmware: Option<&Path>,
    recordings: Option<&Path>,
    obs: &mut dyn Observer,
) -> flextight::Result<Scanner> {
    let connect = |c: &Candidate| match recordings {
        None => c.open(),
        Some(root) => {
            let dir = recording_dir(root, unix_now());
            log::info!("recording the scanner's commands into {}", dir.display());
            c.open_recorded(&dir, "Flexdrum")
        }
    };
    let mut s = match source {
        Source::Simulator(model) => connect(
            &SimSource::new(SimConfig {
                model: *model,
                speed: speed.clone(),
                faults: faults.clone(),
                ..sim_env().clone()
            })
            .candidate(),
        ),
        Source::Device(candidate) => connect(candidate),
        // The session sends these to the host; the scanner thread never sees them.
        Source::Remote(host) => Err(flextight::Error::Protocol(format!(
            "{host:?} is not a local scanner"
        ))),
    }?;
    if s.needs_code() {
        let code = power_on_code(s.model, matches!(source, Source::Simulator(_)), firmware)?;
        s.load_code(&code, obs)?;
    }
    Ok(s)
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// A folder in `root` that does not exist yet, named for the time `now` (Unix seconds).
fn recording_dir(root: &Path, now: i64) -> std::path::PathBuf {
    let stamp = flextight::state::stamp(now);
    let first = root.join(&stamp);
    std::iter::once(first)
        .chain((2..).map(|n| root.join(format!("{stamp}-{n}"))))
        .find(|p| !p.exists())
        .unwrap_or_else(|| root.join(stamp))
}

/// `what` was lost while the scanner worked with the film holder pulled in, so a scanner that
/// stayed on still holds it.
fn holds_film(what: &Lost) -> bool {
    match what {
        Lost::Scan { .. } => true,
        Lost::Step { during, .. } => matches!(
            during,
            Step::HolderRead | Step::Preview | Step::CheckFocus | Step::Detail
        ),
        Lost::HostLink { .. } => false,
    }
}

/// The firmware `model` takes at power-on: the imported file. A simulator runs none, so it gets a
/// made-up one and works without an import.
fn power_on_code(
    model: Model,
    simulated: bool,
    firmware: Option<&Path>,
) -> flextight::Result<Vec<u8>> {
    if simulated {
        return Ok(import::synthetic_microcode(Kit::of(model)));
    }
    let root = firmware.ok_or_else(|| {
        flextight::Error::Firmware(format!(
            "the {} needs its firmware at each start; import it from FlexColor first",
            model.name()
        ))
    })?;
    import::load_microcode(root, model)
}

/// The handles the scanner thread shares with [`Session`].
struct Links {
    events: async_channel::Sender<Event>,
    cancel: Arc<AtomicBool>,
    skipped: Arc<Mutex<HashSet<u64>>>,
    failing: Arc<Mutex<HashSet<u64>>>,
    pending: Arc<Mutex<VecDeque<ScanJob>>>,
    hold: ScanHold,
    /// A local scanner is connected or waited for.
    active: Arc<AtomicBool>,
}

impl Links {
    fn send(&self, e: Event) {
        let _ = self.events.send_blocking(e);
    }

    /// An observer mapping one step's 0..1 into `base..base + span` of the run.
    fn progress(&self, base: f32, span: f32) -> Progress {
        Progress {
            events: self.events.clone(),
            cancel: self.cancel.clone(),
            job: None,
            base,
            span,
        }
    }

    /// Fails every job still queued with `error`, without trying it.
    fn fail_queued(&self, error: &dyn Fn() -> JobFailure) {
        let rest: Vec<ScanJob> = self.pending.lock().unwrap().drain(..).collect();
        for j in rest {
            self.skipped.lock().unwrap().remove(&j.id);
            self.send(Event::JobFailed {
                job: j.id,
                error: error(),
            });
        }
    }

    /// Runs one batch job, its share of the run being `base..base + span`: the scan, or why it
    /// failed. Sends [`Event::JobStarted`] once the job reaches the scanner.
    fn run_job(
        &self,
        s: &mut Scanner,
        job: &ScanJob,
        base: f32,
        span: f32,
        baseline: &mut Option<Detection>,
    ) -> Result<Acquired, JobError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(JobError::Canceled);
        }
        if self.skipped.lock().unwrap().remove(&job.id) {
            return Err(JobError::Removed);
        }
        if job.check_holder {
            match check_holder(s, job, baseline, &self.progress(base, 0.0)) {
                Ok(None) => {}
                Ok(Some(mismatch)) => return Err(JobError::HolderChanged(mismatch)),
                Err(e) if e.connection_lost() => {
                    let what = Lost::Step {
                        during: Step::HolderRead,
                        error: e.to_string(),
                    };
                    return Err(JobError::Lost {
                        error: e,
                        what,
                        partial: None,
                    });
                }
                // A failed read proves nothing about the holder; the scan reports a scanner
                // that really is in trouble.
                Err(e) => log::warn!("holder check before job {} failed: {e}", job.id),
            }
        }
        self.send(Event::JobStarted { job: job.id });
        if self.failing.lock().unwrap().remove(&job.id) {
            return Err(JobError::Simulated);
        }
        let mut obs = Progress {
            job: Some((job.id, job.name.clone())),
            ..self.progress(base, span)
        };
        acquire_live(
            s,
            &job.request,
            &mut obs,
            LiveTarget::Job(job.id),
            &self.events,
            &self.hold,
        )
        .map_err(|f| {
            if f.error.connection_lost() {
                let what = Lost::Scan {
                    job: job.id,
                    error: f.error.to_string(),
                };
                JobError::Lost {
                    error: f.error,
                    what,
                    partial: f.partial,
                }
            } else {
                JobError::Scanner(f.error)
            }
        })
    }
}

/// Why a batch job was not scanned.
#[derive(Debug)]
enum JobError {
    Canceled,
    /// The user removed it from the queue before it started.
    Removed,
    /// The holder in the scanner is not the one the job was queued for: what was expected and
    /// found.
    HolderChanged(HolderMismatch),
    /// The connection was lost; `what` says during which step, `partial` holds the rows read
    /// before it was (None when the image read had not begun).
    Lost {
        error: flextight::Error,
        what: Lost,
        partial: Option<Box<Acquired>>,
    },
    /// The test hook [`Session::fail_job`].
    Simulated,
    Scanner(flextight::Error),
}

impl JobError {
    /// The job's [`Event::JobFailed`] failure.
    fn failure(self) -> JobFailure {
        match self {
            JobError::Canceled => JobFailure::Canceled,
            JobError::Removed => JobFailure::Removed,
            JobError::HolderChanged(m) => JobFailure::HolderChanged {
                message: m.english(),
                mismatch: Some(m),
            },
            JobError::Lost { error, .. } | JobError::Scanner(error) => error.into(),
            JobError::Simulated => {
                JobFailure::Scanner(flextight::Error::NotResponding("simulated".into()))
            }
        }
    }

    /// What each job still queued fails with; None when the batch goes on.
    fn queued(&self) -> Option<Box<dyn Fn() -> JobFailure>> {
        match self {
            JobError::HolderChanged(m) => {
                let m = m.clone();
                Some(Box::new(move || JobFailure::HolderChanged {
                    message: m.english(),
                    mismatch: Some(m.clone()),
                }))
            }
            JobError::Lost { .. } => Some(Box::new(|| JobFailure::NotScanned)),
            _ => None,
        }
    }
}

/// The scanner thread: the connection and what it waits for, driven one [`Command`] at a time.
struct Worker {
    links: Links,
    sim_speed: SimSpeed,
    sim_faults: SimFaults,
    scanner: Option<Scanner>,
    /// The source last connected.
    last: Option<Source>,
    /// The lost scanner being waited for.
    watch: Option<Watch>,
    /// Why there is no connection, when it was not the user's choice: repeated when asked to
    /// scan without one, so the cause stays in view.
    why: Option<Lost>,
    policy: CalPolicy,
    /// Where scanner state backups go ([`Command::SetStateBackups`]).
    state_backups: Option<std::path::PathBuf>,
    /// Where the imported scanner firmware is ([`Command::SetFirmwareRoot`]).
    firmware: Option<std::path::PathBuf>,
    /// Where connections record their commands ([`Command::SetRecordings`]).
    recordings: Option<std::path::PathBuf>,
    /// The scanner that was lost in the middle of its work, so it may still hold the film holder
    /// ([`Scanner::end_interrupted`]). Kept until it is connected again, whatever else is
    /// connected meanwhile.
    interrupted: Option<Source>,
}

impl Worker {
    fn new(links: Links, sim_speed: SimSpeed, sim_faults: SimFaults) -> Worker {
        Worker {
            links,
            sim_speed,
            sim_faults,
            scanner: None,
            last: None,
            watch: None,
            why: None,
            policy: CalPolicy::default(),
            state_backups: None,
            firmware: None,
            recordings: None,
            interrupted: None,
        }
    }

    /// Runs commands until the [`Session`] is dropped.
    fn run(mut self, rx: std::sync::mpsc::Receiver<Command>) {
        while let Some(cmd) = self.next_command(&rx) {
            self.handle(cmd);
            self.note_active();
        }
    }

    /// Tells the session whether a local scanner is connected or waited for.
    fn note_active(&self) {
        let active = self.scanner.is_some() || self.watch.is_some();
        self.links.active.store(active, Ordering::Relaxed);
    }

    /// The next command; while a lost scanner is watched for, looks for it between commands.
    /// None when the session is gone.
    fn next_command(&mut self, rx: &std::sync::mpsc::Receiver<Command>) -> Option<Command> {
        loop {
            let Some(w) = &self.watch else {
                return rx.recv().ok();
            };
            match rx.recv_timeout(w.poll()) {
                Ok(c) => return Some(c),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    self.poll_watch();
                    self.note_active();
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    fn handle(&mut self, cmd: Command) {
        match cmd {
            Command::Connect(source) => self.connect(source),
            Command::Reconnect => self.reconnect(),
            Command::SetCalPolicy(p) => {
                self.policy = p;
                if let Some(s) = self.scanner.as_mut() {
                    s.cal_policy = p;
                }
            }
            Command::SetStateBackups(dir) => self.state_backups = dir,
            Command::SetFirmwareRoot(dir) => self.firmware = dir,
            Command::SetRecordings(dir) => self.recordings = dir,
            Command::ReadUsage => self.read_usage(),
            Command::Disconnect => {
                self.scanner = None;
                self.why = None;
                self.watch = None;
                self.links.send(Event::Disconnected {
                    reason: None,
                    watching: false,
                    lost: None,
                });
            }
            Command::Preview { .. } if self.scanner.is_none() => self.no_scanner(Step::Preview),
            Command::Preview { frame, detect } => {
                self.preview(frame, detect);
                self.links.send(Event::Idle);
            }
            Command::Scan(_) => self.scan(),
            Command::CheckFocus(_) if self.scanner.is_none() => self.no_scanner(Step::CheckFocus),
            Command::CheckFocus(req) => {
                self.check_focus(&req);
                self.links.send(Event::Idle);
            }
            Command::Detail(_) if self.scanner.is_none() => self.no_scanner(Step::Detail),
            Command::Detail(req) => {
                self.detail(&req);
                self.links.send(Event::Idle);
            }
        }
    }

    /// Scans `req` for the Detail view and hands the pixels back instead of making a document.
    /// The caller checks for a connection first and sends Idle after.
    fn detail(&mut self, req: &ScanRequest) {
        let Some(s) = self.scanner.as_mut() else {
            return;
        };
        let mut obs = self.links.progress(0.0, 1.0);
        let links = &self.links;
        match acquire_live(
            s,
            req,
            &mut obs,
            LiveTarget::Detail,
            &links.events,
            &links.hold,
        )
        .map_err(|f| f.error)
        {
            Ok(a) => {
                let image = Image::from_interleaved(a.width as usize, a.data);
                self.links.send(Event::Detail {
                    image,
                    info: a.info,
                });
            }
            Err(e) => self.fail(Step::Detail, e),
        }
    }

    /// Sweeps the focus for `req` without scanning. The caller checks for a connection first
    /// and sends Idle after.
    fn check_focus(&mut self, req: &ScanRequest) {
        let Some(s) = self.scanner.as_mut() else {
            return;
        };
        let mut obs = self.links.progress(0.0, 1.0);
        match s.check_focus(req, &mut obs) {
            Ok(sweep) => self.links.send(Event::FocusChecked(sweep)),
            Err(e) => self.fail(Step::CheckFocus, e),
        }
    }

    /// Takes `s`, opened from `source`, as the connection and says so.
    fn attach(&mut self, mut s: Scanner, source: Source, reconnected: bool) {
        s.cal_policy = self.policy;
        let (name, serial) = s.identity();
        if reconnected {
            log::info!("reconnected to {name} {serial}");
        }
        self.links.send(Event::Connected {
            name: name.to_owned(),
            serial: serial.to_owned(),
            firmware: s.inquiry.revision(),
            simulated: matches!(source, Source::Simulator(_)),
            reconnected,
            model: Some(s.model),
        });
        self.scanner = Some(s);
        self.why = None;
        if self.is_interrupted(&source) {
            self.interrupted = None;
        }
        self.last = Some(source);
        self.watch = None;
    }

    fn is_interrupted(&self, source: &Source) -> bool {
        self.interrupted
            .as_ref()
            .is_some_and(|i| same_source(i, source))
    }

    /// Opens `source`. The scanner whose work a lost connection cut off returns the film holder
    /// first; when it cannot, the connection goes on, and the user takes the holder out.
    fn open(&self, source: &Source) -> flextight::Result<Scanner> {
        let mut s = self.open_only(source)?;
        if self.is_interrupted(source) {
            match s.end_interrupted() {
                Ok(()) => log::info!("stopped the scan that the lost connection cut off"),
                Err(e) if e.is_disconnect() => return Err(e),
                Err(e) => log::warn!("could not return the film holder: {e}"),
            }
        }
        Ok(s)
    }

    fn open_only(&self, source: &Source) -> flextight::Result<Scanner> {
        open(
            source,
            &self.sim_speed,
            &self.sim_faults,
            self.firmware.as_deref(),
            self.recordings.as_deref(),
            &mut self.links.progress(0.0, 1.0),
        )
    }

    fn connect(&mut self, source: Source) {
        // The simulator has no state of its own worth keeping.
        let real = !matches!(source, Source::Simulator(_));
        match self.open(&source) {
            Ok(s) => {
                self.attach(s, source, false);
                self.read_usage();
                if real {
                    self.back_up_state();
                }
            }
            Err(e) => {
                self.why = Some(Lost::Step {
                    during: Step::Connect,
                    error: e.to_string(),
                });
                let error = StepError::Scanner(e);
                self.links.send(Event::Error {
                    during: Step::Connect,
                    error,
                });
            }
        }
    }

    /// Connects again now to the scanner whose connection was lost.
    fn reconnect(&mut self) {
        if self.scanner.is_some() {
            return;
        }
        let lost = self
            .watch
            .as_ref()
            .map(|w| w.source.clone())
            .or(self.last.clone());
        let Some(lost) = lost else {
            self.links.send(Event::Error {
                during: Step::Reconnect,
                error: StepError::NothingToReconnect,
            });
            return;
        };
        let target = find_again(&lost, &self.sim_faults).unwrap_or(lost);
        match self.open(&target) {
            Ok(s) => self.attach(s, target, true),
            Err(e) => {
                self.why = Some(Lost::Step {
                    during: Step::Reconnect,
                    error: e.to_string(),
                });
                let error = StepError::Scanner(e);
                self.links.send(Event::Error {
                    during: Step::Reconnect,
                    error,
                });
            }
        }
    }

    /// One look for the watched scanner; connects when it has been back long enough.
    fn poll_watch(&mut self) {
        let Some(w) = self.watch.as_mut() else {
            return;
        };
        let Some(found) = w.poll_once(&self.sim_faults) else {
            return;
        };
        // The cancel of an earlier scan does not stop this.
        self.links.cancel.store(false, Ordering::Relaxed);
        match self.open(&found) {
            Ok(s) => self.attach(s, found, true),
            // Still starting up (a scanner can drop off the bus once after power on); the next
            // polls try again.
            Err(e) => {
                log::debug!("reconnect attempt failed: {e}");
                if let Some(w) = self.watch.as_mut() {
                    w.back = 0;
                }
            }
        }
    }

    /// The scanner went away or stopped answering: the connection is closed (a reconnect opens
    /// a fresh one, which reads the scanner's state and calibrates again).
    fn lose(&mut self, e: &flextight::Error, what: Lost) {
        let watch = self.last.clone().and_then(|source| Watch::after(source, e));
        self.lost(watch, what);
    }

    /// [`Worker::lose`], with the watch for the scanner already worked out.
    fn lost(&mut self, watch: Option<Watch>, what: Lost) {
        self.scanner = None;
        log::warn!("{what}");
        if holds_film(&what) {
            self.interrupted = self.last.clone();
        }
        self.why = Some(what.clone());
        self.watch = watch;
        self.links.send(Event::Disconnected {
            reason: Some(what.to_string()),
            watching: self.watch.is_some(),
            lost: Some(what),
        });
    }

    /// Step `during` failed with `e`: drops the connection when it was lost, else reports it.
    fn fail(&mut self, during: Step, e: flextight::Error) {
        if e.connection_lost() {
            let what = Lost::Step {
                during,
                error: e.to_string(),
            };
            return self.lose(&e, what);
        }
        let error = StepError::Scanner(e);
        self.links.send(Event::Error { during, error })
    }

    fn no_scanner(&self, during: Step) {
        self.links.send(Event::Error {
            during,
            error: StepError::NoScanner {
                why: self.why.as_ref().map(Lost::to_string),
                lost: self.why.clone(),
            },
        });
    }

    /// Keeps a backup of the scanner's state, read-only, and logs what changed since the last
    /// one (docs/roadmap/scanner-state-backup.md).
    fn back_up_state(&mut self) {
        let (Some(root), Some(s)) = (self.state_backups.clone(), self.scanner.as_mut()) else {
            return;
        };
        match flextight::state::back_up(s, &root, unix_now()) {
            Ok(kept) => {
                if let Some(p) = &kept.written {
                    log::info!("scanner state backed up to {}", p.display());
                }
                for c in &kept.changes {
                    log::warn!("scanner state changed since the last backup: {c}");
                }
            }
            Err(e) => log::warn!("could not back up the scanner state: {e}"),
        }
    }

    fn read_usage(&mut self) {
        let Some(s) = self.scanner.as_mut() else {
            return;
        };
        match s.usage() {
            Ok(u) => self.links.send(Event::Usage(Ok(u))),
            Err(e) if e.connection_lost() => {
                let what = Lost::Step {
                    during: Step::ReadUsage,
                    error: e.to_string(),
                };
                self.lose(&e, what)
            }
            Err(e) => {
                log::warn!("usage log: {e}");
                self.links.send(Event::Usage(Err(e.to_string())));
            }
        }
    }

    /// Previews `frame`, or with `detect` the holder the drum holds. The caller checks for a
    /// connection first and sends Idle after.
    fn preview(&mut self, frame: Frame, detect: Option<Vec<(u16, Frame)>>) {
        let Some(s) = self.scanner.as_mut() else {
            return;
        };
        let mut frame = frame;
        if let Some(custom) = detect {
            self.links.send(Event::Progress {
                fraction: 0.0,
                message: "Reading holder".into(),
            });
            let detection = match s.detect_holder(&self.links.progress(0.0, 0.0)) {
                Ok(d) => d,
                Err(e) => return self.fail(Step::HolderRead, e),
            };
            let found = holders::resolve_for(s.model, &detection, &custom);
            self.links.send(Event::HolderDetected {
                detection,
                frame: found,
            });
            match found {
                Some(f) => frame = f,
                None => return,
            }
        }
        let mut req = ScanRequest::whole_frame(frame);
        req.preview = true;
        let mut obs = self.links.progress(0.0, 1.0);
        let links = &self.links;
        match acquire_live(
            s,
            &req,
            &mut obs,
            LiveTarget::Preview,
            &links.events,
            &links.hold,
        )
        .map_err(|f| f.error)
        {
            Ok(a) => {
                let image = Image::from_interleaved(a.width as usize, a.data);
                self.links.send(Event::Preview {
                    image,
                    info: a.info,
                });
            }
            Err(e) => self.fail(Step::Preview, e),
        }
    }

    /// Runs the queued jobs in turn. A lost connection or a changed holder ends the batch: the
    /// jobs still queued fail without being tried, so they can be retried later.
    fn scan(&mut self) {
        let Some(s) = self.scanner.as_mut() else {
            self.no_scanner(Step::Scan);
            return;
        };
        let n = self.links.pending.lock().unwrap().len().max(1) as f32;
        let mut i = 0;
        // What the drum held when the batch began, for jobs that name no holder.
        let mut baseline: Option<Detection> = None;
        loop {
            let Some(job) = self.links.pending.lock().unwrap().pop_front() else {
                break;
            };
            i += 1;
            let base = (i - 1) as f32 / n;
            let mut err = match self.links.run_job(s, &job, base, 1.0 / n, &mut baseline) {
                Ok(a) => {
                    let image = Image::from_interleaved(a.width as usize, a.data);
                    self.links.send(Event::Scanned {
                        job: job.id,
                        name: job.name,
                        image,
                        info: a.info,
                    });
                    continue;
                }
                Err(err) => err,
            };
            if let JobError::Lost { partial, .. } = &mut err
                && let Some(a) = partial.take()
            {
                let a = *a;
                let rows = a.height() as u32;
                self.links.send(Event::Partial {
                    job: job.id,
                    name: job.name.clone(),
                    image: Image::from_interleaved(a.width as usize, a.data),
                    info: a.info,
                    rows,
                });
            }
            if let JobError::HolderChanged(m) = &err {
                self.links.send(Event::HolderChanged {
                    message: m.english(),
                    left: 1 + self.links.pending.lock().unwrap().len(),
                    mismatch: Some(m.clone()),
                });
            }
            let queued = err.queued();
            let lost = match &err {
                JobError::Lost { error, what, .. } => Some((
                    self.last.clone().and_then(|s| Watch::after(s, error)),
                    what.clone(),
                )),
                _ => None,
            };
            self.links.send(Event::JobFailed {
                job: job.id,
                error: err.failure(),
            });
            let Some(queued) = queued else {
                continue;
            };
            if let Some((watch, what)) = lost {
                self.lost(watch, what);
            }
            self.links.fail_queued(&*queued);
            break;
        }
        self.links.send(Event::Idle);
    }
}

/// Reads the holder before `job` and says what is wrong when it is not the one the job was
/// queued for (`None` when all is well). This is the one place a batch looks at the holder:
/// between jobs, never during a scan. A read that finds no code (a holder the strip does not
/// name) proves nothing and lets the job go on; only an empty drum or a different code stops it.
fn check_holder(
    s: &mut Scanner,
    job: &ScanJob,
    baseline: &mut Option<Detection>,
    obs: &Progress,
) -> flextight::Result<Option<HolderMismatch>> {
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
    Ok(Some(HolderMismatch {
        expected,
        found,
        frame: job.holder.map(|_| job.request.frame.name.to_string()),
    }))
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
            Source::Simulator(_) => SIM_POLL,
            Source::Device(_) | Source::Remote(_) => DEVICE_POLL,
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
            Source::Simulator(_) => 1,
            Source::Device(_) | Source::Remote(_) => DEVICE_POLLS,
        };
        (self.back >= needed).then_some(found)
    }
}

/// The lost scanner, if it is there now. Probing a real scanner sends only INQUIRY.
fn find_again(lost: &Source, faults: &SimFaults) -> Option<Source> {
    match lost {
        Source::Simulator(model) => (!faults.unplugged()).then_some(Source::Simulator(*model)),
        Source::Device(c) => {
            let found = flextight::discover(&[&ScsiSource]);
            same_scanner(c, &found.candidates).map(Source::Device)
        }
        Source::Remote(_) => None,
    }
}

/// `found` is the scanner `lost` was: a power cycle can give a device a new id.
fn same_source(lost: &Source, found: &Source) -> bool {
    match (lost, found) {
        (Source::Simulator(a), Source::Simulator(b)) => a == b,
        (Source::Device(a), Source::Device(b)) => {
            same_scanner(a, std::slice::from_ref(b)).is_some()
        }
        _ => false,
    }
}

/// The candidate that is `lost` again: the same device id, else the only one with its name (a
/// power cycle can give the device a new id). An older scanner has another name until it gets its
/// firmware, so it is also the only one of its family.
fn same_scanner(lost: &Candidate, found: &[Candidate]) -> Option<Candidate> {
    if let Some(c) = found.iter().find(|c| c.id == lost.id) {
        return Some(c.clone());
    }
    let only = |same: &dyn Fn(&Candidate) -> bool| {
        let mut same = found.iter().filter(|c| same(c));
        match (same.next(), same.next()) {
            (Some(c), None) => Some(c.clone()),
            _ => None,
        }
    };
    let named = only(&|c| c.name == lost.name);
    if named.is_some() || lost.model.protocol() != Protocol::One {
        return named;
    }
    only(&|c| Kit::of(c.model) == Kit::of(lost.model))
}

/// Acquires while sending the rows as throttled [`Event::Rows`] bands.
fn acquire_live(
    s: &mut Scanner,
    req: &ScanRequest,
    obs: &mut Progress,
    target: LiveTarget,
    events: &async_channel::Sender<Event>,
    hold: &ScanHold,
) -> Result<Acquired, ScanFailure> {
    let mut batch: Option<RowBatcher> = None;
    let (base, span) = (obs.base, obs.span);
    let cancel = obs.cancel.clone();
    s.acquire_streaming(req, obs, |i, total, row| {
        let b = batch.get_or_insert_with(|| RowBatcher::new(target, (row.len() / 3) as u32, total));
        let reached = base + span * (i + 1) as f32 / total.max(1) as f32;
        // A test hold ends its band on the row that reaches it, so where the scan stops does
        // not depend on how fast the rows came in.
        let band = b
            .push(i, row, Instant::now())
            .or_else(|| if hold.due(reached) { b.take() } else { None });
        if let Some(band) = band {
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
    /// What the jobs a lost connection or a changed holder never started fail with.
    const NOT_SCANNED: &str = "not scanned: the connection to the scanner was lost";
    const HOLDER_CHANGED: &str = "not scanned: the holder changed";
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
            Event::JobScanning { .. } => "JobScanning",
            Event::JobFailed { .. } => "JobFailed",
            Event::Partial { .. } => "Partial",
            Event::Scanned { .. } => "Scanned",
            Event::Preview { .. } => "Preview",
            Event::Error { .. } => "Error",
            Event::HolderChanged { .. } => "HolderChanged",
            Event::Idle => "Idle",
            Event::Rows(_) => "Rows",
            Event::Progress { .. } => "Progress",
            Event::HolderDetected { .. } => "HolderDetected",
            Event::Usage(_) => "Usage",
            Event::FocusChecked(_) => "FocusChecked",
            Event::Detail { .. } => "Detail",
            Event::HostFirmware(_) => "HostFirmware",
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
    fn firmware_for_power_on_comes_from_the_import() {
        let root = std::env::temp_dir().join(format!("flexdrum-code-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // A simulator needs no import.
        let made_up = import::synthetic_microcode(Kit::Photo);
        assert_eq!(power_on_code(Model::Photo, true, None).unwrap(), made_up);
        // A real scanner does, and the error says so.
        for firmware in [None, Some(root.as_path())] {
            let e = power_on_code(Model::Photo, false, firmware).unwrap_err();
            let e = e.to_string();
            assert!(
                e.contains("Flextight Photo") && e.contains("import it from FlexColor"),
                "{e}"
            );
        }
        let set = import::receive("Mac", vec![(Kit::Photo.roles()[0], made_up.clone())]).unwrap();
        import::store(&set, &root).unwrap();
        assert_eq!(
            power_on_code(Model::Photo, false, Some(&root)).unwrap(),
            made_up
        );
        let _ = std::fs::remove_dir_all(&root);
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
        session.send(Command::Connect(Source::Simulator(Model::F848)));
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
                Event::Error { during, error } => panic!("{}", error.describe(during)),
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
        session.send(Command::Connect(Source::Simulator(Model::F848)));
        session.send(Command::Scan(vec![job(1)]));
        let (mut rows, total) = loop {
            match recv(&events) {
                Event::Rows(b) => break (b.rows(), b.total),
                Event::Error { during, error } => panic!("{}", error.describe(during)),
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
                Event::Error { during, error } => panic!("{}", error.describe(during)),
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
        session.send(Command::Connect(Source::Simulator(Model::F848)));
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
                    assert!(matches!(error, JobFailure::Removed), "{error}");
                    removed.push(job);
                }
                Event::Error { during, error } => panic!("{}", error.describe(during)),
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
        session.send(Command::Connect(Source::Simulator(Model::F848)));
        session.send(Command::Scan(vec![job(1), job(2)]));
        let mut reused = Vec::new();
        loop {
            match recv(&events) {
                Event::Scanned { info, .. } => reused.push(info.calibration.reused),
                Event::Error { during, error } => panic!("{}", error.describe(during)),
                Event::Idle => break,
                _ => {}
            }
        }
        assert_eq!(reused, [false, false]);
    }

    #[test]
    fn default_policy_reuses_calibration_on_the_second_scan() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::Connect(Source::Simulator(Model::F848)));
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
                // Only a network client keeps it; the tests read the job's other events.
                Event::JobScanning { .. } => continue,
                Event::Connected {
                    reconnected: false, ..
                } => "connected".into(),
                Event::Connected { .. } => "reconnected".into(),
                Event::Disconnected {
                    reason, watching, ..
                } => format!(
                    "disconnected {reason:?}{}",
                    if watching { " watching" } else { "" }
                ),
                Event::JobStarted { job } => format!("started {job}"),
                Event::JobFailed { job, error } => format!("failed {job}: {error}"),
                Event::Partial { job, rows, .. } => format!("partial {job}: {rows} rows"),
                Event::Scanned { job, .. } => format!("scanned {job}"),
                Event::Preview { .. } => "preview".into(),
                Event::Error { during, error } => format!("error {}", error.describe(during)),
                Event::HolderChanged { message, .. } => format!("holder {message}"),
                Event::FocusChecked(s) => format!("focus {:?}", s.offset),
                Event::Detail { image, .. } => format!("detail {}x{}", image.width, image.height),
                Event::Idle => "idle".into(),
                Event::Rows(_)
                | Event::Progress { .. }
                | Event::HolderDetected { .. }
                | Event::Usage(_)
                | Event::HostFirmware(_) => {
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
        connect_and_settle(&session, &events);
        // The holder comes out during job 1 and a different one goes in.
        session.sim_faults().swap_holder_after(2, Some(0x7707));
        session.send(Command::Scan(vec![
            job_for(1, Some(0x760a)),
            job_for(2, Some(0x760a)),
            job_for(3, Some(0x760a)),
        ]));
        let got = until_idle(&events);
        assert_eq!(got[..2], ["started 1", "scanned 1"], "{got:?}");
        assert!(
            got[2].starts_with("holder expected the 60x60 holder, found "),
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
        connect_and_settle(&session, &events);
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
            ["started 1", "scanned 1", "started 2", "scanned 2", "idle"]
        );
    }

    #[test]
    fn removed_holder_stops_a_batch_that_named_no_holder() {
        let (session, events) = Session::start_with(SimSpeed::new(0.0));
        connect_and_settle(&session, &events);
        session.sim_faults().swap_holder_after(2, None);
        session.send(Command::Scan(vec![job_for(1, None), job_for(2, None)]));
        let got = until_idle(&events);
        assert_eq!(got[..2], ["started 1", "scanned 1"], "{got:?}");
        assert!(
            got[2].starts_with("holder expected the 60x60 / 60x45 holder, found no holder."),
            "{got:?}"
        );
        assert!(got[3].starts_with(&format!("failed 2: {HOLDER_CHANGED}")));
    }

    #[test]
    fn unplug_mid_batch_fails_the_job_reports_the_loss_and_recovers_after_replug() {
        let (session, events) = Session::start_with(SimSpeed::default());
        connect_and_settle(&session, &events);
        session.sim_faults().unplug_after(2);
        session.send(Command::Scan(vec![job(1), job(2), job(3)]));
        let got = until_idle(&events);
        assert_eq!(got[0], "started 1");
        // The rows read before the unplug come first, for the app to offer saving.
        assert_eq!(got[1], "partial 1: 34 rows");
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
        session.send(Command::Connect(Source::Simulator(Model::F848)));
        session.send(Command::Disconnect);
        let next = || match recv(&events) {
            Event::Error { during, error } => error.describe(during),
            Event::Disconnected { reason: None, .. } => "disconnected".into(),
            _ => "other".into(),
        };
        assert!(next().starts_with("No scanner connected. Scan 1 failed: the scanner"));
        let e = next();
        assert!(
            e.starts_with("Cannot connect: the scanner disconnected"),
            "{e}"
        );
        assert_eq!(next(), "disconnected");
        // Plugged back in: a fresh connection scans the queued job.
        session.sim_faults().replug();
        session.send(Command::Connect(Source::Simulator(Model::F848)));
        session.send(Command::Scan(Vec::new()));
        assert_eq!(
            until_idle(&events),
            ["connected", "started 4", "scanned 4", "idle"]
        );
    }

    #[test]
    fn unplug_at_realistic_speed_is_reported_well_within_15_s() {
        let (session, events) = Session::start_with(SimSpeed::new(SimSpeed::REALISTIC));
        session.send(Command::Connect(Source::Simulator(Model::F848)));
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
    fn a_lost_scan_hands_over_the_rows_read_and_only_those() {
        let (session, events) = Session::start_with(SimSpeed::new(0.0));
        connect_and_settle(&session, &events);
        session.sim_faults().unplug_after(2);
        session.send(Command::Scan(vec![job(1)]));
        let partial = loop {
            match recv(&events) {
                Event::Partial {
                    job,
                    name,
                    image,
                    info,
                    rows,
                } => break (job, name, image, info, rows),
                Event::JobFailed { .. } | Event::Idle => panic!("no partial scan"),
                _ => {}
            }
        };
        let (id, name, image, info, rows) = partial;
        assert_eq!((id, name.as_str()), (1, "job 1"));
        assert_eq!(image.height, rows as usize);
        assert_eq!(image.width, info.plan.width as usize);
        assert!(
            rows > 0 && rows < info.plan.lines,
            "{rows} of {}",
            info.plan.lines
        );
        assert!(matches!(recv(&events), Event::JobFailed { job: 1, .. }));
        until_idle(&events);

        // Lost before the first row: nothing to keep.
        session.sim_faults().replug();
        session.send(Command::Connect(Source::Simulator(Model::F848)));
        while !matches!(recv(&events), Event::Usage(_)) {}
        session.sim_faults().unplug_after(0);
        session.send(Command::Scan(vec![job(2)]));
        let got = until_idle(&events);
        assert_eq!(got[0], "started 2");
        assert!(
            got[1].starts_with("failed 2: the scanner disconnected"),
            "{got:?}"
        );

        // A scanner error that leaves the connection up keeps nothing either.
        session.sim_faults().replug();
        session.send(Command::Connect(Source::Simulator(Model::F848)));
        while !matches!(recv(&events), Event::Usage(_)) {}
        session.sim_faults().sense(Some(0x28), &[0x0931]);
        session.send(Command::Scan(vec![job(3)]));
        let got = until_idle(&events);
        assert!(!got.iter().any(|l| l.starts_with("partial")), "{got:?}");
    }

    #[test]
    fn a_stall_mid_scan_fails_the_job_and_drops_the_connection() {
        let (session, events) = Session::start_with(SimSpeed::default());
        connect_and_settle(&session, &events);
        session.sim_faults().stall_after(1);
        session.send(Command::Scan(vec![job(1), job(2)]));
        let got = until_idle(&events);
        assert_eq!(got[1], "partial 1: 14 rows");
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
        session.send(Command::Connect(Source::Simulator(Model::F848)));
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

    /// Connects the simulator and waits until the connect sequence is over (`Connected`, then the
    /// usage log read), so faults armed next are not consumed or tripped by it.
    fn connect_and_settle(session: &Session, events: &async_channel::Receiver<Event>) {
        session.send(Command::Connect(Source::Simulator(Model::F848)));
        while !matches!(recv(events), Event::Connected { .. }) {}
        while !matches!(recv(events), Event::Usage(_)) {}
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
        connect_and_settle(&session, &events);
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
    fn a_scanner_that_stayed_on_returns_the_holder_when_it_is_connected_again() {
        let (session, events) = Session::start_with(SimSpeed::default());
        connect_and_settle(&session, &events);
        let faults = session.sim_faults();
        // The cable comes out in the middle of a scan and goes back in: found by itself.
        faults.unplug_after(2);
        session.send(Command::Scan(vec![job(1)]));
        assert!(until_idle(&events)[3].ends_with(" watching"));
        assert!(faults.pulled_in());
        faults.plug_in();
        assert_eq!(next_named(&events), "reconnected");
        assert!(!faults.pulled_in());
        // The same with a fresh connection instead of the reconnect.
        faults.unplug_after(2);
        session.send(Command::Scan(vec![job(2)]));
        until_idle(&events);
        // Another scanner connected in between changes nothing.
        faults.plug_in();
        session.send(Command::Connect(Source::Simulator(Model::Photo)));
        while !matches!(recv(&events), Event::Usage(_)) {}
        assert!(faults.pulled_in());
        connect_and_settle(&session, &events);
        assert!(!faults.pulled_in());
        session.send(Command::Scan(vec![job(3)]));
        assert_eq!(until_idle(&events), ["started 3", "scanned 3", "idle"]);
    }

    #[test]
    fn recordings_get_a_folder_for_each_connection_and_replay() {
        let root = std::env::temp_dir().join(format!("flexdrum-recordings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::SetRecordings(Some(root.clone())));
        connect_and_settle(&session, &events);
        connect_and_settle(&session, &events);
        // Off again: the next connection records nothing.
        session.send(Command::SetRecordings(None));
        connect_and_settle(&session, &events);
        let mut dirs: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        dirs.sort();
        assert_eq!(dirs.len(), 2, "{dirs:?}");
        for d in &dirs {
            let source = flextight::ReplaySource::new(d);
            let mut s = source.candidate().unwrap().open().unwrap();
            assert_eq!(s.model, Model::F848);
            s.usage().unwrap();
            assert_eq!(source.replay().unwrap().mismatch(), None);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_hardware_sense_error_fails_the_job_and_reconnects_after_a_power_cycle() {
        let (session, events) = Session::start_with(SimSpeed::default());
        connect_and_settle(&session, &events);
        session.sim_faults().sense(Some(0x28), &[0x0400]);
        session.send(Command::Scan(vec![job(1), job(2)]));
        let got = until_idle(&events);
        assert!(
            got[1].starts_with("failed 1: Turn the scanner off and on.")
                && got[1].ends_with("FPGA - hardware error (scanner error 0400)."),
            "{got:?}"
        );
        assert!(got[2].ends_with(" watching"), "{got:?}");
        assert_eq!(got[3], format!("failed 2: {NOT_SCANNED}"));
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
        connect_and_settle(&session, &events);
        session.sim_faults().sense(Some(0xF0), &[0x0931]);
        session.send(Command::Scan(vec![job(1), job(2)]));
        let got = until_idle(&events);
        assert!(
            got[1].starts_with("failed 1: Carefully remove the holder")
                && got[1].ends_with("Switch error (scanner error 0931)."),
            "{got:?}"
        );
        assert_eq!(got[2..], ["started 2", "scanned 2", "idle"]);
    }

    #[test]
    fn a_stalled_scanner_waits_for_reconnect_after_its_power_cycle() {
        let (session, events) = Session::start_with(SimSpeed::default());
        connect_and_settle(&session, &events);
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
    fn a_canceled_scan_does_not_stop_the_firmware_of_the_next_connection() {
        let (mut w, events) = bare_worker();
        let source = Source::Simulator(Model::Photo);
        w.links.cancel.store(true, Ordering::Relaxed);
        w.watch = Some(Watch {
            source,
            gone: true,
            back: 0,
        });
        w.poll_watch();
        assert!(w.scanner.is_some());
        assert_eq!(next_named(&events), "reconnected");
    }

    #[test]
    fn reconnect_while_still_unplugged_says_so_and_keeps_waiting() {
        let (session, events) = Session::start_with(SimSpeed::default());
        session.send(Command::Reconnect);
        assert_eq!(next_named(&events), "error No scanner to reconnect to");
        // Unplugging before the usage read ends would lose the connection there, and the Preview
        // would find no scanner and never send Idle.
        connect_and_settle(&session, &events);
        session.sim_faults().unplug();
        session.send(Command::Preview {
            frame: FRAMES_848[0],
            detect: None,
        });
        let got = until_idle(&events);
        assert!(got[0].ends_with(" watching"), "{got:?}");
        session.send(Command::Reconnect);
        assert!(next_named(&events).starts_with("error Cannot reconnect: the scanner"));
        session.sim_faults().replug();
        assert_eq!(next_named(&events), "reconnected");
    }

    /// A worker driven on the test's own thread, without a [`Session`].
    fn bare_worker() -> (Worker, async_channel::Receiver<Event>) {
        let (events, rx) = async_channel::unbounded();
        let links = Links {
            events,
            cancel: Arc::default(),
            skipped: Arc::default(),
            failing: Arc::default(),
            pending: Arc::default(),
            hold: ScanHold::default(),
            active: Arc::default(),
        };
        (
            Worker::new(links, SimSpeed::default(), SimFaults::default()),
            rx,
        )
    }

    #[test]
    fn each_job_error_has_one_failure_and_says_what_the_queue_gets() {
        use flextight::Error as E;
        let lost = JobError::Lost {
            error: E::Disconnected("gone".into()),
            what: Lost::Scan {
                job: 1,
                error: "gone".into(),
            },
            partial: None,
        };
        let mismatch = HolderMismatch {
            expected: Detection::Empty,
            found: Detection::Unreadable,
            frame: None,
        };
        let changed = || JobFailure::HolderChanged {
            message: "expected no holder, found a holder that could not be read. Put the \
                      correct holder back, then retry the failed jobs"
                .into(),
            mismatch: Some(mismatch.clone()),
        };
        let cases = [
            (JobError::Canceled, JobFailure::Canceled, None),
            (JobError::Removed, JobFailure::Removed, None),
            (
                JobError::HolderChanged(mismatch.clone()),
                changed(),
                Some(changed()),
            ),
            (
                lost,
                JobFailure::Scanner(E::Disconnected("gone".into())),
                Some(JobFailure::NotScanned),
            ),
            (
                JobError::Simulated,
                JobFailure::Scanner(E::NotResponding("simulated".into())),
                None,
            ),
            (JobError::Scanner(E::Canceled), JobFailure::Canceled, None),
            (
                JobError::Scanner(E::Scanner { code: 0x0900 }),
                JobFailure::Scanner(E::Scanner { code: 0x0900 }),
                None,
            ),
        ];
        for (err, failure, queued) in cases {
            let what = format!("{err:?}");
            assert_eq!(
                err.queued().map(|f| format!("{:?}", f())),
                queued.map(|f| format!("{f:?}")),
                "{what}"
            );
            assert_eq!(
                format!("{:?}", err.failure()),
                format!("{failure:?}"),
                "{what}"
            );
        }
    }

    #[test]
    fn a_worker_runs_commands_without_its_thread() {
        let (mut w, events) = bare_worker();
        w.handle(Command::Scan(Vec::new()));
        assert!(
            matches!(
                recv(&events),
                Event::Error {
                    during: Step::Scan,
                    error: StepError::NoScanner { why: None, .. }
                }
            ),
            "scanning without a connection says so"
        );
        w.handle(Command::Connect(Source::Simulator(Model::F848)));
        assert!(matches!(recv(&events), Event::Connected { .. }));
        assert!(matches!(recv(&events), Event::Usage(Ok(_))));
        w.links.failing.lock().unwrap().insert(1);
        w.links.skipped.lock().unwrap().insert(3);
        w.links
            .pending
            .lock()
            .unwrap()
            .extend([job(1), job(2), job(3)]);
        w.handle(Command::Scan(Vec::new()));
        assert_eq!(
            until_idle(&events),
            [
                "started 1",
                "failed 1: the scanner stopped responding (simulated); turn it off and on, then connect again",
                "started 2",
                "scanned 2",
                "failed 3: removed",
                "idle",
            ]
        );
        w.handle(Command::Disconnect);
        assert!(matches!(
            recv(&events),
            Event::Disconnected {
                reason: None,
                watching: false,
                ..
            }
        ));
        assert!(w.scanner.is_none() && w.watch.is_none());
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
        // An older scanner that was turned off and on says only its family.
        let old = |model, name: &str, id: &str| {
            Candidate::new(model, name, id, false, || Err(flextight::Error::Canceled))
        };
        let lost_old = old(Model::Precision2, "Imacon Flextight II", "0x10");
        let loader = |id| old(Model::Precision, "Imacon SCSI Loader", id);
        let photo = old(Model::Photo, "Imacon SCSI Loader", "0x30");
        let pick_old = |found: &[Candidate]| same_scanner(&lost_old, found).map(|c| c.id);
        assert_eq!(
            pick_old(&[photo.clone(), loader("0x22")]),
            Some("0x22".into())
        );
        assert_eq!(pick_old(&[loader("0x22"), loader("0x23")]), None);
        assert_eq!(pick_old(&[photo]), None);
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
