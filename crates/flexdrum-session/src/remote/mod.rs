//! Network scanning: a [`host::Host`] next to the scanner runs the session, and the app's
//! [`Session`](crate::Session) talks to it with the same commands and events
//! ([`Source::Remote`](crate::Source::Remote)). Design and protocol:
//! docs/roadmap/network-scanning.md.

pub(crate) mod client;
pub mod host;
pub mod wire;

use sha2::{Digest, Sha256};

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

    /// The Noise pre-shared key. The secret is long and random, so a plain hash is enough.
    fn psk(&self) -> [u8; 32] {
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

/// A scanner host to connect to: `address` is host:port (the port defaults to
/// [`DEFAULT_PORT`]).
#[derive(Clone, PartialEq, Eq)]
pub struct RemoteHost {
    pub address: String,
    pub secret: Secret,
}

impl RemoteHost {
    /// The address with the default port added when it names none.
    pub fn socket_address(&self) -> String {
        let a = self.address.trim();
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
}

impl std::fmt::Debug for RemoteHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RemoteHost({})", self.address)
    }
}

#[cfg(test)]
mod tests;
