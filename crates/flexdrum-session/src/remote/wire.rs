//! The bytes on the network: the hello, the Noise handshake, encrypted frames, and the messages
//! (a JSON header plus raw row data). See docs/roadmap/network-scanning.md, Protocol.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use flexdrum_imaging::image::Image;
use flextight::calib_cache::CalPolicy;
use flextight::frames::Frame;
use flextight::holders::Detection;
use flextight::scanner::ScanInfo;
use flextight::usage::Usage;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use snow::StatelessTransportState;

use super::{ClientId, Secret};
use crate::{Command, Event, LiveTarget, RowBand, ScanJob};

/// Protocol version. Both ends must speak the same one: a host and an app from different
/// Flexdrum versions refuse each other with a clear message instead of misreading messages.
/// 2: the client says who it is first, the host keeps scans for a client whose connection
/// dropped (`Identify`, `Finishing`, `Welcome.held`, `Received`), and the client's hello says
/// whether it connects or pairs by code (#286).
pub const VERSION: u16 = 2;

/// First bytes of the hello, so a connection from something that is not Flexdrum fails at once.
const MAGIC: [u8; 4] = *b"FXDR";
/// Hello statuses. A client sends OK to connect or PAIR to pair by code; a host answers OK, or
/// VERSION, NOT_PAIRING or PAIR_BUSY and closes.
pub(super) const HELLO_OK: u16 = 0;
const HELLO_VERSION: u16 = 1;
pub(super) const HELLO_PAIR: u16 = 2;
pub(super) const HELLO_NOT_PAIRING: u16 = 3;
pub(super) const HELLO_PAIR_BUSY: u16 = 4;

/// What a client's hello asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    /// Open a connection with the shared secret.
    Connect,
    /// Pair by the code the host shows, to be given the secret.
    Pair,
}

/// Largest message either end accepts (a header and its row data); bigger ones end the
/// connection. Row data is sent in pieces well under it.
pub const MAX_MESSAGE: usize = 8 << 20;
/// Row data per message, in bytes (whole rows; a single wider row still goes alone).
pub const ROWS_CHUNK: usize = 4 << 20;

const NOISE: &str = "Noise_NNpsk0_25519_ChaChaPoly_SHA256";
/// Noise's own limit on one encrypted frame, and its tag.
const MAX_FRAME: usize = 65535;
const TAG: usize = 16;
const MAX_PLAIN: usize = MAX_FRAME - TAG;
/// The handshake messages are tiny; anything bigger is not a Flexdrum peer.
pub(super) const MAX_HANDSHAKE: usize = 1024;

/// How often an end with nothing to send says it is still there, and how long without hearing
/// anything (not even a partial message) the other end counts as gone.
pub const HEARTBEAT: Duration = Duration::from_secs(2);
pub const SILENCE: Duration = Duration::from_secs(10);
/// Socket read timeout: how often a waiting read checks for [`SILENCE`].
const POLL: Duration = Duration::from_millis(500);
/// A write that cannot hand its bytes to the network for this long (the other end stopped
/// reading) ends the connection.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Why a connection could not be made or ended.
#[derive(Debug)]
pub enum LinkError {
    Io(io::Error),
    /// The other end is not a Flexdrum host or client.
    NotFlexdrum,
    /// Protocol versions differ.
    Version {
        ours: u16,
        theirs: u16,
    },
    /// The host refused the secret.
    Refused,
    /// The host serves another client.
    Busy(String),
    /// Pairing was asked of a host that is not in pairing mode.
    NotPairing,
    /// The pairing code did not match the host's.
    WrongCode,
    /// A message that is too big, cannot be decrypted or does not parse.
    Protocol(String),
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkError::Io(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                write!(f, "the other end closed the connection")
            }
            LinkError::Io(e) => write!(f, "{e}"),
            LinkError::NotFlexdrum => write!(f, "not a Flexdrum scanner host"),
            LinkError::Version { ours, theirs } => write!(
                f,
                "the host speaks network protocol {theirs} and this Flexdrum speaks {ours}; \
                 run the same Flexdrum version on both machines"
            ),
            LinkError::Refused => write!(f, "the host refused the secret; check it on the host"),
            LinkError::Busy(who) => write!(f, "the host is busy: {who}"),
            LinkError::NotPairing => write!(
                f,
                "the host is not in pairing mode; start it with flexctl serve --lan --pair"
            ),
            LinkError::WrongCode => write!(
                f,
                "the code does not match the one the host shows (pairing ends after {} wrong \
                 codes)",
                super::pairing::MAX_FAILURES
            ),
            LinkError::Protocol(m) => write!(f, "network protocol error: {m}"),
        }
    }
}

