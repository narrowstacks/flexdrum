//! Restores a damaged library file from a verified copy in a backup folder (issue 593).
//!
//! The one part of the archive checks that writes scan files, so it goes in steps that can each
//! fail and leave the scan's file as it was:
//!
//! 1. the backup copy is written to a temporary file beside the scan's file, hashed as it is
//!    read, and must match the content that the library recorded;
//! 2. the temporary file is read back and must match as well;
//! 3. the scan's file is kept under a new name (see [`KEPT_SUFFIX`]), and the temporary file
//!    takes its place.
//!
//! The old file is never deleted, also after a restore that worked: the user looks at the result
//! first. Backup copies are only read.

use std::fs::{File, Metadata};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use flexdrum_imaging::hash::{FileHasher, FileHashes};
use rusqlite::{OptionalExtension, params};

use crate::fixity::hash_file;
use crate::import::mtime_secs;
use crate::{Cache, Error, FixityStatus, Library, Result, now};

/// What the name of a file that a restore replaced ends in: `scan.fff.before-restore`. Not a
/// scan's extension, so an import of the folder leaves it out.
const KEPT_SUFFIX: &str = ".before-restore";

/// What [`Library::restore_from_backup`] did.
#[derive(Clone, Debug, PartialEq)]
pub enum Restored {
    /// The file is the recorded one again.
    Replaced {
        /// The backup copy it came from.
        from: PathBuf,
        /// Where the file that it replaced is now.
        kept: PathBuf,
    },
    /// The file already had the recorded content: nothing was written, and the problem is gone.
    AlreadyGood,
    Cancelled,
}

/// The library's record of the file to restore.
struct Record {
    path: PathBuf,
    mtime: i64,
    hash: String,
}

/// A file that is deleted when this goes out of scope, unless it was moved away.
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl FixityStatus {
    /// A file in this state can be replaced by its backup copy. Not a missing one: it was
    /// possibly moved, and the library finds it again by content.
    pub fn can_restore(self) -> bool {
        matches!(
            self,
            FixityStatus::Damaged | FixityStatus::MetadataChanged | FixityStatus::ChangedOutside
        )
    }
}

impl Library {
    /// The copies of `file` in the backup folders that matched its recorded content when they
    /// were last read, those that can be reached now first.
    pub fn backup_copies(&self, file: i64) -> Result<Vec<PathBuf>> {
        let mut all: Vec<PathBuf> = {
            let db = self.db();
            let mut st = db.prepare(
                "SELECT b.path FROM backup_files b JOIN files f ON b.hash = f.content_hash
                 WHERE f.id = ?1 AND b.path <> f.path ORDER BY b.path",
            )?;
            st.query_map([file], |r| r.get::<_, String>(0).map(PathBuf::from))?
                .collect::<rusqlite::Result<_>>()?
        };
        all.sort_by_key(|p| !p.is_file());
        Ok(all)
    }

    /// Replaces a file that a check reported as damaged or changed with a backup copy that has
    /// the recorded content, and keeps the replaced file beside it. On an error the file is as
    /// it was. What `cache` holds of the scan goes: it was possibly made from the damaged file.
    pub fn restore_from_backup(
        &self,
        file: i64,
        cache: &Cache,
        cancel: &AtomicBool,
    ) -> Result<Restored> {
        self.restore_with(file, cache, cancel, &mut || {})
    }

