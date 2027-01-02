//! The app's end of a connection to a scanner host: commands go out, the host's events come
//! back as the session's own [`Event`]s. A lost connection ends like a lost scanner: the job
//! that was running fails, then [`Event::Disconnected`], then the queued jobs fail with
//! [`JobFailure::NotScanned`]. The host finishes that job meanwhile and keeps its result: on reconnecting
//! the client collects it, and it arrives as the job's ordinary `Scanned` (or `Partial` and
//! `JobFailed`), after the job's earlier failure.

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::compat::{self, HostInfo, Mismatch};
use super::wake::{self, Mac, WAKE_TIME};
use super::wire::{
    self, Assembly, HEARTBEAT, LinkError, Opener, Sealer, ToClient, ToHost, incoming,
};
use super::{ClientId, RemoteHost};
use crate::{Command, Event, HostFirmware, JobFailure, LiveTarget, Lost, RowBand, Step, StepError};
use flextight::firmware::import::Role;
use flextight::scanner::ScanInfo;

/// A request to the host and its payload (empty but for [`ToHost::SendFirmware`]).
type Request = (ToHost, Vec<u8>);

/// How long connecting to a host may take.
const DIAL: Duration = Duration::from_secs(5);
/// Between two tries to reach a host that wakes.
const WAKE_RETRY: Duration = Duration::from_secs(2);
/// How long a host program may take to start on a computer that is awake.
const START_TIME: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    /// Connecting, or connected: commands go to the host.
    Open,
    /// The connection was lost, why in English and, when known, as values;
    /// [`Command::Reconnect`] dials again.
    Lost(String, Option<Lost>),
    /// Ended on purpose, or never made: the session goes back to local scanners.
    Closed,
}

/// What the link knows about the work it sent, to end it cleanly when the connection is lost.
struct Track {
    phase: Phase,
    /// Batch jobs sent and not started, in order.
    queued: Vec<u64>,
    running: Option<u64>,
    /// A preview or batch was sent and no Idle came back yet.
    busy: bool,
    rows: Assembly,
    /// The next Connected is a reconnect.
    reconnect: bool,
    /// A job whose partial scan arrived; its failure, which follows, completes its result.
    partial: Option<u64>,
    /// The job reading its image, its name and the info its scan will carry
    /// ([`Event::JobScanning`]), so its rows can become a partial scan if the host is lost.
    scanning: Option<(u64, String, ScanInfo)>,
    stream: Option<TcpStream>,
}

struct Shared {
    host: RemoteHost,
    id: ClientId,
    events: async_channel::Sender<Event>,
    track: Mutex<Track>,
    /// To the host, for confirming results as they arrive.
    requests: mpsc::Sender<Request>,
    /// Why the connection could not be made, for a caller that wants more than the message.
    dial_error: Mutex<Option<LinkError>>,
    /// What the host said about itself in its Welcome: its flexctl and its features.
    peer: Mutex<Peer>,
}

/// The host as its Welcome describes it.
#[derive(Default)]
struct Peer {
    info: Option<HostInfo>,
    features: Vec<String>,
    /// Its scanner firmware, as it last said.
    firmware: Option<HostFirmware>,
    /// Its network adapter's hardware address.
    mac: Option<Mac>,
}

/// The step a command is, for the error that answers it without the host.
fn step_of(c: &Command) -> Option<Step> {
    match c {
        Command::Preview { .. } => Some(Step::Preview),
        Command::Scan(_) => Some(Step::Scan),
        Command::ReadUsage => Some(Step::ReadUsage),
        Command::CheckFocus(_) => Some(Step::CheckFocus),
        Command::Detail(_) => Some(Step::Detail),
        _ => None,
    }
}

/// A connection to a scanner host, made in the background.
pub struct Link {
    shared: Arc<Shared>,
    requests: mpsc::Sender<Request>,
}

