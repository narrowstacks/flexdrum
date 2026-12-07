//! Windows: the ICM profile folder; classic MAX_PATH.

use std::path::{Path, PathBuf};

/// Longest whole path written, in bytes (classic MAX_PATH less the terminator).
pub const MAX_PATH_BYTES: usize = 259;

/// The folder where a FlexColor install leaves its ICM profiles.
pub fn system_profile_dirs() -> Vec<PathBuf> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    vec![Path::new(&root).join("System32\\spool\\drivers\\color")]
}

/// An online-only file of OneDrive or another cloud files provider
/// (`FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`): reading it would download it.
pub fn is_cloud_placeholder(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    meta.file_attributes() & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS != 0
}