    /// `before_swap` runs when the copy is ready, before the file is looked at a last time.
    fn restore_with(
        &self,
        file: i64,
        cache: &Cache,
        cancel: &AtomicBool,
        before_swap: &mut dyn FnMut(),
    ) -> Result<Restored> {
        let rec = self.record_to_restore(file)?;
        let target = rec.path.as_path();
        let before = std::fs::symlink_metadata(target)?;
        if !before.is_file() {
            return Err(Error::Other(format!("{} is not a file", target.display())));
        }
        let cancelled = || cancel.load(Ordering::Relaxed);
        // A file that cannot be read is damaged too, so an error here is no reason to stop.
        match hash_file(target, true, &cancelled) {
            Ok(None) => return Ok(Restored::Cancelled),
            Ok(Some(h)) if h.content == rec.hash => {
                self.record_restored(file, &rec.hash, &before, &h)?;
                forget_cached(cache, &h);
                return Ok(Restored::AlreadyGood);
            }
            _ => {}
        }

        let mut tried = Vec::new();
        for copy in self.backup_copies(file)? {
            let (tmp, hashes) = match copy_verified(&copy, target, &rec, &cancelled) {
                Ok(Copied::Good(tmp, hashes)) => (tmp, hashes),
                Ok(Copied::Cancelled) => return Ok(Restored::Cancelled),
                Ok(Copied::Differs) => {
                    // Not a verified copy any more. The next look at the backups reads it again.
                    self.db().execute(
                        "DELETE FROM backup_files WHERE path = ?1",
                        [copy.to_string_lossy()],
                    )?;
                    tried.push(format!("{}: damaged", copy.display()));
                    continue;
                }
                Ok(Copied::Unreadable(e)) => {
                    tried.push(format!("{}: {e}", copy.display()));
                    continue;
                }
                // The scan's own disk: another copy does not help.
                Err(e) => return Err(e),
            };
            let _ = std::fs::set_permissions(&tmp.0, before.permissions());
            before_swap();
            // The swap can take the file away for a moment: the folder watcher waits, so it does
            // not list the scan as missing.
            let _reading = self.reading_first();
            // The copy took a while: a save, or another program, possibly wrote the file.
            let same = std::fs::symlink_metadata(target).is_ok_and(|m| {
                m.len() == before.len() && m.modified().ok() == before.modified().ok()
            });
            if !same || self.record_to_restore(file)?.hash != rec.hash {
                return Err(Error::Other(format!(
                    "{} changed during the restore",
                    target.display()
                )));
            }
            let kept = swap(&tmp.0, target)?;
            let after = std::fs::metadata(target)?;
            // The file is good now, whatever the database says: a failure only leaves the
            // problem listed until the next check.
            if let Err(e) = self.record_restored(file, &rec.hash, &after, &hashes) {
                log::warn!("restored {}, not recorded: {e}", target.display());
            }
            forget_cached(cache, &hashes);
            return Ok(Restored::Replaced { from: copy, kept });
        }
        Err(Error::NoGoodCopy(tried))
    }

    fn record_to_restore(&self, file: i64) -> Result<Record> {
        let row = self
            .db()
            .query_row(
                "SELECT path, mtime, content_hash, fixity, missing FROM files WHERE id = ?1",
                [file],
                |r| {
                    let rec = Record {
                        path: PathBuf::from(r.get::<_, String>(0)?),
                        mtime: r.get(1)?,
                        hash: r.get(2)?,
                    };
                    Ok((rec, r.get::<_, Option<String>>(3)?, r.get::<_, bool>(4)?))
                },
            )
            .optional()?;
        let Some((rec, fixity, missing)) = row else {
            return Err(Error::Other(format!("no file {file} in the library")));
        };
        let status = fixity.as_deref().and_then(FixityStatus::parse);
        if missing || !status.is_some_and(FixityStatus::can_restore) {
            return Err(Error::Other(format!(
                "{} is not reported as damaged or changed",
                rec.path.display()
            )));
        }
        Ok(rec)
    }

    /// Records that the file has its recorded content (`hash`) again.
    fn record_restored(
        &self,
        file: i64,
        hash: &str,
        meta: &Metadata,
        hashes: &FileHashes,
    ) -> Result<()> {
        self.db().execute(
            "UPDATE files SET size = ?3, mtime = ?4, missing = 0, verified_at = ?5, fixity = 'ok',
                scan_data_hash = COALESCE(?6, scan_data_hash)
             WHERE id = ?1 AND content_hash = ?2",
            params![
                file,
                hash,
                meta.len() as i64,
                mtime_secs(meta),
                now(),
                hashes.scan_data
            ],
        )?;
        Ok(())
    }
}

/// Removes what the cache made from the scan. A damaged file with its old size and time still
/// had the good file's key, so its entries possibly show the damage.
fn forget_cached(cache: &Cache, hashes: &FileHashes) {
    if let Some(h) = &hashes.scan_data {
        cache.remove_scan(h);
    }
}

