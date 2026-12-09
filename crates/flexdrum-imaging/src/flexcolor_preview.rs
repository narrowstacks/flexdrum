//! FlexColor's own corrected preview (a 3F's IFD1) reproduced from its uncorrected one (IFD2), to
//! measure how closely the classic engine matches FlexColor: `flexctl inspect --compare` and the
//! golden test both use [`reproduce`].
//!
//! FlexColor for Mac and FlexColor for Windows store different previews (docs/re/
//! image-pipeline.md §W): the Mac one is the classic engine's output as an export would be
//! before any profile conversion; the Windows one is the preview as it is shown on screen.

use std::path::PathBuf;

use crate::document::ScanDocument;
use crate::image::Image;
use crate::settings::ImageSetting;
use crate::{develop, host, icc};

/// Which FlexColor made a 3F's stored preview, from the application string of its source info.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewFlavor {
    /// FlexColor for Mac ("4.8.13 Mac"), and Flexdrum's own writer: the classic engine with
    /// unsharp mask, not converted to any profile.
    Mac,
    /// FlexColor for Windows ("English v. 4.8.9 (PC)"): no unsharp mask, the neutral (gray
    /// point) curves off, then converted from the input profile to the display's profile through
    /// Windows ICM.
    Windows,
}

impl PreviewFlavor {
    /// FlexColor for Windows ends its application string with "(PC)"; everything else (FlexColor
    /// for Mac, Flexdrum) stores the Mac preview.
    pub fn of(application: &str) -> PreviewFlavor {
        if application.trim_end().ends_with("(PC)") {
            PreviewFlavor::Windows
        } else {
            PreviewFlavor::Mac
        }
    }
}

/// FlexColor's preview as Flexdrum reproduces it.
pub struct Reproduced {
    pub image: Image,
    pub flavor: PreviewFlavor,
    /// False when a Windows preview could not go through Windows ICM with the file's input
    /// profile (another OS, or the profile is not installed): it was then converted with Little
    /// CMS, or not at all, and only comes within a level or two of FlexColor's.
    pub exact: bool,
    /// Why the reproduction is not exact, when it is not.
    pub note: Option<String>,
}

/// Develops `uncorrected` (the file's IFD2) the way the FlexColor that wrote `doc` made its stored
/// preview (IFD1).
pub fn reproduce(doc: &ScanDocument, uncorrected: &Image) -> Reproduced {
    let flavor = PreviewFlavor::of(&doc.source.application);
    let mut setting = develop::flexcolor_setting(&doc.current());
    if flavor == PreviewFlavor::Windows {
        windows_preview_setting(&mut setting);
    }
    // FlexColor repairs dust in its preview at the preview's resolution.
    let dpi = doc.dpi * uncorrected.width as f64 / doc.image.width().max(1) as f64;
    let mut image = develop::develop(uncorrected, &setting, doc.dark_std_dev(), dpi, false).image;
    let (exact, note) = match flavor {
        PreviewFlavor::Mac => (true, None),
        PreviewFlavor::Windows => to_display(&setting, &mut image),
    };
    Reproduced {
        image,
        flavor,
        exact,
        note,
    }
}

/// The setting FlexColor for Windows develops its preview with: unsharp mask off, and Gray back to
/// 128 for each channel (no gray point) so that the neutral curves
/// are the identity. FlexColor's preview has neither; why the neutral curves are off is not
/// found yet (§W.3).
fn windows_preview_setting(s: &mut ImageSetting) {
    let c = &mut s.correction;
    c.apply_usm = Some(false);
    let g = c.gray4();
    c.gray = Some(vec![g[0], 128, 128, 128]);
}

/// Converts a developed Windows preview from the setting's input profile to Windows' default
/// display profile, as the on-screen preview path 0x702dc370 does through `CICMColorManager::RGBToRGB`
/// (perceptual, best mode). Returns whether it is exact, and why not.
fn to_display(s: &ImageSetting, img: &mut Image) -> (bool, Option<String>) {
    let name = s
        .correction
        .extra
        .get("InputProfile")
        .and_then(|v| v.as_dictionary())
        .and_then(|d| d.get("Name"))
        .and_then(|v| v.as_string())
        .unwrap_or("Flextight Input")
        .to_owned();
    let read = |file: &str| {
        let path = find_profile(file)?;
        std::fs::read(&path).ok()
    };
    let input = [".icc", ".icm"]
        .iter()
        .find_map(|ext| read(&format!("{name}{ext}")));
    let display = read(host::DEFAULT_DISPLAY_PROFILE);
    let (Some(input), Some(display)) = (input, display) else {
        return (
            false,
            Some(format!(
                "{name} or {} is not installed: not converted",
                host::DEFAULT_DISPLAY_PROFILE
            )),
        );
    };
    let px = img.data.as_chunks_mut::<3>().0;
    if host::system_cmm_rgb14(&input, &display, px) {
        return (true, None);
    }
    match icc::convert_rgb14(&input, &display, px) {
        Ok(()) => (
            false,
            Some("converted with Little CMS, not Windows ICM".into()),
        ),
        Err(e) => (false, Some(format!("not converted: {e}"))),
    }
}

/// `file` in the system profile folders, any letter case.
fn find_profile(file: &str) -> Option<PathBuf> {
    host::system_profile_dirs().into_iter().find_map(|dir| {
        std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
            e.file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(file)
                .then(|| e.path())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flavor_follows_the_application_string() {
        assert_eq!(
            PreviewFlavor::of("English v. 4.8.9 (PC)"),
            PreviewFlavor::Windows
        );
        assert_eq!(PreviewFlavor::of("4.8.13 Mac"), PreviewFlavor::Mac);
        assert_eq!(PreviewFlavor::of(""), PreviewFlavor::Mac);
    }

    #[test]
    fn windows_preview_turns_off_usm_and_the_neutral_curves() {
        let mut s = ImageSetting::new("t", crate::settings::ImageCorrection::color_negative());
        s.correction.gray = Some(vec![128, 94, 92, 90]);
        windows_preview_setting(&mut s);
        assert_eq!(s.correction.apply_usm, Some(false));
        assert_eq!(s.correction.gray4(), [128, 128, 128, 128]);
        // Gray at its reset value makes the neutral curves the identity.
        let with = crate::curves::final_luts_with(&s.correction, true);
        let without = crate::curves::final_luts_with(&s.correction, false);
        assert_eq!(with, without);
    }
}