impl Link {
    /// Starts connecting to `host` as client `id`; `reconnect` when it replaces a lost
    /// connection.
    pub fn open(
        host: RemoteHost,
        id: ClientId,
        events: async_channel::Sender<Event>,
        reconnect: bool,
    ) -> Link {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            host,
            id,
            events,
            requests: tx.clone(),
            dial_error: Mutex::new(None),
            peer: Mutex::new(Peer::default()),
            track: Mutex::new(Track {
                phase: Phase::Open,
                queued: Vec::new(),
                running: None,
                busy: false,
                rows: Assembly::default(),
                reconnect,
                partial: None,
                scanning: None,
                stream: None,
            }),
        });
        let s = shared.clone();
        thread::Builder::new()
            .name("remote-link".into())
            .spawn(move || s.run(rx))
            .expect("spawn the network link thread");
        Link {
            shared,
            requests: tx,
        }
    }

    pub fn host(&self) -> &RemoteHost {
        &self.shared.host
    }

    /// Ended on purpose or never made: no longer the session's scanner.
    pub fn closed(&self) -> bool {
        self.shared.track.lock().unwrap().phase == Phase::Closed
    }

    pub fn lost(&self) -> bool {
        matches!(self.shared.track.lock().unwrap().phase, Phase::Lost(..))
    }

    /// Sends a session command; without a connection it is answered here, as the local
    /// session answers without a scanner.
    pub fn command(&self, c: Command) {
        let mut t = self.shared.track.lock().unwrap();
        let during = step_of(&c);
        if let Phase::Lost(why, lost) = &t.phase {
            if let Some(during) = during {
                let (why, lost) = (Some(why.clone()), lost.clone());
                drop(t);
                self.shared.emit(Event::Error {
                    during,
                    error: StepError::NoScanner { why, lost },
                });
            } else if let Command::Disconnect = c {
                t.phase = Phase::Closed;
                drop(t);
                self.shared.emit(Event::Disconnected {
                    reason: None,
                    watching: false,
                    lost: None,
                });
            }
            return;
        }
        let jobs: Vec<u64> = match &c {
            Command::Scan(jobs) => jobs.iter().map(|j| j.id).collect(),
            _ => Vec::new(),
        };
        let busy = matches!(
            c,
            Command::Scan(_)
                | Command::Preview { .. }
                | Command::CheckFocus(_)
                | Command::Detail(_)
        );
        let r = ToHost::command(c);
        if let Some(lacks) = self.lacks(&r) {
            drop(t);
            if let Some(during) = during {
                self.shared.emit(Event::Error {
                    during,
                    error: StepError::Incompatible(lacks),
                });
            }
            return;
        }
        t.queued.extend(jobs);
        t.busy |= busy;
        drop(t);
        let _ = self.requests.send((r, Vec::new()));
    }

    /// Why the host cannot take `r`: it was added after the major version, and the host does
    /// not list its feature.
    fn lacks(&self, r: &ToHost) -> Option<Mismatch> {
        let feature = r.feature()?;
        let peer = self.shared.peer.lock().unwrap();
        (!compat::has(&peer.features, feature)).then(|| Mismatch {
            ours: wire::VERSION,
            theirs: wire::VERSION,
            host: peer.info.clone(),
            feature: Some(feature.to_string()),
        })
    }

    /// Whether the host lists `feature`, for the app to offer only what the host can do.
    pub fn host_has(&self, feature: &str) -> bool {
        compat::has(&self.shared.peer.lock().unwrap().features, feature)
    }

    /// The host's flexctl, as its Welcome said; None before it or from an older host.
    pub fn host_info(&self) -> Option<HostInfo> {
        self.shared.peer.lock().unwrap().info.clone()
    }

    /// The host's scanner firmware, as it last said; None before its Welcome or from a host
    /// without [`compat::FIRMWARE`].
    pub fn host_firmware(&self) -> Option<HostFirmware> {
        self.shared.peer.lock().unwrap().firmware.clone()
    }

    /// The hardware address to wake the host with later; None before its Welcome, and from a host
    /// that did not say one.
    pub fn host_mac(&self) -> Option<Mac> {
        self.shared.peer.lock().unwrap().mac
    }

    /// Sends a firmware set (`files`, imported from `source`) for the host to check and keep.
    /// The host answers with [`Event::HostFirmware`]; without a connection, or from a host
    /// that cannot take it, an [`Event::Error`] of [`Step::SendFirmware`] answers instead.
    pub fn send_firmware(&self, source: &str, files: &[(Role, Vec<u8>)]) {
        let (r, payload) = wire::send_firmware(source, files);
        let during = Step::SendFirmware;
        if let Phase::Lost(why, _) = &self.shared.track.lock().unwrap().phase {
            return self.shared.emit(Event::Error {
                during,
                error: StepError::Unreachable {
                    address: self.shared.host.address.clone(),
                    why: why.clone(),
                },
            });
        }
        if let Some(lacks) = self.lacks(&r) {
            return self.shared.emit(Event::Error {
                during,
                error: StepError::Incompatible(lacks),
            });
        }
        let _ = self.requests.send((r, payload));
    }

    /// Sends a call that has no command (cancel, skip, reorder) while connected.
    pub fn call(&self, r: ToHost) {
        if self.shared.track.lock().unwrap().phase == Phase::Open && self.lacks(&r).is_none() {
            let _ = self.requests.send((r, Vec::new()));
        }
    }

    /// Ends the connection without a word (another scanner is being connected).
    pub fn close(&self) {
        let mut t = self.shared.track.lock().unwrap();
        t.phase = Phase::Closed;
        if let Some(s) = t.stream.take() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Why the connection could not be made, once: set when it was not (the session gets an
    /// [`Event::Error`] saying so).
    pub fn take_dial_error(&self) -> Option<LinkError> {
        self.shared.dial_error.lock().unwrap().take()
    }

    /// Test hook: cuts the connection as a network failure would.
    pub fn sever(&self) {
        if let Some(s) = &self.shared.track.lock().unwrap().stream {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.close();
    }
}

/// A TCP connection to `address` (host or host:port), ready for the handshake.
pub(crate) fn tcp(address: &str) -> Result<TcpStream, LinkError> {
    let addrs: Vec<_> = super::socket_address(address).to_socket_addrs()?.collect();
    let mut last = None;
    for a in addrs {
        match TcpStream::connect_timeout(&a, DIAL) {
            Ok(s) => {
                wire::prepare(&s)?;
                return Ok(s);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(LinkError::Io(last.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "the address names no host")
    })))
}

/// Calls `dial` until it works, with a packet that wakes the host before each try. Only a host
/// that does not answer is tried again, until `until` is over or `open` says to stop. One that
/// refuses is awake, so it gets only `refused` more, for its host program to start.
fn dial_waking<T>(
    mut wake: impl FnMut(),
    mut dial: impl FnMut() -> Result<T, LinkError>,
    open: impl Fn() -> bool,
    until: Duration,
    refused: Duration,
    pause: Duration,
) -> Result<T, LinkError> {
    let mut end = Instant::now() + until;
    let mut awake = false;
    loop {
        wake();
        match dial() {
            Err(LinkError::Io(e))
                if !awake && e.kind() == std::io::ErrorKind::ConnectionRefused && open() =>
            {
                awake = true;
                end = end.min(Instant::now() + refused);
                thread::sleep(pause.min(refused));
            }
            // An answer that breaks off is no sleeping host.
            Err(LinkError::Io(e))
                if e.kind() != std::io::ErrorKind::UnexpectedEof
                    && open()
                    && Instant::now() + pause < end =>
            {
                log::debug!("the scanner host does not answer yet: {e}");
                thread::sleep(pause);
            }
            r => return r,
        }
    }
}

/// The host's Welcome.
struct Welcome {
    name: String,
    held: Vec<u64>,
    peer: Peer,
}

/// Connects and says who this client is. While the host finishes a scan this client's last
/// connection left, how far it got shows as progress.
fn dial(
    host: &RemoteHost,
    id: ClientId,
    emit: impl Fn(Event),
) -> Result<(TcpStream, Sealer, Opener, Welcome), LinkError> {
    let s = tcp(&host.address)?;
    let (mut sealer, mut opener) = wire::client_handshake(&s, &host.secret)?;
    sealer.send(&ToHost::identify(id), &[])?;
    loop {
        return match opener.recv::<ToClient>()? {
            (
                ToClient::Welcome {
                    host,
                    held,
                    info,
                    features,
                    firmware,
                    mac,
                },
                _,
            ) => Ok((
                s,
                sealer,
                opener,
                Welcome {
                    name: host,
                    held,
                    peer: Peer {
                        info,
                        features,
                        firmware,
                        mac,
                    },
                },
            )),
            (ToClient::Busy(who), _) => Err(LinkError::Busy(who)),
            (ToClient::Ping, _) => continue,
            (ToClient::Finishing { job, fraction }, _) => {
                emit(Event::Progress {
                    fraction,
                    message: format!(
                        "Scan {job} is finishing on the scanner host; Flexdrum \
                         collects it when it is done"
                    ),
                });
                continue;
            }
            (other, _) => Err(LinkError::Protocol(format!("{other:?} before Welcome"))),
        };
    }
}

impl Shared {
    fn emit(&self, e: Event) {
        let _ = self.events.send_blocking(e);
    }

    /// Connects, then sends requests (and a heartbeat when there are none) until the link ends.
    fn run(self: Arc<Self>, rx: mpsc::Receiver<Request>) {
        let progress = |e| {
            if self.track.lock().unwrap().phase == Phase::Open {
                self.emit(e);
            }
        };
        let dialed = match self.host.wake {
            Some(mac) => dial_waking(
                || {
                    if let Err(e) = wake::wake(mac, &self.host.address) {
                        log::warn!("cannot send the packet that wakes the scanner host: {e}");
                    }
                },
                || dial(&self.host, self.id, progress),
                || self.track.lock().unwrap().phase == Phase::Open,
                WAKE_TIME,
                START_TIME,
                WAKE_RETRY,
            ),
            None => dial(&self.host, self.id, progress),
        };
        let (stream, mut sealer, opener) = match dialed {
            Ok((stream, sealer, opener, Welcome { name, held, peer })) => {
                log::info!(
                    "connected to scanner host {name} at {} (flexctl {}, features {:?})",
                    self.host.address,
                    peer.info.as_ref().map_or("?", |i| i.version.as_str()),
                    peer.features
                );
                if let Some(f) = &peer.firmware {
                    self.emit(Event::HostFirmware(f.clone()));
                }
                *self.peer.lock().unwrap() = peer;
                if !held.is_empty() {
                    log::info!("collecting scans {held:?}, finished while the connection was down");
                }
                (stream, sealer, opener)
            }
            Err(e) => return self.dial_failed(e),
        };
        {
            let mut t = self.track.lock().unwrap();
            if t.phase != Phase::Open {
                let _ = stream.shutdown(std::net::Shutdown::Both);
                return;
            }
            t.stream = Some(stream);
        }
        let s = self.clone();
        thread::Builder::new()
            .name("remote-link-read".into())
            .spawn(move || s.read(opener))
            .expect("spawn the network reader thread");
        loop {
            let (r, payload) = match rx.recv_timeout(HEARTBEAT) {
                Ok(r) => r,
                Err(RecvTimeoutError::Timeout) => (ToHost::Ping, Vec::new()),
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if self.track.lock().unwrap().phase != Phase::Open {
                break;
            }
            if let Err(e) = sealer.send(&r, &payload) {
                self.lose(e.to_string());
                break;
            }
        }
        sealer.shutdown();
    }

    fn dial_failed(&self, e: LinkError) {
        let mut t = self.track.lock().unwrap();
        if t.phase != Phase::Open {
            return;
        }
        let during = if t.reconnect {
            Step::Reconnect
        } else {
            Step::Connect
        };
        let error = match &e {
            LinkError::Incompatible(m) => StepError::Incompatible(m.clone()),
            _ => StepError::Unreachable {
                address: self.host.address.clone(),
                why: e.to_string(),
            },
        };
        let what = error.describe(during);
        if t.reconnect {
            t.phase = Phase::Lost(what.clone(), None);
        } else {
            t.phase = Phase::Closed;
        }
        drop(t);
        log::warn!("{what}");
        *self.dial_error.lock().unwrap() = Some(e);
        self.emit(Event::Error { during, error });
    }

    /// Receives the host's messages until the link ends.
    fn read(&self, mut opener: Opener) {
        loop {
            let msg = opener.recv::<ToClient>();
            let mut t = self.track.lock().unwrap();
            if t.phase != Phase::Open {
                return;
            }
            match msg {
                Ok((ToClient::Event(e), _)) => {
                    let Some(e) = incoming(e, &mut t.rows) else {
                        log::warn!("a partial scan from the scanner host arrived incomplete");
                        continue;
                    };
                    let end = self.note(&mut t, &e);
                    let received = match &e {
                        Event::Scanned { job, .. } => Some(*job),
                        Event::Partial { job, .. } => {
                            t.partial = Some(*job);
                            None
                        }
                        Event::JobFailed { job, .. } if t.partial == Some(*job) => {
                            t.partial = None;
                            Some(*job)
                        }
                        _ => None,
                    };
                    let e = match e {
                        Event::Connected {
                            name,
                            serial,
                            firmware,
                            simulated,
                            reconnected,
                            model,
                        } => Event::Connected {
                            name,
                            serial,
                            firmware,
                            simulated,
                            reconnected: reconnected || std::mem::take(&mut t.reconnect),
                            model,
                        },
                        e => e,
                    };
                    self.emit(e);
                    if let Some(job) = received {
                        let _ = self.requests.send((ToHost::Received(job), Vec::new()));
                    }
                    if end {
                        t.phase = Phase::Closed;
                        if let Some(s) = t.stream.take() {
                            let _ = s.shutdown(std::net::Shutdown::Both);
                        }
                        return;
                    }
                }
                Ok((
                    ToClient::Rows {
                        target,
                        width,
                        total,
                        first,
                        live,
                    },
                    payload,
                )) => {
                    let band = RowBand {
                        target,
                        width,
                        total,
                        first,
                        data: wire::samples(&payload),
                    };
                    if let Err(e) = t.rows.add(&band) {
                        log::warn!("rows from the scanner host: {e}");
                    }
                    if live {
                        self.emit(Event::Rows(band));
                    }
                }
                Ok((ToClient::Ping, _)) => {}
                Ok((ToClient::Firmware(f), _)) => {
                    drop(t);
                    self.peer.lock().unwrap().firmware = Some(f.clone());
                    self.emit(Event::HostFirmware(f));
                }
                Ok((other, _)) => {
                    drop(t);
                    return self.lose(format!("unexpected {other:?}"));
                }
                Err(e) => {
                    drop(t);
                    return self.lose(e.to_string());
                }
            }
        }
    }

    /// Follows the work the host reports; true when the link is done (disconnected on request).
    fn note(&self, t: &mut Track, e: &Event) -> bool {
        match e {
            Event::JobStarted { job } => {
                t.queued.retain(|j| j != job);
                t.running = Some(*job);
            }
            Event::JobScanning { job, name, info } => {
                t.scanning = Some((*job, name.clone(), info.clone()));
            }
            Event::Scanned { job, .. } | Event::JobFailed { job, .. } => {
                if t.scanning.as_ref().is_some_and(|(j, ..)| j == job) {
                    t.scanning = None;
                }
                t.rows.forget(LiveTarget::Job(*job));
                t.queued.retain(|j| j != job);
                if t.running == Some(*job) {
                    t.running = None;
                }
            }
            Event::Idle => {
                t.scanning = None;
                t.rows.clear();
                t.busy = false;
                t.running = None;
                t.queued.clear();
            }
            Event::Disconnected { reason: None, .. } => return true,
            _ => {}
        }
        false
    }

    /// The connection is gone: the work in flight ends as it does when a local scanner is lost.
    fn lose(&self, why: String) {
        let mut t = self.track.lock().unwrap();
        if t.phase != Phase::Open {
            return;
        }
        let lost = Lost::HostLink {
            address: self.host.address.clone(),
            error: why.clone(),
        };
        let what = lost.to_string();
        log::warn!("{what}");
        t.phase = Phase::Lost(what.clone(), Some(lost.clone()));
        if let Some(s) = t.stream.take() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        // The rows of the scan the network cut short, for the user to keep if the host never
        // comes back with the whole scan (#307).
        let scanning = t.scanning.take();
        let partial = t.running.zip(scanning).and_then(|(job, (j, name, info))| {
            (job == j).then_some(())?;
            let image = t.rows.take_partial(LiveTarget::Job(job))?;
            let rows = image.height as u32;
            Some(Event::Partial {
                job,
                name,
                image,
                info,
                rows,
            })
        });
        t.rows.clear();
        if let Some(p) = partial {
            self.emit(p);
        }
        if let Some(job) = t.running.take() {
            self.emit(Event::JobFailed {
                job,
                error: JobFailure::HostLost { why: why.clone() },
            });
        }
        self.emit(Event::Disconnected {
            reason: Some(what),
            watching: false,
            lost: Some(lost),
        });
        for job in std::mem::take(&mut t.queued) {
            self.emit(Event::JobFailed {
                job,
                error: JobFailure::NotScanned,
            });
        }
        if std::mem::take(&mut t.busy) {
            self.emit(Event::Idle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silent() -> LinkError {
        LinkError::Io(std::io::ErrorKind::TimedOut.into())
    }

    #[test]
    fn a_host_that_wakes_is_tried_until_it_answers() {
        let (mut packets, mut tries) = (0, 0);
        let r = dial_waking(
            || packets += 1,
            || {
                tries += 1;
                if tries < 3 { Err(silent()) } else { Ok(tries) }
            },
            || true,
            Duration::from_secs(5),
            Duration::ZERO,
            Duration::from_millis(1),
        );
        assert_eq!(r.unwrap(), 3);
        assert_eq!(packets, 3);
    }

    #[test]
    fn a_host_that_refuses_is_awake_and_gets_less_time() {
        let begin = Instant::now();
        let r: Result<(), _> = dial_waking(
            || {},
            || Err(LinkError::Io(std::io::ErrorKind::ConnectionRefused.into())),
            || true,
            Duration::from_secs(60),
            Duration::from_millis(50),
            Duration::from_millis(10),
        );
        assert!(r.is_err() && begin.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn waking_ends_on_an_answer_a_stop_and_the_time() {
        let run = |e: fn() -> LinkError, open: bool, until: u64| {
            let mut tries = 0;
            let r: Result<(), _> = dial_waking(
                || {},
                || {
                    tries += 1;
                    Err(e())
                },
                || open,
                Duration::from_millis(until),
                Duration::ZERO,
                Duration::from_millis(10),
            );
            assert!(r.is_err());
            tries
        };
        // The host is awake and says no.
        assert_eq!(run(|| LinkError::Refused, true, 5000), 1);
        assert_eq!(run(silent, false, 5000), 1);
        assert!((1..=5).contains(&run(silent, true, 50)));
    }
}
