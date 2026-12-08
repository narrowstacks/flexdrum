//! The scanner session: a worker thread that owns the scanner, driven by [`Command`]s and
//! reporting [`Event`]s, and [`remote`], which runs the same session on another machine.

mod session;

pub mod remote;

pub use session::*;
