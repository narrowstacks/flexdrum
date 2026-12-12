//! Updating a scanner host's flexctl from the app (Update Host), across major versions.
//!
//! The app asks with the UPDATE hello. A host takes that hello from any major version, so the
//! steps here must never change: the hello, the host's answer, the Noise handshake with the
//! shared secret and the [`UpdateMsg`]s after it. The host updates only a standalone flexctl
//! (`flexctl self-update`, which checks the release signature), only when no client is
//! connected, and only when `flexctl serve` was not started with `--no-remote-update`. After
//! the update it starts again on the new flexctl.

use std::io::Write;
use std::net::TcpStream;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::compat::HostInfo;
use crate::wire::{
    self, HANDSHAKE, HEARTBEAT, HELLO_UPDATE, HELLO_UPDATE_NO, Intent, LinkError, MAX_HANDSHAKE,
    Sealer,
};
use crate::{RemoteHost, Secret};

/// The longest the app waits for an update to finish (a download on a slow line included).
pub const UPDATE_TIME: Duration = Duration::from_secs(600);

/// Why a host does not update itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Refusal {
    /// `flexctl serve` was started with `--no-remote-update`.
    Off,
    /// Its flexctl is not a standalone copy: the app, Homebrew or a package updates it.
    Managed,
    /// A client is connected, or a scan is finishing.
    Busy,
    /// A reason a newer host has that this build does not know.
    #[serde(other)]
    Other,
}

/// What a host sends with its UPDATE_NO.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    pub why: Refusal,
    pub host: HostInfo,
}

/// The host's messages after the handshake: `Working` while the update runs (so the app's
/// read does not time out), then one `Done`.
#[derive(Debug, Serialize, Deserialize)]
pub enum UpdateMsg {
    Working,
    /// What `flexctl self-update` printed, or why it failed.
    Done(Result<String, String>),
}

/// Why Update Host did not update the host.
#[derive(Debug)]
pub enum UpdateError {
    /// The host could not be reached, or refused the secret.
    Link(LinkError),
    /// The host refused to update itself.
    Refused(Refused),
    /// The host's flexctl is too old to update itself from the app.
    NotSupported,
    /// The update ran and failed: what flexctl said.
    Failed(String),
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpdateError::Link(e) => write!(f, "{e}"),
            UpdateError::Refused(r) => write!(f, "the host refused to update: {:?}", r.why),
            UpdateError::NotSupported => {
                write!(f, "the host's flexctl cannot update itself from the app")
            }
            UpdateError::Failed(m) => write!(f, "the update failed: {m}"),
        }
    }
}

impl From<LinkError> for UpdateError {
    fn from(e: LinkError) -> UpdateError {
        UpdateError::Link(e)
    }
}

/// What both ends mix into the update's handshake: both hellos as sent.
fn prologue(client: [u8; 8], host: [u8; 8]) -> Vec<u8> {
    [b"flexdrum-update".as_slice(), &client, &host].concat()
}

/// A hello with `status` and major version `version` (another end's).
fn hello_of(version: u16, status: u16) -> [u8; 8] {
    let mut h = wire::hello(status);
    h[4..6].copy_from_slice(&version.to_be_bytes());
    h
}

/// Asks the host at `host` to update its flexctl, and waits for it: what flexctl printed. The
/// host then starts again on the new flexctl, so connect again after a few seconds.
pub fn update_host(host: &RemoteHost) -> Result<String, UpdateError> {
    let s = crate::client::tcp(&host.address)?;
    let until = Instant::now() + HANDSHAKE;
    let ours = wire::hello(HELLO_UPDATE);
    (&s).write_all(&ours).map_err(LinkError::Io)?;
    let (theirs, status) = wire::read_hello(&s, Some(until))?;
    match status {
        HELLO_UPDATE => {}
        HELLO_UPDATE_NO => {
            let bytes = wire::read_frame(&s, MAX_HANDSHAKE, Some(until))?;
            let refused =
                serde_json::from_slice(&bytes).map_err(|e| LinkError::Protocol(e.to_string()))?;
            return Err(UpdateError::Refused(refused));
        }
        // A host older than Update Host: it refused the version or took it for a connection.
        _ => return Err(UpdateError::NotSupported),
    }
    let pro = prologue(ours, hello_of(theirs, HELLO_UPDATE));
    let (_sealer, mut opener) = wire::noise_initiator(&s, &host.secret.psk(), &pro, Some(until))?;
    let end = Instant::now() + UPDATE_TIME;
    while Instant::now() < end {
        match opener.recv::<UpdateMsg>()?.0 {
            UpdateMsg::Working => continue,
            UpdateMsg::Done(Ok(said)) => return Ok(said),
            UpdateMsg::Done(Err(why)) => return Err(UpdateError::Failed(why)),
        }
    }
    Err(UpdateError::Failed(
        "the host did not finish in time".into(),
    ))
}

/// The host's refusal of an update request.
pub fn host_refuse(s: &TcpStream, host: &HostInfo, why: Refusal) {
    let mut out = wire::hello(HELLO_UPDATE_NO).to_vec();
    if let Ok(json) = serde_json::to_vec(&Refused {
        why,
        host: host.clone(),
    }) {
        wire::frame(&mut out, &json);
    }
    let _ = (&*s).write_all(&out);
}

/// The host's side of an update request it accepts: checks the client's secret, runs `update`
/// (on another thread, saying `Working` meanwhile) and sends its outcome. Ok with the outcome
/// when the client held the secret; then the host restarts on success.
pub fn host_update(
    s: &TcpStream,
    secret: &Secret,
    intent: Intent,
    until: Instant,
    update: impl FnOnce() -> Result<String, String> + Send + 'static,
) -> Result<Result<String, String>, LinkError> {
    let Intent::Update { theirs } = intent else {
        return Err(LinkError::Protocol("not an update request".into()));
    };
    let ours = wire::hello(HELLO_UPDATE);
    (&*s).write_all(&ours)?;
    let pro = prologue(hello_of(theirs, HELLO_UPDATE), ours);
    let (mut sealer, _opener) = wire::noise_responder(s, &secret.psk(), &pro, Some(until), || {})?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("host-update".into())
        .spawn(move || {
            let _ = tx.send(update());
        })?;
    let done = loop {
        match rx.recv_timeout(HEARTBEAT) {
            Ok(done) => break done,
            Err(RecvTimeoutError::Timeout) => {
                // The client may have gone; the update goes on regardless.
                let _ = sealer.send(&UpdateMsg::Working, &[]);
            }
            Err(RecvTimeoutError::Disconnected) => {
                break Err("the update stopped unexpectedly".into());
            }
        }
    };
    send_done(&mut sealer, &done);
    Ok(done)
}

fn send_done(sealer: &mut Sealer, done: &Result<String, String>) {
    let _ = sealer.send(&UpdateMsg::Done(done.clone()), &[]);
    sealer.shutdown();
}