enum Copied {
    /// The temporary file has the recorded content.
    Good(Temp, FileHashes),
    /// The copy does not have the recorded content.
    Differs,
    Unreadable(std::io::Error),
    Cancelled,
}

/// Copies `copy` to a temporary file beside `target`, on disk and read back, with the
/// modification time that the library recorded. An error is one of the temporary file, never of
/// the copy.
fn copy_verified(
    copy: &Path,
    target: &Path,
    rec: &Record,
    cancelled: &dyn Fn() -> bool,
) -> Result<Copied> {
    static N: AtomicU64 = AtomicU64::new(0);
    let mut from = match File::open(copy) {
        Ok(f) => f,
        Err(e) => return Ok(Copied::Unreadable(e)),
    };
    let path = beside(
        target,
        &format!(
            ".{}-{}.restore-tmp",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ),
    );
    let mut to = File::create_new(&path)?;
    let tmp = Temp(path);
    let mut hasher = FileHasher::new(None);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancelled() {
            return Ok(Copied::Cancelled);
        }
        let n = match from.read(&mut buf) {
            Ok(n) => n,
            Err(e) => return Ok(Copied::Unreadable(e)),
        };
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        to.write_all(&buf[..n])?;
    }
    if hasher.finish().content != rec.hash {
        return Ok(Copied::Differs);
    }
    if let Ok(secs) = u64::try_from(rec.mtime) {
        let _ = to.set_modified(UNIX_EPOCH + Duration::from_secs(secs));
    }
    to.sync_all()?;
    drop(to);
    match hash_file(&tmp.0, true, cancelled)? {
        None => Ok(Copied::Cancelled),
        Some(h) if h.content == rec.hash => Ok(Copied::Good(tmp, h)),
        Some(_) => Err(Error::Other(
            "the new file does not read back as it was written".into(),
        )),
    }
}