impl From<io::Error> for LinkError {
    fn from(e: io::Error) -> LinkError {
        LinkError::Io(e)
    }
}

impl From<snow::Error> for LinkError {
    fn from(e: snow::Error) -> LinkError {
        LinkError::Protocol(e.to_string())
    }
}

/// Sets the socket up for [`read_full`] and bounded writes.
pub fn prepare(s: &TcpStream) -> io::Result<()> {
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(POLL))?;
    s.set_write_timeout(Some(WRITE_TIMEOUT))
}

/// The hello and handshake must be done within this, however slowly the bytes come.
pub const HANDSHAKE: Duration = Duration::from_secs(10);

/// Fills `buf`, failing when nothing at all arrives for [`SILENCE`] (a slow peer that keeps
/// sending, even a byte at a time, is fine).
/// With `until`, also fails at that time.
fn read_full(mut s: &TcpStream, buf: &mut [u8], until: Option<Instant>) -> io::Result<()> {
    let mut n = 0;
    let mut heard = Instant::now();
    while n < buf.len() {
        match s.read(&mut buf[n..]) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(k) => {
                n += k;
                heard = Instant::now();
                if until.is_some_and(|u| heard >= u) && n < buf.len() {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "handshake too slow",
                    ));
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                if heard.elapsed() >= SILENCE || until.is_some_and(|u| Instant::now() >= u) {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("nothing heard for {} s", SILENCE.as_secs()),
                    ));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// One frame: a 2-byte big-endian length and that many bytes, at most `max`.
pub(super) fn read_frame(
    s: &TcpStream,
    max: usize,
    until: Option<Instant>,
) -> Result<Vec<u8>, LinkError> {
    let mut len = [0u8; 2];
    read_full(s, &mut len, until)?;
    let len = usize::from(u16::from_be_bytes(len));
    if len > max {
        return Err(LinkError::Protocol(format!("frame of {len} bytes")));
    }
    let mut buf = vec![0u8; len];
    read_full(s, &mut buf, until)?;
    Ok(buf)
}

pub(super) fn frame(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    out.extend_from_slice(bytes);
}

pub(super) fn hello(status: u16) -> [u8; 8] {
    let mut h = [0u8; 8];
    h[..4].copy_from_slice(&MAGIC);
    h[4..6].copy_from_slice(&VERSION.to_be_bytes());
    h[6..].copy_from_slice(&status.to_be_bytes());
    h
}

/// Reads a hello: its version and status.
fn read_hello(s: &TcpStream, until: Option<Instant>) -> Result<(u16, u16), LinkError> {
    let mut h = [0u8; 8];
    read_full(s, &mut h, until)?;
    if h[..4] != MAGIC {
        return Err(LinkError::NotFlexdrum);
    }
    Ok((
        u16::from_be_bytes([h[4], h[5]]),
        u16::from_be_bytes([h[6], h[7]]),
    ))
}

pub(super) fn builder<'a>(
    psk: &'a [u8; 32],
    prologue: &'a [u8],
) -> Result<snow::Builder<'a>, LinkError> {
    let params = NOISE
        .parse()
        .map_err(|e: snow::Error| LinkError::Protocol(e.to_string()))?;
    Ok(snow::Builder::new(params).psk(0, psk)?.prologue(prologue)?)
}

/// What both ends mix into the handshake, so a changed hello fails it.
fn prologue(client: [u8; 8], host: [u8; 8]) -> Vec<u8> {
    [b"flexdrum".as_slice(), &client, &host].concat()
}

/// The handshake status byte the host sends before its reply.
const ACCEPT: u8 = 0;
const REFUSE: u8 = 1;

