//! The scanner host: runs a [`Session`] next to the scanner and serves it to one client at a
//! time over the network. The scan never waits for the network: the session's events queue in
//! memory while the client reads them.
//!
//! When the client goes away mid-scan the host finishes the job that is scanning (the queued
//! ones are dropped: the client already failed them), keeps its result and any the client had
//! not confirmed for that client to collect when it reconnects (`held`), then disconnects the
//! scanner and waits for the next client. A preview is canceled instead.

use std::io::Write;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use flextight::discovery::ScsiSource;
use flextight::firmware::{Kit, import};
use flextight::model::Model;
use flextight::sim::SimSpeed;
use flextight::transport::{Prompt, Rescan};

use super::compat::{self, HostInfo, Install};
use super::held::{HeldScan, Kept, Store};
pub use super::held::{HoldConfig, KEEP_FOR, MAX_CLIENTS};
use super::pairing::{self, PAIR_WINDOW, PairingCode, PairingMode, PairingStatus};
use super::update::{self as remote_update, Refusal};
use super::wire::{
    self, HEARTBEAT, Intent, LinkError, Opener, Outgoing, RowsSent, Sealer, ToClient, ToHost,
    WireEvent,
};
use super::{ClientId, Secret, wake::Mac};
use crate::{Command, Event, HostFirmware, LiveTarget, RowBand, Session, Source, Step, StepError};

/// The longest a host waits for a canceled scan to stop before taking the next client anyway.
const SETTLE: Duration = Duration::from_secs(120);
/// The longest a host goes on scanning for a client that dropped before it cancels.
const FINISH: Duration = Duration::from_secs(4 * 3600);
/// Connections still in their handshake at once; more are closed unanswered.
const MAX_PENDING: usize = 8;

/// Which scanner the host serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostSource {
    Simulator,
    /// The first Flextight found when a client connects.
    Scanner,
}

#[derive(Clone, Debug)]
pub struct HostConfig {
    /// Where to listen. Use a loopback address unless the LAN was asked for.
    pub bind: SocketAddr,
    pub secret: Secret,
    pub source: HostSource,
    /// The name clients see, e.g. the computer's name.
    pub name: String,
    pub sim_speed: SimSpeed,
    /// Pairing mode from the start, with this code, for [`PAIR_WINDOW`].
    pub pairing: Option<PairingCode>,
    /// Scans finished for a client whose connection dropped.
    pub hold: HoldConfig,
    /// The flexctl serving and how it was installed, for clients of another major version.
    pub info: HostInfo,
    /// How the app's Update Host updates this flexctl; None refuses it.
    pub update: Option<RemoteUpdate>,
    /// Where the host keeps its scanner firmware (the Firmware folder of its config folder),
    /// which it reports to each client. None reports nothing (a host for tests).
    pub firmware: Option<PathBuf>,
    /// Take a firmware set from a client (the app's Send to Host) and keep it in `firmware`.
    pub accept_firmware: bool,
}

/// How the host updates its own flexctl for the app's Update Host.
#[derive(Clone)]
pub struct RemoteUpdate {
    /// Updates the program on disk: what it printed, or why it failed.
    pub run: Arc<dyn Fn() -> Result<String, String> + Send + Sync>,
    /// Starts the new program in place of this one, after the app has the outcome.
    pub restart: Arc<dyn Fn() + Send + Sync>,
}

impl std::fmt::Debug for RemoteUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RemoteUpdate")
    }
}

/// A running host.
pub struct Host {
    addr: SocketAddr,
    inner: Arc<Inner>,
    accept: Option<thread::JoinHandle<()>>,
}

struct Inner {
    config: HostConfig,
    session: Session,
    route: Mutex<Route>,
    /// The client being served.
    client: Mutex<Option<Slot>>,
    /// The job being finished for a client whose connection dropped.
    finishing: Mutex<Option<Finishing>>,
    held: Mutex<Store>,
    stop: AtomicBool,
    /// Connections in their hello or handshake.
    pending: AtomicUsize,
    pairing: Mutex<Pairing>,
    /// An update of this flexctl is running.
    updating: AtomicBool,
    /// Held while a search has the scanner open: one at a time.
    looking: Mutex<()>,
}

/// The pairing mode, if one was started, and how many were before it: an attempt that outlives
/// its mode must not touch the next one.
#[derive(Default)]
struct Pairing {
    nth: u64,
    mode: Option<PairingMode>,
}

impl Pairing {
    /// The mode that attempt `nth` belongs to, while it is still the one that runs.
    fn of(&mut self, nth: u64) -> Option<&mut PairingMode> {
        self.mode.as_mut().filter(|_| self.nth == nth)
    }
}

