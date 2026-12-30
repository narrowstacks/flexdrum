//! Archive fixity (docs/roadmap/archive-fixity.md): re-hash library files and report the ones
//! whose bytes changed without Flexdrum writing them, and count the verified copies of each file
//! found in backup folders.
//!
//! Checks only read. Nothing here writes to a scan file or a backup file; the results go into
//! the library database (`restore.rs` puts a backup copy in place of a damaged file). Flexdrum's
//! own writes go through [`Library::refresh_file`], which records the new hash as verified, so a
//! save never looks like damage.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use flexdrum_imaging::hash::{FileHasher, FileHashes};
use flexdrum_imaging::tiff::{TiffFile, tag};
use rusqlite::params;

use crate::import::{mtime_secs, walk};
use crate::{Error, Library, Result, now};

/// Days after which a file is due for another check, unless set otherwise.
pub const DEFAULT_INTERVAL_DAYS: u32 = 90;
/// A file written less than this many seconds ago may still be being saved: left for later.
const SETTLE_SECS: i64 = 30;

/// The condition on a row `f` of `files` that has something wrong.
pub(crate) const HAS_PROBLEM: &str =
    "(f.missing = 1 OR f.fixity IN ('damaged', 'metadata', 'changed'))";

const DAYS_KEY: &str = "fixity_days";
const BACKUPS_KEY: &str = "backup_folders";
const LAST_RUN_KEY: &str = "fixity_last_run";

/// What a check found out about one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixityStatus {
    Ok,
    /// Different bytes with the same size and modification time: nothing wrote them.
    Damaged,
    /// A different file whose image data is unchanged: another program edited the metadata.
    MetadataChanged,
    /// A different file (new modification time) with different image data.
    ChangedOutside,
    Missing,
}

impl FixityStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            FixityStatus::Ok => "ok",
            FixityStatus::Damaged => "damaged",
            FixityStatus::MetadataChanged => "metadata",
            FixityStatus::ChangedOutside => "changed",
            FixityStatus::Missing => "missing",
        }
    }

    pub fn parse(s: &str) -> Option<FixityStatus> {
        Some(match s {
            "ok" => FixityStatus::Ok,
            "damaged" => FixityStatus::Damaged,
            "metadata" => FixityStatus::MetadataChanged,
            "changed" => FixityStatus::ChangedOutside,
            "missing" => FixityStatus::Missing,
            _ => return None,
        })
    }

    /// Words for lists and messages.
    pub fn label(self) -> &'static str {
        match self {
            FixityStatus::Ok => "Verified",
            FixityStatus::Damaged => "Possibly damaged",
            FixityStatus::MetadataChanged => "Metadata changed outside Flexdrum",
            FixityStatus::ChangedOutside => "Changed outside Flexdrum",
            FixityStatus::Missing => "Missing",
        }
    }
}

/// How much to check in one run.
#[derive(Clone, Debug)]
pub struct FixityOptions {
    /// Check files not verified for this many days (and never checked ones); `None` checks
    /// every file.
    pub due_days: Option<u32>,
    /// Stop after hashing about this many bytes, so a large archive is spread over several
    /// runs (the least recently verified files go first).
    pub max_bytes: Option<u64>,
}

impl Default for FixityOptions {
    fn default() -> Self {
        FixityOptions {
            due_days: Some(DEFAULT_INTERVAL_DAYS),
            max_bytes: None,
        }
    }
}

