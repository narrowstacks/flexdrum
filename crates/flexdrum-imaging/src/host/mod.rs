//! The crate's per-OS code, laid out like the app's `platform` module: this file names the
//! interface, one file per OS implements it. Nothing else in the crate checks the target OS.
//!
//! Each OS file provides:
//! - `system_profile_dirs()`: the folders where the OS keeps ICC profiles.
//! - `MAX_PATH_BYTES`: the longest whole path written, in bytes.

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(target_os = "windows")]
pub use windows::*;
