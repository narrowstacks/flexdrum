//! Pairing by a short code (#286): the host shows a code, the app's user types it, and the host
//! hands the app its long-term secret. The code is short, so it never protects anything on its
//! own: SPAKE2 turns it into a strong key that a listener cannot test guesses against (a
//! recorded pairing is no help offline), and that key is the pre-shared key of the same Noise
//! handshake normal connections use. Each try costs an attacker one online guess, and the host
//! ends pairing mode after [`MAX_FAILURES`] of them or [`PAIR_WINDOW`].
//!
//! After the hello (which asks to pair), the client sends its SPAKE2 message and the host
//! answers with its own; both derive the key, run Noise NNpsk0 with it (the hellos and both
//! SPAKE2 messages as the prologue), and the host sends [`PairedMsg`] over the encrypted link.

use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Identity, Password, Spake2};

use super::Secret;
use super::wire::{self, Intent, LinkError};

/// Digits in a pairing code.
pub const CODE_DIGITS: usize = 8;
/// Wrong codes a host accepts before it ends pairing mode.
pub const MAX_FAILURES: u32 = 3;
/// How long a host stays in pairing mode.
pub const PAIR_WINDOW: Duration = Duration::from_secs(5 * 60);

/// A SPAKE2 message on Ed25519: a side byte and a point.
const SPAKE_MSG: usize = 33;
const ID_APP: &[u8] = b"flexdrum app";
const ID_HOST: &[u8] = b"flexdrum scanner host";

/// The code a host in pairing mode shows: [`CODE_DIGITS`] digits.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingCode(String);

impl PairingCode {
    /// A new random code, every value equally likely.
    pub fn generate() -> PairingCode {
        const N: u32 = 100_000_000;
        const LIMIT: u32 = u32::MAX - u32::MAX % N;
        loop {
            let mut b = [0u8; 4];
            getrandom::fill(&mut b).expect("the system random source");
            let v = u32::from_le_bytes(b);
            if v < LIMIT {
                return PairingCode(format!("{:08}", v % N));
            }
        }
    }

    /// A code as typed: the digits, with any spaces or dashes between them.
    pub fn parse(s: &str) -> Option<PairingCode> {
        let s = s.trim();
        if !s
            .chars()
            .all(|c| c.is_ascii_digit() || c == ' ' || c == '-')
        {
            return None;
        }
        let digits: String = s.chars().filter(char::is_ascii_digit).collect();
        (digits.len() == CODE_DIGITS).then_some(PairingCode(digits))
    }

    /// The code in two groups of four, for showing and typing.
    pub fn display(&self) -> String {
        format!("{} {}", &self.0[..4], &self.0[4..])
    }
}

impl std::fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairingCode(..)")
    }
}

/// What a pairing gives the app.
pub struct Paired {
    /// The host's name.
    pub host: String,
    /// The secret to connect with from now on.
    pub secret: Secret,
}

impl std::fmt::Debug for Paired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Paired({})", self.host)
    }
}

/// The host's message once the code matched.
#[derive(Serialize, Deserialize)]
struct PairedMsg {
    host: String,
    secret: String,
}

/// Why a host's pairing mode ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingEnd {
    /// An app at this address paired.
    Paired(SocketAddr),
    WrongCodes,
    TimedOut,
}

/// A host's pairing mode, for its console.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingStatus {
    /// Not started with a code.
    Off,
    /// Open, with this many wrong codes so far.
    Open {
        failures: u32,
    },
    Ended(PairingEnd),
}

/// Pairing mode on a host: one code, one attempt at a time, open until an app pairs,
/// [`MAX_FAILURES`] wrong codes, or the window ends.
pub struct PairingMode {
    code: PairingCode,
    until: Instant,
    failures: u32,
    busy: bool,
    end: Option<PairingEnd>,
}

impl PairingMode {
    pub fn new(code: PairingCode, now: Instant, window: Duration) -> PairingMode {
        PairingMode {
            code,
            until: now + window,
            failures: 0,
            busy: false,
            end: None,
        }
    }

    pub fn status(&mut self, now: Instant) -> PairingStatus {
        if self.end.is_none() && !self.busy && now >= self.until {
            self.end = Some(PairingEnd::TimedOut);
        }
        match &self.end {
            Some(e) => PairingStatus::Ended(e.clone()),
            None => PairingStatus::Open {
                failures: self.failures,
            },
        }
    }

