//! FlexColor's own corrected preview (a 3F's IFD1) reproduced from its uncorrected one (IFD2), to
//! measure how closely the classic engine matches FlexColor: `flexctl inspect --compare` and the
//! golden test both use [`reproduce`].
//!
//! FlexColor stores one of two previews (docs/re/image-pipeline.md §W). The plain one is the classic
//! engine's output as an export would be before any profile conversion: FlexColor for Mac writes it
//! when it scans. The other is the preview as it is shown on screen: FlexColor for Windows writes
//! it, and so do files edited in FlexColor for Mac (§W.5).

use std::path::PathBuf;

use crate::document::ScanDocument;
use crate::image::Image;
use crate::settings::ImageSetting;
use crate::{develop, host, icc};

/// Which preview a 3F stores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewFlavor {
    /// FlexColor for Mac ("4.8.13 Mac") after a scan, and Flexdrum's own writer: the classic engine
    /// with unsharp mask, not converted to any profile.
    Mac,
    /// A file edited in FlexColor for Mac: made as [`PreviewFlavor::Windows`] is, for an sRGB
    /// display. Nothing in the file tells it from [`PreviewFlavor::Mac`], only the pixels do.
    MacOnScreen,
    /// FlexColor for Windows ("English v. 4.8.9 (PC)"): no unsharp mask, the neutral (gray
    /// point) curves off, then converted from the input profile to the display's profile through
    /// Windows ICM.
    Windows,
}

impl PreviewFlavor {
    /// The previews that the FlexColor with this application string can have stored. FlexColor for
    /// Windows ends its string with "(PC)"; everything else (FlexColor for Mac, Flexdrum) stores
    /// one of the Mac previews.
    pub fn candidates(application: &str) -> &'static [PreviewFlavor] {
        if application.trim_end().ends_with("(PC)") {
            &[PreviewFlavor::Windows]
        } else {
            &[PreviewFlavor::Mac, PreviewFlavor::MacOnScreen]
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PreviewFlavor::Mac => "FlexColor for Mac",
            PreviewFlavor::MacOnScreen => "FlexColor for Mac, on-screen (edited file)",
            PreviewFlavor::Windows => "FlexColor for Windows, on-screen",
        }
    }
}

/// FlexColor's preview as Flexdrum reproduces it.
pub struct Reproduced {
    pub image: Image,
    pub flavor: PreviewFlavor,
    /// How far `image` is from the stored preview.
    pub comparison: Comparison,
    /// False when an on-screen preview could not go through the system's own color management with
    /// the file's input profile: it was then converted with Little CMS, or not at all, and only
    /// comes within a level or two of FlexColor's.
    pub exact: bool,
    /// Why the reproduction is not exact, when it is not.
    pub note: Option<String>,
}

/// Develops `uncorrected` (the file's IFD2) the way the FlexColor that wrote `doc` made `stored`
/// (its IFD1). Of the previews it can have stored, this returns the one closest to `stored`.
pub fn reproduce(
    doc: &ScanDocument,
    uncorrected: &Image,
    stored: &Image,
) -> crate::Result<Reproduced> {
    let mut best: Option<Reproduced> = None;
    for &flavor in PreviewFlavor::candidates(&doc.source.application) {
        let (image, exact, note) = develop_as(doc, uncorrected, flavor);
        let comparison = compare(&image, stored)?;
        if best
            .as_ref()
            .is_none_or(|b| comparison.total() < b.comparison.total())
        {
            best = Some(Reproduced {
                image,
                flavor,
                comparison,
                exact,
                note,
            });
        }
    }
    Ok(best.expect("every application has a candidate"))
}

/// `uncorrected` developed as `flavor`, whether that is exact, and why not.
fn develop_as(
    doc: &ScanDocument,
    uncorrected: &Image,
    flavor: PreviewFlavor,
) -> (Image, bool, Option<String>) {
    let mut setting = develop::flexcolor_setting(&doc.current());
    if flavor != PreviewFlavor::Mac {
        on_screen_setting(&mut setting);
    }
    // FlexColor repairs dust in its preview at the preview's resolution.
    let dpi = doc.dpi_resized(doc.image.width(), uncorrected.width);
    let mut image = develop::develop(uncorrected, &setting, doc.dark_std_dev(), dpi, false).image;
    let (exact, note) = match flavor {
        PreviewFlavor::Mac => (true, None),
        // FlexColor for Mac converted with ColorSync, so Windows ICM is not exact for its files.
        PreviewFlavor::MacOnScreen => to_display(&setting, &mut image, false),
        PreviewFlavor::Windows => to_display(&setting, &mut image, true),
    };
    (image, exact, note)
}

