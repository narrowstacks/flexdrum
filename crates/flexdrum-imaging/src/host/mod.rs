//! The crate's per-OS code, laid out like the app's `platform` module: this file names the
//! interface, one file per OS implements it. Nothing else in the crate checks the target OS.
//!
//! Each OS file provides:
//! - `system_profile_dirs()`: the folders where the OS keeps ICC profiles.
//! - `MAX_PATH_BYTES`: the longest whole path written, in bytes.
//! - `flexcolor_settings_dirs()`: where a FlexColor install keeps its Flextight setups, shipped
//!   and the user's own (they may not exist).
//! - `is_cloud_placeholder(meta)`: whether a file is an online-only placeholder of a cloud-synced
//!   folder, which reading would download.
//! - `system_cmm_rgb14(src, dst, px)`: converts 14-bit RGB through the system CMM the way
//!   FlexColor did on that OS (Windows ICM); false where there is none to match.
//! - `DEFAULT_DISPLAY_PROFILE`: file name of Windows' default display profile.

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
