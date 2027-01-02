//! Scanning with a Flextight attached to another machine. A scanner host (Flexdrum's
//! `flexctl serve`) runs the scanner session next to the scanner; this crate is everything a
//! client needs to use it: the session's messages ([`Command`], [`Event`]), the network protocol
//! ([`wire`]), the connection ([`client::Link`]), LAN discovery ([`discovery`]), pairing by code
//! ([`pairing`]) and a blocking scan API over all of it ([`RemoteSession`]). Design and
//! protocol: docs/roadmap/network-scanning.md in the Flexdrum repository.

pub mod client;
pub mod compat;
pub mod discovery;
mod messages;
pub mod pairing;
mod remote_session;
pub mod update;
pub mod wake;
pub mod wire;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use messages::*;
pub use remote_session::{Error, RemoteSession, ScanError, link_error};

/// The port a host listens on unless told otherwise.
pub const DEFAULT_PORT: u16 = 48848;

/// Shortest secret accepted, counting letters and digits.
pub const MIN_SECRET: usize = 16;

/// The secret a host and its clients share. Only its letters and digits count, upper and lower
/// case alike, so it can be typed with or without the dashes it is shown with.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// A new random secret: 25 characters from a 32-letter alphabet (125 bits).
    pub fn generate() -> Secret {
        const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        let mut bytes = [0u8; 25];
        getrandom::fill(&mut bytes).expect("the system random source");
        Secret(
            bytes
                .iter()
                .map(|b| ALPHABET[usize::from(b & 31)] as char)
                .collect(),
        )
    }

    /// A secret as typed; None when it has fewer than [`MIN_SECRET`] letters and digits.
    pub fn parse(s: &str) -> Option<Secret> {
        let norm: String = s
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        (norm.len() >= MIN_SECRET).then_some(Secret(norm))
    }

    /// The secret in groups of five, for showing and typing.
    pub fn display(&self) -> String {
        self.0
            .as_bytes()
            .chunks(5)
            .map(|c| std::str::from_utf8(c).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("-")
    }

    /// The secret stored at `path`, or a new one written there (readable by the owner only)
    /// when there is none or `renew`. True when it is new.
    pub fn load_or_create(path: &std::path::Path, renew: bool) -> std::io::Result<(Secret, bool)> {
        if !renew && let Ok(text) = std::fs::read_to_string(path) {
            return Secret::parse(&text).map(|s| (s, false)).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("{} holds no usable secret", path.display()),
                )
            });
        }
        let s = Secret::generate();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        std::io::Write::write_all(&mut o.open(path)?, format!("{}\n", s.display()).as_bytes())?;
        Ok((s, true))
    }

    /// The Noise pre-shared key. The secret is long and random, so a plain hash is enough.
    pub(crate) fn psk(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(b"flexdrum network secret 1\0");
        h.update(self.0.as_bytes());
        h.finalize().into()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Who a host's client is, across its connections: random, one per app session. A host keeps
/// the scans it finished after a client's connection dropped for that client alone.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ClientId(pub(crate) [u8; 16]);

impl ClientId {
    pub fn generate() -> ClientId {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).expect("the system random source");
        ClientId(bytes)
    }
}

impl std::fmt::Debug for ClientId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for b in &self.0[..4] {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

/// A scanner host to connect to: `address` is host:port (the port defaults to
/// [`DEFAULT_PORT`]).
#[derive(Clone, PartialEq, Eq)]
pub struct RemoteHost {
    pub address: String,
    pub secret: Secret,
    /// Wake the computer with this hardware address when connecting (see [`wake`]). None only
    /// connects.
    pub wake: Option<wake::Mac>,
}

impl RemoteHost {
    /// The address with the default port added when it names none.
    pub fn socket_address(&self) -> String {
        socket_address(&self.address)
    }
}

/// `address` (host or host:port) with the default port added when it names none.
pub fn socket_address(address: &str) -> String {
    let a = address.trim();
    let has_port = match a.rsplit_once(':') {
        // A bare IPv6 address has colons but no port; in brackets it may have one.
        Some((h, p)) => p.parse::<u16>().is_ok() && (!h.contains(':') || h.ends_with(']')),
        None => false,
    };
    if has_port {
        a.to_string()
    } else if a.contains(':') && !a.starts_with('[') {
        format!("[{a}]:{DEFAULT_PORT}")
    } else {
        format!("{a}:{DEFAULT_PORT}")
    }
}

impl std::fmt::Debug for RemoteHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RemoteHost({})", self.address)
    }
}

#[cfg(test)]
mod tests;
