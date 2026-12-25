//! The folder of scanner profiles made from targets: one ICC file each, so a person can keep one
//! for each film.

use std::path::{Path, PathBuf};

use flexdrum_imaging::Result;
use flexdrum_imaging::icc::InputProfile;
use flexdrum_imaging::naming::safe_component;

/// The longest name, in bytes: a file name has room for it and a number.
const MAX_NAME: usize = 120;

/// Writes a new profile to `dir`. A name that is taken gets a number, so no profile is lost.
/// `icc` makes the bytes for the name it ends up with.
pub(super) fn save(
    dir: &Path,
    name: &str,
    icc: impl Fn(&str) -> Result<Vec<u8>>,
) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = name[..name.floor_char_boundary(MAX_NAME)].trim_end();
    let path = |name: &str| {
        let stem = match safe_component(name) {
            s if s.is_empty() => "Scanner profile".to_string(),
            s => s,
        };
        dir.join(format!("{stem}.icc"))
    };
    let mut free = name.to_string();
    let mut n = 1;
    while path(&free).exists() {
        n += 1;
        free = format!("{name} {n}");
    }
    let to = path(&free);
    // Whole or not at all: the menu must not offer a file cut short.
    let part = to.with_extension("part");
    std::fs::write(&part, icc(&free)?)?;
    std::fs::rename(&part, &to)?;
    Ok(to)
}

/// The profiles in `dir`, by name. Files that are not usable profiles are left out.
pub(in crate::workspace) fn available(dir: &Path) -> Vec<(PathBuf, InputProfile)> {
    let mut all: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("icc") || e.eq_ignore_ascii_case("icm"))
        })
        .filter_map(|p| {
            let profile = InputProfile::from_file(&p)
                .map_err(|e| log::warn!("{}: {e}", p.display()))
                .ok()?;
            Some((p, profile))
        })
        .collect();
    all.sort_by_cached_key(|(p, i)| (i.name().to_lowercase(), p.clone()));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::it8::SYNTHETIC_SCANNER;

    #[test]
    fn a_taken_name_gets_a_number_in_the_file_and_in_the_profile() {
        let dir = std::env::temp_dir().join(format!("flexdrum-profiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(available(&dir).is_empty());
        let icc = |name: &str| SYNTHETIC_SCANNER.icc(name);
        let a = save(&dir, "Ektachrome: E100", icc).unwrap();
        let b = save(&dir, "Ektachrome: E100", icc).unwrap();
        assert_eq!(a.file_name().unwrap(), "Ektachrome_ E100.icc");
        assert_eq!(b.file_name().unwrap(), "Ektachrome_ E100 2.icc");
        std::fs::write(dir.join("notes.icc"), "not a profile").unwrap();
        let all = available(&dir);
        let names: Vec<&str> = all.iter().map(|(_, p)| p.name()).collect();
        assert_eq!(names, ["Ektachrome: E100", "Ektachrome: E100 2"]);
        // A name too long for a file name still gets its number.
        let long = "\u{30d5}".repeat(100);
        let a = save(&dir, &long, icc).unwrap();
        let b = save(&dir, &long, icc).unwrap();
        assert!(a != b && b.to_string_lossy().ends_with(" 2.icc"), "{b:?}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