/// The client's hello for `intent`, and the host's answer: Ok when the host goes on.
pub(super) fn client_hello(
    s: &TcpStream,
    intent: Intent,
    until: Option<Instant>,
) -> Result<(), LinkError> {
    (&*s).write_all(&hello(match intent {
        Intent::Connect => HELLO_OK,
        Intent::Pair => HELLO_PAIR,
    }))?;
    let (theirs, status) = read_hello(s, until)?;
    if status == HELLO_VERSION || theirs != VERSION {
        return Err(LinkError::Version {
            ours: VERSION,
            theirs,
        });
    }
    match status {
        HELLO_NOT_PAIRING => Err(LinkError::NotPairing),
        HELLO_PAIR_BUSY => Err(LinkError::Busy("another app is pairing with it".into())),
        _ => Ok(()),
    }
}

/// The client's side of opening a connection: the hello, then the handshake proving both ends
/// hold `secret`.
pub fn client_handshake(s: &TcpStream, secret: &Secret) -> Result<(Sealer, Opener), LinkError> {
    let until = Some(Instant::now() + HANDSHAKE);
    client_hello(s, Intent::Connect, until)?;
    let pro = prologue(hello(HELLO_OK), hello(HELLO_OK));
    noise_initiator(s, &secret.psk(), &pro, until)
}

/// The client's half of the Noise handshake: proves it holds `psk` and checks the host does.
pub(super) fn noise_initiator(
    s: &TcpStream,
    psk: &[u8; 32],
    prologue: &[u8],
    until: Option<Instant>,
) -> Result<(Sealer, Opener), LinkError> {
    let mut hs = builder(psk, prologue)?.build_initiator()?;
    let mut buf = [0u8; MAX_HANDSHAKE];
    let n = hs.write_message(&[], &mut buf)?;
    let mut out = Vec::new();
    frame(&mut out, &buf[..n]);
    (&*s).write_all(&out)?;
    let reply = read_frame(s, MAX_HANDSHAKE, until)?;
    match reply.split_first() {
        Some((&ACCEPT, msg)) => {
            hs.read_message(msg, &mut buf)
                .map_err(|_| LinkError::Refused)?;
        }
        Some((&REFUSE, _)) => return Err(LinkError::Refused),
        _ => return Err(LinkError::NotFlexdrum),
    }
    halves(s, hs.into_stateless_transport_mode()?)
}

/// The host's first step: the client's hello and what it asks for, and the time the handshake
/// must be done by. Another protocol version is answered and refused here; the host answers
/// the rest.
pub fn host_hello(s: &TcpStream) -> Result<(Intent, Instant), LinkError> {
    let until = Instant::now() + HANDSHAKE;
    let (theirs, status) = read_hello(s, Some(until))?;
    if theirs != VERSION {
        let _ = (&*s).write_all(&hello(HELLO_VERSION));
        return Err(LinkError::Version {
            ours: VERSION,
            theirs,
        });
    }
    let intent = if status == HELLO_PAIR {
        Intent::Pair
    } else {
        Intent::Connect
    };
    Ok((intent, until))
}

/// The host's side of a connection without pairing: [`host_hello`], then [`host_connect`].
pub fn host_handshake(s: &TcpStream, secret: &Secret) -> Result<(Sealer, Opener), LinkError> {
    match host_hello(s)? {
        (Intent::Connect, until) => host_connect(s, secret, until),
        (Intent::Pair, _) => {
            let _ = (&*s).write_all(&hello(HELLO_NOT_PAIRING));
            Err(LinkError::NotPairing)
        }
    }
}

/// The host's side after a hello that asks to connect: answers it, then checks the client's
/// secret. A wrong secret is refused after a pause, to slow guessing.
pub fn host_connect(
    s: &TcpStream,
    secret: &Secret,
    until: Instant,
) -> Result<(Sealer, Opener), LinkError> {
    (&*s).write_all(&hello(HELLO_OK))?;
    let pro = prologue(hello(HELLO_OK), hello(HELLO_OK));
    noise_responder(s, &secret.psk(), &pro, Some(until))
}

