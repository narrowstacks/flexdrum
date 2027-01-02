//! The bytes on the network: the hello, the Noise handshake, encrypted frames, and the messages
//! (a JSON header plus raw row data). See docs/roadmap/network-scanning.md, Protocol.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fff_format::image::Image;
use flextight::calib_cache::CalPolicy;
use flextight::firmware::Kit;
use flextight::firmware::import::Role;
use flextight::focus::Sweep;
use flextight::frames::Frame;
use flextight::holders::Detection;
use flextight::model::Model;
use flextight::scanner::{ScanInfo, ScanRequest};
use flextight::usage::Usage;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use snow::StatelessTransportState;

use super::{ClientId, Secret};
use crate::compat::{self, HostInfo, Mismatch};
use crate::wake::Mac;
use crate::{
    Command, Event, HostFirmware, JobFailure, LiveTarget, RowBand, ScanJob, Step, StepError,
};

/// The protocol's major version. Both ends must speak the same one; it goes up only for a
/// change an older end cannot work with. An addition is a feature instead ([`crate::compat`]),
/// so the app and the host can be updated apart. A host refuses another major version with
/// its [`HostInfo`], so the app can say which end to update and how.
/// 2: the client says who it is first, the host keeps scans for a client whose connection
/// dropped (`Identify`, `Finishing`, `Welcome.held`, `Received`), and the client's hello says
/// whether it connects or pairs by code (#286).
/// 3: failures travel typed ([`WireJobFailure`], [`WireStepError`], [`WireError`]), not as
/// text the client parses back (#334).
/// 4: Check focus (`CheckFocus`, `FocusChecked`) and the autofocus fields on scan requests
/// and results (#389).
/// 5: Detail view (`Detail`, its live target and step).
/// 6: features and versions after the handshake (`Identify`, `Welcome`), and the host's
/// [`HostInfo`] after a VERSION refusal. Additions from here on are features.
pub const VERSION: u16 = 6;

/// First bytes of the hello, so a connection from something that is not Flexdrum fails at once.
const MAGIC: [u8; 4] = *b"FXDR";
/// Hello statuses. A client sends OK to connect or PAIR to pair by code; a host answers OK, or
/// VERSION, NOT_PAIRING or PAIR_BUSY and closes. VERSION is followed by one plain frame: the
/// host's [`HostInfo`] as JSON (none from a host older than version 6).
pub(crate) const HELLO_OK: u16 = 0;
const HELLO_VERSION: u16 = 1;
pub(crate) const HELLO_PAIR: u16 = 2;
pub const HELLO_NOT_PAIRING: u16 = 3;
pub const HELLO_PAIR_BUSY: u16 = 4;
/// A client asks the host to update its flexctl ([`crate::update`]); the host answers UPDATE
/// and goes on, or UPDATE_NO and its refusal. The only hello a host takes from any major
/// version, so its bytes and the steps after it never change.
pub(crate) const HELLO_UPDATE: u16 = 5;
pub(crate) const HELLO_UPDATE_NO: u16 = 6;

