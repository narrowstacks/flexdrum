//! The ICC profiles of the scanners, from the same FlexColor download as the firmware.
//!
//! FlexColor installs an input profile for each scanner family and names one in each setting. A
//! conversion needs it for the same colors as FlexColor. The firmware import keeps them, so that
//! nobody has to install FlexColor for them. Like the firmware they come from the user's own
//! download, and Flexdrum does not include them.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::import::{base_name, replace_folder, sha256_hex};
use crate::{Error, Result};

const FOLDER: &str = "profiles";
const MANIFEST: &str = "manifest.json";

/// Largest profile taken (Hasselblad's are at most 600 KB).
pub(super) const MAX_FILE: u64 = 4 << 20;
/// Profiles kept in one import.
const MAX_FILES: usize = 64;

/// The profiles of FlexColor 4.8, by the name that settings use and the SHA-256. The Mac and the
/// Windows installers have the same files under other names ("Flextight Input" and
/// "Flextight_Input.icc").
const KNOWN: [(&str, &str); 6] = [
    (
        "Flextight Input",
        "f436a3fcd80aada10709bb64f0f0895a265d0b87596c90f72f8517768470d79f",
    ),
    (
        "Flextight X1 848 & 646",
        "6f6d7cf9fe0d2208817b7a12ee35b91f9bcfe5b332de27f67b6221b0ad10968a",
    ),
    (
        "Flextight X5 & 949",
        "f6d1e40f3551843ecc141ac7b27b809b1d92fb2ba1d5bb02d25bf717a16831b7",
    ),
    (
        "Flextight 343 v2",
        "6c363304cfbff2f13e4efa06139cbdf7cc0f8354ce6276f9329d2e86bf8ba505",
    ),
    (
        "Flextight 2848 v2",
        "7ed36a53f1d33722a4afd5f678272943d033510a2012ec492bd66d6e63d6c0d1",
    ),
    (
        "Flextight 2848 ref",
        "8391ef88c780f3ae1f17d4d2a5cc432e5df2e94a5d365ac5fcaef8e52eeab006",
    ),
];

/// One stored profile, as recorded in the manifest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// The name that settings use, without an extension.
    pub name: String,
    /// The file or folder that the user imported from, and where the profile was in it.
    pub origin: String,
    pub sha256: String,
    /// The file is from a FlexColor release that Flexdrum knows.
    pub known: bool,
}

impl Profile {
    fn file_name(&self) -> String {
        format!("{}.icc", self.name)
    }
}

/// The scanner profiles that an import comes across, each name once.
#[derive(Default)]
pub(super) struct Seen(Vec<(Profile, Vec<u8>)>);

/// The name without its extension, if a file called `name` can be a scanner profile. Two Mac
/// profiles have no extension, and the Windows installer calls its second copies `.icc_1`.
fn stem(name: &str) -> Option<&str> {
    let name = base_name(name);
    let stem = match name.rsplit_once('.') {
        Some((stem, ext)) => {
            let ext = ext.to_ascii_lowercase();
            (ext.starts_with("icc") || ext.starts_with("icm")).then_some(stem)?
        }
        None => name,
    };
    // The name goes into a file path.
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ' | '&');
    let flextight = stem
        .get(..9)
        .is_some_and(|s| s.eq_ignore_ascii_case("flextight"));
    (flextight && stem.chars().all(plain)).then_some(stem)
}

pub(super) fn wanted(name: &str) -> bool {
    stem(name).is_some()
}

/// An ICC profile of a scanner that gives RGB, and complete.
fn is_scanner_profile(data: &[u8]) -> bool {
    data.len() >= 128
        && data[..4] == (data.len() as u32).to_be_bytes()
        && &data[12..20] == b"scnrRGB "
        && &data[36..40] == b"acsp"
}

impl Seen {
    pub(super) fn add(&mut self, name: &str, origin: String, data: Vec<u8>) {
        let Some(stem) = stem(name).filter(|_| is_scanner_profile(&data)) else {
            return;
        };
        let sha256 = sha256_hex(&data);
        let known = KNOWN.iter().find(|(_, sha)| *sha == sha256);
        let profile = Profile {
            name: known.map_or(stem, |(name, _)| name).into(),
            origin,
            sha256,
            known: known.is_some(),
        };
        self.put(profile, data);
    }

    /// Adds `profile`, or puts it in place of the one with its name. An unknown file does not
    /// replace a known one.
    fn put(&mut self, profile: Profile, data: Vec<u8>) {
        let full = self.0.len() >= MAX_FILES;
        let same = |(p, _): &&mut (Profile, _)| p.name.eq_ignore_ascii_case(&profile.name);
        match self.0.iter_mut().find(same) {
            Some((old, _)) if old.known && !profile.known => {}
            Some(old) => *old = (profile, data),
            None if full => {}
            None => self.0.push((profile, data)),
        }
    }
}

/// The folder for the profiles in `root`, the folder of the firmware sets.
pub fn folder(root: &Path) -> PathBuf {
    root.join(FOLDER)
}

