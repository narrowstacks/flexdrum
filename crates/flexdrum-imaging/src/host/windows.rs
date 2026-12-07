//! Windows: the ICM profile folder; classic MAX_PATH.

use std::path::{Path, PathBuf};

/// Longest whole path written, in bytes (classic MAX_PATH less the terminator).
pub const MAX_PATH_BYTES: usize = 259;

/// The folder where a FlexColor install leaves its ICM profiles.
pub fn system_profile_dirs() -> Vec<PathBuf> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    vec![Path::new(&root).join("System32\\spool\\drivers\\color")]
}