    /// Takes the attempt slot: the code to check against, or the hello status that refuses.
    pub fn begin(&mut self, now: Instant) -> Result<PairingCode, u16> {
        if !matches!(self.status(now), PairingStatus::Open { .. }) {
            return Err(wire::HELLO_NOT_PAIRING);
        }
        if self.busy {
            return Err(wire::HELLO_PAIR_BUSY);
        }
        self.busy = true;
        Ok(self.code.clone())
    }

    /// The host is about to send its SPAKE2 message: from here the attempt counts as a wrong
    /// code unless it succeeds, so dropping the connection does not avoid the limit.
    pub fn charge(&mut self) {
        self.failures += 1;
    }

    /// Ends the attempt: `paired` names the app when the code matched.
    pub fn finish(&mut self, paired: Option<SocketAddr>) {
        self.busy = false;
        if let Some(peer) = paired {
            self.end = Some(PairingEnd::Paired(peer));
        } else if self.failures >= MAX_FAILURES {
            self.end = Some(PairingEnd::WrongCodes);
        }
    }
}

/// The Noise pre-shared key from the SPAKE2 key.
fn psk(key: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"flexdrum pairing key 1\0");
    h.update(key);
    h.finalize().into()
}

/// What both ends mix into the Noise handshake: the hellos and both SPAKE2 messages.
fn prologue(app: &[u8], host: &[u8]) -> Vec<u8> {
    [
        b"flexdrum pairing".as_slice(),
        &wire::hello(wire::HELLO_PAIR),
        &wire::hello(wire::HELLO_OK),
        app,
        host,
    ]
    .concat()
}

fn send_frame(s: &TcpStream, bytes: &[u8]) -> Result<(), LinkError> {
    let mut out = Vec::new();
    wire::frame(&mut out, bytes);
    Ok((&*s).write_all(&out)?)
}

/// Pairs with the host at `address` (host or host:port) by the code it shows.
pub fn pair(address: &str, code: &PairingCode) -> Result<Paired, LinkError> {
    let s = super::client::tcp(address)?;
    let until = Some(Instant::now() + wire::HANDSHAKE);
    wire::client_hello(&s, Intent::Pair, until)?;
    let (spake, mine) = Spake2::<Ed25519Group>::start_a(
        &Password::new(code.0.as_bytes()),
        &Identity::new(ID_APP),
        &Identity::new(ID_HOST),
    );
    send_frame(&s, &mine)?;
    let theirs = wire::read_frame(&s, SPAKE_MSG, until)?;
    let key = spake.finish(&theirs).map_err(|_| LinkError::NotFlexdrum)?;
    let (_sealer, mut opener) =
        wire::noise_initiator(&s, &psk(&key), &prologue(&mine, &theirs), until).map_err(
            |e| match e {
                LinkError::Refused => LinkError::WrongCode,
                e => e,
            },
        )?;
    let (msg, _) = opener.recv::<PairedMsg>()?;
    let secret = Secret::parse(&msg.secret)
        .ok_or_else(|| LinkError::Protocol("the host sent no usable secret".into()))?;
    let _ = s.shutdown(std::net::Shutdown::Both);
    Ok(Paired {
        host: msg.host,
        secret,
    })
}