/// The host's half of the Noise handshake: a client that does not hold `psk` is refused after
/// a pause ([`LinkError::Refused`]).
pub(super) fn noise_responder(
    s: &TcpStream,
    psk: &[u8; 32],
    prologue: &[u8],
    until: Option<Instant>,
) -> Result<(Sealer, Opener), LinkError> {
    let mut hs = builder(psk, prologue)?.build_responder()?;
    let msg = read_frame(s, MAX_HANDSHAKE, until)?;
    let mut buf = [0u8; MAX_HANDSHAKE];
    if hs.read_message(&msg, &mut buf).is_err() {
        std::thread::sleep(Duration::from_millis(500));
        let mut out = Vec::new();
        frame(&mut out, &[REFUSE]);
        let _ = (&*s).write_all(&out);
        return Err(LinkError::Refused);
    }
    let n = hs.write_message(&[], &mut buf[1..])?;
    buf[0] = ACCEPT;
    let mut out = Vec::new();
    frame(&mut out, &buf[..n + 1]);
    (&*s).write_all(&out)?;
    halves(s, hs.into_stateless_transport_mode()?)
}

fn halves(s: &TcpStream, noise: StatelessTransportState) -> Result<(Sealer, Opener), LinkError> {
    let noise = Arc::new(noise);
    Ok((
        Sealer {
            noise: noise.clone(),
            nonce: 0,
            out: s.try_clone()?,
        },
        Opener {
            noise,
            nonce: 0,
            inp: s.try_clone()?,
        },
    ))
}

/// The sending half of an open connection.
pub struct Sealer {
    noise: Arc<StatelessTransportState>,
    nonce: u64,
    out: TcpStream,
}

impl Sealer {
    /// Sends `header` and `payload` as one message, in as many encrypted frames as it takes.
    pub fn send(&mut self, header: &impl Serialize, payload: &[u8]) -> Result<(), LinkError> {
        let head = serde_json::to_vec(header).map_err(|e| LinkError::Protocol(e.to_string()))?;
        let total = 8 + head.len() + payload.len();
        if total > MAX_MESSAGE {
            return Err(LinkError::Protocol(format!("message of {total} bytes")));
        }
        let mut plain = Vec::with_capacity(total);
        plain.extend_from_slice(&(total as u32).to_be_bytes());
        plain.extend_from_slice(&(head.len() as u32).to_be_bytes());
        plain.extend_from_slice(&head);
        plain.extend_from_slice(payload);
        let mut out = Vec::with_capacity(total + (total / MAX_PLAIN + 1) * (TAG + 2));
        let mut sealed = vec![0u8; MAX_FRAME];
        for piece in plain.chunks(MAX_PLAIN) {
            let n = self.noise.write_message(self.nonce, piece, &mut sealed)?;
            self.nonce += 1;
            frame(&mut out, &sealed[..n]);
        }
        self.out.write_all(&out)?;
        Ok(())
    }

    /// Test hook: a frame whose message says it is `total` bytes long.
    #[cfg(test)]
    pub fn send_claiming(&mut self, total: u32) -> Result<(), LinkError> {
        let mut plain = total.to_be_bytes().to_vec();
        plain.extend_from_slice(&2u32.to_be_bytes());
        plain.extend_from_slice(b"{}");
        let mut sealed = vec![0u8; MAX_FRAME];
        let n = self.noise.write_message(self.nonce, &plain, &mut sealed)?;
        self.nonce += 1;
        let mut out = Vec::new();
        frame(&mut out, &sealed[..n]);
        self.out.write_all(&out)?;
        Ok(())
    }

    /// Closes the connection both ways (the other half's reads end too).
    pub fn shutdown(&self) {
        let _ = self.out.shutdown(std::net::Shutdown::Both);
    }
}

/// The receiving half of an open connection.
pub struct Opener {
    noise: Arc<StatelessTransportState>,
    nonce: u64,
    inp: TcpStream,
}