/// What a client's hello asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    /// Open a connection with the shared secret.
    Connect,
    /// Pair by the code the host shows, to be given the secret.
    Pair,
    /// Update the host's flexctl ([`crate::update`]). `theirs`: the client's major version.
    Update { theirs: u16 },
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
pub(crate) const MAX_HANDSHAKE: usize = 1024;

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
    /// The host and this app cannot work together: one of them must be updated.
    Incompatible(Mismatch),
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
            LinkError::Incompatible(m) => write!(f, "{m}"),
            LinkError::Refused => write!(f, "the host refused the secret; check it on the host"),
            LinkError::Busy(who) => write!(f, "the host is busy: {who}"),
            LinkError::NotPairing => write!(
                f,
                "the host is not in pairing mode; get a new pairing code on the host"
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
pub(crate) fn read_frame(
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

pub(crate) fn frame(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    out.extend_from_slice(bytes);
}

pub fn hello(status: u16) -> [u8; 8] {
    let mut h = [0u8; 8];
    h[..4].copy_from_slice(&MAGIC);
    h[4..6].copy_from_slice(&VERSION.to_be_bytes());
    h[6..].copy_from_slice(&status.to_be_bytes());
    h
}

/// Reads a hello: its version and status.
pub(crate) fn read_hello(s: &TcpStream, until: Option<Instant>) -> Result<(u16, u16), LinkError> {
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

pub(crate) fn builder<'a>(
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
pub(crate) fn client_hello(
    s: &TcpStream,
    intent: Intent,
    until: Option<Instant>,
) -> Result<(), LinkError> {
    client_hello_as(s, intent, until, VERSION)
}

/// [`client_hello`] from a client of major version `ours` (tests try other versions).
pub(crate) fn client_hello_as(
    s: &TcpStream,
    intent: Intent,
    until: Option<Instant>,
    ours: u16,
) -> Result<(), LinkError> {
    let mut h = hello(match intent {
        Intent::Connect => HELLO_OK,
        Intent::Pair => HELLO_PAIR,
        Intent::Update { .. } => HELLO_UPDATE,
    });
    h[4..6].copy_from_slice(&ours.to_be_bytes());
    (&*s).write_all(&h)?;
    let (theirs, status) = read_hello(s, until)?;
    if status == HELLO_VERSION || theirs != ours {
        return Err(LinkError::Incompatible(Mismatch {
            ours,
            theirs,
            host: refusal_info(s, until),
            feature: None,
        }));
    }
    match status {
        HELLO_NOT_PAIRING => Err(LinkError::NotPairing),
        HELLO_PAIR_BUSY => Err(LinkError::Busy("another app is pairing with it".into())),
        _ => Ok(()),
    }
}

/// How long a client waits for the [`HostInfo`] after a VERSION refusal. A host older than
/// version 6 sends none and closes.
const INFO_WAIT: Duration = Duration::from_secs(2);

/// The [`HostInfo`] after a host's VERSION refusal, when it sent one.
fn refusal_info(s: &TcpStream, until: Option<Instant>) -> Option<HostInfo> {
    let soon = Instant::now() + INFO_WAIT;
    let until = until.map_or(soon, |u| u.min(soon));
    let bytes = read_frame(s, MAX_HANDSHAKE, Some(until)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The host's VERSION refusal: the hello, then its [`HostInfo`].
fn refusal(info: &HostInfo) -> Vec<u8> {
    let mut out = hello(HELLO_VERSION).to_vec();
    if let Ok(json) = serde_json::to_vec(info)
        && json.len() <= MAX_HANDSHAKE
    {
        frame(&mut out, &json);
    }
    out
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
pub(crate) fn noise_initiator(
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
/// must be done by. Another major version is refused here, with `info` so the client can say
/// which end to update; the host answers the rest.
pub fn host_hello(s: &TcpStream, info: &HostInfo) -> Result<(Intent, Instant), LinkError> {
    let until = Instant::now() + HANDSHAKE;
    let (theirs, status) = read_hello(s, Some(until))?;
    if status == HELLO_UPDATE {
        return Ok((Intent::Update { theirs }, until));
    }
    if theirs != VERSION {
        let _ = (&*s).write_all(&refusal(info));
        // From the host's side: `ours` is the host's version.
        return Err(LinkError::Incompatible(Mismatch {
            ours: VERSION,
            theirs,
            host: None,
            feature: None,
        }));
    }
    let intent = if status == HELLO_PAIR {
        Intent::Pair
    } else {
        Intent::Connect
    };
    Ok((intent, until))
}

/// The host's side of a connection without pairing: [`host_hello`], then [`host_connect`].
pub fn host_handshake(
    s: &TcpStream,
    secret: &Secret,
    info: &HostInfo,
) -> Result<(Sealer, Opener), LinkError> {
    match host_hello(s, info)? {
        (Intent::Connect, until) => host_connect(s, secret, until),
        (Intent::Pair, _) => {
            let _ = (&*s).write_all(&hello(HELLO_NOT_PAIRING));
            Err(LinkError::NotPairing)
        }
        (Intent::Update { .. }, _) => {
            crate::update::host_refuse(s, info, crate::update::Refusal::Off);
            Err(LinkError::Protocol("an update request".into()))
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
    noise_responder(s, &secret.psk(), &pro, Some(until), || {})
}

/// The host's half of the Noise handshake: a client that does not hold `psk` is refused after
/// a pause ([`LinkError::Refused`]). `refusing` runs just before the refusal goes out, so what
/// the host records about it is in place by the time the client hears.
pub(crate) fn noise_responder(
    s: &TcpStream,
    psk: &[u8; 32],
    prologue: &[u8],
    until: Option<Instant>,
    refusing: impl FnOnce(),
) -> Result<(Sealer, Opener), LinkError> {
    let mut hs = builder(psk, prologue)?.build_responder()?;
    let msg = read_frame(s, MAX_HANDSHAKE, until)?;
    let mut buf = [0u8; MAX_HANDSHAKE];
    if hs.read_message(&msg, &mut buf).is_err() {
        std::thread::sleep(Duration::from_millis(500));
        refusing();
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

/// A message before encryption: its length, its header's length (both 4-byte big-endian), the
/// header as JSON and the payload.
fn plain(header: &impl Serialize, payload: &[u8]) -> Result<Vec<u8>, LinkError> {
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
    Ok(plain)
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
        let plain = plain(header, payload)?;
        let total = plain.len();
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
    /// The first message after the handshake: which client this is, its flextight-remote
    /// version and its [`compat::FEATURES`].
    Identify {
        id: ClientId,
        #[serde(default)]
        version: String,
        #[serde(default)]
        features: Vec<String>,
    },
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
    CheckFocus(ScanRequest),
    Detail(ScanRequest),
    Cancel,
    Skip(u64),
    Reorder(Vec<u64>),
    Ping,
    /// The app's scanner firmware, for a host that has none ([`compat::FIRMWARE`]). The
    /// payload is the files' bytes one after the other, in the order and lengths of `files`.
    /// `source`: what the app imported the set from. The host checks the files as an import
    /// does, stores them and answers with [`ToClient::Firmware`].
    SendFirmware {
        source: String,
        files: Vec<FirmwarePart>,
    },
}

/// One file of [`ToHost::SendFirmware`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwarePart {
    pub role: Role,
    pub len: u32,
}

/// The message and payload that send `files` (from `source`) to a host.
pub fn send_firmware(source: &str, files: &[(Role, Vec<u8>)]) -> (ToHost, Vec<u8>) {
    let parts = files
        .iter()
        .map(|(role, data)| FirmwarePart {
            role: *role,
            len: data.len() as u32,
        })
        .collect();
    let payload = files.iter().flat_map(|(_, d)| d.iter().copied()).collect();
    (
        ToHost::SendFirmware {
            source: source.to_string(),
            files: parts,
        },
        payload,
    )
}

/// The files of a [`ToHost::SendFirmware`]: `payload` cut as `parts` say. An error when the
/// lengths do not add up to the payload.
pub fn firmware_files(
    parts: &[FirmwarePart],
    payload: &[u8],
) -> Result<Vec<(Role, Vec<u8>)>, String> {
    let total: u64 = parts.iter().map(|p| u64::from(p.len)).sum();
    if total != payload.len() as u64 {
        return Err(format!(
            "the files come to {total} bytes, but {} arrived",
            payload.len()
        ));
    }
    let mut at = 0;
    Ok(parts
        .iter()
        .map(|p| {
            let end = at + p.len as usize;
            let data = payload[at..end].to_vec();
            at = end;
            (p.role, data)
        })
        .collect())
}

impl ToHost {
    /// The client's first message: `id`, with this crate's version and this build's features.
    pub fn identify(id: ClientId) -> ToHost {
        ToHost::Identify {
            id,
            version: env!("CARGO_PKG_VERSION").to_string(),
            features: compat::features(),
        }
    }

    /// The [`compat::FEATURES`] name the host must list for this message, for a message added
    /// after the major version. The client does not send it to a host without that feature.
    pub fn feature(&self) -> Option<&'static str> {
        match self {
            ToHost::Identify { .. }
            | ToHost::Received(_)
            | ToHost::Connect
            | ToHost::Reconnect
            | ToHost::Disconnect
            | ToHost::Preview { .. }
            | ToHost::Scan(_)
            | ToHost::SetCalPolicy(_)
            | ToHost::ReadUsage
            | ToHost::CheckFocus(_)
            | ToHost::Detail(_)
            | ToHost::Cancel
            | ToHost::Skip(_)
            | ToHost::Reorder(_)
            | ToHost::Ping => None,
            // A host from before the other kits still takes the 848's.
            ToHost::SendFirmware { files, .. } => {
                let p3 = files.iter().all(|f| Kit::P3.roles().contains(&f.role));
                Some(if p3 {
                    compat::FIRMWARE
                } else {
                    compat::FIRMWARE_KITS
                })
            }
        }
    }

    pub fn command(c: Command) -> ToHost {
        match c {
            Command::Connect(_) => ToHost::Connect,
            Command::Reconnect => ToHost::Reconnect,
            Command::Disconnect => ToHost::Disconnect,
            Command::Preview { frame, detect } => ToHost::Preview { frame, detect },
            Command::Scan(jobs) => ToHost::Scan(jobs),
            Command::SetCalPolicy(p) => ToHost::SetCalPolicy(p),
            Command::ReadUsage => ToHost::ReadUsage,
            Command::CheckFocus(r) => ToHost::CheckFocus(r),
            Command::Detail(r) => ToHost::Detail(r),
            // The session keeps it on this machine (see `Command::SetStateBackups`).
            Command::SetStateBackups(_)
            | Command::SetFirmwareRoot(_)
            | Command::SetRecordings(_) => ToHost::Ping,
        }
    }
}

/// Host to client.
#[derive(Debug, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)] // One message at a time; boxing would only add a step.
pub enum ToClient {
    /// The host serves this client. `held`: jobs whose results the host kept after this
    /// client's connection dropped; their rows and events follow at once. `info` and
    /// `features`: the host's flexctl and its [`compat::FEATURES`].
    Welcome {
        host: String,
        held: Vec<u64>,
        #[serde(default)]
        info: Option<HostInfo>,
        #[serde(default)]
        features: Vec<String>,
        /// The host's scanner firmware; None from a host without [`compat::FIRMWARE`], and
        /// left out then, so the Welcome reads as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        firmware: Option<HostFirmware>,
        /// The hardware address of the host's network adapter on this connection, to wake the
        /// host with later ([`crate::wake`]). None from an older host, or over an adapter that has
        /// none (a VPN, this computer itself).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<Mac>,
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
    /// The host's scanner firmware after a [`ToHost::SendFirmware`] ([`compat::FIRMWARE`]).
    Firmware(HostFirmware),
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
        /// [`Model::key`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    Disconnected {
        reason: Option<String>,
        watching: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lost: Option<crate::Lost>,
    },
    Progress {
        fraction: f32,
        message: String,
    },
    HolderChanged {
        message: String,
        left: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mismatch: Option<crate::HolderMismatch>,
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
    /// Only to a client with [`compat::JOB_SCANNING`].
    JobScanning {
        job: u64,
        name: String,
        info: ScanInfo,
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
        error: WireJobFailure,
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
    FocusChecked(Sweep),
    Detail {
        width: u32,
        height: u32,
        info: ScanInfo,
    },
    Idle,
    Error {
        during: Step,
        error: WireStepError,
    },
}

/// [`flextight::Error`] as it travels. Every variant comes back as it went, except `Io` and a
/// `Transport` failure other than busy: those carry their text (an `std::io::Error` or a
/// transport error cannot be sent), and come back as an I/O or transport error with it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum WireError {
    /// `Transport(TransportError::Busy)`: the one transport failure that is retried.
    Busy,
    Transport(String),
    Disconnected(String),
    NotResponding(String),
    Unsupported(String),
    Scanner {
        code: u16,
    },
    Firmware(String),
    Protocol(String),
    InvalidRequest(String),
    Canceled,
    Io(String),
}

impl From<&flextight::Error> for WireError {
    fn from(e: &flextight::Error) -> WireError {
        use flextight::Error as E;
        use flextight::transport::TransportError as T;
        match e {
            E::Transport(T::Busy) => WireError::Busy,
            // The text inside an I/O transport error, so it comes back as it was.
            E::Transport(T::Io(m)) => WireError::Transport(m.clone()),
            E::Transport(t) => WireError::Transport(t.to_string()),
            E::Disconnected(m) => WireError::Disconnected(m.clone()),
            E::NotResponding(m) => WireError::NotResponding(m.clone()),
            E::Unsupported(m) => WireError::Unsupported(m.clone()),
            E::Scanner { code } => WireError::Scanner { code: *code },
            E::Firmware(m) => WireError::Firmware(m.clone()),
            E::Protocol(m) => WireError::Protocol(m.clone()),
            E::InvalidRequest(m) => WireError::InvalidRequest(m.clone()),
            E::Canceled => WireError::Canceled,
            E::Io(io) => WireError::Io(io.to_string()),
        }
    }
}

impl From<WireError> for flextight::Error {
    fn from(e: WireError) -> flextight::Error {
        use flextight::Error as E;
        use flextight::transport::TransportError as T;
        match e {
            WireError::Busy => E::Transport(T::Busy),
            WireError::Transport(m) => E::Transport(T::Io(m)),
            WireError::Disconnected(m) => E::Disconnected(m),
            WireError::NotResponding(m) => E::NotResponding(m),
            WireError::Unsupported(m) => E::Unsupported(m),
            WireError::Scanner { code } => E::Scanner { code },
            WireError::Firmware(m) => E::Firmware(m),
            WireError::Protocol(m) => E::Protocol(m),
            WireError::InvalidRequest(m) => E::InvalidRequest(m),
            WireError::Canceled => E::Canceled,
            WireError::Io(m) => E::Io(io::Error::other(m)),
        }
    }
}

/// [`JobFailure`] as it travels.
pub type WireJobFailure = JobFailure<WireError>;

/// [`StepError`] as it travels.
pub type WireStepError = StepError<WireError>;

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
    /// [`Event::HostFirmware`], which goes as [`ToClient::Firmware`].
    Firmware(HostFirmware),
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
            model,
        } => Outgoing::Event(WireEvent::Connected {
            name,
            serial,
            firmware,
            simulated,
            reconnected,
            model: model.map(|m| m.key().into()),
        }),
        Event::Disconnected {
            reason,
            watching,
            lost,
        } => Outgoing::Event(WireEvent::Disconnected {
            reason,
            watching,
            lost,
        }),
        Event::Progress { fraction, message } => {
            Outgoing::Event(WireEvent::Progress { fraction, message })
        }
        Event::HolderChanged {
            message,
            left,
            mismatch,
        } => Outgoing::Event(WireEvent::HolderChanged {
            message,
            left,
            mismatch,
        }),
        Event::HolderDetected { detection, frame } => {
            Outgoing::Event(WireEvent::HolderDetected { detection, frame })
        }
        Event::JobStarted { job } => Outgoing::Event(WireEvent::JobStarted { job }),
        Event::JobScanning { job, name, info } => {
            Outgoing::Event(WireEvent::JobScanning { job, name, info })
        }
        Event::JobFailed { job, error } => Outgoing::Event(WireEvent::JobFailed {
            job,
            error: error.map(|e| (&e).into()),
        }),
        Event::Usage(u) => Outgoing::Event(WireEvent::Usage(u)),
        Event::FocusChecked(s) => Outgoing::Event(WireEvent::FocusChecked(s)),
        Event::Detail { image, info } => {
            let (width, height) = dims(&image);
            Outgoing::Image {
                target: LiveTarget::Detail,
                image,
                event: WireEvent::Detail {
                    width,
                    height,
                    info,
                },
            }
        }
        Event::Idle => Outgoing::Event(WireEvent::Idle),
        Event::HostFirmware(f) => Outgoing::Firmware(f),
        Event::Error { during, error } => Outgoing::Event(WireEvent::Error {
            during,
            error: error.map(|e| (&e).into()),
        }),
    }
}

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
            None => Event::Error {
                during: Step::Preview,
                error: StepError::Incomplete,
            },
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
                error: JobFailure::Incomplete,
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
            model,
        } => Event::Connected {
            name,
            serial,
            firmware,
            simulated,
            reconnected,
            model: model.as_deref().and_then(Model::from_key),
        },
        WireEvent::Disconnected {
            reason,
            watching,
            lost,
        } => Event::Disconnected {
            reason,
            watching,
            lost,
        },
        WireEvent::Progress { fraction, message } => Event::Progress { fraction, message },
        WireEvent::HolderChanged {
            message,
            left,
            mismatch,
        } => Event::HolderChanged {
            message,
            left,
            mismatch,
        },
        WireEvent::HolderDetected { detection, frame } => {
            Event::HolderDetected { detection, frame }
        }
        WireEvent::JobStarted { job } => Event::JobStarted { job },
        WireEvent::JobScanning { job, name, info } => Event::JobScanning { job, name, info },
        WireEvent::JobFailed { job, error } => Event::JobFailed {
            job,
            error: error.map(Into::into),
        },
        WireEvent::Usage(u) => Event::Usage(u),
        WireEvent::FocusChecked(s) => Event::FocusChecked(s),
        WireEvent::Detail {
            width,
            height,
            info,
        } => match rows.finish(LiveTarget::Detail, width, height) {
            Some(image) => Event::Detail { image, info },
            None => Event::Error {
                during: Step::Detail,
                error: StepError::Incomplete,
            },
        },
        WireEvent::Idle => Event::Idle,
        WireEvent::Error { during, error } => Event::Error {
            during,
            error: error.map(Into::into),
        },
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

/// The client's copies of the rows of scans in flight, which become their images. A scan whose
/// image could not be reserved keeps no rows (`None`) and never finishes.
#[derive(Default)]
pub struct Assembly(HashMap<LiveTarget, (u32, Option<Vec<u16>>)>);

impl Assembly {
    /// Adds rows; a band that does not follow the ones before it starts over (first 0) or is an
    /// error. The first band reserves the whole image (it carries the row count), or is an error
    /// when it cannot; the scan's later bands are then dropped quietly.
    pub fn add(&mut self, band: &RowBand) -> Result<(), String> {
        let row = band.width as usize * 3;
        if row == 0 || !band.data.len().is_multiple_of(row) {
            return Err("ragged rows".into());
        }
        if band.first == 0 {
            match flextight::scanner::scan_buffer(band.width, band.total) {
                Ok(data) => self.0.insert(band.target, (band.width, Some(data))),
                Err(e) => {
                    self.0.insert(band.target, (band.width, None));
                    return Err(e.to_string());
                }
            };
        }
        let Some((width, data)) = self.0.get_mut(&band.target) else {
            return Err(format!("rows from {} without a start", band.first));
        };
        let Some(data) = data else {
            return Ok(());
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
        let data = data?;
        (w == width && width > 0 && data.len() == width as usize * 3 * height as usize)
            .then(|| Image::from_interleaved(width as usize, data))
    }

    /// The rows of `target` that arrived, as an image that many rows high, for a scan that will
    /// not finish; None when none arrived.
    pub fn take_partial(&mut self, target: LiveTarget) -> Option<Image> {
        let (width, data) = self.0.remove(&target)?;
        let mut data = data?;
        let row = width as usize * 3;
        if row == 0 || data.len() < row {
            return None;
        }
        data.truncate(data.len() / row * row);
        data.shrink_to_fit();
        Some(Image::from_interleaved(width as usize, data))
    }

    /// Drops the rows of a scan that ended without an image.
    pub fn forget(&mut self, target: LiveTarget) {
        self.0.remove(&target);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// The bytes an old host or client expects, pinned: a change here breaks talking to them
/// without a [`VERSION`] bump.
#[cfg(test)]
mod tests {
    use super::*;
    use flextight::frames::FRAMES_848;
    use flextight::scanner::ScanRequest;

    fn json(v: &impl Serialize) -> String {
        serde_json::to_string(v).unwrap()
    }

    /// #514: the session's sentences travel as values beside their English, which older peers
    /// read; a message from an older host, without the values, still parses.
    #[test]
    fn typed_sentences_travel_beside_their_english() {
        use flextight::holders::Detection;
        let m = crate::HolderMismatch {
            expected: Detection::Empty,
            found: Detection::Code(0x4321),
            frame: None,
        };
        let e = WireEvent::HolderChanged {
            message: m.english(),
            left: 1,
            mismatch: Some(m.clone()),
        };
        let back: WireEvent = serde_json::from_str(&json(&e)).unwrap();
        assert!(matches!(back, WireEvent::HolderChanged { mismatch: Some(x), .. } if x == m));
        let old: WireEvent =
            serde_json::from_str(r#"{"HolderChanged":{"message":"m","left":2}}"#).unwrap();
        assert!(matches!(
            old,
            WireEvent::HolderChanged { mismatch: None, .. }
        ));
        let lost = crate::Lost::Step {
            during: Step::HolderRead,
            error: "gone".into(),
        };
        assert_eq!(lost.to_string(), "Cannot read the holder: gone");
        let e = WireEvent::Disconnected {
            reason: Some(lost.to_string()),
            watching: false,
            lost: Some(lost.clone()),
        };
        let back: WireEvent = serde_json::from_str(&json(&e)).unwrap();
        assert!(matches!(back, WireEvent::Disconnected { lost: Some(x), .. } if x == lost));
        let old: WireEvent =
            serde_json::from_str(r#"{"Disconnected":{"reason":"gone","watching":true}}"#).unwrap();
        assert!(matches!(old, WireEvent::Disconnected { lost: None, .. }));
    }

    /// `v` as JSON with its `info` object (a driver `ScanInfo`, the driver's own format) as null.
    fn json_without_info(v: &impl Serialize) -> String {
        let s = json(v);
        let start = s.find(r#""info":{"#).expect("an info") + 7;
        let mut depth = 0;
        let end = start
            + s[start..]
                .bytes()
                .position(|b| {
                    depth += i32::from(b == b'{') - i32::from(b == b'}');
                    depth == 0
                })
                .unwrap();
        format!("{}null{}", &s[..start], &s[end + 1..])
    }

    fn job() -> ScanJob {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut request = ScanRequest::whole_frame(frame);
        request.dpi = Some(800.0);
        ScanJob {
            id: 1,
            name: "job 1".into(),
            request,
            holder: Some(0x1234),
            check_holder: true,
        }
    }

    #[test]
    fn hellos_and_keys_are_unchanged() {
        assert_eq!(VERSION, 6);
        assert_eq!(&hello(HELLO_OK), b"FXDR\0\x06\0\0");
        assert_eq!(&hello(HELLO_PAIR), b"FXDR\0\x06\0\x02");
        assert_eq!(&hello(HELLO_VERSION), b"FXDR\0\x06\0\x01");
        assert_eq!(&hello(HELLO_NOT_PAIRING), b"FXDR\0\x06\0\x03");
        assert_eq!(&hello(HELLO_PAIR_BUSY), b"FXDR\0\x06\0\x04");
        // Update Host's hellos: every major version from 6 on must keep these.
        assert_eq!(&hello(HELLO_UPDATE), b"FXDR\0\x06\0\x05");
        assert_eq!(&hello(HELLO_UPDATE_NO), b"FXDR\0\x06\0\x06");
        assert_eq!(
            prologue(hello(HELLO_OK), hello(HELLO_OK)),
            b"flexdrumFXDR\0\x06\0\0FXDR\0\x06\0\0"
        );
        let psk = Secret::parse("TEST1-SECRT-FOR22-THE33-HOST4")
            .unwrap()
            .psk();
        assert_eq!(
            hex(&psk),
            "f027e1e7db4db23480bc6d42ccd7674f7dd89a1c2dd5fcc084167369a615134e"
        );
        assert_eq!(NOISE, "Noise_NNpsk0_25519_ChaChaPoly_SHA256");
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn a_message_is_its_length_the_header_length_the_json_and_the_payload() {
        let plain = plain(&ToHost::Skip(7), &[1, 2, 3]).unwrap();
        // 21 bytes, a 10-byte header: {"Skip":7}, then the payload.
        assert_eq!(hex(&plain), "000000150000000a7b22536b6970223a377d010203");
    }

    #[test]
    fn messages_to_the_host_encode_as_before() {
        let frame = FRAMES_848[3];
        let custom = Frame {
            name: "My holder",
            ..frame
        };
        let id = ClientId([7; 16]);
        let got: Vec<String> = [
            ToHost::Identify {
                id,
                version: "0.1.0".into(),
                features: vec!["detail".into()],
            },
            ToHost::Received(5),
            ToHost::Connect,
            ToHost::Reconnect,
            ToHost::Disconnect,
            ToHost::Preview {
                frame,
                detect: Some(vec![(0x1234, custom)]),
            },
            ToHost::Preview {
                frame,
                detect: None,
            },
            ToHost::Scan(vec![job()]),
            ToHost::SetCalPolicy(CalPolicy::default()),
            ToHost::ReadUsage,
            ToHost::Cancel,
            ToHost::Skip(7),
            ToHost::Reorder(vec![3, 1]),
            ToHost::Ping,
        ]
        .iter()
        .map(json)
        .collect();
        let want = vec![
            r#"{"Identify":{"id":[7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,7],"version":"0.1.0","features":["detail"]}}"#,
            r#"{"Received":5}"#,
            r#""Connect""#,
            r#""Reconnect""#,
            r#""Disconnect""#,
            r#"{"Preview":{"frame":{"id":32,"name":"24x36 HiRes","model":13,"holder":41,"reflective":false,"category":0,"aux":[0.0,4.5,3.1665,3.1665],"width_mode0":3.524,"width_mode1":2.5374,"height":4.0},"detect":[[4660,{"id":32,"name":"My holder","model":13,"holder":41,"reflective":false,"category":0,"aux":[0.0,4.5,3.1665,3.1665],"width_mode0":3.524,"width_mode1":2.5374,"height":4.0}]]}}"#,
            r#"{"Preview":{"frame":{"id":32,"name":"24x36 HiRes","model":13,"holder":41,"reflective":false,"category":0,"aux":[0.0,4.5,3.1665,3.1665],"width_mode0":3.524,"width_mode1":2.5374,"height":4.0},"detect":null}}"#,
            r#"{"Scan":[{"id":1,"name":"job 1","request":{"frame":{"id":1,"name":"60x60","model":1,"holder":55,"reflective":false,"category":0,"aux":[0.0,0.0,6.333,6.333],"width_mode0":6.344,"width_mode1":6.344,"height":6.45},"crop_left":0.0,"crop_top":0.0,"crop_width":6.344,"crop_height":6.45,"dpi":800.0,"zoom_to_crop":false,"preview":false,"white_target":17406.0,"autofocus":false},"holder":4660,"check_holder":true}]}"#,
            r#"{"SetCalPolicy":{"calibrate_every_scan":false,"idle_limit":{"secs":600,"nanos":0}}}"#,
            r#""ReadUsage""#,
            r#""Cancel""#,
            r#"{"Skip":7}"#,
            r#"{"Reorder":[3,1]}"#,
            r#""Ping""#,
        ];
        assert_eq!(got, want, "{got:#?}");
    }

    #[test]
    fn messages_to_the_client_encode_as_before() {
        let frame = FRAMES_848[3];
        let got: Vec<String> = [
            ToClient::Welcome {
                host: "scanpc".into(),
                held: vec![3],
                info: Some(HostInfo {
                    version: "0.1.0".into(),
                    install: compat::Install::Standalone,
                }),
                features: vec!["detail".into()],
                firmware: None,
                mac: None,
            },
            ToClient::Finishing {
                job: 3,
                fraction: 0.5,
            },
            ToClient::Busy("someone".into()),
            ToClient::Rows {
                target: LiveTarget::Job(4),
                width: 1000,
                total: 100,
                first: 16,
                live: true,
            },
            ToClient::Rows {
                target: LiveTarget::Preview,
                width: 10,
                total: 10,
                first: 0,
                live: false,
            },
            ToClient::Ping,
            ToClient::Event(WireEvent::Connected {
                name: "Flextight 848".into(),
                serial: "SIM0000848".into(),
                firmware: "R185".into(),
                simulated: true,
                reconnected: false,
                model: Some("848".into()),
            }),
            ToClient::Event(WireEvent::Disconnected {
                reason: Some("gone".into()),
                watching: true,
                lost: None,
            }),
            ToClient::Event(WireEvent::Progress {
                fraction: 0.25,
                message: "Scanning".into(),
            }),
            ToClient::Event(WireEvent::HolderChanged {
                message: "m".into(),
                left: 2,
                mismatch: None,
            }),
            ToClient::Event(WireEvent::HolderDetected {
                detection: Detection::Code(0x4321),
                frame: Some(frame),
            }),
            ToClient::Event(WireEvent::HolderDetected {
                detection: Detection::Empty,
                frame: None,
            }),
            ToClient::Event(WireEvent::JobStarted { job: 3 }),
            ToClient::Event(WireEvent::JobFailed {
                job: 3,
                error: WireJobFailure::NotScanned,
            }),
            ToClient::Event(WireEvent::JobFailed {
                job: 3,
                error: WireJobFailure::Scanner(WireError::Scanner { code: 0x0900 }),
            }),
            ToClient::Event(WireEvent::JobFailed {
                job: 3,
                error: WireJobFailure::HostLost {
                    why: "reset".into(),
                },
            }),
            ToClient::Event(WireEvent::Usage(Err("no log".into()))),
            ToClient::Event(WireEvent::Usage(Ok(Usage {
                log: Default::default(),
                service: Some(Default::default()),
            }))),
            ToClient::Event(WireEvent::Idle),
            ToClient::Event(WireEvent::Error {
                during: Step::Preview,
                error: WireStepError::Scanner(WireError::Busy),
            }),
            ToClient::Event(WireEvent::Error {
                during: Step::Scan,
                error: WireStepError::NoScanner {
                    why: None,
                    lost: None,
                },
            }),
        ]
        .iter()
        .map(json)
        .collect();
        let want = vec![
            r#"{"Welcome":{"host":"scanpc","held":[3],"info":{"version":"0.1.0","install":"standalone"},"features":["detail"]}}"#,
            r#"{"Finishing":{"job":3,"fraction":0.5}}"#,
            r#"{"Busy":"someone"}"#,
            r#"{"Rows":{"target":{"Job":4},"width":1000,"total":100,"first":16,"live":true}}"#,
            r#"{"Rows":{"target":"Preview","width":10,"total":10,"first":0,"live":false}}"#,
            r#""Ping""#,
            r#"{"Event":{"Connected":{"name":"Flextight 848","serial":"SIM0000848","firmware":"R185","simulated":true,"reconnected":false,"model":"848"}}}"#,
            r#"{"Event":{"Disconnected":{"reason":"gone","watching":true}}}"#,
            r#"{"Event":{"Progress":{"fraction":0.25,"message":"Scanning"}}}"#,
            r#"{"Event":{"HolderChanged":{"message":"m","left":2}}}"#,
            r#"{"Event":{"HolderDetected":{"detection":{"Code":17185},"frame":{"id":32,"name":"24x36 HiRes","model":13,"holder":41,"reflective":false,"category":0,"aux":[0.0,4.5,3.1665,3.1665],"width_mode0":3.524,"width_mode1":2.5374,"height":4.0}}}}"#,
            r#"{"Event":{"HolderDetected":{"detection":"Empty","frame":null}}}"#,
            r#"{"Event":{"JobStarted":{"job":3}}}"#,
            r#"{"Event":{"JobFailed":{"job":3,"error":"NotScanned"}}}"#,
            r#"{"Event":{"JobFailed":{"job":3,"error":{"Scanner":{"Scanner":{"code":2304}}}}}}"#,
            r#"{"Event":{"JobFailed":{"job":3,"error":{"HostLost":{"why":"reset"}}}}}"#,
            r#"{"Event":{"Usage":{"Err":"no log"}}}"#,
            r#"{"Event":{"Usage":{"Ok":{"log":{"transmission_time":0,"reflective_time":0,"transmission_scans":0,"reflective_scans":0,"power_ups":0,"power_on_time":0,"flatbed_transmission_time":0,"flatbed_reflective_time":0,"flatbed_transmission_scans":0,"flatbed_reflective_scans":0,"frame_feeder_scans":0,"slide_feeder_scans":0},"service":{"transmission_scans":0,"reflective_scans":0,"frame_feeder_scans":0,"slide_feeder_scans":0,"day":0,"month":0,"year":0,"postponed_days":0}}}}}"#,
            r#"{"Event":"Idle"}"#,
            r#"{"Event":{"Error":{"during":"Preview","error":{"Scanner":"Busy"}}}}"#,
            r#"{"Event":{"Error":{"during":"Scan","error":{"NoScanner":{"why":null}}}}}"#,
        ];
        assert_eq!(got, want, "{got:#?}");
    }

    #[test]
    fn events_with_images_encode_as_before() {
        let mut sim =
            flextight::api::Session::open_sim(flextight::sim::SimConfig::default()).unwrap();
        let spec = flextight::api::ScanSpec {
            preview: true,
            ..flextight::api::ScanSpec::new("60x60", Default::default(), None, Default::default())
        };
        let info = sim.scan(&spec, &mut ()).unwrap().info;
        // The driver's own format, nulled by json_without_info; it must still be there.
        assert!(
            json(&WireEvent::Preview {
                width: 1,
                height: 1,
                info: info.clone()
            })
            .contains("\"plan\"")
        );
        let got: Vec<String> = [
            ToClient::Event(WireEvent::Preview {
                width: 10,
                height: 4,
                info: info.clone(),
            }),
            ToClient::Event(WireEvent::Scanned {
                job: 3,
                name: "job 3".into(),
                width: 10,
                height: 4,
                info: info.clone(),
            }),
            ToClient::Event(WireEvent::Partial {
                job: 3,
                name: "job 3".into(),
                width: 10,
                height: 4,
                info,
                rows: 2,
            }),
        ]
        .iter()
        .map(json_without_info)
        .collect();
        let want = vec![
            r#"{"Event":{"Preview":{"width":10,"height":4,"info":null}}}"#,
            r#"{"Event":{"Scanned":{"job":3,"name":"job 3","width":10,"height":4,"info":null}}}"#,
            r#"{"Event":{"Partial":{"job":3,"name":"job 3","width":10,"height":4,"info":null,"rows":2}}}"#,
        ];
        assert_eq!(got, want, "{got:#?}");
    }

    /// Every driver error, every variant once. The match has no wildcard: a new variant fails
    /// to compile here until the wire copy carries it.
    fn every_driver_error() -> Vec<flextight::Error> {
        use flextight::Error as E;
        use flextight::transport::TransportError as T;
        let all = vec![
            E::Transport(T::Busy),
            E::Transport(T::Io("bus reset".into())),
            E::Disconnected("unplugged".into()),
            E::NotResponding("timed out".into()),
            E::Unsupported("Flextight 343".into()),
            E::Scanner { code: 0x0900 },
            E::Firmware("no files".into()),
            E::Protocol("short read".into()),
            E::InvalidRequest("no holder".into()),
            E::Canceled,
            E::Io(io::Error::other("disk full")),
        ];
        for e in &all {
            match e {
                E::Transport(_)
                | E::Disconnected(_)
                | E::NotResponding(_)
                | E::Unsupported(_)
                | E::Scanner { .. }
                | E::Firmware(_)
                | E::Protocol(_)
                | E::InvalidRequest(_)
                | E::Canceled
                | E::Io(_) => {}
            }
        }
        all
    }

    /// Every job failure, every variant once, with no wildcard (see [`every_driver_error`]).
    fn every_job_failure() -> Vec<JobFailure> {
        let mut all = vec![
            JobFailure::Canceled,
            JobFailure::Removed,
            JobFailure::HolderChanged {
                message: "expected A, found B".into(),
                mismatch: None,
            },
            JobFailure::NotScanned,
            JobFailure::HostLost {
                why: "reset".into(),
            },
            JobFailure::Incomplete,
        ];
        all.extend(every_driver_error().into_iter().map(JobFailure::Scanner));
        for f in &all {
            match f {
                JobFailure::Canceled
                | JobFailure::Removed
                | JobFailure::HolderChanged { .. }
                | JobFailure::NotScanned
                | JobFailure::HostLost { .. }
                | JobFailure::Incomplete
                | JobFailure::Scanner(_) => {}
            }
        }
        all
    }

    /// Through JSON and back.
    fn through<W: Serialize + DeserializeOwned>(w: W) -> W {
        serde_json::from_str(&json(&w)).unwrap()
    }

    #[test]
    fn driver_errors_cross_the_wire_as_they_were() {
        for e in every_driver_error() {
            let back: flextight::Error = through(WireError::from(&e)).into();
            // The same text and the same class, whatever the variant.
            assert_eq!(back.to_string(), e.to_string(), "{e:?}");
            assert_eq!(back.kind(), e.kind(), "{e:?}");
            assert_eq!(back.needs_power_cycle(), e.needs_power_cycle(), "{e:?}");
            assert_eq!(format!("{back:?}"), format!("{e:?}"));
        }
    }

    #[test]
    fn job_failures_cross_the_wire_as_they_were() {
        for f in every_job_failure() {
            let text = f.to_string();
            let wire = f.map(|e| WireError::from(&e));
            let back: JobFailure = through(wire.clone()).map(Into::into);
            assert_eq!(back.to_string(), text);
            assert_eq!(back.map(|e| WireError::from(&e)), wire);
        }
    }

    #[test]
    fn step_errors_cross_the_wire_as_they_were() {
        let mut all = vec![
            StepError::NoScanner {
                why: None,
                lost: None,
            },
            StepError::NoScanner {
                why: Some("Lost the connection.".into()),
                lost: None,
            },
            StepError::NothingToReconnect,
            StepError::NoScannerOnHost,
            StepError::HostMayNotSearch,
            StepError::HostMayNotUse,
            StepError::Unreachable {
                address: "scanpc".into(),
                why: "refused".into(),
            },
            StepError::Incomplete,
            StepError::Incompatible(Mismatch {
                ours: 6,
                theirs: 5,
                host: None,
                feature: None,
            }),
        ];
        all.extend(every_driver_error().into_iter().map(StepError::Scanner));
        for e in all {
            match &e {
                StepError::Scanner(_)
                | StepError::NoScanner { .. }
                | StepError::NothingToReconnect
                | StepError::NoScannerOnHost
                | StepError::HostMayNotSearch
                | StepError::HostMayNotUse
                | StepError::Unreachable { .. }
                | StepError::Incomplete
                | StepError::Incompatible(_) => {}
            }
            let text = e.describe(Step::Connect);
            let back: StepError = through(e.map(|e| WireError::from(&e))).map(Into::into);
            assert_eq!(back.describe(Step::Connect), text);
        }
    }

    #[test]
    fn firmware_goes_as_its_bytes_and_comes_apart_the_same() {
        let files = vec![
            (Role::OsCode, vec![1u8, 2, 3]),
            (Role::MainFpga, vec![4u8]),
            (Role::CcdFpga, Vec::new()),
        ];
        let (msg, payload) = send_firmware("Mac", &files);
        assert_eq!(msg.feature(), Some(compat::FIRMWARE));
        assert_eq!(
            serde_json::to_string(&msg).unwrap(),
            r#"{"SendFirmware":{"source":"Mac","files":[{"role":"os_code","len":3},{"role":"main_fpga","len":1},{"role":"ccd_fpga","len":0}]}}"#
        );
        let ToHost::SendFirmware { files: parts, .. } = msg else {
            panic!("not SendFirmware");
        };
        assert_eq!(firmware_files(&parts, &payload).unwrap(), files);
        assert!(firmware_files(&parts, &payload[1..]).is_err());
        assert!(firmware_files(&parts, &[payload.clone(), vec![0]].concat()).is_err());
    }

    #[test]
    fn firmware_an_older_host_does_not_know_needs_its_own_feature() {
        for kit in Kit::ALL {
            let files: Vec<_> = kit.roles().iter().map(|&r| (r, vec![1u8])).collect();
            let want = match kit {
                Kit::P3 => compat::FIRMWARE,
                _ => compat::FIRMWARE_KITS,
            };
            let (msg, _) = send_firmware("Mac", &files);
            assert_eq!(msg.feature(), Some(want), "{kit:?}");
        }
        // The report of a host that has only the 848's set reads as before, both ways.
        let older = r#"{"installed":null,"error":null,"accepts":true}"#;
        let report: HostFirmware = serde_json::from_str(older).unwrap();
        assert!(report.kits.is_empty());
        assert_eq!(serde_json::to_string(&report).unwrap(), older);
    }

    #[test]
    fn an_older_client_reads_a_welcome_with_firmware() {
        let report = HostFirmware {
            installed: None,
            kits: Vec::new(),
            error: Some("damaged".into()),
            accepts: true,
            scanner: Some("photo".into()),
        };
        let welcome = ToClient::Welcome {
            host: "scanpc".into(),
            held: Vec::new(),
            info: None,
            features: compat::features(),
            firmware: Some(report.clone()),
            mac: Mac::parse("a4:83:e7:00:12:ff"),
        };
        let json = serde_json::to_string(&welcome).unwrap();
        // A Welcome without the field (an older host) reads as no report.
        let older = r#"{"Welcome":{"host":"scanpc","held":[]}}"#;
        match serde_json::from_str::<ToClient>(older).unwrap() {
            ToClient::Welcome { firmware, .. } => assert_eq!(firmware, None),
            other => panic!("{other:?}"),
        }
        match serde_json::from_str::<ToClient>(&json).unwrap() {
            ToClient::Welcome { firmware, .. } => assert_eq!(firmware, Some(report)),
            other => panic!("{other:?}"),
        }
    }
}
