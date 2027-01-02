//! Network scanning: a [`host::Host`] next to the scanner runs the session, and the app's
//! [`Session`](crate::Session) talks to it with the same commands and events
//! ([`Source::Remote`](crate::Source::Remote)). The client side, the protocol, discovery and
//! pairing live in the MIT crate [`flextight_remote`], re-exported here; the host stays here.
//! Design and protocol: docs/roadmap/network-scanning.md.

pub mod computer;
pub mod control;
mod held;
pub mod host;
pub mod serve;
pub mod share;
pub mod startup;

pub use flextight_remote::{
    ClientId, DEFAULT_PORT, MIN_SECRET, RemoteHost, Secret, client, compat, discovery, pairing,
    socket_address, update, wake, wire,
};

#[cfg(test)]
mod tests;