/// A file with something to look at.
#[derive(Clone, Debug, PartialEq)]
pub struct FixityProblem {
    pub file_id: i64,
    /// The file's own (non-copy) scan, when it has one.
    pub scan_id: Option<i64>,
    pub path: PathBuf,
    pub status: FixityStatus,
    pub verified_at: Option<i64>,
    pub backup_copies: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FixityReport {
    /// Files read and compared.
    pub checked: usize,
    pub ok: usize,
    /// What was found wrong in this run.
    pub problems: Vec<FixityProblem>,
    /// Online-only cloud placeholders, left unread (reading would download them).
    pub skipped_cloud: Vec<PathBuf>,
    /// Files on a volume that is not mounted.
    pub skipped_offline: usize,
    /// Files being written or unreadable right now, left for the next run.
    pub skipped_busy: usize,
    /// Files still due after the byte budget ran out or the run was cancelled.
    pub remaining: usize,
    pub bytes: u64,
    pub cancelled: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FixitySummary {
    pub files: i64,
    pub never_checked: i64,
    /// Files due for a check now (never checked, or older than the interval).
    pub due: i64,
    pub ok: i64,
    pub damaged: i64,
    pub metadata_changed: i64,
    pub changed_outside: i64,
    pub missing: i64,
    /// Files with no, one, and more than one verified backup copy.
    pub no_backup: i64,
    pub one_backup: i64,
    pub many_backups: i64,
    /// When the oldest still-trusted check happened, and when a run last finished.
    pub oldest_verified: Option<i64>,
    pub last_run: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BackupReport {
    /// Backup folders that could not be read (not mounted), or went away during the search.
    pub unavailable: Vec<PathBuf>,
    /// Files hashed in this run, and known ones kept from earlier runs.
    pub hashed: usize,
    pub cached: usize,
    pub cancelled: bool,
}

/// Byte ranges of the strips of the main image (IFD0, the scan data). The corrected preview
/// and thumbnail are derived from the settings, so they count as metadata.
fn strip_ranges(path: &Path) -> Option<Vec<(u64, u64)>> {
    let t = TiffFile::open(path).ok()?;
    let ifd = t.ifds.first()?;
    let offs = ifd.u64s(t.order, tag::STRIP_OFFSETS)?;
    let lens = ifd.u64s(t.order, tag::STRIP_BYTE_COUNTS)?;
    (offs.len() == lens.len()).then(|| offs.into_iter().zip(lens).collect())
}

/// SHA-256 of the whole file and, with `scan_data` for a TIFF, of its scan data alone (see
/// [`flexdrum_imaging::hash`]). One pass over the file. `None` when `cancelled` turned true before
/// the end.
pub(crate) fn hash_file(
    path: &Path,
    scan_data: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<FileHashes>> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let strips = scan_data
        .then(|| strip_ranges(path))
        .flatten()
        .filter(|r| r.iter().all(|s| s.0.saturating_add(s.1) <= len));
    let mut h = FileHasher::new(strips);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancelled() {
            return Ok(None);
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(Some(h.finish()))
}

/// The hashes of the file at `path`, of `size` bytes: `known` when they were made for a file of
/// that size (by the save that wrote it, as it wrote it), else read from the file.
pub(crate) fn hashes(path: &Path, size: u64, known: Option<&FileHashes>) -> Result<FileHashes> {
    match known {
        Some(h) if h.size == size => Ok(h.clone()),
        _ => hash_file(path, true, &|| false)?.ok_or_else(|| Error::Other("cancelled".into())),
    }
}

/// A file on a macOS volume that is not mounted (`/Volumes/<name>` is gone).
fn on_unmounted_volume(path: &Path) -> bool {
    let mut it = path.components();
    let (a, b, c) = (it.next(), it.next(), it.next());
    match (a, b, c) {
        (Some(_), Some(v), Some(name)) if v.as_os_str() == "Volumes" => {
            !Path::new("/Volumes").join(name.as_os_str()).exists()
        }
        _ => false,
    }
}

struct Row {
    id: i64,
    path: String,
    size: i64,
    mtime: i64,
    hash: String,
    scan_data: Option<String>,
}

impl Library {
    /// Days after which a file is due for another check.
    pub fn fixity_interval_days(&self) -> u32 {
        self.meta(DAYS_KEY)
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_INTERVAL_DAYS)
    }

    pub fn set_fixity_interval_days(&self, days: u32) -> Result<()> {
        self.set_meta(DAYS_KEY, &days.to_string())
    }

    /// Re-hashes the files that are due and records what it finds. Read-only on the files.
    /// `progress` gets (files done, files due, current file); setting `cancel` stops after
    /// the current chunk of the current file, which is then left unchecked.
    pub fn verify_fixity(
        &self,
        opts: &FixityOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize, &Path),
    ) -> Result<FixityReport> {
        let cutoff = opts
            .due_days
            .map_or(i64::MAX, |d| now() - i64::from(d) * 86_400);
        let due: Vec<Row> = {
            let db = self.db();
            let mut st = db.prepare(
                "SELECT id, path, size, mtime, content_hash, scan_data_hash FROM files
                 WHERE verified_at IS NULL OR verified_at < ?1
                 ORDER BY verified_at IS NOT NULL, verified_at, id",
            )?;
            st.query_map([cutoff], |r| {
                Ok(Row {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    size: r.get(2)?,
                    mtime: r.get(3)?,
                    hash: r.get(4)?,
                    scan_data: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        let total = due.len();
        let mut rep = FixityReport::default();
        for (i, row) in due.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                rep.cancelled = true;
                rep.remaining = total - i;
                break;
            }
            if opts.max_bytes.is_some_and(|m| rep.bytes >= m) {
                rep.remaining = total - i;
                break;
            }
            let path = Path::new(&row.path);
            progress(i, total, path);
            match self.check_file(row, cancel, &mut rep)? {
                Checked::Done => {}
                Checked::Cancelled => {
                    rep.cancelled = true;
                    rep.remaining = total - i;
                    break;
                }
            }
        }
        progress(total - rep.remaining, total, Path::new(""));
        if !rep.cancelled {
            self.set_meta(LAST_RUN_KEY, &now().to_string())?;
        }
        Ok(rep)
    }

    fn check_file(
        &self,
        row: &Row,
        cancel: &AtomicBool,
        rep: &mut FixityReport,
    ) -> Result<Checked> {
        let path = Path::new(&row.path);
        let before = match std::fs::metadata(path) {
            Ok(m) if m.is_file() => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if on_unmounted_volume(path) {
                    rep.skipped_offline += 1;
                } else {
                    self.db()
                        .execute("UPDATE files SET missing = 1 WHERE id = ?1", [row.id])?;
                    rep.problems
                        .push(self.problem(row.id, FixityStatus::Missing, None)?);
                }
                return Ok(Checked::Done);
            }
            _ => {
                rep.skipped_busy += 1;
                return Ok(Checked::Done);
            }
        };
        if flexdrum_imaging::host::is_cloud_placeholder(&before) {
            rep.skipped_cloud.push(path.to_path_buf());
            return Ok(Checked::Done);
        }
        let (size, mtime) = (before.len() as i64, mtime_secs(&before));
        if now() - mtime < SETTLE_SECS && mtime != row.mtime {
            rep.skipped_busy += 1;
            return Ok(Checked::Done);
        }
        let hashed = match hash_file(path, true, &|| cancel.load(Ordering::Relaxed)) {
            Ok(Some(h)) => h,
            Ok(None) => return Ok(Checked::Cancelled),
            Err(_) => {
                rep.skipped_busy += 1;
                return Ok(Checked::Done);
            }
        };
        rep.bytes += size as u64;
        // A file rewritten while it was read is judged next time.
        let after = std::fs::metadata(path).ok();
        if after
            .as_ref()
            .is_none_or(|m| m.len() as i64 != size || mtime_secs(m) != mtime)
        {
            rep.skipped_busy += 1;
            return Ok(Checked::Done);
        }
        let FileHashes {
            content: hash,
            scan_data,
            ..
        } = hashed;
        rep.checked += 1;
        let status = if hash == row.hash {
            FixityStatus::Ok
        } else if size == row.size && mtime == row.mtime {
            FixityStatus::Damaged
        } else if scan_data.is_some() && scan_data == row.scan_data {
            FixityStatus::MetadataChanged
        } else {
            FixityStatus::ChangedOutside
        };
        // Only while the row is as it was read: a save that refreshed it meanwhile wins.
        let n = if status == FixityStatus::Ok {
            self.db().execute(
                "UPDATE files SET verified_at = ?2, fixity = 'ok', missing = 0, mtime = ?3,
                    scan_data_hash = COALESCE(?4, scan_data_hash)
                 WHERE id = ?1 AND content_hash = ?5 AND mtime = ?6",
                params![row.id, now(), mtime, scan_data, row.hash, row.mtime],
            )?
        } else {
            self.db().execute(
                "UPDATE files SET verified_at = ?2, fixity = ?3, missing = 0
                 WHERE id = ?1 AND content_hash = ?4 AND mtime = ?5",
                params![row.id, now(), status.as_str(), row.hash, row.mtime],
            )?
        };
        if n == 0 {
            rep.checked -= 1;
            rep.skipped_busy += 1;
        } else if status == FixityStatus::Ok {
            rep.ok += 1;
        } else {
            rep.problems
                .push(self.problem(row.id, status, Some(now()))?);
        }
        Ok(Checked::Done)
    }

    fn problem(
        &self,
        file: i64,
        status: FixityStatus,
        verified_at: Option<i64>,
    ) -> Result<FixityProblem> {
        let db = self.db();
        Ok(db.query_row(
            "SELECT f.path, f.verified_at,
                (SELECT id FROM scans WHERE file_id = f.id AND copy_of IS NULL),
                (SELECT count(*) FROM backup_files b WHERE b.hash = f.content_hash
                    AND b.path <> f.path)
             FROM files f WHERE f.id = ?1",
            [file],
            |r| {
                Ok(FixityProblem {
                    file_id: file,
                    scan_id: r.get(2)?,
                    path: PathBuf::from(r.get::<_, String>(0)?),
                    status,
                    verified_at: verified_at.or(r.get(1)?),
                    backup_copies: r.get(3)?,
                })
            },
        )?)
    }

    /// Every file with something wrong: missing, damaged, or changed outside Flexdrum.
    pub fn fixity_problems(&self) -> Result<Vec<FixityProblem>> {
        let ids: Vec<(i64, FixityStatus)> = {
            let db = self.db();
            let mut st = db.prepare(&format!(
                "SELECT f.id, f.missing, f.fixity FROM files f WHERE {HAS_PROBLEM} ORDER BY f.path"
            ))?;
            st.query_map([], |r| {
                let missing: bool = r.get(1)?;
                let f: Option<String> = r.get(2)?;
                let status = if missing {
                    FixityStatus::Missing
                } else {
                    f.as_deref()
                        .and_then(FixityStatus::parse)
                        .unwrap_or(FixityStatus::Ok)
                };
                Ok((r.get(0)?, status))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        ids.into_iter()
            .map(|(id, s)| self.problem(id, s, None))
            .collect()
    }

    /// Counts for the Archive health view.
    pub fn fixity_summary(&self) -> Result<FixitySummary> {
        let cutoff = now() - i64::from(self.fixity_interval_days()) * 86_400;
        let db = self.db();
        let mut s = db.query_row(
            "SELECT count(*),
                coalesce(sum(verified_at IS NULL), 0),
                coalesce(sum(verified_at IS NULL OR verified_at < ?1), 0),
                coalesce(sum(missing = 0 AND coalesce(fixity, 'ok') = 'ok'), 0),
                coalesce(sum(missing = 0 AND fixity = 'damaged'), 0),
                coalesce(sum(missing = 0 AND fixity = 'metadata'), 0),
                coalesce(sum(missing = 0 AND fixity = 'changed'), 0),
                coalesce(sum(missing = 1), 0),
                min(verified_at)
             FROM files",
            [cutoff],
            |r| {
                Ok(FixitySummary {
                    files: r.get(0)?,
                    never_checked: r.get(1)?,
                    due: r.get(2)?,
                    ok: r.get(3)?,
                    damaged: r.get(4)?,
                    metadata_changed: r.get(5)?,
                    changed_outside: r.get(6)?,
                    missing: r.get(7)?,
                    oldest_verified: r.get(8)?,
                    ..Default::default()
                })
            },
        )?;
        let (n0, n1, n2): (i64, i64, i64) = db.query_row(
            "SELECT coalesce(sum(n = 0), 0), coalesce(sum(n = 1), 0), coalesce(sum(n > 1), 0) FROM (
                SELECT (SELECT count(*) FROM backup_files b WHERE b.hash = f.content_hash
                        AND b.path <> f.path) AS n FROM files f)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        (s.no_backup, s.one_backup, s.many_backups) = (n0, n1, n2);
        s.last_run = db
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [LAST_RUN_KEY],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|v| v.parse().ok());
        Ok(s)
    }

    /// Accepts a changed file as it is now: its current content becomes the recorded one.
    /// Reads the file; never writes it.
    pub fn accept_current(&self, file: i64) -> Result<()> {
        let (path, was): (String, String) = self.db().query_row(
            "SELECT path, content_hash FROM files WHERE id = ?1",
            [file],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let p = Path::new(&path);
        let meta = std::fs::metadata(p)?;
        let h = hashes(p, meta.len(), None)?;
        // A save or a restore while it was read: what was read is not the file any more.
        let after = std::fs::metadata(p)?;
        let changed = || Error::Other(format!("{} changed while it was read", p.display()));
        if after.len() != meta.len() || after.modified().ok() != meta.modified().ok() {
            return Err(changed());
        }
        let n = self.db().execute(
            "UPDATE files SET size = ?2, mtime = ?3, content_hash = ?4, scan_data_hash = ?5,
                missing = 0, verified_at = ?6, fixity = 'ok'
             WHERE id = ?1 AND content_hash = ?7",
            params![
                file,
                meta.len() as i64,
                mtime_secs(&meta),
                h.content,
                h.scan_data,
                now(),
                was
            ],
        )?;
        if n == 0 { Err(changed()) } else { Ok(()) }
    }

    /// The backup folders: copies of scans found under them are counted.
    pub fn backup_folders(&self) -> Vec<PathBuf> {
        self.meta(BACKUPS_KEY)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn add_backup_folder(&self, dir: &Path) -> Result<()> {
        let dir = crate::paths::canonical(dir);
        let mut all = self.backup_folders();
        if !all.contains(&dir) {
            all.push(dir);
            self.save_backup_folders(&all)?;
        }
        Ok(())
    }

    pub fn remove_backup_folder(&self, dir: &Path) -> Result<()> {
        let dir = crate::paths::canonical(dir);
        let mut all = self.backup_folders();
        all.retain(|d| *d != dir);
        self.save_backup_folders(&all)?;
        self.forget_backups_outside(&all)
    }

    fn save_backup_folders(&self, all: &[PathBuf]) -> Result<()> {
        let json = serde_json::to_string(all).map_err(|e| Error::Other(e.to_string()))?;
        self.set_meta(BACKUPS_KEY, &json)
    }

    fn forget_backups_outside(&self, folders: &[PathBuf]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let paths: Vec<String> = {
            let mut st = tx.prepare("SELECT path FROM backup_files")?;
            st.query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        for p in paths {
            if !folders.iter().any(|f| Path::new(&p).starts_with(f)) {
                tx.execute("DELETE FROM backup_files WHERE path = ?1", [p])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Hashes the scan files found under the backup folders that could be copies of a library
    /// file (same size), skipping the ones already hashed with the same size and time.
    /// Read-only on the backups. `progress` gets (files done, files to look at, current file).
    pub fn scan_backups(
        &self,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize, &Path),
    ) -> Result<BackupReport> {
        let folders = self.backup_folders();
        let mut rep = BackupReport::default();
        let sizes: HashSet<i64> = {
            let db = self.db();
            let mut st = db.prepare("SELECT DISTINCT size FROM files")?;
            st.query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut found = Vec::new();
        for f in &folders {
            if f.is_dir() {
                walk(f, 32, &mut found);
            } else {
                rep.unavailable.push(f.clone());
            }
        }
        let known: HashMap<String, (i64, i64)> = {
            let db = self.db();
            let mut st = db.prepare("SELECT path, size, mtime FROM backup_files")?;
            st.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
                .collect::<rusqlite::Result<_>>()?
        };
        let total = found.len();
        let mut present: HashSet<String> = HashSet::new();
        for (i, p) in found.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                rep.cancelled = true;
                break;
            }
            progress(i, total, p);
            let path_s = p.to_string_lossy().into_owned();
            present.insert(path_s.clone());
            let Ok(meta) = std::fs::metadata(p) else {
                continue;
            };
            let (size, mtime) = (meta.len() as i64, mtime_secs(&meta));
            if !sizes.contains(&size) || flexdrum_imaging::host::is_cloud_placeholder(&meta) {
                continue;
            }
            if known.get(&path_s) == Some(&(size, mtime)) {
                rep.cached += 1;
                continue;
            }
            match hash_file(p, false, &|| cancel.load(Ordering::Relaxed)) {
                Ok(Some(FileHashes { content: hash, .. })) => {
                    self.db().execute(
                        "INSERT INTO backup_files(path, size, mtime, hash) VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(path) DO UPDATE SET size = excluded.size,
                            mtime = excluded.mtime, hash = excluded.hash",
                        params![path_s, size, mtime, hash],
                    )?;
                    rep.hashed += 1;
                }
                Ok(None) => {
                    rep.cancelled = true;
                    break;
                }
                Err(_) => {}
            }
        }
        progress(total, total, Path::new(""));
        for f in &folders {
            if !f.is_dir() && !rep.unavailable.contains(f) {
                rep.unavailable.push(f.clone());
            }
        }
        if !rep.cancelled {
            // Forget copies that are gone, or no longer under a backup folder; keep those of a
            // folder that is not mounted right now.
            let mut db = self.db();
            let tx = db.transaction()?;
            for p in known.keys() {
                let under = folders.iter().find(|f| Path::new(p).starts_with(f));
                let drop = match under {
                    None => true,
                    Some(f) => f.is_dir() && !present.contains(p),
                };
                if drop {
                    tx.execute("DELETE FROM backup_files WHERE path = ?1", [p])?;
                }
            }
            tx.commit()?;
        }
        Ok(rep)
    }
}

enum Checked {
    Done,
    Cancelled,
}

#[cfg(test)]
mod tests {
    use flexdrum_imaging::ScanDocumentExt;
    use flexdrum_imaging::develop::Film;
    use flexdrum_imaging::document::Flavor;

    use super::*;
    use crate::fixtures;

    /// A save hashes its file as it writes it; the library takes those hashes instead of reading
    /// the file again, so they must equal what reading it back gives, or entries made either way
    /// would stop matching.
    #[test]
    fn a_save_hashes_its_file_as_reading_it_back_does() {
        let dir = std::env::temp_dir().join(format!("fd-save-hashes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (seed, film) in [(1, Film::ColorNegative), (4, Film::BwNegative)] {
            for flavor in [Flavor::Flexdrum, Flavor::FlexColor] {
                let path = dir.join(format!("{seed}-{flavor:?}.fff"));
                let saved = fixtures::scan(seed, film).save(&path, flavor).unwrap();
                let read = hash_file(&path, true, &|| false).unwrap().unwrap();
                assert_eq!(saved, read, "{seed} {flavor:?}");
                assert!(saved.scan_data.is_some());
                assert_eq!(saved.content, crate::content_hash(&path).unwrap());
                assert_eq!(
                    hashes(&path, saved.size, Some(&saved)).unwrap(),
                    read,
                    "known hashes are taken"
                );
            }
        }
        // Hashes made for another file (a different size) are not trusted: the file is read.
        let path = dir.join(format!("1-{:?}.fff", Flavor::Flexdrum));
        let other = FileHashes {
            content: "0".repeat(64),
            scan_data: None,
            size: 1,
        };
        let size = std::fs::metadata(&path).unwrap().len();
        assert_eq!(
            hashes(&path, size, Some(&other)).unwrap(),
            hash_file(&path, true, &|| false).unwrap().unwrap()
        );
        // The library records the save's hashes as its own.
        let saved = fixtures::scan(2, Film::ColorNegative)
            .save(&path, Flavor::Flexdrum)
            .unwrap();
        let lib = Library::open_in_memory().unwrap();
        lib.register_file(&path, 0, Some(&saved)).unwrap();
        assert_eq!(lib.scan_data_hash(&path), saved.scan_data);
        std::fs::remove_dir_all(&dir).ok();
    }
}