impl Opener {
    fn open_frame(&mut self) -> Result<Vec<u8>, LinkError> {
        let sealed = read_frame(&self.inp, MAX_FRAME, None)?;
        let mut plain = vec![0u8; sealed.len()];
        let n = self
            .noise
            .read_message(self.nonce, &sealed, &mut plain)
            .map_err(|_| LinkError::Protocol("a frame failed to decrypt".into()))?;
        self.nonce += 1;
        plain.truncate(n);
        Ok(plain)
    }

    /// The next message: its header and payload.
    pub fn recv<T: DeserializeOwned>(&mut self) -> Result<(T, Vec<u8>), LinkError> {
        let first = self.open_frame()?;
        if first.len() < 8 {
            return Err(LinkError::Protocol("short message".into()));
        }
        let total = u32::from_be_bytes(first[..4].try_into().unwrap()) as usize;
        let head = u32::from_be_bytes(first[4..8].try_into().unwrap()) as usize;
        if total > MAX_MESSAGE || total < 8 + head || first.len() > total {
            return Err(LinkError::Protocol(format!(
                "message of {total} bytes ({head} header)"
            )));
        }
        let mut plain = first;
        plain.reserve(total - plain.len());
        while plain.len() < total {
            let more = self.open_frame()?;
            if plain.len() + more.len() > total {
                return Err(LinkError::Protocol("message longer than it said".into()));
            }
            plain.extend_from_slice(&more);
        }
        let header = serde_json::from_slice(&plain[8..8 + head])
            .map_err(|e| LinkError::Protocol(e.to_string()))?;
        Ok((header, plain.split_off(8 + head)))
    }
}

/// Client to host: the session's commands and calls.
#[derive(Debug, Serialize, Deserialize)]
pub enum ToHost {
    /// The first message after the handshake: which client this is.
    Identify(ClientId),
    /// Job `job`'s result (its scan, or its partial scan and failure) arrived whole; the host
    /// can let go of it.
    Received(u64),
    /// Connect the host's scanner (the host decides which one).
    Connect,
    Reconnect,
    Disconnect,
    Preview {
        frame: Frame,
        detect: Option<Vec<(u16, Frame)>>,
    },
    Scan(Vec<ScanJob>),
    SetCalPolicy(CalPolicy),
    ReadUsage,
    Cancel,
    Skip(u64),
    Reorder(Vec<u64>),
    Ping,
}

impl ToHost {
    pub fn command(c: Command) -> ToHost {
        match c {
            Command::Connect(_) => ToHost::Connect,
            Command::Reconnect => ToHost::Reconnect,
            Command::Disconnect => ToHost::Disconnect,
            Command::Preview { frame, detect } => ToHost::Preview { frame, detect },
            Command::Scan(jobs) => ToHost::Scan(jobs),
            Command::SetCalPolicy(p) => ToHost::SetCalPolicy(p),
            Command::ReadUsage => ToHost::ReadUsage,
        }
    }
}

/// Host to client.
#[derive(Debug, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)] // One message at a time; boxing would only add a step.
pub enum ToClient {
    /// The host serves this client. `held`: jobs whose results the host kept after this
    /// client's connection dropped; their rows and events follow at once.
    Welcome {
        host: String,
        held: Vec<u64>,
    },
    /// Before Welcome: the host is still finishing job `job` for this client, whose connection
    /// dropped mid-scan.
    Finishing {
        job: u64,
        fraction: f32,
    },
    /// The host serves another client; the connection closes.
    Busy(String),
    Event(WireEvent),
    /// Rows of a scan; the payload is the rows' samples, little-endian u16. `live` rows are
    /// shown as they arrive; the rest are the tail a finished image needs that was not sent live.
    Rows {
        target: LiveTarget,
        width: u32,
        total: u32,
        first: u32,
        live: bool,
    },
    Ping,
}