/// What the scanner of this host does now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Activity {
    /// A preview, a scan or another step that moves the scanner runs, or a batch has more to scan.
    pub busy: bool,
    /// How far that step is, 0 to 1.
    pub fraction: f32,
}

/// Where the session's events go (the client's writer, the finisher, a drain, or nowhere), and
/// the batch job scanning as of the events sent so far.
#[derive(Default)]
struct Route {
    to: Option<mpsc::Sender<Event>>,
    job: Option<u64>,
    /// When the last connection to the scanner failed for want of its firmware.
    needs_firmware: Option<SystemTime>,
    /// The scanner a client last connected to, or tried to.
    scanner: Option<Model>,
    /// The scanner that the last search found; None when it found none, or tells only its family.
    found: Option<Model>,
    /// The last search ended, with or without a scanner.
    searched: Option<bool>,
    activity: Activity,
}

impl Route {
    /// Follows what the scanner does in the session's events.
    fn note_activity(&mut self, e: &Event) {
        match e {
            Event::JobStarted { .. } => {
                self.activity = Activity {
                    busy: true,
                    fraction: 0.0,
                }
            }
            Event::Progress { fraction, .. } => {
                self.activity = Activity {
                    busy: true,
                    fraction: *fraction,
                }
            }
            Event::Idle
            | Event::Connected { .. }
            | Event::Disconnected { .. }
            | Event::Error { .. } => self.activity = Activity::default(),
            _ => {}
        }
    }

    fn note_search(&mut self, found: &flextight::discovery::Discovery) {
        let first = found.candidates.first();
        self.found = first.and_then(|c| c.exact_model());
        self.searched = Some(first.is_some());
    }
}

struct Slot {
    peer: SocketAddr,
    id: ClientId,
    stream: TcpStream,
}

struct Finishing {
    client: ClientId,
    job: u64,
    fraction: f32,
}

/// Job results sent to the client and not yet confirmed.
type Unconfirmed = Arc<Mutex<Vec<Kept>>>;

/// What a connection left when it ended: results the client did not confirm, events the writer
/// did not send, the job still scanning and where the session's events now go.
struct Lost {
    kept: Vec<Kept>,
    left: Vec<Event>,
    job: Option<u64>,
    rx: mpsc::Receiver<Event>,
}

