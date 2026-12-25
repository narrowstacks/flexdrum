//! The cache folder (docs/roadmap/preview-cache.md, library-management.md): data that can be
//! made again from the scan files but is slow to make, kept between runs.
//!
//! One folder, one size cap, one least-recently-used eviction for every kind of entry. An entry
//! is a file named `<kind>-<key>`; its modification time is its last use (a hit touches it).
//! Writing goes through a temporary file and a rename, so a reader never sees half an entry,
//! and evicts the least recently used entries until the folder is under its cap. Nothing here
//! knows what an entry holds: callers key it by what it was made from and check what they read.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

/// Size cap when the user has not set one.
pub const DEFAULT_CAP_BYTES: u64 = 2 << 30;

/// Suffix of an entry being written.
const PARTIAL: &str = ".partial";

#[derive(Debug)]
pub struct Cache {
    dir: PathBuf,
    cap: AtomicU64,
}

impl Cache {
    /// The cache in `dir` (made on the first write), kept under `cap` bytes.
    pub fn new(dir: impl Into<PathBuf>, cap: u64) -> Cache {
        Cache {
            dir: dir.into(),
            cap: AtomicU64::new(cap),
        }
    }

    /// Changes the size cap; the folder is trimmed to it now.
    pub fn set_cap(&self, cap: u64) {
        self.cap.store(cap, Ordering::Relaxed);
        self.evict();
    }

    /// The entry `kind`/`key`, marked as just used; None when there is none.
    pub fn get(&self, kind: &str, key: &str) -> Option<Vec<u8>> {
        let path = self.path(kind, key);
        let bytes = std::fs::read(&path).ok()?;
        if let Ok(f) = std::fs::File::options().write(true).open(&path) {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(bytes)
    }

    /// Stores `bytes` as the entry `kind`/`key`, then evicts the least recently used entries
    /// until the folder is under its cap (this one last).
    pub fn put(&self, kind: &str, key: &str, bytes: &[u8]) -> std::io::Result<()> {
        static N: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(&self.dir)?;
        let path = self.path(kind, key);
        let tmp = path.with_file_name(format!(
            "{kind}-{key}.{}-{}{PARTIAL}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let written = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written?;
        self.evict();
        Ok(())
    }

    /// There is an entry `kind`/`key` (not marked as used).
    pub fn contains(&self, kind: &str, key: &str) -> bool {
        self.path(kind, key).is_file()
    }

    /// Removes the entry `kind`/`key` (one that did not read back, say).
    pub fn remove(&self, kind: &str, key: &str) {
        let _ = std::fs::remove_file(self.path(kind, key));
    }

    /// Removes the entries of every kind made from the scan data with the hash `scan_data`
    /// (their keys start with it).
    pub fn remove_scan(&self, scan_data: &str) {
        for (path, ..) in self.entries() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if (name.split_once('-')).is_some_and(|(_, key)| key.starts_with(scan_data)) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    /// Bytes in the folder now.
    #[cfg(test)]
    fn size(&self) -> u64 {
        self.entries().iter().map(|e| e.1).sum()
    }

    fn path(&self, kind: &str, key: &str) -> PathBuf {
        debug_assert!(!kind.contains(['-', '/', '\\']) && !key.contains(['/', '\\']));
        self.dir.join(format!("{kind}-{key}"))
    }

    /// (path, bytes, last use) of each entry, written or partial.
    fn entries(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        rd.flatten()
            .filter_map(|e| {
                let m = e.metadata().ok().filter(|m| m.is_file())?;
                Some((
                    e.path(),
                    m.len(),
                    m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                ))
            })
            .collect()
    }

    /// Deletes the least recently used entries until the folder is under its cap. Partial
    /// files count; another writer's are left until they are an hour old.
    fn evict(&self) {
        let cap = self.cap.load(Ordering::Relaxed);
        let mut all = self.entries();
        let mut total: u64 = all.iter().map(|e| e.1).sum();
        if total <= cap {
            return;
        }
        all.sort_by_key(|e| e.2);
        let stale = SystemTime::now() - std::time::Duration::from_secs(3600);
        for (path, len, used) in all {
            if total <= cap {
                break;
            }
            let partial = path.to_string_lossy().ends_with(PARTIAL);
            if partial && used > stale {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn age(c: &Cache, kind: &str, key: &str, secs: u64) {
        let f = std::fs::File::options()
            .write(true)
            .open(c.path(kind, key))
            .unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(secs))
            .unwrap();
    }

    #[test]
    fn entries_read_back_and_misses_are_none() {
        let c = Cache::new(crate::test_util::temp_dir("cache-rw"), 1 << 20);
        assert_eq!(c.get("scan", "abc"), None);
        c.put("scan", "abc", b"hello").unwrap();
        c.put("live", "abc", b"other kind").unwrap();
        assert_eq!(c.get("scan", "abc").as_deref(), Some(&b"hello"[..]));
        assert_eq!(c.get("live", "abc").as_deref(), Some(&b"other kind"[..]));
        c.put("scan", "abc", b"again").unwrap();
        assert_eq!(c.get("scan", "abc").as_deref(), Some(&b"again"[..]));
        c.remove("scan", "abc");
        assert_eq!(c.get("scan", "abc"), None);
        // No partial files are left behind.
        assert_eq!(std::fs::read_dir(&c.dir).unwrap().count(), 1);
    }

    #[test]
    fn eviction_keeps_the_folder_under_its_cap_dropping_the_least_recently_used() {
        let c = Cache::new(crate::test_util::temp_dir("cache-lru"), 300);
        for (k, secs) in [("a", 400), ("b", 300), ("c", 200)] {
            c.put("scan", k, &[0; 100]).unwrap();
            age(&c, "scan", k, secs);
        }
        // Reading "a" makes it the most recently used.
        assert!(c.get("scan", "a").is_some());
        c.put("scan", "d", &[0; 100]).unwrap();
        assert!(c.size() <= 300, "{}", c.size());
        assert_eq!(c.get("scan", "b"), None, "the least recently used went");
        for k in ["a", "c", "d"] {
            assert!(c.get("scan", k).is_some(), "{k} kept");
        }
        // A lower cap trims at once.
        c.set_cap(150);
        assert!(c.size() <= 150);
        assert!(c.get("scan", "d").is_some(), "the last used stays");
    }
}
