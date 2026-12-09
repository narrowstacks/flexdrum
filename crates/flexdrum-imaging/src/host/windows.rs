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

/// Converts 14-bit RGB pixels in place from `src_icc` to `dst_icc` through Windows ICM
/// (`mscms`), perceptual intent, best mode, each value `<< 2` in and `>> 2` out: what FlexColor
/// for Windows does to the preview it shows and stores (`CICMColorManager::RGBToRGB`
/// 0x703fbed0, docs/re/image-pipeline.md §W). False when ICM refuses a profile or the transform.
pub fn system_cmm_rgb14(src_icc: &[u8], dst_icc: &[u8], px: &mut [[u16; 3]]) -> bool {
    use std::ffi::c_void;

    #[repr(C)]
    struct Profile {
        kind: u32,
        data: *const c_void,
        len: u32,
    }
    #[link(name = "mscms")]
    unsafe extern "system" {
        fn OpenColorProfileW(p: *const Profile, access: u32, share: u32, creation: u32) -> isize;
        fn CloseColorProfile(h: isize) -> i32;
        fn CreateMultiProfileTransform(
            profiles: *const isize,
            n: u32,
            intents: *const u32,
            n_intents: u32,
            flags: u32,
            cmm: u32,
        ) -> isize;
        fn DeleteColorTransform(t: isize) -> i32;
        fn TranslateColors(
            t: isize,
            src: *const u16,
            n: u32,
            src_type: u32,
            dst: *mut u16,
            dst_type: u32,
        ) -> i32;
    }
    const PROFILE_MEMBUFFER: u32 = 2;
    const PROFILE_READ: u32 = 1;
    const FILE_SHARE_READ: u32 = 1;
    const OPEN_EXISTING: u32 = 3;
    const INTENT_PERCEPTUAL: u32 = 0;
    const BEST_MODE: u32 = 3;
    const COLOR_RGB: u32 = 2;
    // A COLOR is a union whose largest member is a DWORD and a pointer.
    const STRIDE: usize = (4 + size_of::<usize>()).next_multiple_of(size_of::<usize>()) / 2;

    let open = |icc: &[u8]| {
        let p = Profile {
            kind: PROFILE_MEMBUFFER,
            data: icc.as_ptr().cast(),
            len: icc.len() as u32,
        };
        // SAFETY: `p` points at `icc`, which outlives the handle (closed below).
        unsafe { OpenColorProfileW(&p, PROFILE_READ, FILE_SHARE_READ, OPEN_EXISTING) }
    };
    let handles = [open(src_icc), open(dst_icc)];
    let mut ok = false;
    if handles.iter().all(|&h| h != 0) {
        // SAFETY: two open profiles and one intent, as the call expects.
        let t = unsafe {
            CreateMultiProfileTransform(handles.as_ptr(), 2, &INTENT_PERCEPTUAL, 1, BEST_MODE, 0)
        };
        if t != 0 {
            let mut colors = vec![[0u16; STRIDE]; px.len()];
            for (c, p) in colors.iter_mut().zip(px.iter()) {
                for k in 0..3 {
                    c[k] = p[k].min(16383) << 2;
                }
            }
            let mut out = vec![[0u16; STRIDE]; px.len()];
            // SAFETY: both buffers hold `px.len()` COLOR entries.
            ok = unsafe {
                TranslateColors(
                    t,
                    colors.as_ptr().cast(),
                    px.len() as u32,
                    COLOR_RGB,
                    out.as_mut_ptr().cast(),
                    COLOR_RGB,
                )
            } != 0;
            if ok {
                for (p, c) in px.iter_mut().zip(out.iter()) {
                    for k in 0..3 {
                        p[k] = c[k] >> 2;
                    }
                }
            }
            // SAFETY: `t` came from CreateMultiProfileTransform.
            unsafe { DeleteColorTransform(t) };
        }
    }
    for h in handles.into_iter().filter(|&h| h != 0) {
        // SAFETY: `h` came from OpenColorProfileW.
        unsafe { CloseColorProfile(h) };
    }
    ok
}

/// The profile Windows gives a display that has none of its own (what FlexColor's preview
/// converts to on such a machine).
pub const DEFAULT_DISPLAY_PROFILE: &str = "sRGB Color Space Profile.icm";
