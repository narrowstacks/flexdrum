//! A scanner on a scanner host as a blocking session, with the same calls as a local
//! [`flextight::api::Session`]: what it can do, reading the holder, and scans into
//! [`LinearScan`]. It runs over the same [`Link`] and messages as Flexdrum's app, and builds its
//! scans from [`ScanSpec`] the way a local session does. Firmware is the host's job.

use std::thread;
use std::time::{Duration, Instant};

use flextight::api::{
    self, Capabilities, Detection, HolderDetection, LinearScan, Observer, PartialScan, ScanSpec,
};
use flextight::frames::{FRAMES_848, Frame};

use crate::client::Link;
use crate::wire::{LinkError, ToHost};
use crate::{ClientId, Command, Event, JobFailure, RemoteHost, ScanJob, Secret, Step, StepError};

/// How long connecting may take: dialing, the handshake and the host opening its scanner.
const CONNECT: Duration = Duration::from_secs(60);
/// How long closing waits for the host to let go of its scanner.
const CLOSE: Duration = Duration::from_secs(5);
/// How often a wait looks for events and at the observer's cancel.
const POLL: Duration = Duration::from_millis(10);

/// Why a call on a [`RemoteSession`] failed. [`Error::Scanner`] is the scanner's own error as
/// the host reported it, classified as a local one; the rest are about the host and the
/// network. The classification calls answer as [`flextight::Error`]'s do.
#[derive(Debug)]
pub enum Error {
    /// What the scanner (or the driver next to it) reported.
    Scanner(flextight::Error),
    /// The host could not be reached, or the connection to it, or to its scanner, was lost.
    /// Connect again.
    Connection(String),
    /// The host refused: a wrong secret or code, another protocol version, or not a scanner
    /// host at all. The message says what to change.
    Refused(String),
    /// The host serves another client now; try again later.
    Busy(String),
    /// The host broke the protocol: an image that did not arrive whole, or a failure this
    /// session cannot cause (a removed job, a holder check it never asked for).
    Host(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Scanner(e) => write!(f, "{e}"),
            Error::Connection(m) | Error::Refused(m) | Error::Host(m) => f.write_str(m),
            Error::Busy(m) => write!(f, "the scanner host is busy: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<flextight::Error> for Error {
    fn from(e: flextight::Error) -> Error {
        Error::Scanner(e)
    }
}

impl Error {
    /// The same call may well succeed if made again ([`flextight::Error::is_retryable`]), or
    /// the host is busy with another client.
    pub fn is_retryable(&self) -> bool {
        match self {
            Error::Scanner(e) => e.is_retryable(),
            Error::Busy(_) => true,
            _ => false,
        }
    }

    pub fn is_canceled(&self) -> bool {
        matches!(self, Error::Scanner(e) if e.is_canceled())
    }

    /// The session cannot be used again; connect again once the host (or its scanner) is back.
    pub fn connection_lost(&self) -> bool {
        match self {
            Error::Scanner(e) => e.connection_lost(),
            Error::Connection(_) => true,
            _ => false,
        }
    }

    pub fn needs_power_cycle(&self) -> bool {
        matches!(self, Error::Scanner(e) if e.needs_power_cycle())
    }
}

/// Why [`RemoteSession::scan`] failed, and the rows the host's scan read before that: the
/// remote twin of [`api::ScanError`]. `?` turns it into an [`Error`], dropping the rows.
#[derive(Debug)]
pub struct ScanError {
    pub error: Error,
    /// The rows the host sent back: only when the host lost its scanner mid-scan. A canceled
    /// remote scan, or one cut off by the network between here and the host, has none.
    pub partial: Option<Box<PartialScan>>,
}

impl ScanError {
    /// A failure with no rows to hand back.
    pub fn new(error: impl Into<Error>) -> ScanError {
        ScanError {
            error: error.into(),
            partial: None,
        }
    }
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for ScanError {}

impl From<ScanError> for Error {
    fn from(e: ScanError) -> Error {
        e.error
    }
}

impl From<api::ScanError> for ScanError {
    fn from(e: api::ScanError) -> ScanError {
        ScanError {
            error: e.error.into(),
            partial: e.partial,
        }
    }
}

/// A connection or pairing failure as an [`Error`].
pub fn link_error(e: LinkError) -> Error {
    match e {
        LinkError::Io(_) => Error::Connection(e.to_string()),
        LinkError::Busy(who) => Error::Busy(who),
        LinkError::Protocol(_) => Error::Host(e.to_string()),
        LinkError::NotFlexdrum
        | LinkError::Version { .. }
        | LinkError::Refused
        | LinkError::NotPairing
        | LinkError::WrongCode => Error::Refused(e.to_string()),
    }
}

/// A job's failure as the host reported it, as this session's error.
fn job_error(f: JobFailure) -> Error {
    let text = f.to_string();
    match f {
        JobFailure::Scanner(e) => Error::Scanner(e),
        JobFailure::Canceled => Error::Scanner(flextight::Error::Canceled),
        JobFailure::NotScanned | JobFailure::HostLost { .. } => Error::Connection(text),
        // This session neither removes jobs nor checks the holder: from the host, a fault.
        JobFailure::Removed | JobFailure::HolderChanged { .. } | JobFailure::Incomplete => {
            Error::Host(text)
        }
    }
}

/// A step's failure as the host reported it, as this session's error.
fn step_error(during: Step, e: StepError) -> Error {
    let text = e.describe(during);
    match e {
        StepError::Scanner(e) => Error::Scanner(e),
        StepError::NoScanner { .. }
        | StepError::NothingToReconnect
        | StepError::NoScannerOnHost
        | StepError::Unreachable { .. } => Error::Connection(text),
        StepError::Incomplete => Error::Host(text),
    }
}

/// A scanner on a scanner host, held for as many scans as the caller wants. Dropping it lets
/// the host's scanner go.
pub struct RemoteSession {
    link: Link,
    events: async_channel::Receiver<Event>,
    address: String,
    scanner: String,
    serial: String,
    firmware: String,
    simulated: bool,
    capabilities: Capabilities,
    /// Why the session cannot be used any more.
    lost: Option<String>,
    next_job: u64,
}

impl RemoteSession {
    /// Connects to the scanner host at `address` (host or host:port, the port defaulting to
    /// [`crate::DEFAULT_PORT`]) with its secret, and has it connect its scanner.
    pub fn connect(address: &str, secret: &Secret) -> Result<RemoteSession, Error> {
        let (tx, events) = async_channel::unbounded();
        let host = RemoteHost {
            address: address.to_owned(),
            secret: secret.clone(),
        };
        let link = Link::open(host, ClientId::generate(), tx, false);
        link.call(ToHost::Connect);
        let deadline = Instant::now() + CONNECT;
        loop {
            let Some(e) = recv(&events, deadline) else {
                return Err(Error::Connection(format!(
                    "the scanner host at {address} did not connect its scanner within {} s",
                    CONNECT.as_secs()
                )));
            };
            match e {
                Event::Connected {
                    name,
                    serial,
                    firmware,
                    simulated,
                    ..
                } => {
                    let capabilities = Capabilities::for_scanner(&name).ok_or_else(|| {
                        flextight::Error::Unsupported(format!("{name} on the scanner host"))
                    })?;
                    return Ok(RemoteSession {
                        link,
                        events,
                        address: address.to_owned(),
                        scanner: name,
                        serial,
                        firmware,
                        simulated,
                        capabilities,
                        lost: None,
                        next_job: 1,
                    });
                }
                Event::Error { during, error } => {
                    return Err(match link.take_dial_error() {
                        Some(e) => link_error(e),
                        None => step_error(during, error),
                    });
                }
                Event::Disconnected {
                    reason: Some(r), ..
                } => return Err(Error::Connection(r)),
                _ => {}
            }
        }
    }

    /// The address connected to, as given.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// The scanner's vendor and product, e.g. "Imacon Flextight 848".
    pub fn scanner_name(&self) -> &str {
        &self.scanner
    }

    /// The serial number, or "" when the scanner would not report one.
    pub fn serial(&self) -> &str {
        &self.serial
    }

    /// The scanner's firmware revision, e.g. "R185".
    pub fn firmware_revision(&self) -> &str {
        &self.firmware
    }

    /// The host serves its simulator, not a scanner.
    pub fn simulated(&self) -> bool {
        self.simulated
    }

    /// What the host's scanner can do: its model's, as for a local scanner.
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// Reads the code strip of the holder in the host's scanner. Moves the drum; takes a few
    /// seconds. The protocol has no call for this alone: the host is asked for a preview of
    /// the holder it finds, which is canceled once the holder is known.
    pub fn detect_holder(&mut self, obs: &mut dyn Observer) -> Result<HolderDetection, Error> {
        let (detection, frame) = self.read_holder(obs)?;
        Ok(HolderDetection::new(detection, frame.as_ref()))
    }

    fn read_holder(&mut self, obs: &mut dyn Observer) -> Result<(Detection, Option<Frame>), Error> {
        self.usable()?;
        self.link.command(Command::Preview {
            frame: FRAMES_848[0],
            detect: Some(Vec::new()),
        });
        let mut found = None;
        let mut failure = None;
        self.until_idle(obs, |e, link| match e {
            Event::Progress { fraction, message } if found.is_none() => {
                obs_progress(fraction, &message)
            }
            Event::HolderDetected { detection, frame } => {
                found = Some((detection, frame));
                // The preview of it is not wanted.
                link.call(ToHost::Cancel);
                None
            }
            Event::Error { during, error } if found.is_none() => {
                failure = Some(step_error(during, error));
                None
            }
            _ => None,
        })?;
        match (found, failure) {
            (Some(found), _) => Ok(found),
            (None, Some(e)) => Err(e),
            (None, None) => Err(self.ended()),
        }
    }

    /// Scans `spec`, reporting progress to `obs` and canceling the host's scan when
    /// [`Observer::canceled`] turns true, as [`flextight::api::Session::scan`] does. When the
    /// host loses its scanner mid-scan, the rows it read come back in [`ScanError::partial`];
    /// a canceled scan, or one cut off by the network between here and the host, has none.
    pub fn scan(
        &mut self,
        spec: &ScanSpec,
        obs: &mut dyn Observer,
    ) -> Result<LinearScan, ScanError> {
        let read = match spec.frame {
            None => Some(self.read_holder(obs).map_err(ScanError::new)?),
            Some(_) => None,
        };
        let (frame, request) = spec
            .request(|| Ok(read.expect("the holder is read when no frame is named")))
            .map_err(ScanError::new)?;
        self.usable().map_err(ScanError::new)?;
        let id = self.next_job;
        self.next_job += 1;
        self.link.command(Command::Scan(vec![ScanJob {
            id,
            name: format!("scan {id}"),
            request,
            holder: None,
            check_holder: false,
        }]));
        let mut scanned = None;
        let mut partial = None;
        let mut failure = None;
        let model = self.capabilities.model.clone();
        self.until_idle(obs, |e, _| match e {
            Event::Progress { fraction, message } => obs_progress(fraction, &message),
            Event::Scanned {
                job, image, info, ..
            } if job == id => {
                scanned = Some((image, info));
                None
            }
            Event::Partial {
                job, image, info, ..
            } if job == id => {
                partial = Some(Box::new(PartialScan::from_driver(
                    image.width as u32,
                    image.data,
                    model.clone(),
                    spec.film,
                    &frame,
                    info,
                )));
                None
            }
            Event::JobFailed { job, error } if job == id => {
                failure = Some(job_error(error));
                None
            }
            Event::Error { during, error } => {
                failure.get_or_insert_with(|| step_error(during, error));
                None
            }
            _ => None,
        })
        .map_err(ScanError::new)?;
        match (scanned, failure) {
            (Some((image, info)), _) => Ok(LinearScan::from_driver(
                image.width as u32,
                image.data,
                model,
                spec.film,
                &frame,
                info,
            )),
            (None, Some(error)) => Err(ScanError { error, partial }),
            (None, None) => Err(ScanError {
                error: self.ended(),
                partial,
            }),
        }
    }

    fn usable(&mut self) -> Result<(), Error> {
        // The link can be lost between calls, its events still queued here.
        if self.lost.is_none() && (self.link.lost() || self.link.closed()) {
            while let Ok(e) = self.events.try_recv() {
                if let Event::Disconnected {
                    reason: Some(r), ..
                } = e
                {
                    self.lost = Some(r);
                }
            }
            if self.lost.is_none() {
                self.lost = Some(format!(
                    "the connection to the scanner host at {} ended",
                    self.address
                ));
            }
        }
        match &self.lost {
            Some(why) => Err(Error::Connection(why.clone())),
            None => Ok(()),
        }
    }

    fn ended(&self) -> Error {
        Error::Connection(
            self.lost.clone().unwrap_or_else(|| {
                format!("the scanner host at {} stopped answering", self.address)
            }),
        )
    }

    /// Hands the events of a command to `on` until the host is idle again, and the progress
    /// `on` returns to `obs`. Sends a cancel once when `obs` asks for one.
    fn until_idle(
        &mut self,
        obs: &mut dyn Observer,
        mut on: impl FnMut(Event, &Link) -> Option<(f32, String)>,
    ) -> Result<(), Error> {
        let mut canceled = false;
        loop {
            if !canceled && obs.canceled() {
                canceled = true;
                self.link.call(ToHost::Cancel);
            }
            let e = match self.events.try_recv() {
                Ok(e) => e,
                // Lost with nothing left to read: the link sent all it will.
                Err(async_channel::TryRecvError::Empty)
                    if self.link.closed() || self.link.lost() =>
                {
                    self.lost.get_or_insert_with(|| {
                        format!(
                            "the connection to the scanner host at {} ended",
                            self.address
                        )
                    });
                    return Ok(());
                }
                Err(async_channel::TryRecvError::Empty) => {
                    thread::sleep(POLL);
                    continue;
                }
                Err(async_channel::TryRecvError::Closed) => return Ok(()),
            };
            match e {
                Event::Idle => return Ok(()),
                Event::Disconnected {
                    reason: Some(r), ..
                } => {
                    self.lost = Some(r);
                }
                e => {
                    if let Some((fraction, message)) = on(e, &self.link) {
                        obs.progress(fraction, &message);
                    }
                }
            }
        }
    }
}

/// A progress event for [`RemoteSession::until_idle`] to report.
fn obs_progress(fraction: f32, message: &str) -> Option<(f32, String)> {
    Some((fraction, message.to_owned()))
}

/// The next event before `deadline`.
fn recv(events: &async_channel::Receiver<Event>, deadline: Instant) -> Option<Event> {
    loop {
        match events.try_recv() {
            Ok(e) => return Some(e),
            Err(async_channel::TryRecvError::Empty) if Instant::now() < deadline => {
                thread::sleep(POLL)
            }
            Err(_) => return None,
        }
    }
}

impl Drop for RemoteSession {
    /// Asks the host to let go of its scanner, so the next client finds it free at once.
    fn drop(&mut self) {
        if self.link.closed() || self.link.lost() {
            return;
        }
        self.link.command(Command::Disconnect);
        let deadline = Instant::now() + CLOSE;
        while !self.link.closed() && Instant::now() < deadline {
            thread::sleep(POLL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hosts_failures_classify_as_the_drivers_errors() {
        use flextight::Error as E;
        for code in [0x0900u16, 0x0400, 0x09F0, 0x0931, 0x0A07] {
            let e = job_error(JobFailure::Scanner(E::Scanner { code }));
            assert!(
                matches!(e, Error::Scanner(E::Scanner { code: c }) if c == code),
                "{code:04X}: {e:?}"
            );
        }
        assert!(job_error(JobFailure::Canceled).is_canceled());
        let gone = step_error(
            Step::Connect,
            StepError::Scanner(E::Disconnected("x".into())),
        );
        assert!(gone.connection_lost());
        for lost in [
            JobFailure::NotScanned,
            JobFailure::HostLost {
                why: "reset".into(),
            },
        ] {
            let text = lost.to_string();
            let e = job_error(lost);
            assert!(e.connection_lost() && !e.is_retryable(), "{e:?}");
            assert_eq!(e.to_string(), text);
        }
        let e = step_error(Step::Preview, StepError::NoScanner { why: None });
        assert!(e.connection_lost());
        assert_eq!(e.to_string(), "No scanner connected");
        let other = job_error(JobFailure::Incomplete);
        assert!(matches!(other, Error::Host(_)));
        assert!(!other.is_retryable() && !other.connection_lost());
    }

    #[test]
    fn link_errors_say_what_to_do() {
        let refused = link_error(LinkError::Refused);
        assert!(matches!(refused, Error::Refused(_)));
        assert!(refused.to_string().contains("refused the secret"));
        assert!(!refused.is_retryable() && !refused.connection_lost());
        assert!(link_error(LinkError::Busy("x".into())).is_retryable());
        let io = link_error(LinkError::Io(std::io::ErrorKind::ConnectionRefused.into()));
        assert!(io.connection_lost());
    }
}