/// The host's side after a hello that asks to pair, with the attempt slot taken: answers the
/// hello, runs SPAKE2 with `code`, and sends `secret` when the codes match. `charge` runs just
/// before the host's SPAKE2 message goes out. `settle` runs once the codes are known to match
/// (true) or not (false), before the app hears which, so the host's record of the attempt is
/// never behind the app; it does not run when the attempt fails some other way. A wrong code is
/// [`LinkError::WrongCode`].
pub fn host_pair(
    s: &TcpStream,
    code: &PairingCode,
    until: Instant,
    name: &str,
    secret: &Secret,
    charge: impl FnOnce(),
    settle: impl FnOnce(bool),
) -> Result<(), LinkError> {
    let mut settle = Some(settle);
    let until = Some(until);
    (&*s).write_all(&wire::hello(wire::HELLO_OK))?;
    let theirs = wire::read_frame(s, SPAKE_MSG, until)?;
    let (spake, mine) = Spake2::<Ed25519Group>::start_b(
        &Password::new(code.0.as_bytes()),
        &Identity::new(ID_APP),
        &Identity::new(ID_HOST),
    );
    charge();
    send_frame(s, &mine)?;
    let key = spake.finish(&theirs).map_err(|_| LinkError::NotFlexdrum)?;
    let refusing = || {
        if let Some(settle) = settle.take() {
            settle(false);
        }
    };
    let (mut sealer, _opener) =
        wire::noise_responder(s, &psk(&key), &prologue(&theirs, &mine), until, refusing).map_err(
            |e| match e {
                LinkError::Refused => LinkError::WrongCode,
                e => e,
            },
        )?;
    if let Some(settle) = settle.take() {
        settle(true);
    }
    sealer.send(
        &PairedMsg {
            host: name.to_string(),
            secret: secret.display(),
        },
        &[],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_eight_digits_typed_with_or_without_spaces() {
        let c = PairingCode::generate();
        assert_eq!(c.0.len(), CODE_DIGITS);
        assert!(c.0.chars().all(|d| d.is_ascii_digit()));
        assert_eq!(PairingCode::parse(&c.display()), Some(c.clone()));
        assert_eq!(
            PairingCode::parse("1234-5678").unwrap().display(),
            "1234 5678"
        );
        assert_eq!(PairingCode::parse(" 12345678 ").unwrap().0, "12345678");
        assert_eq!(PairingCode::parse("1234567"), None);
        assert_eq!(PairingCode::parse("1234 567a"), None);
        assert!(!format!("{c:?}").contains(&c.0));
    }

    #[test]
    fn pairing_mode_ends_after_the_wrong_codes_the_window_or_a_pairing() {
        let t = Instant::now();
        let code = PairingCode::parse("1234 5678").unwrap();
        let mut m = PairingMode::new(code.clone(), t, PAIR_WINDOW);
        assert_eq!(m.begin(t), Ok(code.clone()));
        assert_eq!(
            m.begin(t),
            Err(wire::HELLO_PAIR_BUSY),
            "one attempt at a time"
        );
        // An attempt that never reached the host's message does not count.
        m.finish(None);
        assert_eq!(m.status(t), PairingStatus::Open { failures: 0 });
        for n in 1..=MAX_FAILURES {
            assert!(m.begin(t).is_ok());
            m.charge();
            m.finish(None);
            assert_eq!(
                m.status(t) == PairingStatus::Ended(PairingEnd::WrongCodes),
                n == MAX_FAILURES
            );
        }
        assert_eq!(m.begin(t), Err(wire::HELLO_NOT_PAIRING));

        let mut m = PairingMode::new(code.clone(), t, PAIR_WINDOW);
        assert_eq!(m.begin(t + PAIR_WINDOW), Err(wire::HELLO_NOT_PAIRING));
        assert_eq!(m.status(t), PairingStatus::Ended(PairingEnd::TimedOut));

        let mut m = PairingMode::new(code, t, PAIR_WINDOW);
        let peer: SocketAddr = "192.168.1.5:50000".parse().unwrap();
        assert!(m.begin(t).is_ok());
        m.charge();
        m.finish(Some(peer));
        assert_eq!(m.status(t), PairingStatus::Ended(PairingEnd::Paired(peer)));
        assert_eq!(
            m.begin(t),
            Err(wire::HELLO_NOT_PAIRING),
            "one code pairs once"
        );
    }

    /// Pinned: a change here breaks pairing with an older app or host.
    #[test]
    fn pairing_keys_and_prologue_are_unchanged() {
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(
            hex(&psk(b"key")),
            "9e9953b045294e5848899ca54ea14a495f481b098e8ad32a9b07d1aa5af2b96f"
        );
        assert_eq!(
            prologue(b"a", b"h"),
            b"flexdrum pairingFXDR\0\x06\0\x02FXDR\0\x06\0\0ah"
        );
        assert_eq!(
            serde_json::to_string(&PairedMsg {
                host: "h".into(),
                secret: "s".into()
            })
            .unwrap(),
            r#"{"host":"h","secret":"s"}"#
        );
        assert_eq!(
            (ID_APP, ID_HOST, SPAKE_MSG),
            (&b"flexdrum app"[..], &b"flexdrum scanner host"[..], 33)
        );
    }
}
