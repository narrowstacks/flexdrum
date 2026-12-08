//! The app's end of a connection to a scanner host: commands go out, the host's events come
//! back as the session's own [`Event`]s. A lost connection ends like a lost scanner: the job
//! that was running fails, then [`Event::Disconnected`], then the queued jobs fail with
//! [`NOT_SCANNED`].

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::RemoteHost;
use super::wire::{
    self, Assembly, HEARTBEAT, LinkError, Opener, Sealer, ToClient, ToHost, incoming,
};
use crate::{Command, Event, LiveTarget, NOT_SCANNED, RowBand};

/// How long connecting to a host may take.
const DIAL: Duration = Duration::from_secs(5);

/// Why the running job fails when the connection to the host is lost.
pub const HOST_LOST: &str = "the connection to the scanner host was lost";

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    /// Connecting, or connected: commands go to the host.
    Open,
    /// The connection was lost; [`Command::Reconnect`] dials again.
    Lost(String),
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
    stream: Option<TcpStream>,
}

struct Shared {
    host: RemoteHost,
    events: async_channel::Sender<Event>,
    track: Mutex<Track>,
}

/// A connection to a scanner host, made in the background.
pub(crate) struct Link {
    shared: Arc<Shared>,
    requests: mpsc::Sender<ToHost>,
}

impl Link {
    /// Starts connecting to `host`; `reconnect` when it replaces a lost connection.
    pub fn open(host: RemoteHost, events: async_channel::Sender<Event>, reconnect: bool) -> Link {
        let shared = Arc::new(Shared {
            host,
            events,
            track: Mutex::new(Track {
                phase: Phase::Open,
                queued: Vec::new(),
                running: None,
                busy: false,
                rows: Assembly::default(),
                reconnect,
                stream: None,
            }),
        });
        let (tx, rx) = mpsc::channel();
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
        matches!(self.shared.track.lock().unwrap().phase, Phase::Lost(_))
    }

    /// Sends a session command; without a connection it is answered here, as the local
    /// session answers without a scanner.
    pub fn command(&self, c: Command) {
        let mut t = self.shared.track.lock().unwrap();
        if let Phase::Lost(why) = &t.phase {
            match c {
                Command::Preview { .. } | Command::Scan(_) | Command::ReadUsage => {
                    let why = why.clone();
                    drop(t);
                    self.shared
                        .emit(Event::Error(format!("No scanner connected. {why}")));
                }
                Command::Disconnect => {
                    t.phase = Phase::Closed;
                    drop(t);
                    self.shared.emit(Event::Disconnected {
                        reason: None,
                        watching: false,
                    });
                }
                _ => {}
            }
            return;
        }
        match &c {
            Command::Scan(jobs) => {
                t.queued.extend(jobs.iter().map(|j| j.id));
                t.busy = true;
            }
            Command::Preview { .. } => t.busy = true,
            _ => {}
        }
        drop(t);
        let _ = self.requests.send(ToHost::command(c));
    }

    /// Sends a call that has no command (cancel, skip, reorder) while connected.
    pub fn call(&self, r: ToHost) {
        if self.shared.track.lock().unwrap().phase == Phase::Open {
            let _ = self.requests.send(r);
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

fn dial(host: &RemoteHost) -> Result<(TcpStream, Sealer, Opener, String), LinkError> {
    let address = host.socket_address();
    let addrs: Vec<_> = address.to_socket_addrs()?.collect();
    let mut last = None;
    for a in addrs {
        match TcpStream::connect_timeout(&a, DIAL) {
            Ok(s) => {
                wire::prepare(&s)?;
                let (sealer, mut opener) = wire::client_handshake(&s, &host.secret)?;
                return match opener.recv::<ToClient>()? {
                    (ToClient::Welcome { host }, _) => Ok((s, sealer, opener, host)),
                    (ToClient::Busy(who), _) => Err(LinkError::Busy(who)),
                    (other, _) => Err(LinkError::Protocol(format!("{other:?} before Welcome"))),
                };
            }
            Err(e) => last = Some(e),
        }
    }
    Err(LinkError::Io(last.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "the address names no host")
    })))
}

impl Shared {
    fn emit(&self, e: Event) {
        let _ = self.events.send_blocking(e);
    }

    /// Connects, then sends requests (and a heartbeat when there are none) until the link ends.
    fn run(self: Arc<Self>, rx: mpsc::Receiver<ToHost>) {
        let (stream, mut sealer, opener) = match dial(&self.host) {
            Ok((stream, sealer, opener, name)) => {
                log::info!("connected to scanner host {name} at {}", self.host.address);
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
            let r = match rx.recv_timeout(HEARTBEAT) {
                Ok(r) => r,
                Err(RecvTimeoutError::Timeout) => ToHost::Ping,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if self.track.lock().unwrap().phase != Phase::Open {
                break;
            }
            if let Err(e) = sealer.send(&r, &[]) {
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
        let what = if t.reconnect {
            let what = format!("Could not reconnect to {}: {e}", self.host.address);
            t.phase = Phase::Lost(what.clone());
            what
        } else {
            t.phase = Phase::Closed;
            format!("Could not connect to {}: {e}", self.host.address)
        };
        drop(t);
        log::warn!("{what}");
        self.emit(Event::Error(what));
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
                    let e = match e {
                        Event::Connected {
                            name,
                            serial,
                            firmware,
                            simulated,
                            reconnected,
                        } => Event::Connected {
                            name,
                            serial,
                            firmware,
                            simulated,
                            reconnected: reconnected || std::mem::take(&mut t.reconnect),
                        },
                        e => e,
                    };
                    self.emit(e);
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
            Event::Scanned { job, .. } | Event::JobFailed { job, .. } => {
                t.rows.forget(LiveTarget::Job(*job));
                t.queued.retain(|j| j != job);
                if t.running == Some(*job) {
                    t.running = None;
                }
            }
            Event::Idle => {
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
        let what = format!(
            "Lost the connection to the scanner host {}: {why}",
            self.host.address
        );
        log::warn!("{what}");
        t.phase = Phase::Lost(what.clone());
        if let Some(s) = t.stream.take() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        t.rows.clear();
        if let Some(job) = t.running.take() {
            self.emit(Event::JobFailed {
                job,
                error: format!("{HOST_LOST}: {why}"),
            });
        }
        self.emit(Event::Disconnected {
            reason: Some(what),
            watching: false,
        });
        for job in std::mem::take(&mut t.queued) {
            self.emit(Event::JobFailed {
                job,
                error: NOT_SCANNED.into(),
            });
        }
        if std::mem::take(&mut t.busy) {
            self.emit(Event::Idle);
        }
    }
}