impl Host {
    /// Binds and starts serving in the background.
    pub fn start(config: HostConfig) -> std::io::Result<Host> {
        let listener = TcpListener::bind(config.bind)?;
        let addr = listener.local_addr()?;
        config.hold.spill.remove_stale();
        let (session, events) = Session::start_with(config.sim_speed.clone());
        session.send(Command::SetFirmwareRoot(config.firmware.clone()));
        let pairing = Pairing {
            nth: 0,
            mode: (config.pairing.clone())
                .map(|code| PairingMode::new(code, Instant::now(), PAIR_WINDOW)),
        };
        let inner = Arc::new(Inner {
            pairing: Mutex::new(pairing),
            held: Mutex::new(Store::new(config.hold.clone())),
            config,
            session,
            route: Mutex::default(),
            client: Mutex::new(None),
            finishing: Mutex::new(None),
            stop: AtomicBool::new(false),
            pending: AtomicUsize::new(0),
            updating: AtomicBool::new(false),
            looking: Mutex::default(),
        });
        let pump = inner.clone();
        thread::Builder::new()
            .name("host-events".into())
            .spawn(move || {
                while let Ok(e) = events.recv_blocking() {
                    let mut route = pump.route.lock().unwrap();
                    route.note_activity(&e);
                    match &e {
                        Event::JobStarted { job } => route.job = Some(*job),
                        Event::Scanned { job, .. } | Event::JobFailed { job, .. }
                            if route.job == Some(*job) =>
                        {
                            route.job = None
                        }
                        Event::Idle => route.job = None,
                        Event::Connected { model, .. } => {
                            route.needs_firmware = None;
                            route.found = model.or(route.found);
                            route.searched = Some(true);
                        }
                        Event::Error {
                            during: Step::Connect,
                            error: StepError::Scanner(flextight::Error::Firmware(_)),
                        } => route.needs_firmware = Some(SystemTime::now()),
                        _ => {}
                    }
                    if let Some(tx) = route.to.as_ref() {
                        let _ = tx.send(e);
                    }
                }
            })?;
        let sweep = inner.clone();
        thread::Builder::new()
            .name("host-held".into())
            .spawn(move || {
                let every = (sweep.config.hold.keep_for / 4)
                    .clamp(Duration::from_millis(10), Duration::from_secs(60));
                while !sweep.stop.load(Ordering::Relaxed) {
                    thread::sleep(every);
                    sweep.held.lock().unwrap().expire(Instant::now());
                }
            })?;
        let acc = inner.clone();
        let accept = thread::Builder::new()
            .name("host-accept".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if acc.stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let inner = acc.clone();
                    let _ = thread::Builder::new()
                        .name("host-client".into())
                        .spawn(move || inner.handle(stream));
                }
            })?;
        log::info!("scanner host listening on {addr}");
        Ok(Host {
            addr,
            inner,
            accept: Some(accept),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The host's own session (test hooks: the simulator's faults, holds).
    pub fn session(&self) -> &Session {
        &self.inner.session
    }

    /// The client being served, if any.
    pub fn client(&self) -> Option<String> {
        self.inner
            .client
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.peer.to_string())
    }

    /// The scanner this host has, as far as it knows.
    pub fn scanner(&self) -> Option<Model> {
        match self.inner.config.source {
            HostSource::Simulator => Some(crate::session::sim_model()),
            HostSource::Scanner => self.inner.route.lock().unwrap().found,
        }
    }

    /// Looks for the scanner once in the background, for [`Self::scanner`]. Not while a client is
    /// served, because its session talks to the scanner.
    pub fn look_for_scanner(&self) {
        if self.inner.config.source != HostSource::Scanner {
            return;
        }
        let inner = self.inner.clone();
        thread::spawn(move || {
            let _one = inner.looking.lock().unwrap();
            if inner.client.lock().unwrap().is_some() {
                return;
            }
            let found = flextight::discover(&[&ScsiSource]);
            inner.route.lock().unwrap().note_search(&found);
        });
    }

    /// It still takes clients.
    pub fn is_running(&self) -> bool {
        self.accept.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// The jobs whose results are kept for clients that dropped, with their spill files.
    pub fn held(&self) -> Vec<(u64, Option<PathBuf>)> {
        self.inner.held.lock().unwrap().list()
    }

    /// Whether the host is in pairing mode, and how it ended.
    pub fn pairing(&self) -> PairingStatus {
        match self.inner.pairing.lock().unwrap().mode.as_mut() {
            Some(p) => p.status(Instant::now()),
            None => PairingStatus::Off,
        }
    }

    /// Starts pairing mode with `code` for [`PAIR_WINDOW`]. A mode that is still open ends, and
    /// its code with it.
    pub fn start_pairing(&self, code: PairingCode) {
        let mut p = self.inner.pairing.lock().unwrap();
        *p = Pairing {
            nth: p.nth + 1,
            mode: Some(PairingMode::new(code, Instant::now(), PAIR_WINDOW)),
        };
    }

    /// Whether the last search found a scanner. None before the first search ends.
    pub fn has_scanner(&self) -> Option<bool> {
        match self.inner.config.source {
            HostSource::Simulator => Some(true),
            HostSource::Scanner => self.inner.route.lock().unwrap().searched,
        }
    }

    /// The scanner did not connect for want of its firmware, and none was stored since.
    pub fn needs_firmware(&self) -> bool {
        let Some(failed) = self.inner.route.lock().unwrap().needs_firmware else {
            return false;
        };
        let root = self.inner.config.firmware.as_deref();
        !root.is_some_and(|r| changed_since(r, failed))
    }

    /// What the scanner does now, also for a client whose connection dropped.
    pub fn activity(&self) -> Activity {
        let (now, job) = {
            let route = self.inner.route.lock().unwrap();
            (route.activity, route.job.is_some())
        };
        Activity {
            busy: now.busy || job || self.inner.finishing.lock().unwrap().is_some(),
            ..now
        }
    }

    /// Test hook: cuts the client's connection as a network failure would.
    pub fn drop_client(&self) {
        if let Some(c) = self.inner.client.lock().unwrap().as_ref() {
            let _ = c.stream.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Serves until the process ends.
    pub fn wait(mut self) {
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
    }
}

/// Something in `folder`, or in a folder right inside it, is newer than `time`.
fn changed_since(folder: &Path, time: SystemTime) -> bool {
    let newer = |p: &Path| {
        (std::fs::metadata(p).and_then(|m| m.modified())).is_ok_and(|changed| changed > time)
    };
    newer(folder)
        || std::fs::read_dir(folder)
            .is_ok_and(|mut entries| entries.any(|e| e.is_ok_and(|e| newer(&e.path()))))
}

impl Drop for Host {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        self.drop_client();
        self.inner.held.lock().unwrap().clear();
        // Wakes the accept loop so it sees `stop`. Windows connects to no unspecified address.
        let mut to = self.addr;
        if to.ip().is_unspecified() {
            to.set_ip(match to {
                SocketAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
                SocketAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
            });
        }
        if TcpStream::connect_timeout(&to, Duration::from_secs(1)).is_ok()
            && let Some(t) = self.accept.take()
        {
            // The port is free from here on, for the next host.
            let _ = t.join();
        }
    }
}

impl Inner {
    fn handle(self: Arc<Self>, stream: TcpStream) {
        let Ok(peer) = stream.peer_addr() else { return };
        if wire::prepare(&stream).is_err() {
            return;
        }
        if self.pending.fetch_add(1, Ordering::Relaxed) >= MAX_PENDING {
            self.pending.fetch_sub(1, Ordering::Relaxed);
            log::warn!("too many connections at once; closed {peer}");
            return;
        }
        let shaken = match wire::host_hello(&stream, &self.config.info) {
            Ok((Intent::Connect, until)) => wire::host_connect(&stream, &self.config.secret, until),
            Ok((intent @ Intent::Update { .. }, until)) => {
                self.remote_update(&stream, peer, intent, until);
                self.pending.fetch_sub(1, Ordering::Relaxed);
                return;
            }
            Ok((Intent::Pair, until)) => {
                self.pair(&stream, peer, until);
                self.pending.fetch_sub(1, Ordering::Relaxed);
                return;
            }
            Err(e) => Err(e),
        };
        self.pending.fetch_sub(1, Ordering::Relaxed);
        let (mut sealer, mut opener) = match shaken {
            Ok(h) => h,
            Err(LinkError::Refused) => {
                log::warn!("refused {peer}: wrong secret");
                return;
            }
            Err(e) => {
                log::warn!("connection from {peer} failed: {e}");
                return;
            }
        };
        let (id, features) = match opener.recv::<ToHost>() {
            Ok((
                ToHost::Identify {
                    id,
                    version,
                    features,
                },
                _,
            )) => {
                log::info!("{peer} runs flextight-remote {version} with features {features:?}");
                (id, features)
            }
            Ok((other, _)) => {
                log::warn!("{peer} sent {other:?} before saying who it is");
                sealer.shutdown();
                return;
            }
            Err(e) => {
                log::warn!("connection from {peer} failed: {e}");
                return;
            }
        };
        match self.take_slot(peer, id, &stream, &mut sealer) {
            Ok(()) => {}
            Err(Some(busy)) => {
                let _ = sealer.send(&ToClient::Busy(busy), &[]);
                sealer.shutdown();
                return;
            }
            Err(None) => return sealer.shutdown(),
        }
        log::info!("serving {peer} (client {id:?})");
        let mac = (stream.local_addr().ok()).and_then(|a| super::computer::mac_of(a.ip()));
        let lost = self.serve(id, &features, mac, sealer, opener);
        if let Some(lost) = lost {
            self.finish(id, lost);
        }
        self.settle();
        *self.client.lock().unwrap() = None;
        log::info!("{peer} left; ready for the next client");
    }

    /// The app's Update Host from `peer`: refused unless this flexctl is a standalone copy, the
    /// host allows it and no client is served. On success the host starts again on the new
    /// flexctl.
    fn remote_update(&self, stream: &TcpStream, peer: SocketAddr, intent: Intent, until: Instant) {
        let info = &self.config.info;
        let refusal = match &self.config.update {
            None => Some(Refusal::Off),
            Some(_) if info.install != Install::Standalone => Some(Refusal::Managed),
            Some(_)
                if self.client.lock().unwrap().is_some()
                    || self.finishing.lock().unwrap().is_some()
                    || self.updating.swap(true, Ordering::SeqCst) =>
            {
                Some(Refusal::Busy)
            }
            Some(_) => None,
        };
        if let Some(why) = refusal {
            log::info!("{peer} asked to update flexctl; refused ({why:?})");
            return remote_update::host_refuse(stream, info, why);
        }
        let Some(update) = self.config.update.clone() else {
            return;
        };
        log::info!("{peer} asked to update flexctl {}", info.version);
        let run = update.run.clone();
        match remote_update::host_update(stream, &self.config.secret, intent, until, move || run())
        {
            Ok(Ok(said)) => {
                log::info!("flexctl updated: {said}; starting again");
                (update.restart)();
            }
            Ok(Err(why)) => log::warn!("the update failed: {why}"),
            Err(e) => log::warn!("update request from {peer} failed: {e}"),
        }
        self.updating.store(false, Ordering::SeqCst);
    }

    /// One pairing attempt by `peer`; the connection closes after it either way.
    fn pair(&self, stream: &TcpStream, peer: SocketAddr, until: Instant) {
        let (nth, begun) = {
            let mut p = self.pairing.lock().unwrap();
            let begun = match p.mode.as_mut() {
                Some(p) => p.begin(Instant::now()),
                None => Err(wire::HELLO_NOT_PAIRING),
            };
            (p.nth, begun)
        };
        let code = match begun {
            Ok(code) => code,
            Err(status) => {
                let _ = (&*stream).write_all(&wire::hello(status));
                log::info!("{peer} asked to pair; the host is not pairing now");
                return;
            }
        };
        let charge = || {
            if let Some(p) = self.pairing.lock().unwrap().of(nth) {
                p.charge();
            }
        };
        // The outcome is recorded before the app hears it, so anyone asking the host right after
        // the app has its answer sees the attempt finished.
        let settled = std::cell::Cell::new(false);
        let finish = |paired: bool| {
            settled.set(true);
            if let Some(p) = self.pairing.lock().unwrap().of(nth) {
                p.finish(paired.then_some(peer));
            }
        };
        let r = pairing::host_pair(
            stream,
            &code,
            until,
            &self.config.name,
            &self.config.secret,
            charge,
            finish,
        );
        if !settled.get() {
            finish(false);
        }
        let _ = stream.shutdown(std::net::Shutdown::Both);
        match r {
            Ok(()) => log::info!("paired with {peer}"),
            Err(e) => log::warn!("pairing with {peer} failed: {e}"),
        }
    }

    /// Makes `peer` the client. A client on the same machine as the one being served, or the
    /// same client, replaces it (the app reconnecting before the host noticed the old connection
    /// drop); one on another machine is refused with who is using the scanner (Err(Some)).
    /// While the old connection's scan is finished for this client, the client hears how far it
    /// got; otherwise only a heartbeat. Err(None): the client went away while waiting.
    fn take_slot(
        &self,
        peer: SocketAddr,
        id: ClientId,
        stream: &TcpStream,
        sealer: &mut Sealer,
    ) -> Result<(), Option<String>> {
        let mut deadline = Instant::now() + SETTLE;
        let mut beat = Instant::now();
        loop {
            {
                let mut client = self.client.lock().unwrap();
                match client.as_ref() {
                    None => {
                        let stream = stream.try_clone().map_err(|_| None)?;
                        *client = Some(Slot { peer, id, stream });
                        return Ok(());
                    }
                    Some(c)
                        if (c.peer.ip() == peer.ip() || c.id == id)
                            && Instant::now() < deadline =>
                    {
                        let _ = c.stream.shutdown(std::net::Shutdown::Both);
                    }
                    Some(c) => {
                        return Err(Some(format!(
                            "another Flexdrum ({}) is using the scanner",
                            c.peer
                        )));
                    }
                }
            }
            if beat.elapsed() >= HEARTBEAT {
                beat = Instant::now();
                let msg = match self.finishing.lock().unwrap().as_ref() {
                    Some(f) if f.client == id => {
                        deadline = Instant::now() + SETTLE;
                        ToClient::Finishing {
                            job: f.job,
                            fraction: f.fraction,
                        }
                    }
                    _ => ToClient::Ping,
                };
                if sealer.send(&msg, &[]).is_err() {
                    return Err(None);
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Serves the client until either end closes the connection or it fails. The results kept
    /// for it go first.
    fn serve(
        &self,
        id: ClientId,
        features: &[String],
        mac: Option<Mac>,
        mut sealer: Sealer,
        mut opener: Opener,
    ) -> Option<Lost> {
        let held = self.held.lock().unwrap().for_client(id);
        let welcome = ToClient::Welcome {
            host: self.config.name.clone(),
            held: held.iter().map(|h| h.job).collect(),
            info: Some(self.config.info.clone()),
            features: compat::features(),
            firmware: self.firmware_report(None),
            mac,
        };
        if sealer.send(&welcome, &[]).is_err() {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        let unconfirmed = Unconfirmed::default();
        self.route.lock().unwrap().to = Some(tx.clone());
        let un = unconfirmed.clone();
        let says_scanning = features.iter().any(|f| f == compat::JOB_SCANNING);
        let writer = thread::Builder::new()
            .name("host-write".into())
            .spawn(move || write(sealer, held, rx, &un, says_scanning));
        while let Ok((r, payload)) = opener.recv::<ToHost>() {
            self.apply(id, r, payload, features, &tx, &unconfirmed);
        }
        if let Some(c) = self.client.lock().unwrap().as_ref() {
            let _ = c.stream.shutdown(std::net::Shutdown::Both);
        }
        // From here on the finisher gets the session's events; the queued jobs are dropped
        // (the client failed them already) and the one scanning goes on.
        let (ftx, frx) = mpsc::channel();
        let job = {
            let mut route = self.route.lock().unwrap();
            route.to = Some(ftx);
            if route.job.is_some() {
                self.session.drop_queued();
            }
            route.job
        };
        drop(tx);
        let left = match writer.map(|w| w.join()) {
            Ok(Ok(rx)) => rx.try_iter().collect(),
            _ => Vec::new(),
        };
        let kept = std::mem::take(&mut *unconfirmed.lock().unwrap());
        Some(Lost {
            kept,
            left,
            job,
            rx: frx,
        })
    }

    /// After a connection ends: finishes the job that was scanning and keeps the results the
    /// client did not confirm for it to collect.
    fn finish(&self, id: ClientId, lost: Lost) {
        let Lost {
            mut kept,
            left,
            job,
            rx,
        } = lost;
        for e in left {
            take_result(&mut kept, e);
        }
        if let Some(job) = job {
            log::info!("finishing scan {job} for client {id:?}, whose connection dropped");
            *self.finishing.lock().unwrap() = Some(Finishing {
                client: id,
                job,
                fraction: 0.0,
            });
            let deadline = Instant::now() + FINISH;
            loop {
                if self.stop.load(Ordering::Relaxed) || Instant::now() >= deadline {
                    self.session.cancel();
                    break;
                }
                match rx.recv_timeout(HEARTBEAT) {
                    Ok(e) => {
                        if let Event::Progress { fraction, .. } = &e
                            && let Some(f) = self.finishing.lock().unwrap().as_mut()
                        {
                            f.fraction = *fraction;
                        }
                        if take_result(&mut kept, e) == Some(job) {
                            break;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            *self.finishing.lock().unwrap() = None;
        }
        self.held.lock().unwrap().keep(id, kept);
    }

    fn apply(
        &self,
        id: ClientId,
        r: ToHost,
        payload: Vec<u8>,
        features: &[String],
        out: &mpsc::Sender<Event>,
        sent: &Unconfirmed,
    ) {
        let s = &self.session;
        match r {
            ToHost::Connect => self.connect(features, out),
            ToHost::Reconnect => s.send(Command::Reconnect),
            ToHost::Disconnect => s.send(Command::Disconnect),
            ToHost::Preview { frame, detect } => s.send(Command::Preview { frame, detect }),
            ToHost::Scan(jobs) => s.send(Command::Scan(jobs)),
            ToHost::SetCalPolicy(p) => s.send(Command::SetCalPolicy(p)),
            ToHost::ReadUsage => s.send(Command::ReadUsage),
            ToHost::CheckFocus(r) => s.send(Command::CheckFocus(r)),
            ToHost::Detail(r) => s.send(Command::Detail(r)),
            ToHost::Cancel => s.cancel(),
            ToHost::Skip(job) => s.skip(job),
            ToHost::Reorder(ids) => s.reorder(&ids),
            ToHost::Received(job) => {
                sent.lock().unwrap().retain(|k| k.job != job);
                self.held.lock().unwrap().received(id, job);
            }
            ToHost::SendFirmware { source, files } => {
                let sent = self.take_firmware(id, &source, &files, &payload);
                let stored = sent.is_ok();
                if let Some(report) = self.firmware_report(Some(sent)) {
                    let _ = out.send(Event::HostFirmware(report));
                }
                // An older scanner may have waited for just this.
                if stored && self.route.lock().unwrap().needs_firmware.take().is_some() {
                    self.connect(features, out);
                }
            }
            ToHost::Identify { .. } | ToHost::Ping => {}
        }
    }

    /// Connects the host's scanner for the client, after telling it which one that is.
    fn connect(&self, features: &[String], out: &mpsc::Sender<Event>) {
        let s = &self.session;
        match self.config.source {
            HostSource::Simulator => s.send(Command::Connect(Source::Simulator(
                crate::session::sim_model(),
            ))),
            HostSource::Scanner => {
                let found = {
                    let _one = self.looking.lock().unwrap();
                    flextight::discover_rescanning(Prompt::Never)
                };
                self.route.lock().unwrap().note_search(&found);
                match found.candidates.into_iter().next() {
                    Some(c) => {
                        self.route.lock().unwrap().scanner = Some(c.model);
                        if features.iter().any(|f| f == compat::FIRMWARE_KITS)
                            && let Some(report) = self.firmware_report(None)
                        {
                            let _ = out.send(Event::HostFirmware(report));
                        }
                        s.send(Command::Connect(Source::Device(c)));
                    }
                    None => {
                        let error = no_scanner(found.rescan, features);
                        log::warn!("{}", error.describe(Step::Connect));
                        let _ = out.send(Event::Error {
                            during: Step::Connect,
                            error,
                        });
                    }
                }
            }
        }
    }

    /// The host's scanner firmware for its clients. `error` is why the set of `sent` was refused,
    /// or without one, why a stored set cannot be used: damage to one family's set says nothing
    /// about another that was just sent. None when the host keeps no firmware.
    fn firmware_report(&self, sent: Option<Result<(), String>>) -> Option<HostFirmware> {
        let root = self.config.firmware.as_ref()?;
        let mut damaged = None;
        let mut set = |kit| match import::installed(root, kit) {
            Ok(i) => i.map(|i| i.manifest),
            Err(e) => {
                damaged.get_or_insert(e.to_string());
                None
            }
        };
        let installed = set(Kit::P3);
        let kits = Kit::ALL
            .into_iter()
            .filter(|k| *k != Kit::P3)
            .filter_map(&mut set)
            .collect();
        Some(HostFirmware {
            installed,
            kits,
            error: match sent {
                Some(sent) => sent.err(),
                None => damaged,
            },
            accepts: self.config.accept_firmware,
            scanner: self.route.lock().unwrap().scanner.map(|m| m.key().into()),
        })
    }

    /// Checks a firmware set a client sent as an import does and keeps it. Refused when the
    /// host does not take firmware, while it scans, and when it would replace a verified set
    /// with one that is not.
    fn take_firmware(
        &self,
        id: ClientId,
        source: &str,
        parts: &[wire::FirmwarePart],
        payload: &[u8],
    ) -> Result<(), String> {
        let root = match &self.config.firmware {
            Some(root) if self.config.accept_firmware => root,
            _ => return Err("this scanner host does not take firmware from apps".into()),
        };
        if self.route.lock().unwrap().job.is_some() {
            return Err("the scanner host is scanning; send the firmware after the scan".into());
        }
        let files = wire::firmware_files(parts, payload)?;
        let checked = import::receive(source, files).map_err(|e| e.to_string())?;
        if !checked.manifest.verified()
            && let Some(kit) = checked.manifest.kit()
            && let Ok(Some(old)) = import::installed(root, kit)
            && old.manifest.verified()
        {
            return Err(
                "the scanner host keeps a verified set and does not replace it with files that \
                 are not a known release"
                    .into(),
            );
        }
        import::store(&checked, root).map_err(|e| e.to_string())?;
        log::info!(
            "client {id:?} sent scanner firmware from {source} ({}); stored in {}",
            checked.manifest.status(),
            root.display()
        );
        Ok(())
    }

    /// After a client: stops what it left running and disconnects the scanner, so the next
    /// client starts clean.
    fn settle(&self) {
        let (tx, rx) = mpsc::channel();
        self.route.lock().unwrap().to = Some(tx);
        self.session.cancel();
        self.session.queue(Command::Disconnect);
        let deadline = Instant::now() + SETTLE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(Event::Disconnected { reason: None, .. }) => break,
                Ok(Event::JobFailed { job, error }) => log::info!("job {job}: {error}"),
                Ok(_) => {}
                Err(_) => {
                    log::warn!("the scanner did not stop within {} s", SETTLE.as_secs());
                    break;
                }
            }
        }
        self.route.lock().unwrap().to = None;
    }
}

/// Why this host has no scanner for a client with `features`, by how the search ended.
fn no_scanner(rescan: Option<Rescan>, features: &[String]) -> StepError {
    let tells = features.iter().any(|f| f == compat::HOST_ACCESS);
    match rescan {
        Some(Rescan::NotAllowed) if tells => StepError::HostMayNotSearch,
        Some(Rescan::NoAccess) if tells => StepError::HostMayNotUse,
        _ => StepError::NoScannerOnHost,
    }
}

/// Notes a job's result among the session's events (a later result of the same job replaces
/// it); the job whose result it ends, if any.
fn take_result(kept: &mut Vec<Kept>, e: Event) -> Option<u64> {
    match e {
        Event::JobFailed { job, error } => {
            if let Some(k) = kept.iter_mut().find(|k| k.job == job) {
                k.failed.get_or_insert(error.map(|e| (&e).into()));
            }
            Some(job)
        }
        e @ (Event::Scanned { .. } | Event::Partial { .. }) => {
            let Outgoing::Image {
                target: LiveTarget::Job(job),
                image,
                event,
            } = wire::outgoing(e)
            else {
                return None;
            };
            let ended = matches!(event, WireEvent::Scanned { .. }).then_some(job);
            kept.retain(|k| k.job != job);
            kept.push(Kept {
                job,
                image,
                event,
                failed: None,
            });
            ended
        }
        _ => None,
    }
}

/// Sends the results kept for the client, then the session's events, with a heartbeat while
/// there are none. Gives back the channel, with what it did not send. `says_scanning`: the
/// client takes [`Event::JobScanning`] (an older one cannot read it).
fn write(
    mut sealer: Sealer,
    held: Vec<Arc<HeldScan>>,
    rx: mpsc::Receiver<Event>,
    unconfirmed: &Mutex<Vec<Kept>>,
    says_scanning: bool,
) -> mpsc::Receiver<Event> {
    // Each by value: once the client confirms one, its file goes.
    for h in held {
        if let Err(e) = send_held(&mut sealer, &h) {
            log::warn!("sending kept scan {} to the client failed: {e}", h.job);
            sealer.shutdown();
            return rx;
        }
        log::info!("sent kept scan {} to the client", h.job);
    }
    let mut sent = RowsSent::default();
    loop {
        let r = match rx.recv_timeout(HEARTBEAT) {
            Ok(Event::JobScanning { .. }) if !says_scanning => Ok(()),
            Ok(e) => send_event(&mut sealer, &mut sent, e, unconfirmed),
            Err(RecvTimeoutError::Timeout) => sealer.send(&ToClient::Ping, &[]),
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if let Err(e) = r {
            log::warn!("sending to the client failed: {e}");
            break;
        }
    }
    sealer.shutdown();
    rx
}

/// A kept result: all its rows, then its event (and the job's failure after a partial scan).
fn send_held(sealer: &mut Sealer, h: &HeldScan) -> Result<(), LinkError> {
    let (width, height) = (h.image.width() as u32, h.image.height());
    let per = wire::rows_per_message(width);
    for first in (0..height).step_by(per) {
        let header = ToClient::Rows {
            target: LiveTarget::Job(h.job),
            width,
            total: height as u32,
            first: first as u32,
            live: false,
        };
        sealer.send(&header, &h.image.row_bytes(first, per)?)?;
    }
    sealer.send(&ToClient::Event(h.event.clone()), &[])?;
    if let Some(error) = &h.failed {
        let failed = WireEvent::JobFailed {
            job: h.job,
            error: error.clone(),
        };
        sealer.send(&ToClient::Event(failed), &[])?;
    }
    Ok(())
}

/// Sends one event. A job's result stays with the host (`unconfirmed`) until the client says
/// it arrived.
fn send_event(
    sealer: &mut Sealer,
    sent: &mut RowsSent,
    e: Event,
    unconfirmed: &Mutex<Vec<Kept>>,
) -> Result<(), LinkError> {
    let out = wire::outgoing(e);
    if let Outgoing::Event(WireEvent::JobFailed { job, error }) = &out
        && let Some(k) = unconfirmed
            .lock()
            .unwrap()
            .iter_mut()
            .find(|k| k.job == *job)
    {
        k.failed.get_or_insert_with(|| error.clone());
    }
    match out {
        Outgoing::Rows(band) => {
            send_rows(sealer, &band, true)?;
            sent.sent(&band);
            Ok(())
        }
        Outgoing::Image {
            target,
            image,
            event,
        } => {
            let tail = sent.tail(target, &image);
            let msg = ToClient::Event(event);
            let r = match &tail {
                Some(t) => send_rows(sealer, t, false),
                None => Ok(()),
            }
            .and_then(|()| sealer.send(&msg, &[]));
            if let (LiveTarget::Job(job), ToClient::Event(event)) = (target, msg) {
                let mut un = unconfirmed.lock().unwrap();
                un.retain(|k| k.job != job);
                un.push(Kept {
                    job,
                    image,
                    event,
                    failed: None,
                });
            }
            r
        }
        Outgoing::Firmware(f) => sealer.send(&ToClient::Firmware(f), &[]),
        Outgoing::Event(event) => {
            if matches!(event, WireEvent::Idle) {
                *sent = RowsSent::default();
            }
            sealer.send(&ToClient::Event(event), &[])
        }
    }
}

/// A band in messages of at most [`wire::ROWS_CHUNK`] bytes of rows.
fn send_rows(sealer: &mut Sealer, band: &RowBand, live: bool) -> Result<(), LinkError> {
    let row = band.width as usize * 3;
    let per = wire::rows_per_message(band.width);
    for (i, rows) in band.data.chunks(per * row.max(1)).enumerate() {
        let header = ToClient::Rows {
            target: band.target,
            width: band.width,
            total: band.total,
            first: band.first + (i * per) as u32,
            live,
        };
        sealer.send(&header, &wire::sample_bytes(rows))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_hears_why_only_if_it_knows_the_words() {
        let new = compat::features();
        let old = vec![compat::JOB_SCANNING.to_string()];
        let none = "Cannot connect: the host has no scanner";
        let why = |r, f| no_scanner(r, f).describe(Step::Connect);
        let search = no_scanner(Some(Rescan::NotAllowed), &new);
        assert!(matches!(search, StepError::HostMayNotSearch));
        let access = no_scanner(Some(Rescan::NoAccess), &new);
        assert!(matches!(access, StepError::HostMayNotUse));
        for r in [None, Some(Rescan::NoBus), Some(Rescan::Done)] {
            assert_eq!(why(r, &new), none);
        }
        for r in [Rescan::NotAllowed, Rescan::NoAccess] {
            assert_eq!(why(Some(r), &old), none);
        }
    }
}
