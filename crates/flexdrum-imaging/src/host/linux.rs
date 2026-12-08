//! Linux and other Unixes: the conventional ICC folders; PATH_MAX is 4096.

use std::path::{Path, PathBuf};

/// Longest whole path written, in bytes (PATH_MAX less the terminator).
pub const MAX_PATH_BYTES: usize = 4095;

/// The folders where ICC profiles conventionally live.
pub fn system_profile_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(Path::new(&home).join(".local/share/icc"));
        dirs.push(Path::new(&home).join(".color/icc"));
    }
    dirs.push("/usr/share/color/icc".into());
    dirs.push("/usr/local/share/color/icc".into());
    dirs
}

/// FlexColor has no Linux version: setups are imported from a chosen folder.
pub fn flexcolor_settings_dirs() -> Vec<PathBuf> {
    Vec::new()
}

/// No cloud placeholder flag to read here.
pub fn is_cloud_placeholder(_meta: &std::fs::Metadata) -> bool {
    false
}
