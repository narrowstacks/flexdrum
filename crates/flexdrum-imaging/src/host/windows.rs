//! Windows: the ICM profile folder; classic MAX_PATH.

use std::path::{Path, PathBuf};

/// Longest whole path written, in bytes (classic MAX_PATH less the terminator).
pub const MAX_PATH_BYTES: usize = 259;

/// The folder where a FlexColor install leaves its ICM profiles.
pub fn system_profile_dirs() -> Vec<PathBuf> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    vec![Path::new(&root).join("System32\\spool\\drivers\\color")]
}

/// Where a FlexColor install may keep its setups (`.xml_2` files): the program folder under
/// either Program Files, and FlexColor's folder in the roaming application data. The Windows
/// layout is not confirmed, so the folders are searched as a whole.
pub fn flexcolor_settings_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(root) = std::env::var_os(var) {
            for sub in ["Hasselblad\\FlexColor", "Imacon\\FlexColor", "FlexColor"] {
                dirs.push(Path::new(&root).join(sub));
            }
        }
    }
    if let Some(app) = std::env::var_os("APPDATA") {
        dirs.push(Path::new(&app).join("FlexColor"));
    }
    dirs
}

/// An online-only file of OneDrive or another cloud files provider
/// (`FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`): reading it would download it.
pub fn is_cloud_placeholder(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    meta.file_attributes() & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS != 0
}
