//! Paths as the library stores and shows them: canonical, and plain where the OS allows it.
//! On Windows `std::fs::canonicalize` returns verbatim paths (`\\?\C:\...`), which other
//! programs, and Flexdrum on another OS, may not read (#448); `dunce` gives `C:\...` instead
//! whenever that names the same file, and is `std::fs::canonicalize` elsewhere.

use std::io;
use std::path::{Path, PathBuf};

/// `path` resolved to its canonical, plain form.
pub fn try_canonical(path: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(path)
}

/// [`try_canonical`], or `path` as given when it cannot be resolved (it does not exist).
pub fn canonical(path: &Path) -> PathBuf {
    try_canonical(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_existing_file_resolves_to_a_plain_absolute_path() {
        let dir = crate::test_util::temp_dir("paths");
        let f = dir.join("a.fff");
        std::fs::write(&f, b"x").unwrap();
        let p = canonical(&dir.join(".").join("a.fff"));
        assert!(p.is_absolute());
        assert!(!p.to_string_lossy().starts_with(r"\\?\"), "{}", p.display());
        assert_eq!(p.file_name(), f.file_name());
    }

    #[test]
    fn a_missing_file_is_kept_as_given() {
        let p = Path::new("no/such/file.fff");
        assert_eq!(canonical(p), p);
    }
}