/// An [`Event`] without pixels: images are put together on the client from the rows.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum WireEvent {
    Connected {
        name: String,
        serial: String,
        firmware: String,
        simulated: bool,
        reconnected: bool,
    },
    Disconnected {
        reason: Option<String>,
        watching: bool,
    },
    Progress {
        fraction: f32,
        message: String,
    },
    HolderChanged {
        message: String,
        left: usize,
    },
    HolderDetected {
        detection: Detection,
        frame: Option<Frame>,
    },
    Preview {
        width: u32,
        height: u32,
        info: ScanInfo,
    },
    JobStarted {
        job: u64,
    },
    Scanned {
        job: u64,
        name: String,
        width: u32,
        height: u32,
        info: ScanInfo,
    },
    JobFailed {
        job: u64,
        error: String,
    },
    /// The rows read before the scanner was lost (`height` of them); the rows go first.
    Partial {
        job: u64,
        name: String,
        width: u32,
        height: u32,
        info: ScanInfo,
        rows: u32,
    },
    Usage(Result<Usage, String>),
    Idle,
    Error(String),
}

/// What the host sends for one event.
pub enum Outgoing {
    Rows(RowBand),
    /// An event that carries an image: the rows of it not sent yet go first.
    Image {
        target: LiveTarget,
        image: Image,
        event: WireEvent,
    },
    Event(WireEvent),
}

/// Splits an event into what goes on the wire.
pub fn outgoing(e: Event) -> Outgoing {
    let dims = |i: &Image| (i.width as u32, i.height as u32);
    match e {
        Event::Rows(band) => Outgoing::Rows(band),
        Event::Preview { image, info } => {
            let (width, height) = dims(&image);
            Outgoing::Image {
                target: LiveTarget::Preview,
                image,
                event: WireEvent::Preview {
                    width,
                    height,
                    info,
                },
            }
        }
        Event::Scanned {
            job,
            name,
            image,
            info,
        } => {
            let (width, height) = dims(&image);
            Outgoing::Image {
                target: LiveTarget::Job(job),
                image,
                event: WireEvent::Scanned {
                    job,
                    name,
                    width,
                    height,
                    info,
                },
            }
        }
        Event::Partial {
            job,
            name,
            image,
            info,
            rows,
        } => {
            let (width, height) = dims(&image);
            Outgoing::Image {
                target: LiveTarget::Job(job),
                image,
                event: WireEvent::Partial {
                    job,
                    name,
                    width,
                    height,
                    info,
                    rows,
                },
            }
        }
        Event::Connected {
            name,
            serial,
            firmware,
            simulated,
            reconnected,
        } => Outgoing::Event(WireEvent::Connected {
            name,
            serial,
            firmware,
            simulated,
            reconnected,
        }),
        Event::Disconnected { reason, watching } => {
            Outgoing::Event(WireEvent::Disconnected { reason, watching })
        }
        Event::Progress { fraction, message } => {
            Outgoing::Event(WireEvent::Progress { fraction, message })
        }
        Event::HolderChanged { message, left } => {
            Outgoing::Event(WireEvent::HolderChanged { message, left })
        }
        Event::HolderDetected { detection, frame } => {
            Outgoing::Event(WireEvent::HolderDetected { detection, frame })
        }
        Event::JobStarted { job } => Outgoing::Event(WireEvent::JobStarted { job }),
        Event::JobFailed { job, error } => Outgoing::Event(WireEvent::JobFailed { job, error }),
        Event::Usage(u) => Outgoing::Event(WireEvent::Usage(u)),
        Event::Idle => Outgoing::Event(WireEvent::Idle),
        Event::Error(e) => Outgoing::Event(WireEvent::Error(e)),
    }
}

/// Why a finished scan fails on the client when its rows did not all arrive.
pub const INCOMPLETE: &str = "the image did not arrive whole from the scanner host";