/// `path` with `suffix` after its whole name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Puts `new` in the place of `target` and keeps the old file under a free name, which it
/// returns. On an error `target` is the old file.
fn swap(new: &Path, target: &Path) -> Result<PathBuf> {
    let kept = (1..)
        .map(|n| match n {
            1 => beside(target, KEPT_SUFFIX),
            n => beside(target, &format!("{KEPT_SUFFIX}-{n}")),
        })
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .expect("an unused number");
    // With a second name for the old file, the new one replaces it in one step, and there is a
    // file at `target` at all times. Some disks (exFAT) have no second names: move it away.
    let linked = std::fs::hard_link(target, &kept).is_ok();
    if !linked {
        std::fs::rename(target, &kept)?;
    }
    if let Err(e) = std::fs::rename(new, target) {
        let back = if linked {
            std::fs::remove_file(&kept)
        } else {
            std::fs::rename(&kept, target)
        };
        return Err(match back {
            Err(_) if !linked => Error::Other(format!("{e}. The file is now {}", kept.display())),
            _ => e.into(),
        });
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;
    use crate::{Filter, FixityOptions, ScanRow, fixtures, test_util::temp_dir};

    /// Six scans in a library, a backup folder with a copy of each, and the first scan damaged
    /// by one bit, as a check reports it.
    struct Setup {
        dir: PathBuf,
        lib: Library,
        cache: Cache,
        file: i64,
        path: PathBuf,
        copy: PathBuf,
        good: Vec<u8>,
        bad: Vec<u8>,
        mtime: SystemTime,
    }

    fn flip(path: &Path) -> Vec<u8> {
        let t = std::fs::metadata(path).unwrap().modified().unwrap();
        let mut bytes = std::fs::read(path).unwrap();
        bytes[1000] ^= 1;
        std::fs::write(path, &bytes).unwrap();
        let f = File::options().write(true).open(path).unwrap();
        f.set_modified(t).unwrap();
        bytes
    }

    fn check(lib: &Library) -> usize {
        let opts = FixityOptions {
            due_days: None,
            max_bytes: None,
        };
        let never = AtomicBool::new(false);
        let rep = lib.verify_fixity(&opts, &never, &mut |_, _, _| {}).unwrap();
        assert_eq!(rep.skipped_busy, 0, "{rep:?}");
        rep.problems.len()
    }

    fn setup(tag: &str) -> Setup {
        let dir = crate::paths::canonical(&temp_dir(tag));
        let scans = dir.join("scans");
        let backup = dir.join("backup");
        std::fs::create_dir_all(&backup).unwrap();
        let files = fixtures::write_folder(&scans).unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        for (k, f) in files.iter().enumerate() {
            File::options()
                .write(true)
                .open(f)
                .unwrap()
                .set_modified(old)
                .unwrap();
            std::fs::copy(f, backup.join(format!("{k}.fff"))).unwrap();
        }
        let lib = Library::open(&dir.join("library.sqlite")).unwrap();
        lib.import_paths(&[scans], now(), &mut |_, _, _| {})
            .unwrap();
        lib.add_backup_folder(&backup).unwrap();
        look_at_backups(&lib);
        let path = crate::paths::canonical(&files[0]);
        let good = std::fs::read(&path).unwrap();
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
        let bad = flip(&path);
        assert_eq!(check(&lib), 1);
        let file = lib.fixity_problems().unwrap()[0].file_id;
        Setup {
            cache: Cache::new(dir.join("cache"), 1 << 20),
            copy: backup.join("0.fff"),
            dir,
            lib,
            file,
            path,
            good,
            bad,
            mtime,
        }
    }

    fn look_at_backups(lib: &Library) {
        lib.scan_backups(&AtomicBool::new(false), &mut |_, _, _| {})
            .unwrap();
    }

    impl Setup {
        fn restore(&self) -> Result<Restored> {
            let never = AtomicBool::new(false);
            self.lib.restore_from_backup(self.file, &self.cache, &never)
        }

        fn problems(&self) -> Vec<ScanRow> {
            let f = Filter {
                problems_only: true,
                ..Default::default()
            };
            self.lib.scans(&f).unwrap()
        }

        /// The scan's folder has its file with `bytes` and no file that a restore made.
        fn untouched(&self, bytes: &[u8]) {
            assert!(std::fs::read(&self.path).unwrap() == bytes, "file changed");
            assert_eq!(self.extra(), Vec::<String>::new());
        }

        fn extra(&self) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(self.path.parent().unwrap())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n.contains("restore"))
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_damaged_file_gets_its_good_copy_and_is_kept() {
        let s = setup("restore");
        assert_eq!(s.problems().len(), 1);
        assert_eq!(s.problems()[0].path, s.path);
        // A cached view made from the damaged file has the good file's key.
        let hash = s.lib.scan_data_hash(&s.path).unwrap();
        s.cache
            .put("view", &format!("{hash}-96-v1"), b"bad")
            .unwrap();
        s.cache.put("view", "other-96-v1", b"good").unwrap();

        let Restored::Replaced { from, kept } = s.restore().unwrap() else {
            panic!("not replaced");
        };
        assert_eq!(from, s.copy);
        assert!(std::fs::read(&s.path).unwrap() == s.good);
        assert!(
            std::fs::read(&kept).unwrap() == s.bad,
            "the old file is kept"
        );
        assert!(std::fs::read(&s.copy).unwrap() == s.good);
        assert_eq!(s.extra().len(), 1, "no temporary file: {:?}", s.extra());
        assert!(!crate::is_scan_file(&kept), "an import leaves it out");
        let t = std::fs::metadata(&s.path).unwrap().modified().unwrap();
        let secs = |t: SystemTime| t.duration_since(UNIX_EPOCH).unwrap().as_secs();
        assert_eq!(secs(t), secs(s.mtime), "it has its recorded time");
        assert!(!s.cache.contains("view", &format!("{hash}-96-v1")));
        assert!(s.cache.contains("view", "other-96-v1"));
        assert_eq!(s.lib.scan_data_hash(&s.path), Some(hash));

        assert!(s.problems().is_empty());
        assert_eq!(check(&s.lib), 0);
        assert!(s.restore().is_err(), "nothing to restore any more");
        // Damaged again: the first kept file stays.
        flip(&s.path);
        assert_eq!(check(&s.lib), 1);
        let Restored::Replaced { kept: second, .. } = s.restore().unwrap() else {
            panic!("not replaced");
        };
        assert_ne!(second, kept);
        assert!(kept.is_file() && second.is_file());
    }

    #[test]
    fn a_copy_that_went_bad_is_passed_over() {
        let s = setup("restore-bad-copy");
        // The copy rots after it was verified, with the same size and time.
        flip(&s.copy);
        match s.restore() {
            Err(Error::NoGoodCopy(tried)) => assert_eq!(tried.len(), 1),
            r => panic!("{r:?}"),
        }
        s.untouched(&s.bad);
        assert!(s.lib.backup_copies(s.file).unwrap().is_empty());
        assert_eq!(s.problems().len(), 1, "still reported");

        // With one bad and one good copy, the good one is used.
        std::fs::write(s.copy.with_file_name("9.fff"), &s.good).unwrap();
        look_at_backups(&s.lib);
        assert!(matches!(
            s.restore().unwrap(),
            Restored::Replaced { from, .. } if from.ends_with("9.fff")
        ));
        assert!(std::fs::read(&s.path).unwrap() == s.good);
    }

    #[test]
    fn without_a_copy_or_when_cancelled_the_file_stays() {
        let s = setup("restore-none");
        let stop = AtomicBool::new(true);
        assert_eq!(
            s.lib.restore_from_backup(s.file, &s.cache, &stop).unwrap(),
            Restored::Cancelled
        );
        s.untouched(&s.bad);
        // The backup disk is not connected.
        std::fs::rename(s.dir.join("backup"), s.dir.join("away")).unwrap();
        assert!(matches!(s.restore(), Err(Error::NoGoodCopy(t)) if t.len() == 1));
        s.untouched(&s.bad);
        assert_eq!(s.lib.backup_copies(s.file).unwrap().len(), 1, "still known");
    }

    #[test]
    fn a_file_written_during_the_restore_is_left_alone() {
        let s = setup("restore-race");
        let never = AtomicBool::new(false);
        let r = s.lib.restore_with(s.file, &s.cache, &never, &mut || {
            std::fs::write(&s.path, b"a new save").unwrap();
        });
        assert!(r.is_err(), "{r:?}");
        s.untouched(b"a new save");
        // The same when Flexdrum saved it and the library knows.
        std::fs::write(&s.path, &s.bad).unwrap();
        let r = s.lib.restore_with(s.file, &s.cache, &never, &mut || {
            s.lib.refresh_file(&s.path, now(), None).unwrap();
        });
        assert!(r.is_err(), "{r:?}");
        s.untouched(&s.bad);
    }

    #[test]
    fn a_fault_of_the_scans_disk_is_not_blamed_on_the_copy() {
        let s = setup("restore-disk");
        let rec = s.lib.record_to_restore(s.file).unwrap();
        let nowhere = s.dir.join("no folder").join("a.fff");
        assert!(matches!(
            copy_verified(&s.copy, &nowhere, &rec, &|| false),
            Err(Error::Io(_))
        ));
        assert!(matches!(
            copy_verified(&nowhere, &s.path, &rec, &|| false),
            Ok(Copied::Unreadable(_))
        ));
        s.untouched(&s.bad);
    }

    #[test]
    fn a_failed_swap_puts_the_old_file_back() {
        let s = setup("restore-swap");
        assert!(swap(&s.dir.join("not there"), &s.path).is_err());
        s.untouched(&s.bad);
    }

    #[test]
    fn a_file_that_is_good_again_is_not_written() {
        let s = setup("restore-good");
        std::fs::write(&s.path, &s.good).unwrap();
        assert_eq!(s.restore().unwrap(), Restored::AlreadyGood);
        s.untouched(&s.good);
        assert!(s.problems().is_empty());
        assert_eq!(check(&s.lib), 0);
    }

    #[test]
    fn missing_and_healthy_files_are_refused() {
        let s = setup("restore-refuse");
        std::fs::remove_file(&s.path).unwrap();
        assert_eq!(check(&s.lib), 1);
        assert_eq!(s.problems().len(), 1, "a missing file is a problem");
        assert!(s.restore().is_err());
        assert!(!s.path.exists());
        let f = Filter::default();
        let healthy = s.lib.scans(&f).unwrap();
        let healthy = healthy.iter().find(|r| r.path != s.path).unwrap();
        let never = AtomicBool::new(false);
        let r = s.lib.restore_from_backup(healthy.file_id, &s.cache, &never);
        assert!(r.is_err());
    }
}
