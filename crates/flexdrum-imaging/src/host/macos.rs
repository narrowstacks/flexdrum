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

/// FlexColor's Flextight setups: the app's shipped ones (in `/Applications` or
/// `~/Applications`) and the user's own, in FlexColor's Application Support folder
/// (`CSetupHandler::GetLocation`: `<data folder>/Settings/Flextight`).
pub fn flexcolor_settings_dirs() -> Vec<PathBuf> {
    const IN_APP: &str = "FlexColor.app/Contents/Resources/Settings/Flextight";
    let mut dirs = vec![Path::new("/Applications").join(IN_APP)];
    if let Some(home) = std::env::var_os("HOME") {
        let home = Path::new(&home);
        dirs.push(home.join("Applications").join(IN_APP));
        dirs.push(home.join("Library/Application Support/FlexColor/Settings/Flextight"));
    }
    dirs
}

/// An online-only file of iCloud Drive or a File Provider folder (`SF_DATALESS`): reading it
/// would download it.
pub fn is_cloud_placeholder(meta: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    meta.st_flags() & SF_DATALESS != 0
}

/// Windows ICM only: false here (see the Windows version).
pub fn system_cmm_rgb14(_src_icc: &[u8], _dst_icc: &[u8], _px: &mut [[u16; 3]]) -> bool {
    false
}

/// The file name of Windows' default display profile, searched in [`system_profile_dirs`] (a copy
/// may be installed here).
pub const DEFAULT_DISPLAY_PROFILE: &str = "sRGB Color Space Profile.icm";
