//! macOS: ColorSync profile folders; PATH_MAX is 1024.

use std::path::{Path, PathBuf};

/// Longest whole path written, in bytes (PATH_MAX less the terminator).
pub const MAX_PATH_BYTES: usize = 1023;

/// The folders where a FlexColor install leaves its ColorSync profiles.
pub fn system_profile_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(Path::new(&home).join("Library/ColorSync/Profiles"));
    }
    dirs.push("/Library/ColorSync/Profiles".into());
    dirs
}

/// An online-only file of iCloud Drive or a File Provider folder (`SF_DATALESS`): reading it
/// would download it.
pub fn is_cloud_placeholder(meta: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    meta.st_flags() & SF_DATALESS != 0
}