/// Keeps the profiles in `root`, with the ones that an earlier import stored there.
pub(super) fn store(seen: Seen, root: &Path) -> Result<()> {
    if seen.0.is_empty() {
        return Ok(());
    }
    let mut all = Seen::default();
    for p in stored(root) {
        let data = std::fs::read(folder(root).join(p.file_name()))?;
        all.put(p, data);
    }
    for (p, data) in seen.0 {
        all.put(p, data);
    }
    all.0.sort_by(|(a, _), (b, _)| a.name.cmp(&b.name));
    let manifest: Vec<&Profile> = all.0.iter().map(|(p, _)| p).collect();
    let json = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| Error::Firmware(format!("profile manifest: {e}")))?;
    let names: Vec<String> = all.0.iter().map(|(p, _)| p.file_name()).collect();
    let mut files: Vec<(&str, &[u8])> = (names.iter().map(String::as_str))
        .zip(all.0.iter().map(|(_, data)| data.as_slice()))
        .collect();
    files.push((MANIFEST, &json));
    replace_folder(root, FOLDER, &files)
}

/// The profiles stored under `root`, by name. A file that is gone or not the imported one any
/// more is left out.
pub fn stored(root: &Path) -> Vec<Profile> {
    let dir = folder(root);
    let Ok(bytes) = std::fs::read(dir.join(MANIFEST)) else {
        return Vec::new();
    };
    let all: Vec<Profile> = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        log::warn!("{}: {e}", dir.join(MANIFEST).display());
        Vec::new()
    });
    all.into_iter()
        .filter(|p| {
            let file = p.file_name();
            let same = wanted(&file)
                && std::fs::read(dir.join(&file)).is_ok_and(|d| sha256_hex(&d) == p.sha256);
            if !same {
                log::warn!("the scanner profile {file} changed since it was imported");
            }
            same
        })
        .collect()
}

/// A made-up file that passes for a scanner profile here, but has no colors. For tests only.
#[doc(hidden)]
pub fn synthetic(seed: u8) -> Vec<u8> {
    let mut data = vec![seed; 200];
    data[..4].copy_from_slice(&200u32.to_be_bytes());
    data[12..20].copy_from_slice(b"scnrRGB ");
    data[36..40].copy_from_slice(b"acsp");
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firmware::import;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("flextight-icc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn names(root: &Path) -> Vec<String> {
        stored(root).into_iter().map(|p| p.name).collect()
    }

    #[test]
    fn only_scanner_profiles_are_wanted() {
        for n in [
            "Library/ColorSync/Profiles/Flextight Input",
            "Flextight X1 848 & 646.icc",
            "flextight_input.ICM",
            "Flextight_Input.icc_1",
        ] {
            assert!(wanted(n), "{n}");
        }
        for n in [
            "Hasselblad RGB.icc",
            "Flextight.xml",
            "Flextight: a.icc",
            "Flex.icc",
            "Flextight..icc",
        ] {
            assert!(!wanted(n), "{n}");
        }
        assert!(is_scanner_profile(&synthetic(1)));
        assert!(!is_scanner_profile(&synthetic(1)[..199]), "cut short");
        assert!(!is_scanner_profile(b"Flextight"));
    }

    #[test]
    fn an_import_keeps_the_profiles_beside_the_firmware() {
        let (src, root) = (tmp("src"), tmp("root"));
        let run = || import::import(&src, &root, &[], &mut |_: &str| {}).unwrap();
        import::write_synthetic_848(&src, 185).unwrap();
        // A download without profiles still imports its firmware.
        assert_eq!(run().len(), 1);
        assert_eq!(names(&root), [""; 0]);
        std::fs::write(src.join("Flextight Input"), synthetic(1)).unwrap();
        std::fs::write(src.join("Flextight Old.icc"), synthetic(2)).unwrap();
        std::fs::write(src.join("Flextight Bad.icc"), "not a profile").unwrap();
        run();
        assert_eq!(names(&root), ["Flextight Input", "Flextight Old"]);
        assert!(folder(&root).join("Flextight Input.icc").is_file());
        // The next download adds to them and replaces the ones it has.
        std::fs::remove_file(src.join("Flextight Old.icc")).unwrap();
        std::fs::write(src.join("Flextight Input"), synthetic(3)).unwrap();
        run();
        assert_eq!(names(&root), ["Flextight Input", "Flextight Old"]);
        let input = std::fs::read(folder(&root).join("Flextight Input.icc")).unwrap();
        assert_eq!(input, synthetic(3));
        // A changed file does not count, and the next import puts it right.
        std::fs::write(folder(&root).join("Flextight Input.icc"), "changed").unwrap();
        assert_eq!(names(&root), ["Flextight Old"]);
        run();
        assert_eq!(names(&root), ["Flextight Input", "Flextight Old"]);
        for d in [src, root] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn an_unknown_file_does_not_replace_a_known_one() {
        let profile = |known| Profile {
            name: "Flextight Input".into(),
            origin: String::new(),
            sha256: String::new(),
            known,
        };
        let mut seen = Seen::default();
        for (known, data) in [(false, 1), (true, 2), (false, 3)] {
            seen.put(profile(known), vec![data]);
        }
        assert_eq!(seen.0, [(profile(true), vec![2])]);
    }

    /// Reads the real installer when it has been extracted locally (tools/re/extract.sh).
    #[test]
    fn the_real_installer_has_every_known_profile() {
        let vendor = std::env::var_os("FLEXDRUM_VENDOR_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor"));
        for source in ["win/files", "win/setup/fc/FlexColor_v4891_Installer.exe"] {
            let source = vendor.join(source);
            if !source.exists() {
                continue;
            }
            let root = tmp("real");
            import::import(&source, &root, &[], &mut |_: &str| {}).unwrap();
            let mut all = KNOWN.map(|(name, _)| name);
            all.sort_unstable();
            assert_eq!(names(&root), all);
            assert!(stored(&root).iter().all(|p| p.known));
            let _ = std::fs::remove_dir_all(root);
        }
    }
}
