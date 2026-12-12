//! Network scanning: a [`host::Host`] next to the scanner runs the session, and the app's
//! [`Session`](crate::Session) talks to it with the same commands and events
//! ([`Source::Remote`](crate::Source::Remote)). The client side, the protocol, discovery and
//! pairing live in the MIT crate [`flextight_remote`], re-exported here; the host stays here.
//! Design and protocol: docs/roadmap/network-scanning.md.

mod held;
pub mod host;

pub use flextight_remote::{
    ClientId, DEFAULT_PORT, MIN_SECRET, RemoteHost, Secret, client, compat, discovery, pairing,
    socket_address, update, wire,
};

#[cfg(test)]
mod tests;