/// The setting FlexColor develops its on-screen preview with: unsharp mask off, and Gray back to
/// 128 for each channel (no gray point) so that the neutral curves
/// are the identity. FlexColor's preview has neither; why the neutral curves are off is not
/// found yet (§W.3).
fn on_screen_setting(s: &mut ImageSetting) {
    let c = &mut s.correction;
    c.apply_usm = Some(false);
    let g = c.gray4();
    c.gray = Some(vec![g[0], 128, 128, 128]);
}

/// Converts a developed on-screen preview from the setting's input profile to sRGB, Windows' default
/// display profile, as the on-screen preview path 0x702dc370 does through `CICMColorManager::RGBToRGB`
/// (perceptual, best mode). `icm` uses Windows ICM where it is at hand. Returns whether it is
/// exact, and why not.
fn to_display(s: &ImageSetting, img: &mut Image, icm: bool) -> (bool, Option<String>) {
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
    // FlexColor for Mac installs some of its profiles without an extension.
    let input = [".icc", ".icm", ""]
        .iter()
        .find_map(|ext| read(&format!("{name}{ext}")));
    let Some(input) = input else {
        return (
            false,
            Some(format!("{name} is not installed: not converted")),
        );
    };
    let px = img.data.as_chunks_mut::<3>().0;
    if icm
        && let Some(display) = read(host::DEFAULT_DISPLAY_PROFILE)
        && host::system_cmm_rgb14(&input, &display, px)
    {
        return (true, None);
    }
    match icc::convert_rgb14(&input, icc::DisplayProfile::srgb().icc(), px) {
        Ok(()) => (
            false,
            Some(format!(
                "converted from {name} with Little CMS, so within a level or two"
            )),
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

/// Absolute errors for one color channel, in 8-bit levels.
#[derive(Clone, Copy, Debug)]
pub struct ChannelError {
    pub mean: f64,
    pub p99: u8,
    pub max: u8,
}

/// Differences between a reproduced preview and FlexColor's stored preview.
pub struct Comparison {
    pub channels: [ChannelError; 3],
    /// Percent of all samples off by 0-1, 2-4, 5-10, 11-25 and more than 25 levels.
    pub hist: [f64; 5],
    /// Mean signed difference (ours minus FlexColor).
    pub signed: [f64; 3],
    /// Mean signed difference by eighth of FlexColor's range. Omit bins with few samples.
    pub by_tone: [[Option<f64>; 8]; 3],
}

impl Comparison {
    /// The mean errors of the channels added up, to rank reproductions.
    fn total(&self) -> f64 {
        self.channels.iter().map(|c| c.mean).sum()
    }
}

/// Compare two equal-sized 14-bit RGB previews at the precision of the stored 8-bit image.
pub fn compare(ours: &Image, theirs: &Image) -> crate::Result<Comparison> {
    let size = (ours.width, ours.height);
    let n = ours.data.len() / 3;
    if size != (theirs.width, theirs.height)
        || n == 0
        || !ours.data.len().is_multiple_of(3)
        || ours.data.len() != theirs.data.len()
        || ours.width.checked_mul(ours.height) != Some(n)
    {
        return Err(crate::Error::Format(
            "expected two nonempty RGB previews of the same size".into(),
        ));
    }

    let mut counts = [[0u64; 256]; 3];
    let mut signed = [0i64; 3];
    let mut tone = [[(0i64, 0u64); 8]; 3];
    for (a, b) in ours
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .zip(theirs.data.as_chunks::<3>().0)
    {
        for c in 0..3 {
            let reference = (b[c] >> 6).min(255);
            let delta = i64::from((a[c] >> 6).min(255)) - i64::from(reference);
            counts[c][delta.unsigned_abs() as usize] += 1;
            signed[c] += delta;
            let bin = &mut tone[c][usize::from(reference / 32)];
            bin.0 += delta;
            bin.1 += 1;
        }
    }
    let mut bands = [0u64; 5];
    let channels = counts.map(|hist| {
        let mut total = 0;
        let mut seen = 0;
        let mut p99 = 0;
        let mut max = 0;
        for (d, &count) in hist.iter().enumerate() {
            if count == 0 {
                continue;
            }
            if seen * 100 < n as u64 * 99 {
                p99 = d as u8;
            }
            seen += count;
            total += d as u64 * count;
            max = d as u8;
            bands[match d {
                0..=1 => 0,
                2..=4 => 1,
                5..=10 => 2,
                11..=25 => 3,
                _ => 4,
            }] += count;
        }
        ChannelError {
            mean: total as f64 / n as f64,
            p99,
            max,
        }
    });
    Ok(Comparison {
        channels,
        hist: bands.map(|k| k as f64 * 100.0 / ours.data.len() as f64),
        signed: signed.map(|s| s as f64 / n as f64),
        by_tone: tone.map(|bins| bins.map(|(s, k)| (k >= 50).then_some(s as f64 / k as f64))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_follow_the_application_string() {
        let mac = [PreviewFlavor::Mac, PreviewFlavor::MacOnScreen];
        assert_eq!(
            PreviewFlavor::candidates("English v. 4.8.9 (PC)"),
            [PreviewFlavor::Windows]
        );
        assert_eq!(PreviewFlavor::candidates("4.8.13 Mac"), mac);
        assert_eq!(PreviewFlavor::candidates(""), mac);
    }

    /// A scan with edges (so unsharp mask shows), a gray point and a FlexColor for Mac source.
    fn edited_mac_scan() -> (ScanDocument, Image) {
        let data = (0..64 * 48)
            .flat_map(|i| {
                let (x, y) = (i % 64, i / 64);
                let edge = if (x / 8 + y / 8) % 2 == 0 { 3000 } else { 0 };
                [4000 + x * 90 + edge, 3000 + y * 80 + edge, 2500 + x * 40]
            })
            .map(|v| v as u16)
            .collect();
        let image = Image::from_interleaved(64, data);
        let mut setting =
            ImageSetting::new("t", crate::settings::ImageCorrection::color_negative());
        setting.correction.gray = Some(vec![128, 190, 172, 129]);
        let doc = ScanDocument::new(
            image.clone(),
            3200.0,
            setting,
            Default::default(),
            crate::document::SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", "4.8.13 Mac"),
        );
        (doc, image)
    }

    #[test]
    fn a_mac_file_is_compared_with_the_preview_it_stores() {
        let (doc, raw) = edited_mac_scan();
        for flavor in [PreviewFlavor::Mac, PreviewFlavor::MacOnScreen] {
            let (stored, ..) = develop_as(&doc, &raw, flavor);
            let r = reproduce(&doc, &raw, &stored).unwrap();
            assert_eq!(r.flavor, flavor);
            assert_eq!(r.comparison.total(), 0.0);
            // ColorSync's own result is never at hand.
            assert_eq!(r.exact, flavor == PreviewFlavor::Mac);
            assert_eq!(r.note.is_none(), r.exact);
        }
    }

    #[test]
    fn on_screen_preview_turns_off_usm_and_the_neutral_curves() {
        let mut s = ImageSetting::new("t", crate::settings::ImageCorrection::color_negative());
        s.correction.gray = Some(vec![128, 94, 92, 90]);
        on_screen_setting(&mut s);
        assert_eq!(s.correction.apply_usm, Some(false));
        assert_eq!(s.correction.gray4(), [128, 128, 128, 128]);
        // Gray at its reset value makes the neutral curves the identity.
        let with = crate::curves::final_luts_with(&s.correction, true);
        let without = crate::curves::final_luts_with(&s.correction, false);
        assert_eq!(with, without);
    }

    #[test]
    fn comparison_counts_levels_percentiles_and_signed_tone_errors() {
        let reference = Image::from_interleaved(10, [64, 2048, 16383].repeat(100));
        let mut ours = Image::from_interleaved(10, [0, 2304, 14783].repeat(100));
        ours.data[0] = 64 * 26;
        let result = compare(&ours, &reference).unwrap();
        assert_eq!(result.channels.map(|e| e.p99), [1, 4, 25]);
        assert_eq!(result.channels.map(|e| e.max), [25, 4, 25]);
        assert_eq!(result.channels[0].mean, 1.24);
        assert_eq!(result.signed, [-0.74, 4.0, -25.0]);
        assert_eq!(result.by_tone[1][1], Some(4.0));
        assert_eq!(result.by_tone[2][7], Some(-25.0));
        assert_eq!(result.by_tone[0][1], None);
        assert_eq!(result.hist[0], 33.0);
    }

    #[test]
    fn comparison_rejects_missing_and_mismatched_pixels() {
        let empty = Image::new(0, 0);
        assert!(compare(&empty, &empty).is_err());
        let image = Image::new(1, 2);
        assert!(compare(&image, &Image::new(2, 1)).is_err());
        let mut short = image.clone();
        short.data.pop();
        assert!(compare(&image, &short).is_err());
    }
}