/// The event again; an image is put together from the rows in `rows`. None for a partial scan
/// whose rows did not all arrive (the job's failure follows anyway).
pub fn incoming(e: WireEvent, rows: &mut Assembly) -> Option<Event> {
    Some(match e {
        WireEvent::Preview {
            width,
            height,
            info,
        } => match rows.finish(LiveTarget::Preview, width, height) {
            Some(image) => Event::Preview { image, info },
            None => Event::Error(format!("Preview failed: {INCOMPLETE}")),
        },
        WireEvent::Scanned {
            job,
            name,
            width,
            height,
            info,
        } => match rows.finish(LiveTarget::Job(job), width, height) {
            Some(image) => Event::Scanned {
                job,
                name,
                image,
                info,
            },
            None => Event::JobFailed {
                job,
                error: INCOMPLETE.into(),
            },
        },
        WireEvent::Partial {
            job,
            name,
            width,
            height,
            info,
            rows: read,
        } => Event::Partial {
            job,
            name,
            image: rows.finish(LiveTarget::Job(job), width, height)?,
            info,
            rows: read,
        },
        WireEvent::Connected {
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
            reconnected,
        },
        WireEvent::Disconnected { reason, watching } => Event::Disconnected { reason, watching },
        WireEvent::Progress { fraction, message } => Event::Progress { fraction, message },
        WireEvent::HolderChanged { message, left } => Event::HolderChanged { message, left },
        WireEvent::HolderDetected { detection, frame } => {
            Event::HolderDetected { detection, frame }
        }
        WireEvent::JobStarted { job } => Event::JobStarted { job },
        WireEvent::JobFailed { job, error } => Event::JobFailed { job, error },
        WireEvent::Usage(u) => Event::Usage(u),
        WireEvent::Idle => Event::Idle,
        WireEvent::Error(e) => Event::Error(e),
    })
}

/// Little-endian bytes of samples.
pub fn sample_bytes(s: &[u16]) -> Vec<u8> {
    s.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// Samples from little-endian bytes.
pub fn samples(b: &[u8]) -> Vec<u16> {
    b.as_chunks::<2>()
        .0
        .iter()
        .map(|p| u16::from_le_bytes(*p))
        .collect()
}

/// Rows per message for `width` pixels: as many whole rows as fit [`ROWS_CHUNK`], at least one.
pub fn rows_per_message(width: u32) -> usize {
    (ROWS_CHUNK / (width as usize * 6).max(1)).max(1)
}

/// The host's count of rows sent per scan, so a finished image only sends what is missing.
#[derive(Default)]
pub struct RowsSent(HashMap<LiveTarget, u32>);

impl RowsSent {
    /// Notes a live band.
    pub fn sent(&mut self, band: &RowBand) {
        let n = self.0.entry(band.target).or_default();
        if band.first == 0 {
            *n = 0;
        }
        *n = band.first + band.rows();
    }

    /// The rows of a finished `image` not sent live (forgets the scan).
    pub fn tail(&mut self, target: LiveTarget, image: &Image) -> Option<RowBand> {
        let sent = self.0.remove(&target).unwrap_or(0) as usize;
        if sent >= image.height {
            return None;
        }
        let row = image.width * 3;
        Some(RowBand {
            target,
            width: image.width as u32,
            total: image.height as u32,
            first: sent as u32,
            data: image.data[sent * row..].to_vec(),
        })
    }
}

/// The client's copies of the rows of scans in flight, which become their images.
#[derive(Default)]
pub struct Assembly(HashMap<LiveTarget, (u32, Vec<u16>)>);

impl Assembly {
    /// Adds rows; a band that does not follow the ones before it starts over (first 0) or is an
    /// error.
    pub fn add(&mut self, band: &RowBand) -> Result<(), String> {
        let row = band.width as usize * 3;
        if row == 0 || !band.data.len().is_multiple_of(row) {
            return Err("ragged rows".into());
        }
        if band.first == 0 {
            self.0.insert(band.target, (band.width, Vec::new()));
        }
        let Some((width, data)) = self.0.get_mut(&band.target) else {
            return Err(format!("rows from {} without a start", band.first));
        };
        let have = (data.len() / row) as u32;
        if *width != band.width || have != band.first {
            self.0.remove(&band.target);
            return Err(format!("rows from {} after {have}", band.first));
        }
        data.extend_from_slice(&band.data);
        Ok(())
    }

    /// The finished image of `target`, when every row of a `width` by `height` image arrived.
    pub fn finish(&mut self, target: LiveTarget, width: u32, height: u32) -> Option<Image> {
        let (w, data) = self.0.remove(&target)?;
        (w == width && width > 0 && data.len() == width as usize * 3 * height as usize)
            .then(|| Image::from_interleaved(width as usize, data))
    }

    /// Drops the rows of a scan that ended without an image.
    pub fn forget(&mut self, target: LiveTarget) {
        self.0.remove(&target);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}
